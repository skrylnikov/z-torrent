use super::*;

struct TrackerDns;

impl reqwest::dns::Resolve for TrackerDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addresses = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|addr| ports::external(addr.ip()))
                .collect::<Vec<_>>();
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

impl Native {
    pub async fn open(
        mut cfg: Config,
        root: PathBuf,
        state: Option<PathBuf>,
        sqlite: bool,
    ) -> Result<Arc<Self>> {
        if let Some(dir) = &state {
            ensure!(
                !dir.starts_with(&root) && !root.starts_with(dir),
                "keep session state separate from downloads"
            );
            ensure!(
                !dir.join("session.json").try_exists()?,
                "unsupported legacy session.json in state_dir; use a new state directory"
            );
        }
        ensure!(
            !sqlite || cfg!(feature = "sqlite"),
            "SQLite support disabled"
        );
        let session_peer_limit = cfg.session_peer_limit.unwrap_or(256);
        ensure!(
            (1..=Semaphore::MAX_PERMITS).contains(&session_peer_limit),
            "invalid session_peer_limit"
        );
        ensure!(cfg.peer_limit != Some(0), "invalid peer limit");
        let backend = chunks::Backend::new(&cfg)?;
        ensure!(
            matches!(backend, chunks::Backend::Disk) || state.is_none(),
            "state_dir requires disk storage"
        );
        let fast_resume = cfg.fast_resume.unwrap_or(false);
        ensure!(
            !fast_resume || state.is_some(),
            "fast_resume requires state_dir"
        );
        let limit = cfg.buffer_bytes.unwrap_or(64 << 20);
        let cache = cfg
            .cache_bytes
            .unwrap_or(if matches!(backend, chunks::Backend::Ram(..)) {
                0
            } else {
                8 << 20
            });
        ensure!(
            limit >= BLOCK && (cache == 0 || cache >= 65536),
            "buffer_bytes must be >=16384 and cache_bytes zero or >=65536"
        );
        let tcp = cfg.tcp.unwrap_or(true);
        let encryption = cfg.tcp_encryption.unwrap_or_default();
        ensure!(
            tcp || encryption == Encryption::Off,
            "tcp_encryption requires TCP"
        );
        let ip = tcp || cfg.utp.unwrap_or(false);
        #[cfg(not(feature = "webrtc"))]
        ensure!(
            !cfg.webrtc.unwrap_or(false) && cfg.ice_servers.as_ref().is_none_or(|v| v.is_empty()),
            "WebRTC requires the webrtc feature"
        );
        #[cfg(feature = "webrtc")]
        let rtc = rtc::Settings::new(&cfg)?;
        let web = cfg
            .web_seeds
            .unwrap_or(false)
            .then(webseed::Client::new)
            .transpose()?;
        ensure!(
            ip || cfg.webrtc.unwrap_or(false) || web.is_some(),
            "enable TCP, uTP, WebRTC or Web Seeds"
        );
        let http = http::Server::bind(cfg.http_listen, cfg.http_origin.take()).await?;
        let v4 = cfg.ipv4_only.unwrap_or(false);
        let bind = cfg.listen.unwrap_or_else(|| {
            if v4 {
                ([0; 4], 0).into()
            } else {
                ([0; 8], 0).into()
            }
        });
        ensure!(!v4 || bind.is_ipv4(), "IPv4 address required");
        let cancel = CancellationToken::new();
        let guard = cancel.clone().drop_guard();
        let mut listen = bind;
        let mut listeners = Vec::new();
        if tcp {
            let socket = TcpListener::bind(bind).await?;
            listen = socket.local_addr()?;
            listeners.push(network::Listener::Tcp(socket));
        }
        let utp = if cfg.utp.unwrap_or(false) {
            let socket = librqbit_utp::UtpSocketUdp::new_udp_with_opts(
                listen,
                librqbit_utp::SocketOpts {
                    cancellation_token: cancel.child_token(),
                    ..Default::default()
                },
                Default::default(),
            )
            .await?;
            listen = socket.bind_addr();
            listeners.push(network::Listener::Utp(socket.clone()));
            Some(socket)
        } else {
            None
        };
        let mapping = nat_pmp::Mapping::start(&cfg, listen, cancel.clone()).await?;
        let lsd = if ip && cfg.local_discovery.unwrap_or(false) {
            Some(
                librqbit_lsd::LocalServiceDiscovery::new(
                    librqbit_lsd::LocalServiceDiscoveryOptions {
                        cancel_token: cancel.child_token(),
                        ..Default::default()
                    },
                )
                .await?,
            )
        } else {
            None
        };
        let dht = if !ip || !cfg.dht.unwrap_or(true) {
            None
        } else if let Some(dir) = &state {
            Some(
                PersistentDht::create(
                    DhtPersistenceConfig {
                        config_filename: Some(dir.join("dht.json")),
                        ..Default::default()
                    },
                    cfg.dht_port,
                    v4,
                    cfg.bootstrap,
                    Some(cancel.child_token()),
                    None,
                )
                .await?,
            )
        } else {
            Some(
                DhtBuilder::with_config(DhtConfig {
                    bootstrap_addrs: cfg.bootstrap,
                    cancellation_token: Some(cancel.child_token()),
                    listen_addr: Some(dht_listen_addr(cfg.dht_port, None, v4)),
                    ..Default::default()
                })
                .await?,
            )
        };
        let trackers = if ip && cfg.trackers.unwrap_or(true) {
            let mut http = reqwest::Client::builder().user_agent("Z-Torrent/0.1");
            if cfg.public_trackers_only {
                http = http
                    .redirect(reqwest::redirect::Policy::none())
                    .no_proxy()
                    .dns_resolver(Arc::new(TrackerDns));
            }
            Some((
                http.build()?,
                UdpTrackerClient::new(cancel.child_token(), None).await?,
            ))
        } else {
            None
        };
        let mut id = rand::random::<[u8; 20]>();
        id[..8].copy_from_slice(b"-ZT0100-");
        let playback_bps = cfg.playback_bps.map(|rate| rate.get());
        let client = Arc::new(Self {
            events: Arc::default(),
            backend,
            rebuffer_ms: cfg.rebuffer_ms.unwrap_or(0),
            playback_bps,
            read_ahead: cfg
                .read_ahead_bytes
                .unwrap_or_else(|| playback_bps.map_or(2 << 20, selection::playback_bytes)),
            fast_resume,
            memory: memory::Memory::new(limit, cache),
            root,
            download_dir: Mutex::default(),
            #[cfg(feature = "sqlite")]
            database: if sqlite {
                Some(database::Database::open(
                    state.as_deref().context("SQLite requires state_dir")?,
                )?)
            } else {
                None
            },
            state,
            torrents: Mutex::default(),
            stopped: Default::default(),
            additions: Arc::default(),
            folders: Mutex::default(),
            read_only_seeds: cfg.read_only_seeds,
            public_trackers_only: cfg.public_trackers_only,
            mutations: tokio::sync::Mutex::new(()),
            next_id: AtomicUsize::new(0),
            download_slots: AtomicUsize::new(cfg.download_slots.unwrap_or_default()),
            cancel,
            listen,
            public_incoming: AtomicUsize::new(0),
            live_incoming: Default::default(),
            announce: mapping
                .as_ref()
                .map(|m| m.port)
                .or(cfg.announce_port)
                .unwrap_or(listen.port()),
            mapping,
            v4,
            tcp,
            recovery: tokio::sync::watch::channel([0, 0]).0,
            routes: Default::default(),
            encryption,
            pex: cfg.ut_pex.unwrap_or(true),
            #[cfg(feature = "webrtc")]
            rtc,
            http: http.as_ref().map(|(server, _)| server.clone()),
            web,
            utp,
            lsd,
            upload_slots: if cfg.download_only {
                0
            } else {
                cfg.upload_slots.unwrap_or(4)
            },
            peer_limit: cfg.peer_limit.map(|n| n.min(512)),
            session_peer_limit,
            peer_slots: Arc::new(Semaphore::new(session_peer_limit)),
            incoming: Arc::new(Semaphore::new(128)),
            id: Id20::new(id),
            dht,
            trackers,
            down: Arc::default(),
            up: Limit::default(),
        });
        client.limits(cfg.download_bps, cfg.upload_bps)?;
        #[cfg(feature = "sqlite")]
        if let Some(db) = &client.database {
            let hashes = db.hashes()?;
            for hash in hashes {
                let (raw, opts, previous) = db.load(&hash)?;
                ensure!(
                    !opts.base.is_absolute() || cfg.download_roots.contains(&opts.base),
                    "unapproved download directory"
                );
                client.add(raw, opts, true, false, Some(previous)).await?;
            }
            let weak = Arc::downgrade(&client);
            tokio::spawn(async move {
                let mut tick = 0;
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    let Some(c) = weak.upgrade() else { break };
                    if c.cancel.is_cancelled() {
                        break;
                    }
                    tick = (tick + 1) % 15;
                    let _ = tokio::task::spawn_blocking(move || {
                        use database::Sample;
                        let sample = if tick == 0 {
                            Sample::Checkpoint
                        } else {
                            Sample::Rates
                        };
                        if let Err(e) = c.sample(sample) {
                            eprintln!("saving transfer statistics: {e}")
                        }
                    })
                    .await;
                }
            });
        }
        if !client.uses_database()
            && let Some(dir) = &client.state
        {
            for file in fs::read_dir(dir)? {
                let path = file?.path();
                if path.extension().is_none_or(|e| e != "ztstate") {
                    continue;
                }
                let opts: Options = serde_json::from_slice(&fs::read(&path)?)?;
                if opts.base.is_absolute() {
                    ensure!(
                        cfg.download_roots.contains(&opts.base),
                        "unapproved download directory"
                    );
                }
                let raw = fs::read(path.with_extension("torrent"))?;
                client.add(raw, opts, true, false, Some([0, 0])).await?;
            }
        }
        if ip && cfg.upnp.unwrap_or(false) {
            let forward = librqbit_upnp::UpnpPortForwarder::new(vec![client.announce], None, None)?;
            let token = client.cancel.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _=token.cancelled()=>(),
                    _=forward.run_forever()=>(),
                }
            });
        }
        if let Some((server, listener)) = http {
            tokio::spawn(server.run(client.clone(), listener));
        }
        for listener in listeners {
            tokio::spawn(client.clone().listen(listener));
        }
        client.monitor();
        guard.disarm();
        Ok(client)
    }
}
