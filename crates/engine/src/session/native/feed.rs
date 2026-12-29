//! BEP 49. Feed contents are untrusted metadata until explicitly selected.
use super::*;
use crate::meta::{blob, field};
use storage::{Entry, component, encode};

#[derive(Default, Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FeedOptions {
    /// Root filenames in publication order.
    pub items: Vec<String>,
    pub archive: bool,
    pub archive_next: Option<String>,
    pub prev: Option<String>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Feed {
    /// File indices of root-level items, excluding padding and metadata directories.
    pub items: Vec<usize>,
    pub archive: bool,
    pub archive_next: Option<String>,
    pub prev: Option<String>,
    pub source: Option<String>,
}

impl Feed {
    pub(super) fn parse(info: &[u8], files: &[Entry], multi: bool) -> Result<Option<Self>> {
        let Some(dict) = field(info, b"bep49") else {
            return Ok(None);
        };
        ensure!(
            multi && dict.starts_with(b"d"),
            "expected multi-file BEP 49 feed"
        );
        let link = |key: &[u8]| -> Result<Option<String>> {
            if field(dict, key).is_none() {
                return Ok(None);
            }
            let uri = std::str::from_utf8(blob(dict, key).context("invalid feed link")?)?;
            ensure!(
                uri.starts_with("magnet:?") && uri.len() <= 8192,
                "invalid feed magnet"
            );
            if key == b"bep46 source" {
                ensure!(update::Source::parse(uri)?.is_some(), "invalid feed source");
            } else {
                let m = Magnet::parse(uri)?;
                ensure!(
                    m.as_id20().is_some() || m.as_id32().is_some(),
                    "missing archive hash"
                );
            }
            Ok(Some(uri.to_owned()))
        };
        let archive = match field(dict, b"archive") {
            None => false,
            Some(b"i1e") => true,
            _ => bail!("invalid archive flag"),
        };
        let source = link(b"bep46 source")?;
        let prev = link(b"prev")?;
        ensure!(
            !archive || (source.is_none() && prev.is_none()),
            "archive cannot have source or previous revision"
        );
        let mut items = Vec::new();
        for (index, f) in files.iter().enumerate() {
            if f.path.components().count() == 1 {
                ensure!(
                    f.attributes.sha1.is_some() && f.attributes.symlink.is_none(),
                    "feed item requires a regular file with SHA-1"
                );
                items.push(index);
            }
        }
        Ok(Some(Self {
            items,
            archive,
            source,
            prev,
            archive_next: link(b"archive next")?,
        }))
    }
}

pub(super) fn create(
    path: &Path,
    options: FeedOptions,
    piece: usize,
    trackers: &[String],
    cancel: &CancellationToken,
) -> Result<Vec<u8>> {
    use std::io::Read;
    ensure!(
        path.is_dir() && !options.items.is_empty(),
        "expected a nonempty feed directory"
    );
    ensure!(
        (BLOCK..=16 << 20).contains(&piece) && piece.is_power_of_two(),
        "invalid feed piece length"
    );
    let mut info = b"d5:bep49d".to_vec();
    if options.archive {
        info.extend(b"7:archivei1e")
    }
    for (name, value) in [
        ("archive next", options.archive_next),
        ("bep46 source", options.source),
        ("prev", options.prev),
    ] {
        if let Some(value) = value {
            encode(&mut info, name.as_bytes());
            encode(&mut info, value.as_bytes());
        }
    }
    info.extend(b"e5:filesl");
    let mut hashes = Vec::new();
    let mut buf = vec![0; piece];
    for name in options.items {
        let file = path.join(component(name.as_bytes())?);
        ensure!(
            file.symlink_metadata()?.is_file(),
            "feed item must be a regular file"
        );
        let mut source = storage::open_feed_file(&file)?;
        let len = usize::try_from(source.metadata()?.len())?;
        let mut digest = Sha1::new();
        for start in (0..len).step_by(piece) {
            ensure!(!cancel.is_cancelled(), "session closed");
            let size = piece.min(len - start);
            source.read_exact(&mut buf[..size])?;
            digest.update(&buf[..size]);
            buf[size..].fill(0);
            hashes.extend(Sha1::digest(&buf));
            ensure!(hashes.len() <= 64 << 20, "feed too large");
        }
        info.extend(format!("d6:lengthi{len}e4:pathl").as_bytes());
        encode(&mut info, name.as_bytes());
        info.extend(b"e4:sha120:");
        info.extend(digest.finalize());
        info.push(b'e');
        let pad = (piece - len % piece) % piece;
        if pad > 0 {
            info.extend(format!("d4:attr1:p6:lengthi{pad}e4:pathl4:.pad").as_bytes());
            encode(&mut info, pad.to_string().as_bytes());
            info.extend(b"ee");
        }
        ensure!(info.len() + hashes.len() <= 64 << 20, "feed too large");
    }
    info.extend(b"e4:name");
    encode(
        &mut info,
        path.file_name()
            .and_then(|s| s.to_str())
            .context("invalid feed name")?
            .as_bytes(),
    );
    info.extend(format!("12:piece lengthi{piece}e6:pieces").as_bytes());
    encode(&mut info, &hashes);
    info.push(b'e');
    Ok(storage::envelope(&info, trackers))
}

