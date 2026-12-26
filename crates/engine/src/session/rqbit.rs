use super::*;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, CreateTorrentOptions,
    DhtSessionConfig, ListenerMode, ListenerOptions, ManagedTorrent, Session, SessionOptions,
    SessionPersistenceConfig, api::TorrentIdOrHash, dht::DhtPersistenceConfig,
    limits::LimitsConfig,
};
use std::io::SeekFrom;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
pub(super) struct Rqbit {
    session: Arc<Session>,
    root: PathBuf,
}

fn limits(
    download_bps: Option<NonZeroU32>,
    upload_bps: Option<NonZeroU32>,
) -> Result<LimitsConfig> {
    for rate in [download_bps, upload_bps].into_iter().flatten() {
        ensure!(
            rate.get() >= BLOCK as u32,
            "rate below one block per second"
        );
    }
    Ok(LimitsConfig {
        download_bps,
        upload_bps,
    })
}

fn magnet(url: &str) -> Result<AddTorrent<'_>> {
    ensure!(url.starts_with("magnet:?"), "expected a magnet URI");
    Ok(AddTorrent::from_url(url))
}

fn summary(t: &ManagedTorrent) -> Value {
    json!({"id":t.id(),"hash":t.info_hash().as_string(),"name":t.name(),"stats":t.stats()})
}

impl Rqbit {
    pub(super) async fn stop(&self) {
        self.session.stop().await;
    }
    pub(super) fn token(&self) -> &CancellationToken {
        self.session.cancellation_token()
    }
    pub(super) async fn open(
        cfg: Config,
        workers: usize,
        root: PathBuf,
        state: Option<PathBuf>,
    ) -> Result<Self> {
        let ipv4_only = cfg.ipv4_only.unwrap_or(false);
        let enable_tcp = cfg.tcp.unwrap_or(true);
        let listen = ListenerOptions {
            mode: match (enable_tcp, cfg.utp.unwrap_or(false)) {
                (true, false) => ListenerMode::TcpOnly,
                (true, true) => ListenerMode::TcpAndUtp,
                (false, true) => ListenerMode::UtpOnly,
                (false, false) => bail!("enable TCP or uTP"),
            },
            listen_addr: cfg
                .listen
                .unwrap_or_else(|| ListenerOptions::default().listen_addr),
            announce_port: cfg.announce_port,
            enable_upnp_port_forwarding: cfg.upnp.unwrap_or(false),
            ipv4_only,
            ..Default::default()
        };
        let dht = cfg.dht.unwrap_or(true).then_some(DhtSessionConfig {
            bootstrap_addrs: cfg.bootstrap,
            port: cfg.dht_port,
            persistence: state.as_ref().map(|dir| DhtPersistenceConfig {
                config_filename: Some(dir.join("dht.json")),
                ..Default::default()
            }),
        });
        let opts = SessionOptions {
            dht,
            ipv4_only,
            listen: Some(listen),
            connect: Some(ConnectionOptions {
                enable_tcp,
                ..Default::default()
            }),
            disable_trackers: !cfg.trackers.unwrap_or(true),
            disable_local_service_discovery: !cfg.local_discovery.unwrap_or(false),
            peer_limit: cfg.peer_limit,
            fastresume: state.is_some(),
            persistence: state.map(|folder| SessionPersistenceConfig::Json {
                folder: Some(folder),
            }),
            ratelimits: limits(cfg.download_bps, cfg.upload_bps)?,
            runtime_worker_threads: Some(workers),
            client_name_and_version: Some(
                concat!("Z-Torrent/", env!("CARGO_PKG_VERSION")).to_owned(),
            ),
            ..Default::default()
        };
        let session = Session::new_with_opts(root.clone(), opts).await?;
        Ok(Self { session, root })
    }

    fn torrent(&self, id: usize) -> Result<Arc<ManagedTorrent>> {
        self.session
            .get(TorrentIdOrHash::Id(id))
            .context("unknown torrent")
    }

