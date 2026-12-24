//! Non-file stores share the validated torrent layout and piece verification path.
use super::*;
use std::io::{Error, ErrorKind, Result as IoResult};
use tokio::sync::OwnedSemaphorePermit;

#[derive(Clone)]
pub(super) enum Backend {
    Disk,
    Ram(Arc<Semaphore>, usize),
    Host(Callbacks),
}

impl Backend {
    pub fn new(cfg: &Config) -> Result<Self> {
        if let Some(size) = cfg.ram_bytes {
            ensure!(
                cfg.custom_store.is_none() && (1..=Semaphore::MAX_PERMITS).contains(&size),
                "invalid ram_bytes or multiple stores"
            );
            Ok(Self::Ram(Arc::new(Semaphore::new(size)), size))
        } else if let Some(host) = cfg.custom_store {
            Ok(Self::Host(host))
        } else {
            Ok(Self::Disk)
        }
    }

    pub fn info(&self) -> Value {
        match self {
            Self::Ram(budget, size) => {
                json!({"kind":"ram","limit":size,"used":size-budget.available_permits()})
            }
            Self::Host(_) => json!({"kind":"custom"}),
            Self::Disk => json!({"kind":"disk"}),
        }
    }

    pub fn chunks(&self) -> Option<Chunks> {
        match self {
            Self::Disk => None,
            Self::Host(cb) => Some(Chunks::Host(*cb)),
            Self::Ram(budget, _) => Some(Chunks::Ram(budget.clone(), Mutex::default())),
        }
    }
}

pub(super) struct Piece {
    bytes: Box<[u8]>,
    _permit: OwnedSemaphorePermit,
}

pub(super) enum Chunks {
    Host(Callbacks),
    Ram(Arc<Semaphore>, Mutex<HashMap<usize, Piece>>),
}

impl Chunks {
    pub fn read(&self, l: &Layout, mut at: usize, mut buf: &mut [u8]) -> IoResult<()> {
        while !buf.is_empty() {
            let i = at / l.piece;
            let offset = at % l.piece;
            let n = buf.len().min(l.len(i).saturating_sub(offset));
            if n == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            let (part, rest) = buf.split_at_mut(n);
            match self {
                Self::Host(cb) => {
                    // The host may signal a missing piece during the initial scan.
                    let code = unsafe {
                        (cb.read.unwrap())(
                            cb.context,
                            l.hash.0.as_ptr(),
                            i,
                            offset,
                            part.as_mut_ptr(),
                            n,
                        )
                    };
                    match code {
                        0 => (),
                        1 => return Err(ErrorKind::UnexpectedEof.into()),
                        _ => return Err(Error::other("custom store read failed")),
                    }
                }
                Self::Ram(_, map) => {
                    let pieces = map.lock();
                    let p = pieces.get(&i).ok_or(ErrorKind::UnexpectedEof)?;
                    part.copy_from_slice(&p.bytes[offset..offset + n]);
                }
            }
            buf = rest;
            at += n;
        }
        Ok(())
    }

    pub fn write(&self, l: &Layout, at: usize, buf: &[u8]) -> IoResult<()> {
        let i = at / l.piece;
        if !at.is_multiple_of(l.piece) || l.len(i) != buf.len() {
            return Err(ErrorKind::InvalidInput.into());
        }
        match self {
            Self::Host(cb) => {
                let code = unsafe {
                    (cb.write.unwrap())(cb.context, l.hash.0.as_ptr(), i, buf.as_ptr(), buf.len())
                };
                if code != 0 {
                    return Err(Error::other("custom store write failed"));
                }
            }
            Self::Ram(budget, map) => {
                let n = u32::try_from(buf.len()).map_err(|_| ErrorKind::InvalidInput)?;
                let permit = budget
                    .clone()
                    .try_acquire_many_owned(n)
                    .map_err(|_| Error::other("RAM store full"))?;
                let piece = Piece {
                    bytes: buf.into(),
                    _permit: permit,
                };
                map.lock().insert(i, piece);
            }
        }
        Ok(())
    }
}
