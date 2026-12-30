use super::*;
use crate::{
    Meta,
    meta::{blob, field, int, item, string},
};
#[cfg(feature = "bench")]
use std::io::{self, IoSlice};
#[cfg(unix)]
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::{
    fs::{File, OpenOptions},
    io::Read,
};
use walkdir::WalkDir;
#[cfg(unix)]
const OPEN_FLAGS: i32 = libc::O_NOFOLLOW | libc::O_NONBLOCK;
#[cfg(windows)]
use super::windows::Positioned;
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
#[cfg(windows)]
const OPEN_FLAGS: u32 = windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

#[cfg(feature = "bench")]
pub(super) enum BenchWriter {
    Ordinary,
    Prehash,
    Adaptive(Mutex<prehash::Selector>),
    Locked(Mutex<()>),
    Threaded(writer::Queue),
    Grouped,
    Vectored,
    Mapped(Mutex<mapped::Writer>),
}

#[cfg(feature = "bench")]
impl BenchWriter {
    fn configured(layout: &Layout, overwrite: bool) -> Result<Self> {
        if layout.v2.is_some() {
            return Ok(Self::Ordinary);
        }
        Ok(match std::env::var("ZT_BENCH_STORAGE").as_deref() {
            Err(std::env::VarError::NotPresent) | Ok("pwrite") => Self::Ordinary,
            Ok("prehash") => Self::Prehash,
            Ok("adaptive") => Self::Adaptive(Mutex::default()),
            Ok("locked") => Self::Locked(Mutex::new(())),
            Ok("writer") => Self::Threaded(writer::Queue::new()?),
            Ok("grouped") => Self::Grouped,
            Ok("pwritev") => Self::Vectored,
            Ok(mode @ ("reserved" | "mapped" | "window")) => {
                if overwrite || !layout.padding.is_empty() || layout.files.len() != 1 {
                    return Ok(Self::Ordinary);
                }
                let window = match mode {
                    "reserved" => 0,
                    "mapped" => layout.size,
                    _ => 32 << 20,
                };
                Self::Mapped(Mutex::new(mapped::Writer::new(layout.size, window)))
            }
            _ => bail!("unknown benchmark storage"),
        })
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, PartialEq, Eq)]
pub struct FileAttributes {
    pub hidden: bool,
    pub executable: bool,
    pub sha1: Option<String>,
    pub symlink: Option<PathBuf>,
}
impl FileAttributes {
    pub(super) fn parse(dict: &[u8]) -> Result<Self> {
        let attr = blob(dict, b"attr").unwrap_or_default();
        let sha1 = if field(dict, b"sha1").is_some() {
            let hash = blob(dict, b"sha1")
                .filter(|h| h.len() == 20)
                .context("invalid file sha1")?;
            Some(hex::encode(hash))
        } else {
            None
        };
        let symlink = if attr.contains(&b'l') {
            ensure!(
                !attr.contains(&b'p')
                    && (field(dict, b"length").is_none() || int(dict, b"length") == Some(0)),
                "invalid symlink length"
            );
            let mut path = PathBuf::new();
            list(
                field(dict, b"symlink path").context("missing symlink target")?,
                |mut part| {
                    path.push(component(
                        string(&mut part).context("bad symlink component")?,
                    )?);
                    Ok(())
                },
            )?;
            ensure!(!path.as_os_str().is_empty(), "empty symlink target");
            Some(path)
        } else {
            None
        };
        Ok(Self {
            hidden: attr.contains(&b'h'),
            executable: attr.contains(&b'x'),
            sha1,
            symlink,
        })
    }
    fn empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(serde::Serialize, PartialEq, Eq)]
pub(super) struct Entry {
    #[serde(skip_serializing_if = "FileAttributes::empty")]
    pub attributes: FileAttributes,
    pub path: PathBuf,
    pub length: usize,
    pub offset: usize,
}

/// BEP 38 hints can appear on either side of the info dictionary.
#[derive(Default)]
pub(super) struct Hints {
    similar: HashSet<Id20>,
    collections: HashSet<String>,
}

