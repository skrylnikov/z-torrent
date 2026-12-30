use super::*;

struct TrackerDns {
    public_only: bool,
    ipv6: Option<bool>,
}

impl reqwest::dns::Resolve for TrackerDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let Self { public_only, ipv6 } = *self;
        Box::pin(async move {
            let addresses = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|addr| ipv6.is_none_or(|v6| v6 == addr.is_ipv6()))
                .filter(|addr| !public_only || ports::external(addr.ip()))
                .collect::<Vec<_>>();
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

impl announce::TrackerHttp {
    pub(super) fn new(
        public_only: bool,
        bind: std::net::IpAddr,
        preferences: bool,
    ) -> Result<Self> {
        let build = |ipv6: Option<bool>| {
            let mut http = reqwest::Client::builder().user_agent("Z-Torrent/0.1");
            if public_only {
                http = http.redirect(reqwest::redirect::Policy::none()).no_proxy();
            }
            if public_only || ipv6.is_some() {
                http = http.dns_resolver(Arc::new(TrackerDns { public_only, ipv6 }));
            }
            if bind.is_ipv4() || !bind.is_unspecified() {
                http = http.local_address(bind);
            }
            http.build()
        };
        // A proxy chooses the destination family. Do not send duplicate announces through it.
        let proxy = !public_only
            && ["http_proxy", "https_proxy", "all_proxy"].iter().any(|k| {
                std::env::var_os(k).is_some() || std::env::var_os(k.to_uppercase()).is_some()
            });
        let family = (bind.is_ipv4() || !bind.is_unspecified()).then_some(bind.is_ipv6());
        Ok(Self {
            seed_requests: Arc::new(Semaphore::new(16)),
            preferences: if preferences && !proxy {
                announce::preferences::system()
            } else {
                None
            },
            default: build(family)?,
            families: if family.is_none() && !proxy {
                Some([build(Some(false))?, build(Some(true))?])
            } else {
                None
            },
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
        ensure!(
            !cfg.super_seed || (!cfg.download_only && cfg.upload_slots != Some(0)),
            "super_seed requires uploads"
        );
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
            let socket = z_torrent_utp::UtpSocketUdp::new_udp_with_opts(
                listen,
                z_torrent_utp::SocketOpts {
                    fast_start: cfg.utp_fast_start,
                    congestion: z_torrent_utp::CongestionConfig {
                        kind: if cfg.utp_hybrid {
                            z_torrent_utp::CongestionControllerKind::Hybrid
                        } else {
                            Default::default()
                        },
                        ..Default::default()
                    },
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
        let mut dht = Vec::new();
        if ip && cfg.dht.unwrap_or(true) {
            if cfg.dht_bind.is_empty() {
                dht.push(
                    Dht::bind(
                        cfg.dht_port,
                        v4,
                        cfg.bootstrap,
                        cfg.dht_read_only,
                        state.as_ref().map(|dir| dir.join("dht.json")),
                        cancel.child_token(),
                    )
                    .await?,
                );
            } else {
                let mut seen = HashSet::new();
                for &addr in &cfg.dht_bind {
                    ensure!(
                        !addr.is_unspecified()
                            && !addr.is_multicast()
                            && addr.to_canonical() == addr
                            && seen.insert(addr),
                        "expected distinct local unicast IPs in dht_bind"
                    );
                    ensure!(!v4 || addr.is_ipv4(), "IPv4 address required in dht_bind");
                }
                let mut ids = HashSet::new();
                for addr in cfg.dht_bind {
                    let path = state.as_ref().map(|dir| {
                        dir.join(format!("dht-{}.json", addr.to_string().replace(':', "_")))
                    });
                    let node = Dht::bind_on(
                        addr,
                        cfg.dht_port,
                        cfg.bootstrap.clone(),
                        cfg.dht_read_only,
                        path,
                        cancel.child_token(),
                    )
                    .await
                    .with_context(|| format!("binding DHT to {addr}"))?;
                    ensure!(ids.insert(node.stats().id), "duplicate DHT node ID");
                    dht.push(node);
                }
            }
        }
        let trackers = if ip && cfg.trackers.unwrap_or(true) {
            Some((
                announce::TrackerHttp::new(
                    cfg.public_trackers_only,
                    bind.ip(),
                    cfg.tracker_dns_preferences,
                )?,
                UdpTrackerClient::new(cancel.child_token(), bind.ip()).await?,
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
            #[cfg(feature = "sqlite")]
            catalog: if cfg.catalog_mib == 0 {
                None
            } else {
                ensure!(sqlite, "catalog requires a SQLite session");
                Some(Arc::new(catalog::Catalog::open(
                    state.as_deref().context("missing state directory")?,
                    cfg.catalog_mib,
                )?))
            },
            state,
            torrents: Mutex::default(),
            seed_files: Arc::default(),
            busy_seeds: Mutex::default(),
            stopped: Default::default(),
            additions: Arc::default(),
            folders: Mutex::default(),
            read_only_seeds: cfg.read_only_seeds,
            super_seed: cfg.super_seed,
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
            #[cfg(feature = "webrtc")]
            sockets: Default::default(),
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
            item_watches: Mutex::default(),
            #[cfg(feature = "sqlite")]
            subscriptions: Mutex::default(),
            updates: Mutex::default(),
            tracker_retries: Default::default(),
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
        #[cfg(feature = "sqlite")]
        if client.database.is_some() {
            client.start_subscriptions()?;
            client.start_catalog();
        }
        client.monitor();
        guard.disarm();
        Ok(client)
    }
}
