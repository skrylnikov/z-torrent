//! BEP 46 resolves a signed pointer before ordinary magnet metadata exchange.
use super::*;
use url::Url;
use z_torrent_dht::item::{Item, Signature, mutable_target};

#[derive(Debug, serde::Serialize)]
pub struct TorrentUpdate {
    pub hash: String,
    pub seq: u64,
    pub magnet: String,
}

/// Bencoded BEP 46 value. Sign with BEP 44 signing_bytes before publication.
pub fn update_value(hash: [u8; 20]) -> Vec<u8> {
    let mut value = b"d2:ih20:".to_vec();
    value.extend(hash);
    value.push(b'e');
    value
}

pub(super) struct Source {
    pub(super) key: [u8; 32],
    pub(super) salt: Vec<u8>,
}
impl Source {
    pub fn parse(uri: &str) -> Result<Option<Self>> {
        let url = Url::parse(uri)?;
        let mut keys = url
            .query_pairs()
            .filter(|(k, v)| k == "xs" && v.starts_with("urn:btpk:"));
        let Some((_, value)) = keys.next() else {
            return Ok(None);
        };
        ensure!(
            uri.starts_with("magnet:?")
                && keys.next().is_none()
                && !url.query_pairs().any(|(k, _)| k == "xt"),
            "ambiguous update magnet"
        );
        let mut key = [0; 32];
        hex::decode_to_slice(&value[9..], &mut key).context("invalid btpk")?;
        let mut salts = url.query_pairs().filter(|(k, _)| k == "s");
        let salt = if let Some((_, s)) = salts.next() {
            ensure!(
                s.len() <= 128 && salts.next().is_none(),
                "invalid update salt"
            );
            hex::decode(s.as_bytes())?
        } else {
            vec![]
        };
        Ok(Some(Self { key, salt }))
    }

    pub fn target(&self) -> [u8; 20] {
        mutable_target(&self.key, &self.salt)
    }

    pub fn pinned(uri: &str, hash: &str) -> Result<String> {
        let mut url = Url::parse(&format!("magnet:?xt=urn:btih:{hash}"))?;
        for (k, v) in Url::parse(uri)?.query_pairs() {
            if matches!(k.as_ref(), "dn" | "tr" | "so" | "ws" | "x.pe") {
                url.query_pairs_mut().append_pair(&k, &v);
            }
        }
        Ok(url.into())
    }

    pub async fn resolve(&self, client: &Native, uri: &str) -> Result<TorrentUpdate> {
        let item = self
            .lookup(client)
            .await?
            .context("no verified update found")?;
        self.accept(client, uri, &item)
    }
    pub(super) async fn lookup(&self, client: &Native) -> Result<Option<Item>> {
        let target = self.target();
        client.dht_node()?.get_item(target, &self.salt).await
    }
    pub(super) fn accept(&self, client: &Native, uri: &str, item: &Item) -> Result<TorrentUpdate> {
        let target = self.target();
        let auth = item
            .signature()
            .filter(|a| a.key == self.key && a.salt == self.salt)
            .context("unexpected update publisher")?;
        let hash = update_hash(item).context("invalid BEP 46 info hash")?;
        client.check_public_hash(hash)?;
        {
            let mut versions = client.updates.lock();
            if let Some((seq, old)) = versions.get(&target) {
                ensure!(
                    auth.seq > *seq || (auth.seq == *seq && *old == hash),
                    "stale or conflicting update"
                );
            } else {
                ensure!(versions.len() < 1024, "update lookup limit reached");
            }
            versions.insert(target, (auth.seq, hash));
        }
        let hash = hash.as_string();
        Ok(TorrentUpdate {
            seq: auth.seq,
            magnet: Self::pinned(uri, &hash)?,
            hash,
        })
    }
}

pub(super) fn update_hash(item: &Item) -> Option<Id20> {
    Some(Id20::new(
        crate::meta::blob(item.value(), b"ih")?.try_into().ok()?,
    ))
}

impl Native {
    pub(super) fn dht_node(&self) -> Result<&Dht> {
        self.ensure_open()?;
        self.dht.as_deref().context("DHT disabled")
    }
    pub(super) async fn publish(&self, item: &Item, cas: Option<u64>) -> Result<usize> {
        if let Some(hash) = update_hash(item) {
            self.check_public_hash(hash)?;
        }
        let stored = self.dht_node()?.put_item(item, cas).await?;
        if item.signature().is_some()
            && update_hash(item).is_some()
            && let Some(dht) = &self.dht
            && let Ok(topic) = dht.subscribe_topic(item.clone())
        {
            // A one-shot publisher stays reachable through the bootstrap round.
            let cancel = self.cancel.clone();
            tokio::spawn(async move {
                tokio::select! {_=cancel.cancelled()=>(),_=tokio::time::sleep(Duration::from_secs(30))=>()}
                drop(topic);
            });
        }
        Ok(stored)
    }
    pub(super) async fn resolve_update(&self, uri: &str) -> Result<TorrentUpdate> {
        Source::parse(uri)?
            .context("missing btpk")?
            .resolve(self, uri)
            .await
    }
}

pub(super) fn from_payload(
    data: &[u8],
    key: Option<String>,
    salt: Option<String>,
    seq: Option<u64>,
    sig: Option<String>,
) -> Result<Item> {
    ensure!(data.len() <= 1000, "205: value too large");
    match (key, seq, sig) {
        (None, None, None) if salt.is_none() => Item::immutable(data.to_vec()),
        (Some(k), Some(seq), Some(s)) => {
            let mut key = [0; 32];
            let mut sig = [0; 64];
            hex::decode_to_slice(k, &mut key)?;
            hex::decode_to_slice(s, &mut sig)?;
            let salt = hex::decode(salt.unwrap_or_default())?;
            Item::signed(
                data.to_vec(),
                Signature {
                    key,
                    seq,
                    sig,
                    salt,
                },
            )
        }
        _ => bail!("signed items require key, seq and sig"),
    }
}

pub(super) fn as_json(item: Item) -> Value {
    let mut v = json!({"hash":hex::encode(item.target()),"value":hex::encode(item.value())});
    if let Some(a) = item.signature() {
        v["key"] = json!(hex::encode(a.key));
        v["salt"] = json!(hex::encode(&a.salt));
        v["seq"] = json!(a.seq);
        v["sig"] = json!(hex::encode(a.sig));
    }
    v
}

#[test]
fn bep46_magnet_vectors() -> Result<()> {
    let uri =
        "magnet:?xs=urn:btpk:8543d3e6115f0f98c944077a4493dcd543e49c739fd998550a1f614ab36ed63e";
    for (suffix, expected) in [
        ("", "cc3f9d90b572172053626f9980ce261a850d050b"),
        ("&s=6e", "59ee7c2cb9b4f7eb1986ee2d18fd2fdb8a56554f"),
    ] {
        let source = Source::parse(&format!("{uri}{suffix}"))?.unwrap();
        assert_eq!(hex::encode(source.target()), expected);
    }
    for suffix in ["&s=1", "&s=00&s=01", "&xt=urn:btih:bad"] {
        assert!(Source::parse(&format!("{uri}{suffix}")).is_err());
    }
    Ok(())
}