impl Hints {
    fn parse(raw: &[u8], info: &[u8]) -> Self {
        let mut hints = Self::default();
        for dict in [info, raw] {
            for key in [b"similar".as_slice(), b"collections"] {
                let Some(values) = field(dict, key) else {
                    continue;
                };
                // Optional hints cannot invalidate a usable torrent or grow without bound.
                let _ = list(values, |mut value| {
                    ensure!(
                        hints.similar.len() + hints.collections.len() < 256,
                        "too many hints"
                    );
                    if let Some(bytes) = string(&mut value) {
                        if key == b"similar" {
                            if let Ok(hash) = bytes.try_into() {
                                hints.similar.insert(Id20::new(hash));
                            }
                        } else if (1..=256).contains(&bytes.len())
                            && let Ok(name) = std::str::from_utf8(bytes)
                        {
                            hints.collections.insert(name.to_owned());
                        }
                    }
                    Ok(())
                });
            }
        }
        hints
    }
}

pub(super) struct Layout {
    pub hints: Hints,
    pub hash: Id20,
    pub name: String,
    pub private: bool,
    pub trackers: Vec<String>,
    pub tiers: Vec<std::ops::Range<usize>>,
    pub padding: Vec<std::ops::Range<usize>>,
    pub web_seeds: Vec<webseed::Seed>,
    pub files: Vec<Entry>,
    pub base: PathBuf,
    pub folder: PathBuf,
    pub piece: usize,
    pub size: usize,
    pub hashes: Vec<[u8; 20]>,
    pub v2: Option<v2::Index>,
    pub info: Vec<u8>,
    pub feed: Option<feed::Feed>,
}

pub(super) fn component(raw: &[u8]) -> Result<&str> {
    let name = std::str::from_utf8(raw)?;
    ensure!(
        !matches!(name, "" | "." | "..") && !name.contains(['/', '\\', '\0']),
        "invalid path component"
    );
    #[cfg(windows)]
    {
        let stem = name
            .split('.')
            .next()
            .unwrap()
            .trim_end()
            .to_ascii_uppercase();
        let device = ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
        ensure!(
            !name.ends_with([' ', '.'])
                && !name.contains([':', '*', '?', '"', '<', '>', '|'])
                && !name.chars().any(char::is_control)
                && !device
                && !matches!(
                    stem.as_str(),
                    "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
                ),
            "invalid Windows filename"
        );
    }
    Ok(name)
}

pub(super) fn list(mut raw: &[u8], mut visit: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    raw = raw.strip_prefix(b"l").context("expected list")?;
    while raw != b"e" {
        visit(item(&mut raw, 1).context("invalid list item")?)?;
    }
    Ok(())
}

impl Layout {
    pub fn matches_update(&self, hash: &str) -> bool {
        if hash.len() == 64 {
            self.v2.as_ref().is_some_and(|v| v.id.as_string() == hash)
        } else {
            !self.hashes.is_empty() && self.hash.as_string() == hash
        }
    }

    pub fn related(&self, other: &Self, previous_feed: Option<&str>) -> bool {
        !other.private
            && (self.hints.similar.contains(&other.hash)
                || other.hints.similar.contains(&self.hash)
                || !self.hints.collections.is_disjoint(&other.hints.collections)
                || (self.feed.is_some()
                    && other.feed.is_some()
                    && previous_feed.is_some_and(|h| other.matches_update(h))))
    }