impl Torrent {
    pub(super) async fn feed_item(&self, index: usize) -> Result<Vec<u8>> {
        let l = &self.store.layout;
        ensure!(
            l.feed
                .as_ref()
                .is_some_and(|feed| feed.items.binary_search(&index).is_ok()),
            "not a feed item"
        );
        let f = &l.files[index];
        ensure!(f.length <= 64 << 20, "feed item too large");
        ensure!(
            self.progress.lock().file_progress[index] == f.length,
            "feed item is incomplete"
        );
        let mut data = Vec::with_capacity(f.length);
        while data.len() < f.length {
            data.extend(
                self.read(
                    index,
                    data.len() as u64,
                    (f.length - data.len()).min(8 << 20),
                )
                .await?,
            );
        }
        ensure!(
            f.attributes.sha1.as_deref() == Some(&hex::encode(Sha1::digest(&data))),
            "feed item SHA-1 mismatch"
        );
        Layout::parse(&data, Path::new(""))?;
        Ok(data)
    }

    // Only copy complete pieces into a new revision. File digests are lookup hints.
    pub(super) fn reuse_feed(&mut self, old: &Torrent) -> Result<()> {
        let src = &old.store.layout;
        let dst = &self.store.layout;
        let (Some(a), Some(b)) = (&src.feed, &dst.feed) else {
            return Ok(());
        };
        let mut offsets = HashMap::new();
        let p = old.progress.lock();
        for &i in &a.items {
            let f = &src.files[i];
            if f.length > 0 && p.file_progress[i] == f.length {
                offsets.insert((&f.attributes.sha1, f.length), f.offset);
            }
        }
        drop(p);
        if offsets.is_empty() {
            return Ok(());
        }
        let mut buf = Vec::new();
        for i in 0..dst.count() {
            ensure!(!self.removed.is_cancelled(), "session closed");
            let start = i * dst.piece;
            buf.clear();
            let mut complete = true;
            dst.ranges(start, dst.len(i), |idx, pos, range| {
                let f = &dst.files[idx];
                if let Some(offset) = offsets.get(&(&f.attributes.sha1, f.length))
                    && b.items.binary_search(&idx).is_ok()
                {
                    buf.resize(dst.len(i), 0);
                    complete &= old
                        .store
                        .read(*offset + pos as usize, &mut buf[range])
                        .is_ok();
                } else {
                    complete = false
                }
                Ok(())
            })?;
            if complete && !buf.is_empty() && dst.valid(i, &buf) {
                self.store.write(start, &buf)?;
            }
        }
        self.scan(false)
    }
}

#[test]
fn attributes_and_links() -> Result<()> {
    let raw=b"d4:infod5:filesld4:attr3:hxq6:lengthi1e4:pathl1:ae4:sha120:abcdefghijklmnopqrsted4:attr1:l4:pathl1:be12:symlink pathl1:aeee4:name1:x12:piece lengthi1e6:pieces20:abcdefghijklmnopqrstee";
    let layout = Layout::parse(raw, Path::new(""))?;
    assert!(layout.files[0].attributes.hidden && layout.files[0].attributes.executable);
    assert_eq!(
        layout.files[1].attributes.symlink.as_deref(),
        Some(Path::new("a"))
    );
    for target in ["2:..", "1:b", "1:c"] {
        let invalid = String::from_utf8_lossy(raw)
            .replace("symlink pathl1:a", &format!("symlink pathl{target}"));
        assert!(Layout::parse(invalid.as_bytes(), Path::new("")).is_err());
    }
    Ok(())
}
