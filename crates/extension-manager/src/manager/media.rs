//! File-scoped playback capabilities. Guest code sees metadata and indices only.
mod artwork;
use super::{Client, Error, panel::Panel};
use axum::{
    body::Body,
    http::{HeaderMap, Method, StatusCode},
    response::Response,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::{
    Arc, RwLock,
    atomic::{AtomicU32, Ordering},
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tokio::sync::{OnceCell, Semaphore, watch};
use ztorrent_rust::Torrent;

#[derive(Clone, Copy, serde::Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    All,
    Video,
    Audio,
}

#[derive(Clone)]
pub struct File {
    torrent: Torrent,
    index: usize,
    offset: usize,
    size: usize,
    mime: &'static str,
    name: String,
    art: Option<artwork::Source>,
}

pub fn catalog(client: &Client, page: usize, kind: Kind) -> (Vec<File>, bool) {
    let mut skip = page.saturating_mul(16);
    let mut files = Vec::new();
    for torrent in client.torrents() {
        let Ok(entries) = torrent.files() else {
            continue;
        };
        let mut verified = None;
        for (index, f) in entries.iter().enumerate() {
            if f.length == 0 {
                continue;
            }
            let ext = f
                .path
                .extension()
                .and_then(|v| v.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let mime = match ext.as_str() {
                "avi" => "video/x-msvideo",
                "mp4" | "m4v" => "video/mp4",
                "webm" => "video/webm",
                "mov" => "video/quicktime",
                "mkv" => "video/x-matroska",
                "mp3" => "audio/mpeg",
                "m4a" => "audio/mp4",
                "flac" => "audio/flac",
                "ogg" | "opus" => "audio/ogg",
                "wav" => "audio/wav",
                "aac" => "audio/aac",
                _ => continue,
            };
            let video = mime.starts_with("video/");
            if kind != Kind::All && video != (kind == Kind::Video) {
                continue;
            }
            if skip > 0 {
                skip -= 1;
                continue;
            }
            if files.len() == 16 {
                return (files, true);
            }
            let name: String = f
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect();
            if name.trim().is_empty() {
                continue;
            }
            let art = if kind != Kind::All {
                let bytes = verified.get_or_insert_with(|| {
                    torrent
                        .activity()
                        .map(|a| a.verified_bytes)
                        .unwrap_or_default()
                });
                artwork::find(&torrent, &entries, index, video, bytes)
            } else {
                None
            };
            files.push(File {
                art,
                torrent: torrent.clone(),
                index,
                offset: f.offset,
                size: f.length,
                mime,
                name,
            });
        }
    }
    (files, false)
}

pub fn metadata(files: &[File]) -> Value {
    Value::Array(
        files
            .iter()
            .map(|f| json!({"name":f.name,"size":f.size,"mime":f.mime}))
            .collect(),
    )
}

#[derive(Serialize)]
pub struct Track {
    #[serde(skip)]
    pub session_id: usize,
    pub has_cover: bool,
    pub row: usize,
    pub url: String,
    pub mime: &'static str,
}

#[derive(Clone)]
pub struct Artwork {
    source: artwork::Source,
    bytes: Arc<OnceCell<Option<Vec<u8>>>>,
}
impl Artwork {
    pub async fn load(&self) -> Option<Vec<u8>> {
        static DECODERS: Semaphore = Semaphore::const_new(3);
        self.bytes
            .get_or_init(|| async {
                let _permit = DECODERS.acquire().await.ok()?;
                self.source.load().await
            })
            .await
            .clone()
    }
}
struct Grant {
    rate: Arc<AtomicU32>,
    artwork: Option<Artwork>,
    id: String,
    file: File,
    expires: Instant,
    cancel: watch::Sender<()>,
}
#[derive(Default)]
pub struct Player(RwLock<BTreeMap<String, Grant>>);

impl Player {
    pub(super) fn clear(&self) {
        self.0.write().unwrap().clear();
    }

    pub fn revoke(&self, id: &str) {
        self.0
            .write()
            .unwrap()
            .retain(|_, g| g.id != id && g.expires > Instant::now());
    }

    pub fn issue(&self, id: &str, panel: &Panel, files: &[File]) -> Result<Vec<Track>, Error> {
        let mut tokens = self.0.write().unwrap();
        tokens.retain(|_, g| g.expires > Instant::now());
        let mut existing = BTreeMap::new();
        let mut covers = BTreeMap::new();
        for (token, g) in tokens.iter() {
            if g.id != id {
                continue;
            }
            existing.insert((g.file.torrent.session_id(), g.file.index), token.clone());
            if let Some(art) = &g.artwork {
                covers.insert(art.source.key, art.clone());
            }
        }
        let mut grants = Vec::new();
        let mut tracks = Vec::new();
        for (row, r) in panel.rows.iter().enumerate() {
            let Some(index) = r.media else { continue };
            let file = files
                .get(index)
                .ok_or_else(|| Error::msg("Invalid media index"))?
                .clone();
            let key = (file.torrent.session_id(), file.index);
            let token = if let Some(token) = existing.get(&key) {
                token.clone()
            } else {
                let mut secret = [0; 32];
                getrandom::fill(&mut secret)?;
                let token = super::digest(&secret);
                existing.insert(key, token.clone());
                token
            };
            let artwork = file.art.clone().map(|source| {
                covers
                    .entry(source.key)
                    .or_insert_with(|| Artwork {
                        source,
                        bytes: Arc::new(OnceCell::new()),
                    })
                    .clone()
            });
            tracks.push(Track {
                session_id: file.torrent.session_id(),
                has_cover: artwork.is_some(),
                row,
                url: format!("/media/{token}"),
                mime: file.mime,
            });
            grants.push((token, file, artwork));
        }
        for (token, file, artwork) in grants {
            let g = tokens.entry(token).or_insert_with(|| Grant {
                id: id.into(),
                rate: Arc::new(AtomicU32::new(match file.mime {
                    "audio/wav" => 192_000,
                    "audio/flac" => 100_000,
                    mime if mime.starts_with("audio/") => 32_000,
                    _ => 1_000_000,
                })),
                file,
                artwork: None,
                expires: Instant::now() + Duration::from_secs(6 * 3600),
                cancel: watch::channel(()).0,
            });
            if artwork.is_some() {
                g.artwork = artwork;
            }
        }
        Ok(tracks)
    }

    /// Update active and future ranges from container duration, never HTTP burst speed.
    pub fn set_duration(&self, token: &str, seconds: f64) -> bool {
        if !seconds.is_finite() || seconds <= 0.0 {
            return false;
        }
        let tokens = self.0.read().unwrap();
        let Some(grant) = tokens.get(token).filter(|g| g.expires > Instant::now()) else {
            return false;
        };
        let rate = (grant.file.size as f64 / seconds)
            .ceil()
            .clamp(1.0, 64_000_000.0);
        grant.rate.store(rate as u32, Ordering::Relaxed);
        true
    }

    pub fn artwork(&self, token: &str) -> Option<Artwork> {
        self.0
            .read()
            .unwrap()
            .get(token)
            .filter(|g| g.expires > Instant::now())?
            .artwork
            .clone()
    }
    pub fn serve(
        &self,
        token: &str,
        method: Method,
        headers: HeaderMap,
    ) -> Result<Response, StatusCode> {
        let (file, rate, mut cancel) = {
            let tokens = self.0.read().unwrap();
            let grant = tokens
                .get(token)
                .filter(|g| g.expires > Instant::now())
                .ok_or(StatusCode::NOT_FOUND)?;
            (
                grant.file.clone(),
                grant.rate.clone(),
                grant.cancel.subscribe(),
            )
        };
        let size = file.size;
        let mut reply = Response::builder()
            .header("accept-ranges", "bytes")
            .header("cache-control", "private, no-store")
            .header("x-content-type-options", "nosniff")
            .header("cross-origin-resource-policy", "same-origin")
            .header("content-security-policy", "default-src 'none'; sandbox")
            .header("referrer-policy", "no-referrer");
        let span = if let Some(value) = headers.get("range") {
            let Some(span) = value
                .to_str()
                .ok()
                .and_then(|s| ztorrent_rust::file_byte_range(s, size))
            else {
                return Ok(reply
                    .status(416)
                    .header("content-range", format!("bytes */{size}"))
                    .body(Body::empty())
                    .unwrap());
            };
            reply = reply.status(206).header(
                "content-range",
                format!("bytes {}-{}/{size}", span.start, span.end - 1),
            );
            span
        } else {
            0..size
        };
        let len = span.len();
        let body = if method == Method::HEAD {
            Body::empty()
        } else {
            let mut reader = file
                .torrent
                .playback(file.index)
                .map_err(|_| StatusCode::GONE)?;
            Body::from_stream(async_stream::stream! {
                let mut offset = span.start;
                while offset < span.end {
                    // Keep Ogg reads within a 32 KiB block even after an unaligned seek.
                    let chunk = if file.mime == "audio/ogg" {
                        const BLOCK: usize = 32 << 10;
                        BLOCK - (file.offset + offset) % BLOCK
                    } else {
                        128 << 10
                    };
                    let read = reader.read(
                        offset as u64,
                        (span.end - offset).min(chunk),
                        rate.load(Ordering::Relaxed),
                    );
                    let result=tokio::select!{
                        biased;
                        _=cancel.changed()=>break,
                        result=tokio::time::timeout(Duration::from_secs(60),read)=>result,
                    };
                    match result{
                        Ok(Ok(bytes)) if !bytes.is_empty()=>{offset+=bytes.len();yield Ok(bytes);}
                        _=>{yield Err(std::io::Error::other("Media unavailable"));break;}
                    }
                }
            })
        };
        Ok(reply
            .header("content-type", file.mime)
            .header("content-length", len)
            .body(body)
            .unwrap())
    }
}