    pub(super) async fn execute(&self, command: Command, data: &[u8]) -> Result<Vec<u8>> {
        let session = &self.session;
        let response = match command {
            Command::SelectPieces { .. }
            | Command::DeselectPieces { .. }
            | Command::Critical { .. }
            | Command::Events { .. }
            | Command::AddPeer { .. }
            | Command::RemovePeer { .. } => {
                bail!("operation requires native engine")
            }
            Command::Info => {
                let dht = session
                    .get_dht()
                    .map(|d| json!({"addr": d.listen_addr(),"stats":d.stats()}));
                json!({
                    "engine":"rqbit", "listen": session.listen_addr(), "announce_port": session.announce_port(),
                    "dht": dht, "limits": session.ratelimits.get_config()
                })
            }
            Command::List => {
                let torrents =
                    session.with_torrents(|ts| ts.map(|(_, t)| t.clone()).collect::<Vec<_>>());
                Value::Array(torrents.iter().map(|t| summary(t)).collect())
            }
            Command::Inspect => {
                ensure!(!data.is_empty(), "missing torrent bytes");
                let opts = AddTorrentOptions {
                    list_only: true,
                    ..Default::default()
                };
                let AddTorrentResponse::ListOnly(meta) = session
                    .add_torrent(AddTorrent::from_bytes(data.to_vec()), Some(opts))
                    .await?
                else {
                    bail!("missing metadata")
                };
                let files = meta
                    .info
                    .iter_file_details()
                    .map(|file| json!({"path": file.filename.to_pathbuf(), "length": file.len}))
                    .collect::<Vec<_>>();
                json!({
                    "hash": meta.info_hash.as_string(), "name": meta.info.name(),
                    "private": meta.info.info().private, "files": files, "folder": meta.output_folder
                })
            }
            Command::Add {
                strategy,
                url_list,
                magnet: uri,
                peers,
                only_files,
                overwrite,
                paused,
            } => {
                ensure!(strategy.is_none(), "strategy requires native engine");
                ensure!(url_list.is_none(), "url_list requires the native engine");
                let source = if let Some(uri) = &uri {
                    magnet(uri)?
                } else {
                    ensure!(!data.is_empty(), "missing torrent bytes");
                    AddTorrent::from_bytes(data.to_vec())
                };
                let options = AddTorrentOptions {
                    initial_peers: peers,
                    only_files,
                    overwrite: overwrite.unwrap_or(false),
                    paused: paused.unwrap_or(false),
                    ..Default::default()
                };
                let t = session
                    .add_torrent(source, Some(options))
                    .await?
                    .into_handle()
                    .context("missing torrent")?;
                summary(&t)
            }
            Command::Resolve { magnet: uri, peers } => {
                let opts = AddTorrentOptions {
                    initial_peers: peers,
                    list_only: true,
                    ..Default::default()
                };
                let AddTorrentResponse::ListOnly(result) =
                    session.add_torrent(magnet(&uri)?, Some(opts)).await?
                else {
                    bail!("missing metadata")
                };
                return Ok(result.torrent_bytes.to_vec());
            }
            Command::Discover { hash } => {
                let dht = session.get_dht().context("DHT disabled")?;
                let mut stream = dht.get_peers(hash.0, None);
                let first = stream.next().await.context("DHT stopped")?;
                let mut peers = HashSet::from([first]);
                let _ = timeout(Duration::from_millis(250), async {
                    while peers.len() < 64 {
                        let Some(p) = stream.next().await else { break };
                        peers.insert(p);
                    }
                })
                .await;
                json!({"peers":peers})
            }
            Command::Seed {
                url_list,
                version,
                path,
                trackers,
                piece_length,
            } => {
                ensure!(url_list.is_none(), "url_list requires the native engine");
                ensure!(
                    version.unwrap_or(Version::V1) == Version::V1,
                    "v2 requires native engine"
                );
                let path = self.root.join(path).canonicalize()?;
                ensure!(
                    path.starts_with(&self.root) && path != self.root,
                    "seed must be under the download root"
                );
                if let Some(n) = piece_length {
                    ensure!(
                        (16384..=16777216).contains(&n) && n.is_power_of_two(),
                        "invalid piece length"
                    );
                }
                let opts = CreateTorrentOptions {
                    trackers: trackers.unwrap_or_default(),
                    piece_length,
                    ..Default::default()
                };
                let (meta, t) = session
                    .create_and_serve_torrent(&path, opts)
                    .await
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let mut value = summary(&t);
                value["magnet"] = json!(meta.as_magnet().to_string());
                value
            }
            Command::Status { id } => {
                let t = self.torrent(id)?;
                let mut value = summary(&t);
                let files = t.with_metadata(|m| {
                    m.file_infos
                        .iter()
                        .map(|f| {
                            json!({
                                "path": f.relative_filename,
                                "length": f.len,
                                "offset": f.offset_in_torrent
                            })
                        })
                        .collect::<Vec<_>>()
                })?;
                value["files"] = Value::Array(files);
                value["only_files"] = json!(t.only_files());
                value["folder"] = json!(t.output_folder());
                value
            }
            Command::Peers { id } => {
                let live = self.torrent(id)?.live().context("torrent is not active")?;
                serde_json::to_value(live.per_peer_stats_snapshot(Default::default()))?
            }
            Command::Metainfo { id } => {
                return self
                    .torrent(id)?
                    .with_metadata(|m| m.torrent_bytes.to_vec());
            }
            Command::Wait { id } => {
                let t = self.torrent(id)?;
                t.wait_until_completed().await?;
                summary(&t)
            }
            Command::Read {
                id,
                file,
                offset,
                length,
            } => {
                ensure!(length <= 8 * 1024 * 1024, "read exceeds 8 MiB");
                let t = self.torrent(id)?;
                let size = t
                    .with_metadata(|m| m.file_infos.get(file).map(|f| f.len))?
                    .context("invalid file index")?;
                ensure!(offset <= size, "offset past end of file");
                let mut buf = vec![0; length.min((size - offset) as usize)];
                if !buf.is_empty() {
                    t.wait_until_initialized().await?;
                    let mut stream = t.stream(file).await?;
                    stream.seek(SeekFrom::Start(offset)).await?;
                    stream.read_exact(&mut buf).await?;
                }
                return Ok(buf);
            }
            Command::Pause { id } => {
                session.pause(&self.torrent(id)?).await?;
                json!({})
            }
            Command::Resume { id } => {
                session.unpause(&self.torrent(id)?).await?;
                json!({})
            }
            Command::Select { id, files } => {
                let t = self.torrent(id)?;
                ensure!(
                    t.with_metadata(|m| files.iter().all(|&i| i < m.file_infos.len()))?,
                    "invalid file index"
                );
                let was_seeding = t.live().is_some() && t.stats().finished;
                session.update_only_files(&t, &files).await?;
                // A seed may still be disconnecting when the selection expands.
                // Restart its peer sources so an explicit peer cannot be lost in that race.
                if was_seeding && !t.stats().finished {
                    session.pause(&t).await?;
                    session.unpause(&t).await?;
                }
                json!({})
            }
            Command::Remove { id } => {
                session.delete(TorrentIdOrHash::Id(id), false).await?;
                json!({})
            }
            Command::Limits {
                download_bps,
                upload_bps,
            } => {
                let rates = limits(download_bps, upload_bps)?;
                session.ratelimits.set_download_bps(rates.download_bps);
                session.ratelimits.set_upload_bps(rates.upload_bps);
                json!(rates)
            }
        };
        Ok(serde_json::to_vec(&response)?)
    }
}
