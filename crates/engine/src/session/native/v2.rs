//! BEP 52 file alignment and authenticated piece layers.
use super::*;
use crate::meta::{Hash, blob, field, int, item, padding, root, string};
use sha2::Sha256;
use std::collections::BTreeMap;
use storage::{Entry, component, encode, list};

pub(super) type Layers = BTreeMap<Hash, Vec<u8>>;
const MAX_PIECES: usize = (64 << 20) / 32;

pub(super) struct Index {
    pub id: Id32,
    pub pieces: Vec<Hash>,
    pub short: HashSet<usize>,
    pub roots: HashMap<Hash, usize>,
    pub end: usize,
}

pub fn swarm(id: Id32) -> Id20 {
    Id20::new(id.0[..20].try_into().unwrap())
}
impl Index {
    pub fn swarm(&self) -> Id20 {
        swarm(self.id)
    }
}

pub(super) struct Tree {
    pub files: Vec<Entry>,
    pub piece: usize,
    pub size: usize,
    pub roots: Vec<Option<Hash>>,
    end: usize,
}

fn dictionary<'a>(
    dict: &'a [u8],
    mut visit: impl FnMut(&'a [u8], &'a [u8]) -> Result<()>,
) -> Result<()> {
    let mut rest = dict.strip_prefix(b"d").context("expected dictionary")?;
    let mut last = None;
    while rest != b"e" {
        let key = string(&mut rest).context("invalid dictionary key")?;
        ensure!(
            last.is_none_or(|k| k < key),
            "unsorted or duplicate dictionary key"
        );
        last = Some(key);
        visit(key, item(&mut rest, 1).context("invalid dictionary value")?)?;
    }
    Ok(())
}

pub(super) fn padded_sha1(data: &[u8], len: usize) -> [u8; 20] {
    let mut digest = Sha1::new().chain_update(data);
    let mut left = len - data.len();
    while left > 0 {
        let n = left.min(BLOCK);
        digest.update(&[0; BLOCK][..n]);
        left -= n;
    }
    digest.finalize().into()
}

fn layer_root(bytes: &[u8], piece: usize) -> Hash {
    root(
        bytes,
        32,
        (bytes.len() / 32).next_power_of_two(),
        padding(piece / BLOCK),
    )
}

impl Tree {
    pub fn parse(info: &[u8]) -> Result<Self> {
        dictionary(info, |_, _| Ok(()))?;
        ensure!(
            int(info, b"meta version") == Some(2),
            "unsupported meta version"
        );
        let piece = int(info, b"piece length").context("missing piece length")?;
        ensure!(
            (BLOCK..=16 << 20).contains(&piece) && piece.is_power_of_two(),
            "invalid v2 piece length"
        );
        let mut tree = Self {
            files: vec![],
            piece,
            size: 0,
            roots: vec![],
            end: 0,
        };
        tree.walk(
            field(info, b"file tree").context("missing file tree")?,
            Path::new(""),
        )?;
        ensure!(tree.size > 0, "empty torrent");
        Ok(tree)
    }

    fn walk(&mut self, dict: &[u8], path: &Path) -> Result<()> {
        let mut leaf = false;
        ensure!(dict != b"de", "empty file tree node");
        dictionary(dict, |key, value| {
            ensure!(!leaf, "file also used as directory");
            if !key.is_empty() {
                return self.walk(value, &path.join(component(key)?));
            }
            leaf = true;
            dictionary(value, |_, _| Ok(()))?;
            ensure!(
                !path.as_os_str().is_empty()
                    && path.as_os_str().len() <= 4096
                    && self.files.len() < 65536,
                "invalid file tree path or count"
            );
            ensure!(
                !blob(value, b"attr").is_some_and(|attr| attr.contains(&b'p')),
                "unsupported v2 file attributes"
            );
            let attributes = storage::FileAttributes::parse(value)?;
            let length = if attributes.symlink.is_some() {
                0
            } else {
                int(value, b"length").context("missing v2 length")?
            };
            let offset = self.end.next_multiple_of(self.piece);
            self.end = offset.checked_add(length).context("file too large")?;
            ensure!(
                self.end.div_ceil(self.piece) <= MAX_PIECES,
                "too many v2 pieces"
            );
            let hash = if length == 0 {
                ensure!(field(value, b"pieces root").is_none(), "root on empty file");
                None
            } else {
                Some(
                    blob(value, b"pieces root")
                        .context("missing pieces root")?
                        .try_into()
                        .context("invalid pieces root")?,
                )
            };
            self.size += length;
            self.files.push(Entry {
                attributes,
                path: path.to_owned(),
                length,
                offset,
            });
            self.roots.push(hash);
            Ok(())
        })
    }

