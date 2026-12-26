//! Artwork comes only from verified data in the selected torrent.
use std::{io::Cursor, path::Path, time::Duration};
use ztorrent_rust::{FileInfo, Torrent};

const MAX: usize = 4 << 20;
#[derive(Clone)]
pub(super) struct Source {
    pub key: (usize, usize),
    torrent: Torrent,
    length: usize,
    embedded: bool,
}

pub(super) fn find(
    torrent: &Torrent,
    files: &[FileInfo],
    index: usize,
    video: bool,
    verified: &[usize],
) -> Option<Source> {
    let path = &files[index].path;
    let stem = |p: &Path| {
        p.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
    };
    let name = stem(path);
    let common = if video {
        ["poster", "cover", "folder", "front"]
    } else {
        ["cover", "folder", "front", "poster"]
    };
    let sidecar = files
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            if f.length == 0 || f.length > MAX || verified.get(i) != Some(&f.length) {
                return None;
            }
            let ext = f.path.extension()?.to_str()?.to_ascii_lowercase();
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                return None;
            }
            let same = f.path.parent() == path.parent();
            let root = f.path.parent() == Some(Path::new(""));
            if !same && !root {
                return None;
            }
            let title = stem(&f.path);
            let score = if same && (title == name || title == format!("{name}-poster")) {
                0
            } else {
                common.iter().position(|v| *v == title)? + if same { 1 } else { 5 }
            };
            Some((score, i))
        })
        .min();
    let (i, embedded) = match sidecar {
        Some((_, i)) => (i, false),
        None if path.extension()?.to_str()?.eq_ignore_ascii_case("mp3")
            && verified.get(index) == Some(&files[index].length) =>
        {
            (index, true)
        }
        _ => return None,
    };
    Some(Source {
        key: (torrent.session_id(), i),
        torrent: torrent.clone(),
        length: files[i].length,
        embedded,
    })
}

impl Source {
    pub async fn load(&self) -> Option<Vec<u8>> {
        let read = |length| {
            tokio::time::timeout(
                Duration::from_millis(250),
                self.torrent.read(self.key.1, 0, length),
            )
        };
        let embedded = self.embedded;
        let size = if embedded {
            let header = read(10).await.ok()?.ok()?;
            if header.len() != 10
                || !header.starts_with(b"ID3")
                || header[6..].iter().any(|b| *b > 127)
            {
                return None;
            }
            let size = 10
                + header[6..]
                    .iter()
                    .fold(0usize, |n, &b| (n << 7) | b as usize);
            if size > MAX || size > self.length {
                return None;
            }
            size
        } else {
            self.length
        };
        let data = read(size).await.ok()?.ok()?;
        tokio::task::spawn_blocking(move || {
            if embedded {
                let tag = id3::Tag::read_from2(Cursor::new(data)).ok()?;
                let picture = tag.pictures().next()?;
                thumbnail(&picture.data)
            } else {
                thumbnail(&data)
            }
        })
        .await
        .ok()?
    }
}

fn thumbnail(data: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits);
    let img = reader.decode().ok()?.thumbnail(288, 432).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82)
        .encode_image(&img)
        .ok()?;
    Some(out)
}
