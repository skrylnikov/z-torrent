use crate::BLOCK;
use sha1::{Digest, Sha1};
use sha2::Sha256;

pub(crate) type Hash = [u8; 32];

// Retain the original bencode slices. Swarm IDs depend on the exact bytes of info.
fn number(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty()
        || (bytes.len() > 1 && bytes[0] == b'0')
        || !bytes.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

pub(crate) fn string<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    let end = input.iter().position(|&b| b == b':')?;
    let len = number(&input[..end])?;
    let (value, rest) = input[end + 1..].split_at_checked(len)?;
    *input = rest;
    Some(value)
}

pub(crate) fn item<'a>(input: &mut &'a [u8], depth: usize) -> Option<&'a [u8]> {
    if depth > 32 {
        return None;
    }
    let original = *input;
    let (&tag, mut tail) = input.split_first()?;
    match tag {
        b'i' => {
            let end = tail.iter().position(|&b| b == b'e')?;
            let digits = &tail[..end];
            number(digits.strip_prefix(b"-").unwrap_or(digits))?;
            *input = &tail[end + 1..];
        }
        b'd' | b'l' => {
            while *tail.first()? != b'e' {
                if tag == b'd' {
                    string(&mut tail)?;
                }
                item(&mut tail, depth + 1)?;
            }
            *input = &tail[1..];
        }
        _ => {
            string(input)?;
        }
    }
    Some(&original[..original.len() - input.len()])
}

fn entries<'a>(
    dict: &'a [u8],
    mut visit: impl FnMut(&'a [u8], &'a [u8]) -> Option<()>,
) -> Option<()> {
    let mut rest = dict.strip_prefix(b"d")?;
    while rest != b"e" {
        let key = string(&mut rest)?;
        visit(key, item(&mut rest, 1)?)?;
    }
    Some(())
}

pub fn field<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut value = None;
    entries(dict, |name, raw| {
        if key == name && value.replace(raw).is_some() {
            return None;
        }
        Some(())
    })?;
    value
}

pub fn int(dict: &[u8], key: &[u8]) -> Option<usize> {
    number(field(dict, key)?.strip_prefix(b"i")?.strip_suffix(b"e")?)
}

pub(crate) fn blob<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    string(&mut field(dict, key)?)
}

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
    #[cfg(feature = "webrtc")]
    pub count: usize,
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
                        total = total.checked_add(int(item(&mut files, 1)?, b"length")?)?;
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
            #[cfg(feature = "webrtc")]
            count,
            hashes,
            layer,
        })
    }

    #[cfg(feature = "webrtc")]
    pub fn len(&self, index: usize) -> usize {
        self.piece.min(self.size - index * self.piece)
    }

    #[cfg(feature = "webrtc")]
    pub fn verify(&self, index: usize, data: &[u8]) -> bool {
        let start = index * self.piece;
        self.verify_piece(index, &data[start..start + self.len(index)])
    }

    #[cfg(feature = "webrtc")]
    pub fn verify_piece(&self, index: usize, piece: &[u8]) -> bool {
        debug_assert_eq!(piece.len(), self.len(index));
        if let Some(layer) = self.layer {
            let leaves = if self.count == 1 {
                piece.len().div_ceil(BLOCK).next_power_of_two()
            } else {
                self.piece / BLOCK
            };
            if root(piece, BLOCK, leaves, [0; 32]) != layer[index * 32..][..32] {
                return false;
            }
        }
        self.hashes
            .is_none_or(|hashes| Sha1::digest(piece)[..] == hashes[index * 20..][..20])
    }
}