    fn hybrid(&mut self, info: &[u8], name: &str) -> Result<(usize, bool)> {
        if let Some(files) = field(info, b"files") {
            ensure!(field(info, b"length").is_none(), "conflicting v1 layout");
            let mut index = 0;
            let mut offset = 0usize;
            list(files, |file| {
                let attrs = storage::FileAttributes::parse(file)?;
                let length = if attrs.symlink.is_some() {
                    0
                } else {
                    int(file, b"length").context("missing length")?
                };
                if blob(file, b"attr").is_some_and(|s| s.contains(&b'p')) {
                    ensure!(
                        length > 0 && length == offset.next_multiple_of(self.piece) - offset,
                        "invalid hybrid padding"
                    );
                    offset = offset.checked_add(length).context("invalid file length")?;
                    return Ok(());
                }
                let mut path = PathBuf::new();
                list(field(file, b"path").context("missing path")?, |mut part| {
                    path.push(component(string(&mut part).context("invalid path")?)?);
                    Ok(())
                })?;
                ensure!(!path.as_os_str().is_empty(), "empty path");
                let f = self.files.get_mut(index).context("extra hybrid file")?;
                ensure!(
                    f.path == path
                        && f.length == length
                        && f.offset == offset
                        && f.attributes.symlink == attrs.symlink,
                    "mismatched hybrid files"
                );
                f.attributes.hidden |= attrs.hidden;
                f.attributes.executable |= attrs.executable;
                f.attributes.sha1 = f.attributes.sha1.take().or(attrs.sha1);
                index += 1;
                offset = offset.checked_add(length).context("invalid file length")?;
                Ok(())
            })?;
            ensure!(index == self.files.len(), "incomplete hybrid layout");
            Ok((offset, false))
        } else {
            ensure!(
                self.files.len() == 1
                    && self.files[0].path == Path::new(name)
                    && int(info, b"length") == Some(self.size),
                "mismatched single-file hybrid"
            );
            Ok((self.size, true))
        }
    }

    pub fn validate(
        &mut self,
        info: &[u8],
        raw: &[u8],
        name: &str,
    ) -> Result<(Index, Vec<[u8; 20]>, bool)> {
        let mut layers = HashMap::new();
        if let Some(dict) = field(raw, b"piece layers") {
            dictionary(dict, |key, mut value| {
                let hash: Hash = key.try_into().context("invalid layer key")?;
                let bytes = string(&mut value).context("invalid layer")?;
                layers.insert(hash, bytes);
                Ok(())
            })?;
        }
        let mut pieces = Vec::new();
        let mut short = HashSet::new();
        let mut roots = HashMap::new();
        for (i, (f, hash)) in self.files.iter().zip(&self.roots).enumerate() {
            let Some(hash) = hash else { continue };
            let count = f.length.div_ceil(self.piece);
            if let Some(&j) = roots.get(hash) {
                let prev: &Entry = &self.files[j];
                ensure!(prev.length == f.length, "inconsistent duplicate root");
            } else {
                roots.insert(*hash, i);
            }
            if count == 1 {
                short.insert(pieces.len());
                pieces.push(*hash);
            } else {
                let bytes = layers.get(hash).context("missing v2 piece layer")?;
                ensure!(
                    bytes.len() == 32 * count && layer_root(bytes, self.piece) == *hash,
                    "invalid v2 piece layer"
                );
                pieces.extend_from_slice(bytes.as_chunks::<32>().0);
            }
        }
        ensure!(
            layers.keys().all(|h| roots
                .get(h)
                .is_some_and(|&i| self.files[i].length > self.piece)),
            "unreferenced piece layer"
        );
        let (end, single, hashes) = if field(info, b"pieces").is_some() {
            let (end, single) = self.hybrid(info, name)?;
            let bytes = blob(info, b"pieces").context("missing v1 hashes")?;
            ensure!(bytes.len() == pieces.len() * 20, "wrong hybrid piece count");
            (end, single, bytes.as_chunks::<20>().0.to_vec())
        } else {
            ensure!(
                field(info, b"files").is_none() && field(info, b"length").is_none(),
                "incomplete hybrid torrent"
            );
            (
                self.end,
                self.files.len() == 1 && self.files[0].path == Path::new(name),
                vec![],
            )
        };
        Ok((
            Index {
                id: Id32::new(Sha256::digest(info).into()),
                pieces,
                short,
                roots,
                end,
            },
            hashes,
            single,
        ))
    }
}

