use super::*;

pub(super) const DEFAULT_PIECE_LENGTH: u32 = 256 << 10;

#[derive(Default)]
pub(super) struct Registry {
    jobs: HashMap<usize, Arc<Torrent>>,
    swarms: HashMap<Id20, usize>,
    pub encrypted: HashMap<[u8; 20], Id20>,
    paths: HashSet<PathBuf>,
    pub scheduled: HashSet<usize>,
}

impl std::ops::Deref for Registry {
    type Target = HashMap<usize, Arc<Torrent>>;
    fn deref(&self) -> &Self::Target {
        &self.jobs
    }
}

impl Registry {
    pub fn by_swarm(&self, hash: Id20) -> Option<Arc<Torrent>> {
        self.swarms
            .get(&hash)
            .and_then(|id| self.jobs.get(id))
            .cloned()
    }

    fn index(&mut self, t: &Torrent, disk: bool, add: bool) {
        let l = &t.store.layout;
        for hash in std::iter::once(l.hash).chain(l.other_swarm()) {
            let key = mse::swarm_key(hash);
            if add {
                self.swarms.insert(hash, t.id);
                self.encrypted.insert(key, hash);
            } else {
                self.swarms.remove(&hash);
                self.encrypted.remove(&key);
            }
        }
        if disk {
            for file in &l.files {
                let path = l.folder.join(&file.path);
                if add {
                    self.paths.insert(path);
                } else {
                    self.paths.remove(&path);
                }
            }
        }
    }
}

impl Native {
    pub(super) fn save(&self, t: &Torrent, new: bool) -> Result<()> {
        if self.state.is_none() {
            return Ok(());
        }
        self.persist(t, new, &self.options(t)?)
    }

    pub(super) fn validate_root(&self, path: &std::path::Path) -> Result<()> {
        ensure!(
            path.is_dir() && path.canonicalize()? == path,
            "download directory unavailable: {}",
            path.display()
        );
        if let Some(state) = &self.state {
            ensure!(
                !state.starts_with(path) && !path.starts_with(state),
                "keep session state separate from downloads"
            );
        }
        Ok(())
    }

    pub(super) fn options(&self, t: &Torrent) -> Result<Options> {
        self.options_with_peers(t, &t.addresses.borrow().manual)
    }

    pub(super) fn options_with_peers(&self, t: &Torrent, peers: &[SocketAddr]) -> Result<Options> {
        let l = &t.store.layout;
        let p = t.progress.lock();
        let base = if p.subfolder.is_some() {
            l.base.parent().context("missing category parent")?
        } else {
            &l.base
        };
        Ok(Options {
            policy: p.policy.snapshot(),
            reserved_id: None,
            seed_resume: None,
            reuse_feed: None,
            reused_bytes: t.reused_bytes,
            read_only: t.store.read_only,
            labels: p.labels.clone(),
            subfolder: p.subfolder.clone(),
            peers: peers.to_vec(),
            selected: p.selected.clone(),
            spans: p.spans.clone(),
            strategy: p.strategy(),
            paused: p.active.is_none() && !p.policy.queued,
            base: base.strip_prefix(&self.root).unwrap_or(base).to_owned(),
        })
    }

    pub(super) fn persist(&self, t: &Torrent, new: bool, opts: &Options) -> Result<()> {
        let Some(dir) = &self.state else {
            return Ok(());
        };
        let l = &t.store.layout;
        let path = dir.join(l.hash.as_string());
        if new && !self.uses_database() {
            fs::write(path.with_extension("part"), &t.raw)?;
            fs::rename(path.with_extension("part"), path.with_extension("torrent"))?;
        }
        #[cfg(feature = "sqlite")]
        if let Some(db) = &self.database {
            return db.save(t, new, opts);
        }
        fs::write(path.with_extension("tmp"), serde_json::to_vec(opts)?)?;
        fs::rename(path.with_extension("tmp"), path.with_extension("ztstate"))?;
        Ok(())
    }