    pub fn parse(raw: &[u8], root: &Path) -> Result<Self> {
        ensure!(raw.len() <= 64 << 20, "metainfo too large");
        let info = field(raw, b"info").context("invalid torrent")?;
        let name = component(blob(info, b"name").context("missing name")?)?.to_owned();
        let mut folder = root.to_owned();
        let mut padding = Vec::new();
        let (files, piece, size, hash, hashes, v2) =
            if field(info, b"meta version").is_some() || field(info, b"file tree").is_some() {
                let mut tree = v2::Tree::parse(info)?;
                let (index, hashes, single) = tree.validate(info, raw, &name)?;
                if !single {
                    folder.push(&name);
                }
                let hash = if hashes.is_empty() {
                    index.swarm()
                } else {
                    Id20::new(Sha1::digest(info).into())
                };
                (tree.files, tree.piece, tree.size, hash, hashes, Some(index))
            } else {
                let m = Meta::parse(raw).context("invalid torrent")?;
                ensure!(m.layer.is_none(), "invalid v1 torrent");

                let mut files = Vec::new();

                if let Some(raw) = field(m.info, b"files") {
                    folder.push(&name);
                    let mut offset = 0;
                    let mut seen = HashSet::new();
                    list(raw, |f| {
                        let attributes = FileAttributes::parse(f)?;
                        let length = if attributes.symlink.is_some() {
                            0
                        } else {
                            int(f, b"length").context("missing length")?
                        };
                        if blob(f, b"attr").is_some_and(|attr| attr.contains(&b'p')) {
                            padding.push(offset..offset + length);
                            offset += length;
                            return Ok(());
                        }
                        let mut path = PathBuf::new();
                        list(field(f, b"path").context("missing path")?, |mut part| {
                            path.push(component(string(&mut part).context("invalid path")?)?);
                            Ok(())
                        })?;
                        ensure!(
                            !path.as_os_str().is_empty() && seen.insert(path.clone()),
                            "invalid or duplicate path"
                        );
                        files.push(Entry {
                            attributes,
                            path,
                            length,
                            offset,
                        });
                        offset += length;
                        Ok(())
                    })?;
                } else {
                    files.push(Entry {
                        attributes: FileAttributes::parse(info)?,
                        path: name.clone().into(),
                        length: m.size,
                        offset: 0,
                    });
                }
                ensure!(!files.is_empty(), "no payload files");
                let hashes = m
                    .hashes
                    .context("expected v1 hashes")?
                    .as_chunks::<20>()
                    .0
                    .to_vec();
                (files, m.piece, m.size, Id20::new(m.swarm), hashes, None)
            };
        if files.iter().any(|f| f.attributes.symlink.is_some()) {
            let targets: HashSet<_> = files
                .iter()
                .filter(|f| f.attributes.symlink.is_none())
                .map(|f| &f.path)
                .collect();
            for f in &files {
                if let Some(target) = &f.attributes.symlink {
                    ensure!(
                        targets.contains(target),
                        "symlink must point to a regular torrent file"
                    );
                }
            }
        }
        let feed = feed::Feed::parse(info, &files, folder != root)?;
        let mut trackers = Vec::new();
        let mut tiers = Vec::new();
        let push = |trackers: &mut Vec<String>, b: &[u8]| {
            if let Ok(url) = std::str::from_utf8(b)
                && trackers.len() < 64
                && !trackers.iter().any(|u| u == url)
            {
                trackers.push(url.to_owned());
            }
        };
        if let Some(listed) = field(raw, b"announce-list") {
            list(listed, |tier| {
                let start = trackers.len();
                list(tier, |mut value| {
                    if let Some(url) = string(&mut value) {
                        push(&mut trackers, url);
                    }
                    Ok(())
                })?;
                if start < trackers.len() {
                    tiers.push(start..trackers.len());
                }
                Ok(())
            })?;
        } else if let Some(url) = blob(raw, b"announce") {
            push(&mut trackers, url);
        }
        Ok(Self {
            hints: Hints::parse(raw, info),
            feed,
            tiers,
            padding,
            hash,
            name,
            files,
            base: root.to_owned(),
            folder,
            private: int(info, b"private") == Some(1),
            trackers,
            web_seeds: webseed::parse(raw)?,
            piece,
            size,
            hashes,
            v2,
            info: info.to_vec(),
        })
    }

    pub fn count(&self) -> usize {
        self.v2
            .as_ref()
            .map_or(self.hashes.len(), |v| v.pieces.len())
    }
    pub fn other_swarm(&self) -> Option<Id20> {
        self.v2
            .as_ref()
            .map(v2::Index::swarm)
            .filter(|h| *h != self.hash)
    }
    pub fn magnet(&self) -> Result<String> {
        let mut magnet = Magnet::new(
            (!self.hashes.is_empty()).then_some(self.hash),
            self.v2.as_ref().map(|v| v.id),
            Vec::new(),
            None,
        )?
        .to_string();
        let mut params = url::form_urlencoded::Serializer::new(String::new());
        for url in &self.trackers {
            params.append_pair("tr", url);
        }
        for seed in &self.web_seeds {
            let webseed::Seed::File(url) = seed else {
                continue;
            };
            params.append_pair("ws", url.as_str());
        }
        let params = params.finish();
        if !params.is_empty() {
            magnet.push('&');
            magnet.push_str(&params);
        }
        Ok(magnet)
    }
    pub fn public_path(&self, index: usize) -> PathBuf {
        self.folder
            .strip_prefix(&self.base)
            .expect("layout under base")
            .join(&self.files[index].path)
    }
    pub fn describe(&self, value: &mut Value) {
        if let Some(feed) = &self.feed {
            value["feed"] = json!(feed);
        }
        value["web_seed_count"] = json!(self.web_seeds.len());
        value["version"] = json!(match (&self.v2, self.hashes.is_empty()) {
            (None, _) => "v1",
            (Some(_), true) => "v2",
            _ => "hybrid",
        });
        if let Some(v) = &self.v2 {
            value["hash_v2"] = json!(v.id.as_string());
        }
    }
    pub fn len(&self, i: usize) -> usize {
        let start = i * self.piece;
        let end = if self.v2.is_some() {
            let f = &self.files[self.files.partition_point(|f| f.offset + f.length <= start)];
            f.offset + f.length
        } else {
            self.size
        };
        self.piece.min(end - start)
    }
    // JS peers can request the alignment gap as part of the preceding piece.
    pub fn wire_len(&self, i: usize) -> usize {
        self.v2
            .as_ref()
            .map_or_else(|| self.len(i), |v| self.piece.min(v.end - i * self.piece))
    }