pub fn envelope(info: &[u8], trackers: &[String], layers: &Layers) -> Vec<u8> {
    let mut out = storage::envelope(info, trackers);
    out.pop();
    out.extend_from_slice(b"12:piece layersd");
    for (hash, bytes) in layers {
        encode(&mut out, hash);
        encode(&mut out, bytes);
    }
    out.extend_from_slice(b"ee");
    out
}

pub fn create(
    path: &Path,
    piece: usize,
    trackers: &[String],
    cancel: &CancellationToken,
    hybrid: bool,
) -> Result<Vec<u8>> {
    use std::io::Read;
    ensure!(
        (BLOCK..=16 << 20).contains(&piece) && piece.is_power_of_two(),
        "invalid piece length"
    );
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("invalid name")?;
    let folder = path.is_dir();
    let mut layers = Layers::new();
    let mut tree = vec![b'd'];
    let mut previous = Vec::<String>::new();
    let mut v1 = vec![];
    let mut hashes = vec![];
    let mut buf = vec![0; piece];
    let mut pad = 0;
    let mut count = 0;
    for entry in walkdir::WalkDir::new(path).sort_by_file_name() {
        let entry = entry?;
        if entry.file_type().is_dir() {
            continue;
        }
        ensure!(entry.file_type().is_file(), "expected regular seed file");
        let relative = if folder {
            entry.path().strip_prefix(path)?
        } else {
            Path::new(name)
        };
        let parts = relative
            .iter()
            .map(|s| s.to_str().context("invalid path"))
            .collect::<Result<Vec<_>>>()?;
        ensure!(parts.len() <= 26, "file tree too deep");
        let shared = parts
            .iter()
            .zip(&previous)
            .take_while(|(a, b)| a == b)
            .count();
        tree.extend(std::iter::repeat_n(b'e', previous.len() - shared));
        previous.truncate(shared);
        for &part in &parts[shared..] {
            encode(&mut tree, part.as_bytes());
            tree.push(b'd');
            previous.push(part.to_owned());
        }
        let mut file = fs::File::open(entry.path())?;
        let length = usize::try_from(file.metadata()?.len())?;
        if hybrid {
            if folder {
                if pad > 0 {
                    hashes.extend_from_slice(&padded_sha1(&buf[..piece - pad], piece));
                    v1.extend_from_slice(
                        format!("d4:attr1:p6:lengthi{pad}e4:pathl4:.pad").as_bytes(),
                    );
                    encode(&mut v1, pad.to_string().as_bytes());
                    v1.extend_from_slice(b"ee");
                }
                v1.push(b'd');
            }
            v1.extend_from_slice(format!("6:lengthi{length}e").as_bytes());
            if folder {
                v1.extend_from_slice(b"4:pathl");
                for part in &parts {
                    encode(&mut v1, part.as_bytes());
                }
                v1.extend_from_slice(b"ee");
            }
        }
        tree.extend_from_slice(format!("0:d6:lengthi{length}e").as_bytes());
        let mut bytes = vec![];
        pad = 0;
        for start in (0..length).step_by(piece) {
            ensure!(!cancel.is_cancelled(), "session cancelled");
            count += 1;
            ensure!(count <= MAX_PIECES, "too many pieces");
            let n = piece.min(length - start);
            file.read_exact(&mut buf[..n])?;
            let leaves = if length <= piece {
                n.div_ceil(BLOCK).next_power_of_two()
            } else {
                piece / BLOCK
            };
            bytes.extend_from_slice(&root(&buf[..n], BLOCK, leaves, [0; 32]));
            if hybrid {
                // Delay padding the tail until we know another file follows.
                pad = piece - n;
                if pad == 0 {
                    hashes.extend_from_slice(&Sha1::digest(&buf[..n]));
                }
            }
        }
        if length > 0 {
            let hash = layer_root(&bytes, piece);
            tree.extend_from_slice(b"11:pieces root");
            encode(&mut tree, &hash);
            if length > piece {
                layers.entry(hash).or_insert(bytes);
            }
        }
        tree.push(b'e');
        ensure!(
            tree.len() + v1.len() + hashes.len() <= 64 << 20,
            "metainfo too large"
        );
    }
    if pad > 0 {
        hashes.extend_from_slice(&Sha1::digest(&buf[..piece - pad]));
    }
    tree.extend(std::iter::repeat_n(b'e', previous.len() + 1));
    let mut info = b"d9:file tree".to_vec();
    info.extend(tree);
    if hybrid {
        if folder {
            info.extend_from_slice(b"5:filesl");
        }
        info.extend(v1);
        if folder {
            info.push(b'e');
        }
    }
    info.extend_from_slice(b"12:meta versioni2e4:name");
    encode(&mut info, name.as_bytes());
    info.extend_from_slice(format!("12:piece lengthi{piece}e").as_bytes());
    if hybrid {
        info.extend_from_slice(b"6:pieces");
        encode(&mut info, &hashes);
    }
    info.push(b'e');
    Ok(envelope(&info, trackers, &layers))
}