    pub(super) async fn add(
        self: &Arc<Self>,
        raw: Vec<u8>,
        mut opts: Options,
        overwrite: bool,
        created: bool,
        previous: Option<[u64; 2]>,
    ) -> Result<Arc<Torrent>> {
        self.ensure_open()?;
        let storage_root = if opts.base.is_absolute() {
            self.validate_root(&opts.base)?;
            &opts.base
        } else {
            ensure!(
                opts.base
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
                "invalid base"
            );
            &self.root
        };
        let mut destination = self.root.join(&opts.base);
        if let Some(subfolder) = &opts.subfolder {
            destination.push(storage::component(subfolder.as_bytes())?);
        }
        let layout = Layout::parse(&raw, &destination)?;
        // Only hash directories under the fixed disk root are disjoint by construction.
        let key = layout.hash.as_string();
        let addition = if opts.base.as_os_str().is_empty()
            && opts.subfolder.as_deref() == Some(key.as_str())
            && matches!(self.backend, chunks::Backend::Disk)
        {
            let shared = self.additions.clone().read_owned().await;
            let folder = {
                let mut folders = self.folders.lock();
                folders.retain(|_, lock| lock.strong_count() > 0);
                let lock = folders
                    .get(&key)
                    .and_then(|v| v.upgrade())
                    .unwrap_or_default();
                folders.insert(key, Arc::downgrade(&lock));
                lock
            };
            futures::future::Either::Left((shared, folder.lock_owned().await))
        } else {
            futures::future::Either::Right(self.additions.clone().write_owned().await)
        };
        {
            // Wait for removal to drain writes and finish deleting old paths.
            let _guard = self.mutation().await?;
            let torrents = self.torrents.lock();
            if let Some(id) = torrents.swarms.get(&layout.hash) {
                ensure!(opts.seed_resume.is_none(), "seed already registered");
                return Ok(torrents[id].clone());
            }
            ensure!(
                !layout
                    .other_swarm()
                    .is_some_and(|h| torrents.swarms.contains_key(&h)),
                "swarm already registered"
            );
            if matches!(self.backend, chunks::Backend::Disk) {
                ensure!(
                    layout
                        .files
                        .iter()
                        .all(|f| !torrents.paths.contains(&layout.folder.join(&f.path))),
                    "output path already in use"
                );
            }
        }
        if let Some(files) = &opts.selected {
            ensure!(
                files.iter().all(|&i| i < layout.files.len()),
                "invalid file index"
            );
        }
        ensure!(
            layout.piece.min(layout.size) <= self.memory.limit,
            "piece exceeds buffer_bytes"
        );
        let store = match self.backend.chunks() {
            Some(chunks) => Store::custom(layout, chunks),
            None if opts.read_only => Store::open_seed(storage_root, layout)?,
            None => Store::open(storage_root, layout, overwrite)?,
        };
        let id = opts
            .reserved_id
            .unwrap_or_else(|| self.next_id.fetch_add(1, Ordering::Relaxed));
        if store.layout.private {
            opts.peers.clear();
        }
        let mut torrent = Torrent::new(
            id,
            raw,
            store,
            opts.peers,
            opts.selected,
            opts.strategy,
            self.cancel.child_token(),
        )?;
        torrent.previous = previous.unwrap_or_default();
        torrent.reused_bytes = opts.reused_bytes;
        let p = torrent.progress.get_mut();
        p.budget = peer_budget::Budget::new(self.peer_limit, self.session_peer_limit);
        p.policy = opts.policy;
        p.policy.uploaded = previous.unwrap_or_default()[1];
        p.labels = opts.labels;
        p.subfolder = opts.subfolder;
        p.picker.ahead.rebuffer_ms = self.rebuffer_ms;
        p.picker.ahead.limit = self.read_ahead;
        p.picker.ahead.playback_bps = self.playback_bps;
        if !opts.spans.is_empty() {
            ensure!(
                opts.spans.len() <= 1024
                    && opts
                        .spans
                        .iter()
                        .all(|s| s.start <= s.end && s.end < torrent.store.layout.count()),
                "invalid saved range"
            );
            p.spans = opts.spans;
            p.select(&torrent.store.layout, p.selected.clone())?;
        }
        torrent.memory = self.memory.clone();
        torrent.events = self.events.clone();
        if self.fast_resume && !torrent.store.read_only {
            torrent.track_files()?;
        }
        #[cfg(feature = "sqlite")]
        if let Some(db) = &self.database
            && previous.is_some()
        {
            torrent.resume_bits = db.resume(&torrent)?;
        }
        if !self.uses_database()
            && let Some(dir) = &self.state
        {
            let path = dir
                .join(torrent.store.layout.hash.as_string())
                .with_extension("ztresume");
            if previous.is_some() {
                torrent.resume_bits = torrent.restore_bits(&path);
            }
            let _ = fs::remove_file(path);
        }
        if let Some(snapshot) = opts.seed_resume {
            ensure!(opts.read_only && overwrite, "expected read-only seed");
            torrent.resume_bits = torrent.decode_snapshot(&snapshot);
        }
        let sources = if !overwrite
            && !torrent.store.layout.private
            && matches!(self.backend, chunks::Backend::Disk)
        {
            let dst = &torrent.store.layout;
            self.torrents
                .lock()
                .values()
                .filter(|old| dst.related(&old.store.layout, opts.reuse_feed.as_deref()))
                .cloned()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        // A dropped add future cannot stop a blocking scan. Keep the output
        // reserved in the worker until it exits, even if its caller goes away.
        let (mut torrent, _addition) = if overwrite || !sources.is_empty() {
            tokio::task::spawn_blocking(move || -> Result<_> {
                if overwrite {
                    torrent.scan(created)?;
                }
                for old in sources {
                    if torrent.progress.get_mut().finished() {
                        break;
                    }
                    torrent.reuse_from(&old)?;
                }
                if opts.read_only {
                    ensure!(
                        torrent.progress.get_mut().finished(),
                        "seed data differs from metainfo"
                    );
                }
                Ok((torrent, addition))
            })
            .await??
        } else {
            (torrent, addition)
        };
        let _guard = self.mutation().await?;
        if torrent.store.read_only {
            torrent.store.cache = Some(self.seed_files.clone());
        }
        if self.super_seed {
            let p = torrent.progress.get_mut();
            if !p.verified.is_empty() && p.verified.iter().all(|v| *v) {
                p.super_seed = Some(Box::new(super_seed::SuperSeed::new(p.verified.len())));
            }
        }
        let t = Arc::new(torrent);
        if !opts.paused {
            if !t.store.read_only && self.download_slots.load(Ordering::Relaxed) > 0 {
                t.progress.lock().policy.queued = true;
            } else {
                t.progress.lock().active = Some(t.removed.child_token());
            }
        }
        if t.store.read_only {
            t.progress.lock().policy.running(!opts.paused);
        }
        if previous.is_none() {
            self.save(&t, true)?;
        }
        {
            let mut jobs = self.torrents.lock();
            jobs.index(&t, matches!(self.backend, chunks::Backend::Disk), true);
            if !t.store.read_only
                || t.progress.lock().policy.limits != policy::SeedLimits::default()
            {
                jobs.scheduled.insert(id);
            }
            jobs.jobs.insert(id, t.clone());
        }
        self.events.push(id,"added",json!({"hash":t.store.layout.hash.as_string(),"finished":t.progress.lock().finished(),"paused":opts.paused}));
        if t.progress.lock().policy.queued {
            self.schedule(false)?;
        } else {
            self.launch(&t);
        }
        Ok(t)
    }

    pub(super) fn torrent(&self, id: usize) -> Result<Arc<Torrent>> {
        self.torrents
            .lock()
            .get(&id)
            .cloned()
            .context("unknown torrent")
    }

    pub(super) async fn unregister(self: &Arc<Self>, id: usize, delete: bool) -> Result<()> {
        let _guard = self.mutation().await?;
        let t = self.torrent(id)?;
        let files = if delete {
            ensure!(!t.store.read_only, "cannot delete a read-only seed");
            t.store.payload_paths()?
        } else {
            Vec::new()
        };
        {
            let mut jobs = self.torrents.lock();
            #[cfg(feature = "sqlite")]
            if let Some(db) = &self.database {
                db.remove(&t)?;
            }
            if !self.uses_database()
                && let Some(dir) = &self.state
            {
                let path = dir.join(t.store.layout.hash.as_string());
                fs::remove_file(path.with_extension("ztstate"))?;
                let _ = fs::remove_file(path.with_extension("ztresume"));
                let _ = fs::remove_file(path.with_extension("torrent"));
            }
            jobs.index(&t, matches!(self.backend, chunks::Backend::Disk), false);
            jobs.scheduled.remove(&id);
            self.busy_seeds.lock().remove(&id);
            jobs.jobs.remove(&id);
        }
        self.events.push(id, "removed", json!({}));
        // Wait for ongoing positional writes before the same paths can be reused.
        let _drain = t.writes.write();
        t.removed.cancel();
        self.memory.forget(id, None);
        t.notify_state_change();
        for path in files {
            fs::remove_file(path)?;
        }
        drop(_drain);
        self.schedule(false)
    }

    pub(super) async fn register(
        self: &Arc<Self>,
        cmd: Command,
        data: &[u8],
        labels: Vec<String>,
        subfolder: Option<String>,
    ) -> Result<Arc<Torrent>> {
        self.ensure_open()?;
        match cmd {
            Command::Add {
                strategy,
                url_list,
                magnet,
                peers,
                only_files,
                overwrite,
                paused,
            } => {
                let base = self.download_dir.lock().clone();
                let mut peers = peers.unwrap_or_default();
                let mut selected = only_files;
                let raw = if let Some(uri) = magnet {
                    let (raw, addr, selection) = self.resolve(&uri, &peers).await?;
                    if let Some(addr) = addr
                        && !peers.contains(&addr)
                    {
                        peers.push(addr);
                    }
                    if selected.is_none() {
                        selected = selection;
                    }
                    raw
                } else {
                    data.to_vec()
                };
                ensure!(
                    self.web.is_some() || url_list.as_ref().is_none_or(Vec::is_empty),
                    "enable web_seeds for url_list"
                );
                let raw = webseed::merge(raw, url_list.unwrap_or_default())?;
                let options = Options {
                    labels,
                    subfolder,
                    base,
                    peers,
                    strategy: strategy.unwrap_or_default(),
                    selected: selected.map(|v| v.into_iter().collect()),
                    paused: paused.unwrap_or(false),
                    ..Default::default()
                };
                self.add(raw, options, overwrite.unwrap_or(false), false, None)
                    .await
            }
            Command::Seed {
                feed,
                url_list,
                version,
                path,
                trackers,
                piece_length,
            } => {
                ensure!(
                    matches!(self.backend, chunks::Backend::Disk),
                    "path seeding requires disk storage"
                );
                let path = self.root.join(path).canonicalize()?;
                ensure!(
                    path.starts_with(&self.root) && path != self.root,
                    "seed must be under the download root"
                );
                let base = path.parent().unwrap().strip_prefix(&self.root)?.to_owned();
                let cancel = self.cancel.clone();
                let urls = trackers.unwrap_or_default();
                let is_feed = feed.is_some();
                let raw = tokio::task::spawn_blocking(move || {
                    let piece = piece_length.unwrap_or(DEFAULT_PIECE_LENGTH) as usize;
                    if let Some(options) = feed {
                        ensure!(
                            matches!(version, None | Some(Version::V1)),
                            "feed creation requires v1"
                        );
                        return feed::create(&path, options, piece, &urls, &cancel);
                    }
                    match version.unwrap_or(Version::V1) {
                        Version::V1 => storage::create(&path, piece, &urls, &cancel),
                        kind => v2::create(&path, piece, &urls, &cancel, kind == Version::Hybrid),
                    }
                })
                .await??;
                let raw = webseed::merge(raw, url_list.unwrap_or_default())?;
                self.add(
                    raw,
                    Options {
                        read_only: self.read_only_seeds || is_feed,
                        base,
                        ..Default::default()
                    },
                    true,
                    !is_feed,
                    None,
                )
                .await
            }
            _ => bail!("expected add or seed"),
        }
    }
}
