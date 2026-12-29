//! SQLite-backed signed BEP 46 subscriptions and web feeds.
use super::*;
pub(super) mod web;
use update::{Source, update_hash};
use z_torrent_dht::item::{Item, Signature};

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Subscription {
    pub id: String,
    pub name: String,
    // Preserve all 63 bits in JS.
    pub seq: String,
    pub hash: String,
    pub pending: bool,
    pub automatic: bool,
    pub publisher: Option<String>,
    pub items: Option<Vec<(String, String)>>,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Clone, serde::Serialize, Deserialize)]
struct Record {
    uri: String,
    seq: u64,
    value: Vec<u8>,
    signature: Vec<u8>,
    queued: Option<String>,
    automatic: bool,
    checked: u64,
    published: u64,
    #[serde(skip)]
    error: Option<String>,
}
impl Record {
    fn source(&self) -> Result<Source> {
        Source::parse(&self.uri)?.context("missing subscription key")
    }
    fn item(&self) -> Result<Item> {
        let source = self.source()?;
        Item::signed(
            self.value.clone(),
            Signature {
                key: source.key,
                salt: source.salt,
                seq: self.seq,
                sig: self.signature.as_slice().try_into()?,
            },
        )
    }
    fn hash(&self) -> String {
        hex::encode(crate::meta::blob(&self.value, b"ih").expect("validated BEP 46 value"))
    }
}
#[derive(Default)]
pub(super) struct Subscriptions {
    web: std::collections::BTreeMap<String, web::Feed>,
    records: std::collections::BTreeMap<String, Record>,
    busy: HashSet<String>,
    topics: HashMap<String, tokio_util::sync::DropGuard>,
}
impl Subscriptions {
    pub(super) fn list(&self) -> Vec<Subscription> {
        self.records
            .iter()
            .map(|(id, r)| {
                let hash = r.hash();
                let name = url::Url::parse(&r.uri)
                    .ok()
                    .and_then(|u| {
                        u.query_pairs()
                            .find(|(k, _)| k == "dn")
                            .map(|(_, v)| v.into_owned())
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| id[..12].to_owned());
                Subscription {
                    id: id.clone(),
                    name,
                    seq: r.seq.to_string(),
                    pending: r.queued.as_ref() != Some(&hash),
                    hash,
                    automatic: r.automatic,
                    publisher: None,
                    items: None,
                    busy: self.busy.contains(id),
                    error: r.error.clone(),
                }
            })
            .chain(
                self.web
                    .iter()
                    .map(|(id, r)| r.summary(id, self.busy.contains(id))),
            )
            .collect()
    }
}
struct Busy<'a>(&'a Native, &'a str);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.subscriptions.lock().busy.remove(self.1);
    }
}
fn now() -> u64 {
    std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs()
}
impl Native {
    fn reserve_subscription<'a>(&'a self, id: &'a str) -> Result<Busy<'a>> {
        self.ensure_open()?;
        ensure!(
            self.subscriptions.lock().busy.insert(id.into()),
            "subscription busy"
        );
        Ok(Busy(self, id))
    }
    fn save_subscription(&self, id: &str, r: &Record) -> Result<()> {
        let mut subs = self.subscriptions.lock();
        ensure!(
            subs.records.contains_key(id) || subs.records.len() < 128,
            "subscription limit reached"
        );
        self.database
            .as_ref()
            .context("SQLite disabled")?
            .conn
            .lock()
            .execute(
                "INSERT OR REPLACE INTO subscriptions(target,record) VALUES(?,?)",
                rusqlite::params![id, serde_json::to_vec(r)?],
            )?;
        subs.records.insert(id.into(), r.clone());
        Ok(())
    }
    fn watch_topic(self: &Arc<Self>, id: String, item: Item) {
        let Some(dht) = self.dht.first() else { return };
        if dht.read_only() {
            return;
        }
        let Ok(mut changes) = dht.subscribe_topic(item) else {
            return;
        };
        let cancel = self.cancel.child_token();
        self.subscriptions
            .lock()
            .topics
            .insert(id.clone(), cancel.clone().drop_guard());
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let run = async {
                loop {
                    let Some(client) = weak.upgrade() else { return };
                    let candidate = changes.borrow_and_update().clone();
                    let seq = candidate.signature().unwrap().seq;
                    if client
                        .subscriptions
                        .lock()
                        .records
                        .get(&id)
                        .is_some_and(|r| r.seq < seq)
                    {
                        if client.subscriptions.lock().busy.contains(&id) {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                            continue;
                        }
                        let _ = client
                            .update_subscription(&id, "check", Some(candidate))
                            .await;
                    }
                    drop(client);
                    if changes.changed().await.is_err() {
                        break;
                    }
                }
            };
            tokio::select! {_=cancel.cancelled()=>(),_=run=>()}
        });
    }

    pub(super) fn start_subscriptions(self: &Arc<Self>) -> Result<()> {
        let mut topics = Vec::new();
        {
            let conn = self.database.as_ref().unwrap().conn.lock();
            let mut query = conn.prepare("SELECT target,record FROM subscriptions")?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let record: Record = serde_json::from_slice(&row.get::<_, Vec<u8>>(1)?)?;
                let item = record.item()?;
                ensure!(
                    id == hex::encode(item.target()),
                    "subscription target mismatch"
                );
                let hash = update_hash(&item).context("invalid subscription hash")?;
                self.updates
                    .lock()
                    .insert(item.target(), (record.seq, hash));
                self.subscriptions.lock().records.insert(id.clone(), record);
                topics.push((id, item));
            }
        }
        for (id, item) in topics {
            self.watch_topic(id, item);
        }
        self.restore_web()?;
        let weak = Arc::downgrade(self);
        let cancel = self.cancel.clone();
        tokio::spawn(async move {
            let run = async {
                loop {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    let Some(client) = weak.upgrade() else { return };
                    let due: Vec<_> = client
                        .subscriptions
                        .lock()
                        .records
                        .iter()
                        .filter(|(_, r)| {
                            !client.dht.is_empty() && {
                                now().saturating_sub(r.checked) >= 1200 || r.checked > now()
                            }
                        })
                        .map(|(id, _)| id.clone())
                        .collect();
                    let feeds: Vec<_> = client
                        .subscriptions
                        .lock()
                        .web
                        .iter()
                        .filter(|(_, f)| f.due())
                        .map(|(id, _)| id.clone())
                        .collect();
                    futures::stream::iter(due.into_iter().chain(feeds))
                        .for_each_concurrent(8, |id| {
                            let client = &client;
                            async move {
                                if let Err(e) = client.subscription_action(&id, "check").await {
                                    eprintln!("Subscription {id}: {e}");
                                }
                            }
                        })
                        .await;
                }
            };
            tokio::select! {_=cancel.cancelled()=>{},_=run=>{}}
        });
        Ok(())
    }

    pub(super) async fn subscribe_magnet(
        self: &Arc<Self>,
        source: &Source,
        uri: &str,
        opts: Options,
    ) -> Result<usize> {
        let id = hex::encode(source.target());
        let _busy = self.reserve_subscription(&id)?;
        let item = source
            .lookup(self)
            .await?
            .context("no verified update found")?;
        let old = self.subscriptions.lock().records.get(&id).cloned();
        let update = source.accept(self, uri, &item)?;
        if let Some(record) = &old
            && update.seq == record.seq
        {
            ensure!(item == record.item()?, "conflicting signed record");
        }
        let mut record = Record {
            uri: uri.into(),
            seq: update.seq,
            value: item.value().into(),
            signature: item.signature().unwrap().sig.to_vec(),
            queued: old.as_ref().and_then(|r| r.queued.clone()),
            automatic: old.is_some_and(|r| r.automatic),
            checked: now(),
            published: now(),
            error: None,
        };
        self.save_subscription(&id, &record)?;
        self.watch_topic(id.clone(), item);
        let result = self.queue_version(&mut record, opts).await;
        record.error = result.as_ref().err().map(ToString::to_string);
        self.save_subscription(&id, &record)?;
        result
    }

    async fn queue_version(self: &Arc<Self>, r: &mut Record, mut opts: Options) -> Result<usize> {
        let hash = r.hash();
        let source = r.source()?;
        source.accept(self, &r.uri, &r.item()?)?;
        let uri = Source::pinned(&r.uri, &hash)?;
        let existing = self
            .torrents
            .lock()
            .values()
            .find(|t| t.store.layout.hash.as_string() == hash)
            .map(|t| t.id);
        let id = if let Some(id) = existing {
            id
        } else {
            let (raw, peer, files) = self.resolve(&uri, &[]).await?;
            let layout = Layout::parse(&raw, &self.root)?;
            ensure!(
                !layout.private && layout.hash.as_string() == hash,
                "unexpected or private subscription metadata"
            );
            opts.reuse_feed = r.queued.clone();
            opts.subfolder = Some(hash.clone());
            opts.peers = peer.into_iter().collect();
            opts.selected = files.map(|v| v.into_iter().collect());
            self.add(raw, opts, false, false, None).await?.id
        };
        r.queued = Some(hash);
        Ok(id)
    }

    pub(super) async fn subscription_action(
        self: &Arc<Self>,
        id: &str,
        action: &str,
    ) -> Result<()> {
        if id.starts_with("web-") {
            return self.web_action(id, action).await;
        }
        self.update_subscription(id, action, None).await
    }

    async fn update_subscription(
        self: &Arc<Self>,
        id: &str,
        action: &str,
        push: Option<Item>,
    ) -> Result<()> {
        let _busy = self.reserve_subscription(id)?;
        let mut r = self
            .subscriptions
            .lock()
            .records
            .get(id)
            .cloned()
            .context("unknown subscription")?;
        match action {
            "unsubscribe" => {
                self.database
                    .as_ref()
                    .context("SQLite disabled")?
                    .conn
                    .lock()
                    .execute("DELETE FROM subscriptions WHERE target=?", [id])?;
                let mut subs = self.subscriptions.lock();
                subs.topics.remove(id);
                subs.records.remove(id);
                return Ok(());
            }
            "auto" | "manual" => {
                r.automatic = action == "auto";
                return self.save_subscription(id, &r);
            }
            "check" | "download" => {}
            _ => bail!("unknown subscription action"),
        }
        let result = timeout(Duration::from_secs(120), async {
            let mut publication = Ok(());
            if action == "check" {
                r.checked = now();
                let source = r.source()?;
                let pushed = push.is_some();
                let next = match push {
                    Some(item) => Some(item),
                    None => source.lookup(self).await?,
                };
                if let Some(item) = &next {
                    let update = source.accept(self, &r.uri, item)?;
                    if update.seq > r.seq {
                        r.seq = update.seq;
                        r.value = item.value().into();
                        r.signature = item.signature().unwrap().sig.to_vec();
                        self.save_subscription(id, &r)?;
                        if !pushed && let Some(dht) = self.dht.first() {
                            let _ = dht.subscribe_topic(item.clone());
                        }
                    } else {
                        ensure!(item == &r.item()?, "conflicting signed record")
                    }
                }
                if !pushed
                    && !self.dht_node()?.read_only()
                    && (now().saturating_sub(r.published) >= 3600 || r.published > now())
                {
                    let item = r.item()?;
                    source.accept(self, &r.uri, &item)?;
                    publication = self.dht_node()?.refresh_item(&item).await;
                    if publication.is_ok() {
                        r.published = now();
                    }
                } else {
                    ensure!(next.is_some(), "no verified update found")
                }
            }
            if action == "download" || (r.automatic && r.queued.as_ref() != Some(&r.hash())) {
                let opts = Options {
                    base: self.download_dir.lock().clone(),
                    ..Default::default()
                };
                self.queue_version(&mut r, opts).await?;
            }
            publication
        })
        .await
        .unwrap_or_else(|e| Err(e.into()));
        r.error = result.as_ref().err().map(ToString::to_string);
        self.save_subscription(id, &r)?;
        result
    }
}