    pub fn valid_request(&self, i: usize, offset: usize, length: usize) -> bool {
        if i >= self.count() || !(1..=BLOCK).contains(&length) {
            return false;
        }
        let size = self.wire_len(i);
        // libtorrent can request the complete final block of a v2-only torrent.
        let limit = if self.hashes.is_empty() {
            size.next_multiple_of(BLOCK)
        } else {
            size
        };
        offset < size && length <= limit - offset
    }

    pub fn valid(&self, i: usize, data: &[u8]) -> bool {
        if data.len() != self.len(i) {
            return false;
        }
        if let Some(v) = &self.v2 {
            let leaves = if v.short.contains(&i) {
                data.len().div_ceil(BLOCK).next_power_of_two()
            } else {
                self.piece / BLOCK
            };
            if crate::meta::root(data, BLOCK, leaves, [0; 32]) != v.pieces[i] {
                return false;
            }
            if self.hashes.is_empty() {
                return true;
            }
            return v2::padded_sha1(data, self.wire_len(i)) == self.hashes[i];
        }
        let start = i * self.piece;
        let end = start + data.len();
        let first = self.padding.partition_point(|p| p.end <= start);
        for pad in &self.padding[first..] {
            if pad.start >= end {
                break;
            }
            if data[pad.start.saturating_sub(start)..pad.end.min(end) - start]
                .iter()
                .any(|&b| b != 0)
            {
                return false;
            }
        }
        Sha1::digest(data)[..] == self.hashes[i]
    }
    pub fn inspect(&self) -> Value {
        let mut value = json!({"hash":self.hash.as_string(),"name":self.name,"private":self.private,"files":self.files,"folder":self.folder});
        self.describe(&mut value);
        value
    }
    pub fn ranges(
        &self,
        offset: usize,
        len: usize,
        mut visit: impl FnMut(usize, u64, std::ops::Range<usize>) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let mut i = self
            .files
            .partition_point(|f| f.offset + f.length <= offset);
        while let Some(f) = self.files.get(i) {
            if f.offset >= offset + len {
                break;
            }
            let start = f.offset.saturating_sub(offset);
            let end = len.min(f.offset + f.length - offset);
            if end > start {
                visit(i, offset.saturating_sub(f.offset) as u64, start..end)?;
            }
            i += 1;
        }
        Ok(())
    }
}

type CachedFile = (Instant, resume::Stamp, Arc<File>);

#[derive(Default)]
pub(super) struct SeedFiles(Mutex<HashMap<PathBuf, CachedFile>>);

impl SeedFiles {
    pub fn expire(&self) {
        self.0
            .lock()
            .retain(|_, (used, ..)| used.elapsed() < Duration::from_secs(60));
    }
}

