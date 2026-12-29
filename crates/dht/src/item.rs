//! BEP 44 values retain their original encoding for hashing and signature checks.
use super::*;
use anyhow::{bail, ensure};
use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use sha1::{Digest, Sha1};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    value: Vec<u8>,
    mutable: Option<Signature>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub key: [u8; 32],
    pub salt: Vec<u8>,
    pub seq: u64,
    pub sig: [u8; 64],
}

fn check(value: &[u8]) -> Result<()> {
    ensure!(value.len() <= 1000, "205: value too large");
    ensure!(bencode::canonical(value), "expected one bencoded value");
    Ok(())
}

pub fn mutable_target(key: &[u8; 32], salt: &[u8]) -> [u8; 20] {
    Sha1::new()
        .chain_update(key)
        .chain_update(salt)
        .finalize()
        .into()
}

/// Bytes to sign externally with Ed25519. The value is already bencoded.
pub fn signing_bytes(value: &[u8], salt: &[u8], seq: u64) -> Result<Vec<u8>> {
    check(value)?;
    ensure!(salt.len() <= 64, "207: salt too large");
    ensure!(seq <= i64::MAX as u64, "invalid sequence number");
    let mut out = Vec::new();
    if !salt.is_empty() {
        out.extend(b"4:salt");
        wire::bytes(&mut out, salt)
    }
    out.extend(format!("3:seqi{seq}e1:v").as_bytes());
    out.extend(value);
    Ok(out)
}

impl Item {
    pub fn immutable(value: Vec<u8>) -> Result<Self> {
        check(&value)?;
        Ok(Self {
            value,
            mutable: None,
        })
    }

    pub fn signed(value: Vec<u8>, auth: Signature) -> Result<Self> {
        let message = signing_bytes(&value, &auth.salt, auth.seq)?;
        UnparsedPublicKey::new(&ED25519, auth.key)
            .verify(&message, &auth.sig)
            .map_err(|_| anyhow::anyhow!("206: invalid Ed25519 signature"))?;
        Ok(Self {
            value,
            mutable: Some(auth),
        })
    }

    pub fn target(&self) -> [u8; 20] {
        match &self.mutable {
            Some(auth) => mutable_target(&auth.key, &auth.salt),
            None => Sha1::digest(&self.value).into(),
        }
    }

    pub fn value(&self) -> &[u8] {
        &self.value
    }
    pub fn signature(&self) -> Option<&Signature> {
        self.mutable.as_ref()
    }
    pub(super) fn seq(&self) -> Option<u64> {
        self.signature().map(|a| a.seq)
    }

    pub(super) fn decode(dict: &[u8], salt: &[u8]) -> Result<Self, u16> {
        let v = field(dict, b"v").ok_or(203u16)?;
        if v.len() > 1000 {
            return Err(205);
        }
        if salt.len() > 64 {
            return Err(207);
        }
        if !bencode::canonical(v) {
            return Err(203);
        }
        if field(dict, b"k").is_some() {
            let key = blob(dict, b"k")
                .and_then(|b| b.try_into().ok())
                .ok_or(206u16)?;
            let sig = blob(dict, b"sig")
                .and_then(|b| b.try_into().ok())
                .ok_or(206u16)?;
            let seq = int(dict, b"seq").ok_or(203u16)? as u64;
            Self::signed(
                v.to_vec(),
                Signature {
                    key,
                    sig,
                    seq,
                    salt: salt.to_vec(),
                },
            )
            .map_err(|_| 206)
        } else {
            if !salt.is_empty()
                || [b"seq".as_slice(), b"sig", b"cas", b"salt"]
                    .iter()
                    .any(|k| field(dict, k).is_some())
            {
                return Err(203);
            }
            Self::immutable(v.to_vec()).map_err(|_| 203)
        }
    }

    pub(super) fn fields(&self, out: &mut Vec<u8>, put: bool, known: Option<usize>) {
        if let Some(auth) = self.signature() {
            if known.is_some_and(|s| s as u64 >= auth.seq) {
                out.extend(format!("3:seqi{}e", auth.seq).as_bytes());
                return;
            }
            if put {
                out.extend(b"1:k32:");
                out.extend(auth.key);
            }
            if put && !auth.salt.is_empty() {
                out.extend(b"4:salt");
                wire::bytes(out, &auth.salt)
            }
            out.extend(format!("3:seqi{}e3:sig64:", auth.seq).as_bytes());
            out.extend(auth.sig);
        }
    }
}

