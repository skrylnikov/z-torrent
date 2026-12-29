use crate::BLOCK;
use sha1::{Digest, Sha1};
use sha2::Sha256;

pub(crate) type Hash = [u8; 32];

pub use z_torrent_dht::bencode::{blob, entries, field, int, item, string};

fn parent(left: Hash, right: Hash) -> Hash {
    Sha256::new()
        .chain_update(left)
        .chain_update(right)
        .finalize()
        .into()
}

// BEP 52 pads partial trees with zero hashes, not hashes of zero-filled blocks.
pub(crate) fn root(data: &[u8], stride: usize, leaves: usize, pad: Hash) -> Hash {
    if leaves == 1 {
        if data.is_empty() {
            return pad;
        }
        if stride == BLOCK {
            return Sha256::digest(data).into();
        }
        return data.try_into().expect("piece layer checked at parse time");
    }
    let (a, b) = data.split_at(data.len().min(stride * (leaves / 2)));
    parent(
        root(a, stride, leaves / 2, pad),
        root(b, stride, leaves / 2, pad),
    )
}

pub(crate) fn padding(leaves: usize) -> Hash {
    let mut pad = [0; 32];
    for _ in 0..leaves.ilog2() {
        pad = parent(pad, pad);
    }
    pad
}

pub struct Meta<'a> {
    pub info: &'a [u8],
    pub swarm: [u8; 20],
    pub size: usize,
    pub piece: usize,
    pub(crate) hashes: Option<&'a [u8]>,
    pub layer: Option<&'a [u8]>,
}

fn unique<T>(slot: &mut Option<T>, value: T) -> Option<()> {
    slot.replace(value).is_none().then_some(())
}

impl<'a> Meta<'a> {
    pub fn parse(src: &'a [u8]) -> Option<Self> {
        if src.len() > 64 << 20 {
            return None;
        }
        let info = field(src, b"info")?;
        let piece = int(info, b"piece length")?;
        if !(1..=16 << 20).contains(&piece) {
            return None;
        }
        let mut size = None;
        let mut tree = None;
        let mut hashes = None;
        let mut version = None;
        entries(info, |key, mut value| {
            match key {
                b"length" => {
                    unique(&mut size, int(info, key)?)?;
                }
                b"files" => {
                    let mut files = value.strip_prefix(b"l")?;
                    let mut total = 0usize;
                    while files != b"e" {
                        let file = item(&mut files, 1)?;
                        let length = if field(file, b"length").is_none()
                            && blob(file, b"attr").is_some_and(|s| s.contains(&b'l'))
                        {
                            0
                        } else {
                            int(file, b"length")?
                        };
                        total = total.checked_add(length)?;
                    }
                    unique(&mut size, total)?;
                }
                b"pieces" => {
                    unique(&mut hashes, string(&mut value)?)?;
                }
                b"file tree" => {
                    unique(&mut tree, value)?;
                }
                b"meta version" => {
                    version = Some(int(info, key)?);
                }
                _ => {}
            }
            Some(())
        })?;
        if hashes.is_some() != size.is_some() || tree.is_some() != version.is_some() {
            return None;
        }
        let mut layer = None;
        if let Some(tree) = tree {
            if version != Some(2) || piece < BLOCK || !piece.is_power_of_two() {
                return None;
            }
            let mut props = None;
            entries(tree, |name, leaf| {
                if name.is_empty() {
                    return None;
                }
                entries(leaf, |key, value| {
                    if !key.is_empty() || props.replace(value).is_some() {
                        return None;
                    }
                    Some(())
                })
            })?;
            let len = int(props?, b"length")?;
            if size.replace(len).is_some_and(|v| v != len) {
                return None;
            }
            let digest = blob(props?, b"pieces root")?;
            if digest.len() != 32 {
                return None;
            }
            let count = len.div_ceil(piece);
            layer = Some(if count == 1 {
                digest
            } else {
                let bytes = blob(field(src, b"piece layers")?, digest)?;
                if bytes.len() != count.checked_mul(32)? || count == 0 {
                    return None;
                }
                if root(bytes, 32, count.next_power_of_two(), padding(piece / BLOCK)) != digest {
                    return None;
                }
                bytes
            });
        }
        let size = size?;
        let count = size.div_ceil(piece);
        if size == 0 || size > 1usize << 50 {
            return None;
        }
        if let Some(hashes) = hashes
            && hashes.len() != count.checked_mul(20)?
        {
            return None;
        }
        let swarm = if hashes.is_some() {
            Sha1::digest(info).into()
        } else {
            Sha256::digest(info)[..20].try_into().ok()?
        };
        Some(Self {
            info,
            swarm,
            size,
            piece,
            hashes,
            layer,
        })
    }
}