impl Store {
    fn open_read_only(&self, index: usize) -> std::io::Result<Arc<File>> {
        let path = self.layout.folder.join(&self.layout.files[index].path);
        let expected = self.stamps.as_ref().expect("verified seed").lock()[index];
        if let Some(cache) = &self.cache
            && let Some((used, stamp, file)) = cache.0.lock().get_mut(&path)
            && *stamp == expected
        {
            *used = Instant::now();
            return Ok(file.clone());
        }
        let parent = path.parent().unwrap();
        if parent.canonicalize()? != parent {
            return Err(std::io::Error::other("redirected seed parent"));
        }
        let file = Arc::new(
            OpenOptions::new()
                .read(true)
                .custom_flags(OPEN_FLAGS)
                .open(&path)?,
        );
        if resume::stamp(&file)? != expected {
            return Err(std::io::Error::other("seed file changed"));
        }
        if let Some(cache) = &self.cache {
            let mut files = cache.0.lock();
            if files.len() >= 512
                && let Some(old) = files
                    .iter()
                    .min_by_key(|(_, v)| v.0)
                    .map(|(k, _)| k.clone())
            {
                files.remove(&old);
            }
            files.insert(path, (Instant::now(), expected, file.clone()));
        }
        Ok(file)
    }
}

pub(super) struct Store {
    pub stamps: Option<Mutex<Vec<resume::Stamp>>>,
    pub cache: Option<Arc<SeedFiles>>,
    pub read_only: bool,
    chunks: Option<chunks::Chunks>,
    pub layout: Layout,
    pub files: Vec<File>,
    #[cfg(feature = "bench")]
    pub writer: BenchWriter,
}

impl Store {
    // Preflight every entry before unregistering the job. Never walk or remove directories.
    pub(super) fn payload_paths(&self) -> Result<Vec<PathBuf>> {
        ensure!(
            self.chunks.is_none() && self.layout.files.len() == self.files.len(),
            "expected disk storage"
        );
        self.layout
            .files
            .iter()
            .zip(&self.files)
            .map(|(entry, open)| {
                let path = self.layout.folder.join(&entry.path);
                let parent = path.parent().context("missing payload parent")?;
                ensure!(
                    parent.canonicalize()? == parent,
                    "redirected payload parent"
                );
                let current = OpenOptions::new()
                    .read(true)
                    .custom_flags(OPEN_FLAGS)
                    .open(&path)?;
                #[cfg(unix)]
                {
                    let (a, b) = (open.metadata()?, current.metadata()?);
                    ensure!(
                        b.is_file() && a.dev() == b.dev() && a.ino() == b.ino(),
                        "payload was replaced"
                    );
                }
                #[cfg(windows)]
                {
                    let (a, b, _) = super::windows::info(open, false)?;
                    let (c, d, _) = super::windows::info(&current, false)?;
                    ensure!((a, b) == (c, d), "payload was replaced");
                }
                Ok(path)
            })
            .collect()
    }