// BEP 52 requests name a subtree by its height above the 16 KiB leaves.
// Piece-level nodes use authenticated metadata. Lower nodes require local data.
fn node(t: &Torrent, f: &Entry, level: u32, position: usize) -> Result<Hash> {
    let layout = &t.store.layout;
    let width = 1usize << level;
    let start = width * position * BLOCK;
    if start >= f.length {
        return Ok(padding(width));
    }
    let blocks = layout.piece / BLOCK;
    if width >= blocks {
        let at = (f.offset + start) / layout.piece;
        let n = (f.length - start)
            .div_ceil(layout.piece)
            .min(width / blocks);
        let pieces = &layout.v2.as_ref().unwrap().pieces[at..at + n];
        return Ok(root(
            pieces.as_flattened(),
            32,
            width / blocks,
            padding(blocks),
        ));
    }
    let piece = (f.offset + start) / layout.piece;
    ensure!(t.progress.lock().verified[piece], "piece unavailable");
    let mut data = vec![0; (width * BLOCK).min(f.length - start)];
    t.store.read(f.offset + start, &mut data)?;
    Ok(root(&data, BLOCK, width, [0; 32]))
}

pub fn response(
    t: &Torrent,
    hash: Hash,
    base: u32,
    index: usize,
    len: usize,
    proof: u32,
) -> Result<Vec<u8>> {
    let layout = &t.store.layout;
    let v2 = layout.v2.as_ref().context("missing v2 index")?;
    let f = &layout.files[*v2.roots.get(&hash).context("unknown pieces root")?];
    let blocks = f.length.div_ceil(BLOCK);
    let height = blocks.next_power_of_two().ilog2();
    ensure!(
        (base == 0 || base == (layout.piece / BLOCK).ilog2())
            && base < height
            && (2..=512).contains(&len)
            && len.is_power_of_two()
            && index.is_multiple_of(len)
            && index << base < blocks
            && index + len <= 1usize << (height - base)
            && proof < height - base,
        "invalid hash range"
    );
    let mut out = Vec::with_capacity(len * 32);
    for pos in index..index + len {
        out.extend_from_slice(&node(t, f, base, pos)?);
    }
    for level in len.ilog2()..=proof {
        out.extend_from_slice(&node(t, f, base + level, (index >> level) ^ 1)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn serve_leaf_proof_and_reject_invalid_ranges() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("zt-tree-{}", rand::random::<u64>()));
        let data = vec![42u8; 4 * BLOCK + 11];
        fs::write(&path, &data).unwrap();
        let cancel = CancellationToken::new();
        let raw = create(&path, 2 * BLOCK, &[], &cancel, true).unwrap();
        let layout = Layout::parse(&raw, &dir).unwrap();
        let hash = *layout.v2.as_ref().unwrap().roots.keys().next().unwrap();
        let store = Store::open(&dir, layout, true).unwrap();
        fs::remove_file(&path).unwrap();
        let mut t =
            Torrent::new(0, raw, store, vec![], None, Strategy::Sequential, cancel).unwrap();
        assert!(response(&t, hash, 0, 0, 2, 2).is_err());
        t.scan(false).unwrap();
        assert!(t.progress.lock().finished());
        let reply = response(&t, hash, 0, 0, 2, 2).unwrap();
        assert_eq!(reply.len(), 128);
        assert_eq!(reply[..32], Sha256::digest(&data[..BLOCK])[..]);
        let mut node = Hash::try_from(&reply[..32]).unwrap();
        for uncle in reply[32..].as_chunks::<32>().0 {
            node = Sha256::new()
                .chain_update(node)
                .chain_update(uncle)
                .finalize()
                .into();
        }
        assert_eq!(node, hash);
        let last = response(&t, hash, 1, 2, 2, 0).unwrap();
        assert_eq!(last[32..], padding(2));
        for (base, index, len, proof) in [
            (0, 1, 2, 0),
            (1, 4, 2, 0),
            (0, 0, 3, 0),
            (0, 0, 1024, 0),
            (0, 0, 2, 3),
            (32, 0, 2, 0),
        ] {
            assert!(response(&t, hash, base, index, len, proof).is_err());
        }
    }
}
