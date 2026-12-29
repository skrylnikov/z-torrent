use super::*;
use rusqlite::{Connection, params};

pub(super) enum Sample {
    Rates,
    Checkpoint,
    Shutdown,
}

pub(super) struct Database {
    pub(super) conn: Mutex<Connection>,
    stats: Mutex<Statistics>,
}

struct Statistics {
    archived: [u64; 2],
    history: std::collections::VecDeque<[u64; 2]>,
}

impl Database {
    pub fn open(dir: &Path) -> Result<Self> {
        let mut conn = Connection::open(dir.join("session.db"))?;
        let tx = conn.transaction()?;
        match tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? {
            0 => {
                tx.execute_batch("CREATE TABLE metainfo(hash TEXT PRIMARY KEY, meta BLOB NOT NULL);
                CREATE TABLE jobs(hash TEXT PRIMARY KEY, options BLOB NOT NULL, received INTEGER NOT NULL DEFAULT 0, sent INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE snapshots(hash TEXT PRIMARY KEY, data BLOB NOT NULL);
                CREATE TABLE archived(id INTEGER PRIMARY KEY CHECK(id=1), received INTEGER NOT NULL, sent INTEGER NOT NULL);
                INSERT INTO archived VALUES(1,0,0);
                PRAGMA user_version=1;")?;
                for entry in fs::read_dir(dir)? {
                    let path = entry?.path();
                    if path.extension().is_none_or(|x| x != "ztstate") {
                        continue;
                    }
                    let opts = fs::read(&path)?;
                    let _: Options = serde_json::from_slice(&opts)?;
                    let meta = fs::read(path.with_extension("torrent"))?;
                    let hash = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .context("invalid session filename")?;
                    ensure!(
                        Layout::parse(&meta, dir)?.hash.as_string() == hash,
                        "session hash mismatch"
                    );
                    Self::insert(&tx, hash, &meta, &opts)?;
                    let resume = path.with_extension("ztresume");
                    if fs::metadata(&resume).is_ok_and(|s| s.len() <= 64 << 20)
                        && let Ok(raw) = fs::read(resume)
                    {
                        tx.execute("INSERT INTO snapshots VALUES(?,?)", params![hash, raw])?;
                    }
                }
            }
            1 => (),
            _ => anyhow::bail!("unsupported session database version"),
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS subscriptions(target TEXT PRIMARY KEY, record BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS pending_magnets(
            hash TEXT PRIMARY KEY, uri TEXT NOT NULL, destination BLOB NOT NULL
        )",
        )?;
        tx.commit()?;
        let archived = conn.query_row("SELECT received,sent FROM archived", [], |r| {
            Ok([r.get(0)?, r.get(1)?])
        })?;
        Ok(Self {
            conn: Mutex::new(conn),
            stats: Mutex::new(Statistics {
                archived,
                history: Default::default(),
            }),
        })
    }
    pub fn pending(&self, destination: &std::path::Path) -> Result<Vec<String>> {
        Ok(self
            .conn
            .lock()
            .prepare("SELECT uri FROM pending_magnets WHERE destination=? ORDER BY rowid")?
            .query_map([serde_json::to_vec(destination)?], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn begin_lookup(&self, hash: &str, uri: &str, destination: &std::path::Path) -> Result<()> {
        let saved = self.conn.lock().execute(
            "INSERT INTO pending_magnets(hash,uri,destination)
             SELECT ?1,?2,?3 WHERE (SELECT COUNT(*) FROM pending_magnets)<64
                 OR EXISTS(SELECT 1 FROM pending_magnets WHERE hash=?1)
             ON CONFLICT(hash) DO UPDATE SET uri=excluded.uri,destination=excluded.destination",
            params![hash, uri, serde_json::to_vec(destination)?],
        )?;
        ensure!(saved == 1, "too many pending magnets");
        Ok(())
    }

    pub fn end_lookup(&self, hash: &str, uri: &str) -> Result<()> {
        self.conn.lock().execute(
            "DELETE FROM pending_magnets WHERE hash=? AND uri=?",
            params![hash, uri],
        )?;
        Ok(())
    }

    pub fn resume(&self, t: &Torrent) -> Result<Option<Vec<Option<bool>>>> {
        use rusqlite::OptionalExtension;
        let raw: Option<Vec<u8>> = self
            .conn
            .lock()
            .query_row(
                "SELECT data FROM snapshots WHERE hash=?",
                [t.store.layout.hash.as_string()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|data| t.decode_snapshot(&data)))
    }
    pub fn hashes(&self) -> Result<Vec<String>> {
        Ok(self
            .conn
            .lock()
            .prepare("SELECT hash FROM jobs ORDER BY rowid")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn load(&self, hash: &str) -> Result<(Vec<u8>, Options, [u64; 2])> {
        let (meta, opts, counts): (Vec<u8>, Vec<u8>, _) = self.conn.lock().query_row(
            "SELECT meta,options,received,sent FROM jobs JOIN metainfo USING(hash) WHERE hash=?",
            [hash],
            |r| Ok((r.get(0)?, r.get(1)?, [r.get(2)?, r.get(3)?])),
        )?;
        Ok((meta, serde_json::from_slice(&opts)?, counts))
    }
    fn insert(
        tx: &rusqlite::Transaction<'_>,
        hash: &str,
        meta: &[u8],
        options: &[u8],
    ) -> Result<()> {
        tx.execute(
            "INSERT INTO jobs(hash,options) VALUES(?,?)",
            params![hash, options],
        )?;
        tx.execute("INSERT INTO metainfo VALUES(?,?)", params![hash, meta])?;
        Ok(())
    }

    pub fn save(&self, t: &Torrent, new: bool, opts: &Options) -> Result<()> {
        let hash = t.store.layout.hash.as_string();
        let data = serde_json::to_vec(opts)?;
        if new {
            let mut conn = self.conn.lock();
            let tx = conn.transaction()?;
            Self::insert(&tx, &hash, &t.raw, &data)?;
            tx.execute("DELETE FROM pending_magnets WHERE hash=?", [&hash])?;
            tx.commit()?;
        } else {
            ensure!(
                self.conn.lock().execute(
                    "UPDATE jobs SET options=? WHERE hash=?",
                    params![data, hash]
                )? == 1,
                "missing torrent"
            );
        }
        Ok(())
    }
    pub fn remove(&self, t: &Torrent) -> Result<()> {
        let [down, up] = t.totals();
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        ensure!(
            tx.execute(
                "DELETE FROM jobs WHERE hash=?",
                [t.store.layout.hash.as_string()]
            )? == 1,
            "missing torrent"
        );
        tx.execute(
            "DELETE FROM metainfo WHERE hash=?",
            [t.store.layout.hash.as_string()],
        )?;
        tx.execute(
            "DELETE FROM snapshots WHERE hash=?",
            [t.store.layout.hash.as_string()],
        )?;
        tx.execute(
            "UPDATE archived SET received=received+?,sent=sent+?",
            params![down, up],
        )?;
        tx.commit()?;
        // unregister holds the registry until the job leaves the live totals.
        let mut stats = self.stats.lock();
        stats.archived[0] += down;
        stats.archived[1] += up;
        Ok(())
    }
}
impl Torrent {
    pub fn totals(&self) -> [u64; 2] {
        [
            self.previous[0] + self.received.load(Ordering::Relaxed),
            self.previous[1] + self.uploaded.load(Ordering::Relaxed),
        ]
    }
}
impl Native {
    pub fn statistics(&self) -> ([u64; 2], Vec<[u64; 2]>) {
        let Some(db) = &self.database else {
            return Default::default();
        };
        let jobs = self.torrents.lock();
        let (mut totals, history) = {
            let stats = db.stats.lock();
            (stats.archived, stats.history.iter().copied().collect())
        };
        for t in jobs.values() {
            let [d, u] = t.totals();
            totals[0] += d;
            totals[1] += u;
        }
        (totals, history)
    }
    pub(super) fn sample(&self, sample: Sample) -> Result<()> {
        let Some(db) = &self.database else {
            return Ok(());
        };
        let guard = self.torrents.lock();
        // A timer task queued before cancellation must not overwrite the final
        // checkpoint. The registry orders this check with the shutdown sample.
        if self.cancel.is_cancelled() && !matches!(sample, Sample::Shutdown) {
            return Ok(());
        }
        let flush = !matches!(sample, Sample::Rates);
        // Pin the persisted jobs before releasing the registry. A remove and
        // re-add of the same hash must not receive the old job's snapshot.
        let conn = flush.then(|| db.conn.lock());
        let jobs: Vec<_> = guard.values().cloned().collect();
        drop(guard);
        let mut rates = [0, 0];
        for t in &jobs {
            let (d, u) = t.meter.rates();
            rates[0] += d;
            rates[1] += u;
        }
        {
            let mut stats = db.stats.lock();
            if stats.history.len() == 60 {
                stats.history.pop_front();
            }
            stats.history.push_back(rates);
        }
        if let Some(mut conn) = conn {
            let mut dirty = Vec::new();
            let result = (|| -> Result<()> {
                let tx = conn.transaction()?;
                {
                    let mut stmt = tx.prepare(
                        "UPDATE jobs SET received=?1,sent=?2
                         WHERE hash=?3 AND (received!=?1 OR sent!=?2)",
                    )?;
                    for t in &jobs {
                        let [d, u] = t.totals();
                        let hash = t.store.layout.hash.as_string();
                        stmt.execute(params![d, u, hash])?;
                        if t.dirty.swap(false, Ordering::Relaxed) {
                            dirty.push(t);
                            tx.execute(
                                "INSERT OR REPLACE INTO snapshots VALUES(?,?)",
                                params![hash, t.snapshot()?],
                            )?;
                        }
                    }
                }
                tx.commit()?;
                Ok(())
            })();
            if result.is_err() {
                for t in dirty {
                    t.dirty.store(true, Ordering::Relaxed);
                }
            }
            result?;
        }
        Ok(())
    }
}