    pub fn custom(layout: Layout, chunks: chunks::Chunks) -> Self {
        Self {
            layout,
            stamps: None,
            cache: None,
            read_only: false,
            chunks: Some(chunks),
            files: Vec::new(),
            #[cfg(feature = "bench")]
            writer: BenchWriter::Ordinary,
        }
    }
    pub fn open(root: &Path, layout: Layout, overwrite: bool) -> Result<Self> {
        Self::open_files(root, layout, overwrite, false)
    }
    // Completed imports may be hard links. Never open those in
    // write mode. Add/resume still require exclusively owned payloads.
    pub fn open_seed(root: &Path, layout: Layout) -> Result<Self> {
        Self::open_files(root, layout, true, true)
    }
    fn open_files(root: &Path, layout: Layout, overwrite: bool, seed: bool) -> Result<Self> {
        let mut files = Vec::new();
        let mut stamps = Vec::new();
        let mut unique = HashSet::new();
        for entry in &layout.files {
            let path = layout.folder.join(&entry.path);
            let mut parent = root.to_owned();
            for component in path.parent().unwrap().strip_prefix(root)?.components() {
                parent.push(component);
                if !seed && !parent.try_exists()? {
                    std::fs::create_dir(&parent)?;
                }
                let metadata = parent.symlink_metadata()?;
                #[cfg(windows)]
                ensure!(
                    metadata.file_attributes()
                        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                        == 0,
                    "redirected parent directory"
                );
                ensure!(metadata.is_dir(), "unsafe parent directory");
            }
            let file = OpenOptions::new()
                .read(true)
                .write(!seed)
                .create(!seed)
                .create_new(!overwrite && !seed)
                .custom_flags(OPEN_FLAGS)
                .open(&path)
                .with_context(|| format!("opening {}", path.display()))?;
            let stat = file.metadata()?;
            #[cfg(unix)]
            let identity = {
                ensure!(seed || stat.nlink() == 1, "invalid or shared file");
                (stat.dev(), stat.ino())
            };
            #[cfg(windows)]
            let identity = {
                let (volume, index, _) = super::windows::info(&file, seed)?;
                (volume, index)
            };
            ensure!(
                stat.is_file() && unique.insert(identity),
                "invalid or shared file"
            );
            ensure!(
                stat.len() <= entry.length as u64 && (!seed || stat.len() == entry.length as u64),
                "existing file exceeds declared length"
            );
            if seed {
                stamps.push(resume::stamp(&file)?);
            } else {
                files.push(file);
            }
        }
        Ok(Self {
            #[cfg(feature = "bench")]
            writer: BenchWriter::configured(&layout, overwrite)?,
            stamps: seed.then(|| Mutex::new(stamps)),
            cache: seed.then(Arc::default),
            read_only: seed,
            chunks: None,
            layout,
            files,
        })
    }
    pub fn read(&self, offset: usize, buf: &mut [u8]) -> std::io::Result<()> {
        if let Some(chunks) = &self.chunks {
            return chunks.read(&self.layout, offset, buf);
        }
        if !self.layout.padding.is_empty() {
            buf.fill(0);
        }
        self.layout.ranges(offset, buf.len(), |i, pos, range| {
            if self.read_only {
                return self.open_read_only(i)?.read_exact_at(&mut buf[range], pos);
            }
            self.files[i].read_exact_at(&mut buf[range], pos)
        })
    }
    pub fn write(&self, offset: usize, buf: &[u8]) -> std::io::Result<()> {
        if self.read_only {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        if let Some(chunks) = &self.chunks {
            return chunks.write(&self.layout, offset, buf);
        }
        #[cfg(feature = "bench")]
        if let BenchWriter::Mapped(writer) = &self.writer {
            return writer.lock().write(&self.files[0], offset, buf);
        }
        self.layout.ranges(offset, buf.len(), |i, pos, range| {
            #[cfg(feature = "bench")]
            WRITES.fetch_add(1, Ordering::Relaxed);
            self.files[i].write_all_at(&buf[range], pos)
        })
    }

    #[cfg(feature = "bench")]
    pub fn write_run(&self, mut offset: usize, bufs: &mut [IoSlice<'_>]) -> io::Result<()> {
        if self.layout.padding.is_empty()
            && matches!(self.writer, BenchWriter::Vectored)
            && bufs.len() > 1
        {
            let i = self
                .layout
                .files
                .partition_point(|f| f.offset + f.length <= offset);
            let entry = &self.layout.files[i];
            let local = offset - entry.offset;
            if bufs.iter().map(|b| b.len()).sum::<usize>() <= entry.length - local {
                return write_all_vectored_at(bufs, local as i64, |parts, at| {
                    WRITES.fetch_add(1, Ordering::Relaxed);
                    nix::sys::uio::pwritev(&self.files[i], parts, at).map_err(Into::into)
                });
            }
        }
        // Pieces crossing file boundaries retain the ordinary range splitting.
        for buf in bufs {
            self.write(offset, buf)?;
            offset += buf.len();
        }
        Ok(())
    }
}

#[cfg(feature = "bench")]
fn write_all_vectored_at(
    mut bufs: &mut [IoSlice<'_>],
    mut offset: i64,
    mut write: impl FnMut(&[IoSlice<'_>], i64) -> io::Result<usize>,
) -> io::Result<()> {
    while !bufs.is_empty() {
        match write(bufs, offset) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                IoSlice::advance_slices(&mut bufs, n);
                offset += n as i64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(feature = "bench")]
static WRITES: AtomicUsize = AtomicUsize::new(0);

#[cfg(feature = "bench")]
#[unsafe(no_mangle)]
extern "C" fn zt_bench_writes() -> usize {
    WRITES.load(Ordering::Relaxed)
}

pub(super) fn encode(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(format!("{}:", b.len()).as_bytes());
    out.extend_from_slice(b);
}

pub(super) fn envelope(info: &[u8], trackers: &[String]) -> Vec<u8> {
    let mut out = vec![b'd'];
    if let Some(first) = trackers.first() {
        out.extend_from_slice(b"8:announce");
        encode(&mut out, first.as_bytes());
        out.extend_from_slice(b"13:announce-listl");
        for url in trackers {
            out.push(b'l');
            encode(&mut out, url.as_bytes());
            out.push(b'e');
        }
        out.push(b'e');
    }
    out.extend_from_slice(b"4:info");
    out.extend_from_slice(info);
    out.push(b'e');
    out
}

pub(super) fn open_feed_file(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_FLAGS)
        .open(path)?;
    ensure!(file.metadata()?.is_file(), "invalid feed item");
    Ok(file)
}

pub(super) fn create(
    path: &Path,
    piece: usize,
    trackers: &[String],
    cancel: &CancellationToken,
) -> Result<Vec<u8>> {
    ensure!(
        (BLOCK..=16 << 20).contains(&piece) && piece.is_power_of_two(),
        "invalid piece length"
    );
    let mut info = vec![b'd'];
    let folder = path.is_dir();
    if folder {
        info.extend_from_slice(b"5:filesl");
    }
    let mut hashes = Vec::new();
    let mut buffer = vec![0; piece];
    let mut used = 0;
    for entry in WalkDir::new(path).sort_by_file_name() {
        let entry = entry?;
        if entry.file_type().is_dir() {
            continue;
        }
        ensure!(entry.file_type().is_file(), "expected regular seed file");
        let mut f = File::open(entry.path())?;
        let mut left = f.metadata()?.len();
        if folder {
            info.push(b'd');
        }
        info.extend_from_slice(format!("6:lengthi{left}e").as_bytes());
        if folder {
            info.extend_from_slice(b"4:pathl");
            for part in entry.path().strip_prefix(path)?.iter() {
                encode(
                    &mut info,
                    part.to_str().context("invalid filename")?.as_bytes(),
                );
            }
            info.extend_from_slice(b"ee");
        }
        while left > 0 {
            ensure!(!cancel.is_cancelled(), "session cancelled");
            let n = (piece - used).min(left as usize);
            f.read_exact(&mut buffer[used..used + n])?;
            used += n;
            left -= n as u64;
            if used == piece {
                hashes.extend_from_slice(&Sha1::digest(&buffer));
                used = 0;
            }
            ensure!(info.len() + hashes.len() <= 64 << 20, "metainfo too large");
        }
    }
    if used > 0 {
        hashes.extend_from_slice(&Sha1::digest(&buffer[..used]));
    }
    if folder {
        info.push(b'e');
    }
    info.extend_from_slice(b"4:name");
    encode(
        &mut info,
        path.file_name()
            .and_then(|n| n.to_str())
            .context("invalid name")?
            .as_bytes(),
    );
    info.extend_from_slice(format!("12:piece lengthi{piece}e6:pieces").as_bytes());
    encode(&mut info, &hashes);
    info.push(b'e');
    Ok(envelope(&info, trackers))
}

#[cfg(all(test, feature = "bench"))]
mod tests {
    use super::*;

    #[test]
    fn vectored_write_retries_interrupts_and_short_writes() {
        let mut buffers = [
            IoSlice::new(b"abc"),
            IoSlice::new(b"defg"),
            IoSlice::new(b"h"),
        ];
        let mut steps = [
            Err(io::Error::from(io::ErrorKind::Interrupted)),
            Ok(2),
            Ok(5),
            Ok(1),
        ]
        .into_iter();
        let mut written = Vec::new();
        write_all_vectored_at(&mut buffers, 100, |pending, at| {
            assert_eq!(at, 100 + written.len() as i64);
            let remaining: Vec<u8> = pending.iter().flat_map(|b| b.iter().copied()).collect();
            assert_eq!(remaining, b"abcdefgh"[written.len()..]);
            let n = steps.next().unwrap()?;
            written.extend_from_slice(&remaining[..n]);
            Ok(n)
        })
        .unwrap();
        assert_eq!(written, b"abcdefgh");
    }

    #[test]
    fn vectored_write_propagates_stalls_and_disk_errors() {
        let mut buffers = [IoSlice::new(b"ab"), IoSlice::new(b"cd")];
        let stalled = write_all_vectored_at(&mut buffers, 0, |_, _| Ok(0)).unwrap_err();
        assert_eq!(stalled.kind(), io::ErrorKind::WriteZero);
        let full = write_all_vectored_at(&mut buffers, 0, |_, at| {
            if at == 0 {
                Ok(3)
            } else {
                Err(io::Error::from_raw_os_error(libc::ENOSPC))
            }
        })
        .unwrap_err();
        assert_eq!(full.raw_os_error(), Some(libc::ENOSPC));
    }
}
