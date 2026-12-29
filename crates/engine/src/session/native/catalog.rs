use super::*;
use rusqlite::{Connection, params};

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct CatalogEntry {
    pub hash: String,
    pub name: String,
    pub size: usize,
    pub files: usize,
    /// Recent BEP 33 estimate, absent when no nodes reported availability.
    pub seeds: Option<usize>,
    pub peers: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct CatalogView {
    pub total: usize,
    pub last_hour: usize,
    pub bytes: u64,
    pub limit: u64,
    pub entries: Vec<CatalogEntry>,
}

pub(super) struct Catalog {
    conn: Mutex<Connection>,
    pages: usize,
    page_size: usize,
}

impl Catalog {
    pub fn open(dir: &Path, mib: u32) -> Result<Self> {
        ensure!((1..=64).contains(&mib), "invalid catalog size");
        let conn = Connection::open(dir.join("catalog.db"))?;
        conn.execute_batch(
            "PRAGMA auto_vacuum=FULL;
            CREATE TABLE IF NOT EXISTS entries(
                hash TEXT UNIQUE NOT NULL, name TEXT NOT NULL, folded TEXT NOT NULL,
                size INTEGER NOT NULL, files INTEGER NOT NULL
            )",
        )?;
        if conn.query_row("PRAGMA user_version", [], |r| r.get::<_, usize>(0))? == 0 {
            conn.execute_batch(
                "BEGIN;
                ALTER TABLE entries ADD COLUMN added INTEGER NOT NULL DEFAULT 0;
                ALTER TABLE entries ADD COLUMN checked INTEGER NOT NULL DEFAULT 0;
                ALTER TABLE entries ADD COLUMN seeds INTEGER;
                ALTER TABLE entries ADD COLUMN peers INTEGER;
                PRAGMA user_version=1;
                COMMIT;",
            )?;
        }
        let page_size: usize = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        let pages = ((mib as usize) << 20) / page_size;
        Self::trim(&conn, pages)?;
        let limit: usize =
            conn.query_row(&format!("PRAGMA max_page_count={pages}"), [], |r| r.get(0))?;
        ensure!(limit == pages, "could not enforce catalog quota");
        Ok(Self {
            conn: Mutex::new(conn),
            pages,
            page_size,
        })
    }

    fn trim(conn: &Connection, pages: usize) -> Result<()> {
        // Reserve room for one bounded row and B-tree splits. FULL shrinks on commit.
        loop {
            let used = conn.query_row("PRAGMA page_count", [], |r| r.get::<_, usize>(0))?;
            if used + 12 <= pages {
                return Ok(());
            }
            let batch = (used + 12 - pages).clamp(128, 4096);
            ensure!(
                conn.execute(
                    "DELETE FROM entries WHERE rowid IN
                (SELECT rowid FROM entries ORDER BY
                    CASE WHEN checked < unixepoch()-86400 OR seeds IS NULL THEN 1
                         WHEN seeds+peers = 0 THEN 0
                         ELSE 2 END,
                    CASE WHEN checked >= unixepoch()-86400 THEN coalesce(seeds+peers,0) ELSE 0 END,
                    rowid LIMIT ?)",
                    [batch]
                )? > 0,
                "cannot shrink catalog"
            );
        }
    }

    fn contains(&self, hash: &str) -> Result<bool> {
        Ok(self.conn.lock().query_row(
            "SELECT EXISTS(SELECT 1 FROM entries WHERE hash=?)",
            [hash],
            |r| r.get(0),
        )?)
    }

    pub(super) fn insert(&self, item: CatalogEntry) -> Result<()> {
        ensure!(item.name.len() <= 512, "catalog name too long");
        let conn = self.conn.lock();
        Self::trim(&conn, self.pages)?;
        conn.execute(
            "INSERT OR IGNORE INTO entries(hash,name,folded,size,files,added) VALUES(?,?,?,?,?,unixepoch())",
            params![
                item.hash,
                item.name,
                item.name.to_lowercase(),
                item.size,
                item.files
            ],
        )?;
        Ok(())
    }

    fn next_check(&self) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self.conn.lock().query_row(
            "SELECT hash FROM entries WHERE checked < unixepoch()-3600 ORDER BY checked,rowid LIMIT 1",
            [], |r| r.get(0)).optional()?)
    }

    fn record(&self, hash: &str, sample: Option<z_torrent_dht::DhtScrape>) -> Result<()> {
        self.conn.lock().execute(
            "UPDATE entries SET checked=unixepoch(), seeds=?, peers=? WHERE hash=?",
            params![
                sample.as_ref().map(|s| s.seeds),
                sample.as_ref().map(|s| s.peers),
                hash
            ],
        )?;
        Ok(())
    }

    pub fn view(&self, query: &str) -> Result<CatalogView> {
        let conn = self.conn.lock();
        let pages: usize = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        let (total, last_hour) = conn.query_row(
            "SELECT count(*), count(*) FILTER(WHERE added > unixepoch()-3600) FROM entries",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(CatalogView {
            total,
            last_hour,
            bytes: (pages * self.page_size) as u64,
            limit: (self.pages * self.page_size) as u64,
            entries: Self::matches(&conn, query, 50)?,
        })
    }

    pub fn search(&self, query: &str) -> Result<Vec<CatalogEntry>> {
        Self::matches(&self.conn.lock(), query, 10)
    }

    fn matches(conn: &Connection, query: &str, limit: usize) -> Result<Vec<CatalogEntry>> {
        let mut stmt = conn.prepare(
            "SELECT hash,name,size,files,
            CASE WHEN checked >= unixepoch()-86400 THEN seeds END,
            CASE WHEN checked >= unixepoch()-86400 THEN peers END FROM entries
            WHERE instr(folded,?1) OR instr(hash,?1) ORDER BY rowid DESC LIMIT ?2",
        )?;
        Ok(stmt
            .query_map(params![query.trim().to_lowercase(), limit], |r| {
                Ok(CatalogEntry {
                    hash: r.get(0)?,
                    name: r.get(1)?,
                    size: r.get(2)?,
                    files: r.get(3)?,
                    seeds: r.get(4)?,
                    peers: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}

impl Native {
    pub(super) fn start_catalog(self: &Arc<Self>) {
        let Some(db) = self.catalog.clone() else {
            return;
        };
        if self.dht.iter().all(|dht| dht.read_only()) {
            return;
        }
        let weak = Arc::downgrade(self);
        let cancel = self.cancel.clone();
        tokio::spawn(async move {
            let mut queue = Vec::new();
            let mut index = 0;
            let mut cycle = 0;
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = tokio::time::sleep(Duration::from_secs(15)) => {}
                }
                let Some(client) = weak.upgrade() else { return };
                cycle = (cycle + 1) % 4;
                let step = async {
                    if cycle == 0 {
                        let storage = db.clone();
                        if let Some(key) =
                            tokio::task::spawn_blocking(move || storage.next_check()).await??
                        {
                            let hash = key.parse::<Id20>()?;
                            let sample = timeout(Duration::from_secs(10), client.dht_scrape(hash))
                                .await
                                .ok()
                                .and_then(Result::ok)
                                .flatten();
                            let storage = db.clone();
                            tokio::task::spawn_blocking(move || storage.record(&key, sample))
                                .await??;
                            return Ok(());
                        }
                    }
                    if queue.is_empty() {
                        let dht = &client.dht[index];
                        index = (index + 1) % client.dht.len();
                        if let Some(reply) = dht.sample_known().await? {
                            queue.extend(reply.samples.into_iter().take(24));
                        }
                    }
                    while let Some(key) = queue.pop() {
                        let hash = key.parse::<Id20>()?;
                        if client.check_public_hash(hash).is_err() || db.contains(&key)? {
                            continue;
                        }
                        if let Some(item) = client.catalog_metadata(hash).await? {
                            let db = db.clone();
                            tokio::task::spawn_blocking(move || db.insert(item)).await??;
                        }
                        break;
                    }
                    Ok::<_, anyhow::Error>(())
                };
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    result = timeout(Duration::from_secs(12), step) => {
                        if let Ok(Err(err)) = result { tracing::debug!("catalog: {err}"); }
                    }
                }
            }
        });
    }

    async fn catalog_metadata(&self, hash: Id20) -> Result<Option<CatalogEntry>> {
        let magnet = Magnet::new(Some(hash), None, Vec::new(), None)?;
        let mut peers = self.dht_peers(hash, None).take(4);
        while let Some(addr) = peers.next().await {
            if !self.eligible(addr) || !z_torrent_dht::external(addr.ip()) {
                continue;
            }
            if let Ok(entry) = self.catalog_peer(addr, hash, &magnet).await {
                return Ok(Some(entry));
            }
        }
        Ok(None)
    }

    pub(super) async fn catalog_peer(
        &self,
        addr: SocketAddr,
        hash: Id20,
        magnet: &Magnet,
    ) -> Result<CatalogEntry> {
        let raw = self
            .lookup_metadata(addr, hash, magnet, &AtomicUsize::new(0))
            .await?;
        let layout = Layout::parse(&raw, Path::new(""))?;
        ensure!(
            layout.hash == hash && !layout.private,
            "invalid catalog metadata"
        );
        Ok(CatalogEntry {
            hash: hash.as_string(),
            name: layout.name,
            size: layout.files.iter().map(|f| f.length).sum(),
            files: layout.files.len(),
            seeds: None,
            peers: None,
        })
    }
}

#[test]
fn catalog_quota() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("zt-catalog-{:032x}", rand::random::<u128>()));
    fs::create_dir(&dir)?;
    let session = dir.join("session.db");
    fs::write(&session, b"untouched")?;
    let path = dir.join("catalog.db");
    assert!(Catalog::open(&dir, 65).is_err());
    Connection::open(&path)?.execute_batch("PRAGMA auto_vacuum=FULL;
        CREATE TABLE entries(hash TEXT UNIQUE NOT NULL, name TEXT NOT NULL, folded TEXT NOT NULL,
            size INTEGER NOT NULL, files INTEGER NOT NULL);
        INSERT INTO entries VALUES('ffffffffffffffffffffffffffffffffffffffff','Legacy','legacy',1,1)")?;
    let db = Catalog::open(&dir, 2)?;
    let legacy = db.view("legacy")?;
    assert_eq!(
        (legacy.total, legacy.last_hour, legacy.entries[0].seeds),
        (1, 0, None)
    );
    db.conn.lock().execute("DELETE FROM entries", [])?;
    let entry = |i: usize| CatalogEntry {
        hash: format!("{i:040x}"),
        name: format!("Тест % {i} {}", "x".repeat(450)),
        size: i,
        files: 1,
        seeds: None,
        peers: None,
    };
    for i in 0..3 {
        db.insert(entry(i))?;
    }
    assert_eq!(db.next_check()?, Some(entry(0).hash));
    let report = |seeds| {
        Some(z_torrent_dht::DhtScrape {
            seeds,
            peers: 0,
            responses: 1,
        })
    };
    db.record(&entry(0).hash, report(7))?;
    db.record(&entry(1).hash, None)?;
    db.record(&entry(2).hash, report(0))?;
    let view = db.view("")?;
    assert_eq!((view.total, view.last_hour, view.limit), (3, 3, 2 << 20));
    assert_eq!(view.bytes, fs::metadata(&path)?.len());
    assert_eq!(
        view.entries.iter().map(|e| e.seeds).collect::<Vec<_>>(),
        [Some(0), None, Some(7)]
    );
    assert_eq!(db.next_check()?, None);
    for i in 3..3000 {
        db.insert(entry(i))?;
    }
    assert!(fs::metadata(&path)?.len() <= 2 << 20);
    assert!(db.contains(&entry(0).hash)?);
    assert!(!db.contains(&entry(2).hash)?);
    assert!(!db.contains(&entry(1).hash)?);
    drop(db);
    let db = Catalog::open(&dir, 1)?;
    assert!(fs::metadata(path)?.len() <= 1 << 20);
    assert_eq!(db.search(&entry(0).hash)?[0].seeds, Some(7));
    db.conn
        .lock()
        .execute("UPDATE entries SET checked=1 WHERE seeds=7", [])?;
    assert_eq!(db.search(&entry(0).hash)?[0].seeds, None);
    assert_eq!(db.search("тЕст %")?.len(), 10);
    assert_eq!(db.search(&entry(2999).hash)?, [entry(2999)]);
    assert!(db.search("_")?.is_empty());
    assert_eq!(fs::read(session)?, b"untouched");
    drop(db);
    fs::remove_dir_all(dir)?;
    Ok(())
}