#[derive(Default)]
pub(super) struct Store(HashMap<Id20, (Item, Instant)>);
impl Store {
    pub fn get(&self, key: &Id20) -> Option<&Item> {
        self.0
            .get(key)
            .filter(|(_, t)| t.elapsed().as_secs() < 7200)
            .map(|(v, _)| v)
    }
    pub fn put(&mut self, item: Item, cas: Option<u64>) -> Result<(), u16> {
        let key = Id20::new(item.target());
        self.0.retain(|_, (_, t)| t.elapsed().as_secs() < 7200);
        let old = self.0.get_mut(&key);
        if cas.is_some() && cas != old.as_ref().and_then(|(v, _)| v.seq()) {
            return Err(301);
        }
        if let Some((prev, time)) = old {
            if item.seq().is_some() && item.seq() <= prev.seq() {
                if item == *prev {
                    *time = Instant::now()
                }
                return Err(302);
            }
        } else if self.0.len() >= 512 {
            return Err(202);
        }
        self.0.insert(key, (item, Instant::now()));
        Ok(())
    }
}

pub(super) struct Lookup<'a> {
    pub salt: &'a [u8],
    pub best: Option<Item>,
    holders: Vec<SocketAddr>,
    pub tokens: Vec<([u8; 20], SocketAddr, Vec<u8>)>,
}

impl Lookup<'_> {
    pub fn accept(&mut self, target: Id20, from: SocketAddr, r: &[u8]) {
        if let Ok(item) = Item::decode(r, self.salt)
            && item.target() == target.0
        {
            if self.best.as_ref().is_none_or(|old| item.seq() > old.seq()) {
                self.holders.clear();
                self.best = Some(item);
            } else if self.best.as_ref() != Some(&item) {
                return;
            }
            self.holders.push(from);
        }
    }
}

impl Dht {
    async fn lookup_item<'a>(&self, target: [u8; 20], salt: &'a [u8]) -> Result<Lookup<'a>> {
        ensure!(salt.len() <= 64, "207: salt too large");
        let mut lookup = Lookup {
            salt,
            best: None,
            holders: Vec::new(),
            tokens: Vec::new(),
        };
        tokio::select! {
            _=self.cancel.cancelled()=>bail!("DHT stopped"),
            _=self.walk(Id20::new(target),None,None,false,None,Some(&mut lookup))=>Ok(lookup),
        }
    }

    /// Return the highest verified sequence seen in this lookup.
    pub async fn get_item(&self, target: [u8; 20], salt: &[u8]) -> Result<Option<Item>> {
        Ok(self.lookup_item(target, salt).await?.best)
    }

    /// Publish once to the closest eligible nodes and return the acknowledgement count.
    pub async fn put_item(&self, item: &Item, cas: Option<u64>) -> Result<usize> {
        self.write_item(item, cas, false).await
    }

    /// Refresh an existing record. A node holding identical bytes may return 302.
    pub async fn refresh_item(&self, item: &Item) -> Result<()> {
        self.write_item(item, None, true).await.map(drop)
    }

    async fn write_item(&self, item: &Item, cas: Option<u64>, refresh: bool) -> Result<usize> {
        ensure!(!self.read_only, "read-only DHT");
        ensure!(
            cas.is_none_or(|n| n <= i64::MAX as u64 && item.signature().is_some()),
            "invalid CAS"
        );
        let salt = item.signature().map_or(&[][..], |a| &a.salt);
        let mut lookup = self.lookup_item(item.target(), salt).await?;
        let refresh = refresh && lookup.best.as_ref() == Some(item);
        if let Some(old) = lookup.best {
            ensure!(cas.is_none() || cas == old.seq(), "301: CAS mismatch");
            ensure!(
                item.seq().is_none() || item.seq() > old.seq() || item == &old,
                "302: stale sequence"
            );
        }
        let holders = &lookup.holders;
        lookup.tokens.sort_unstable();
        let mut writes = futures::stream::iter(lookup.tokens.into_iter().take(8))
            .map(|(_, addr, token)| async move {
                let reply = self.transact(addr, Query::Put(item, cas, &token)).await?;
                if let Some(err) = field(&reply, b"e") {
                    let mut tail = err.strip_prefix(b"l")?;
                    let code = bencode::item(&mut tail, 1)?;
                    let code = std::str::from_utf8(code.strip_prefix(b"i")?.strip_suffix(b"e")?)
                        .ok()?
                        .parse::<u16>()
                        .ok()?;
                    if refresh && code == 302 && holders.contains(&addr) {
                        return Some(Ok(()));
                    }
                    return Some(Err(code));
                }
                let remote = id(field(&reply, b"r")?, b"id")?;
                identity::valid(remote, addr.ip()).then_some(Ok(()))
            })
            .buffer_unordered(4);
        let mut count = 0;
        let mut error = None;
        loop {
            tokio::select! {
                _=self.cancel.cancelled()=>bail!("DHT stopped"),
                result=writes.next()=>match result{
                    None=>break,
                    Some(Some(Ok(())))=>count+=1,
                    Some(Some(Err(code)))=>error=Some(code),
                    _=>()
                }
            }
        }
        if count == 0
            && let Some(code) = error
        {
            bail!("DHT put rejected ({code})")
        }
        ensure!(count > 0, "no DHT node acknowledged put");
        Ok(count)
    }
}
