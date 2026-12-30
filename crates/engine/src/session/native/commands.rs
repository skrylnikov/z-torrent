use super::*;

impl Native {
    pub(super) async fn dht_sample(
        &self,
        addr: SocketAddr,
        target: Option<[u8; 20]>,
    ) -> Result<Option<z_torrent_dht::DhtSample>> {
        self.ensure_open()?;
        let node = self
            .dht
            .iter()
            .find(|node| node.supports(addr))
            .context("no DHT socket for this address")?;
        node.sample_infohashes(addr, target.unwrap_or_else(rand::random))
            .await
    }

    pub async fn execute(self: &Arc<Self>, cmd: Command, data: &[u8]) -> Result<Vec<u8>> {
        let value = match cmd {
            Command::Events {
                after,
                limit,
                wait,
                include_stats,
            } => {
                let mut page = self
                    .events
                    .read(
                        after.unwrap_or(0),
                        limit.unwrap_or(64),
                        wait.unwrap_or(false),
                    )
                    .await?;
                if include_stats.unwrap_or(false) {
                    page["torrents"] =
                        Value::Array(self.torrents.lock().values().map(|t| t.stats()).collect());
                }
                page
            }
            Command::AddPeer { id, addr } | Command::RemovePeer { id, addr } => {
                let _guard = self.mutation().await?;
                let t = self.torrent(id)?;
                let add = matches!(cmd, Command::AddPeer { .. });
                ensure!(
                    !add || !t.store.layout.private,
                    "private torrents only accept tracker peers"
                );
                ensure!(
                    self.eligible(addr),
                    "invalid IP peer or disabled IP transport"
                );
                let mut addresses = t.addresses.borrow().clone();
                let changed = if add {
                    ensure!(
                        addresses.manual.len() < 1024 || addresses.manual.contains(&addr),
                        "manual peer limit"
                    );
                    addresses.blocked.remove(&addr);
                    if addresses.manual.contains(&addr) {
                        false
                    } else {
                        addresses.manual.push(addr);
                        true
                    }
                } else {
                    ensure!(
                        addresses.blocked.len() < 1024 || addresses.blocked.contains(&addr),
                        "suppressed peer limit"
                    );
                    addresses.manual.retain(|a| *a != addr);
                    addresses.blocked.insert(addr)
                };
                if changed {
                    if self.state.is_some() {
                        let opts = self.options_with_peers(&t, &addresses.manual)?;
                        self.persist(&t, false, &opts)?;
                    }
                    self.events.push(
                        id,
                        if add { "peer_added" } else { "peer_removed" },
                        json!({"addr":addr}),
                    );
                    t.addresses.send_replace(addresses);
                }
                json!({"changed":changed})
            }
            Command::Info => {
                let dht=self.dht.first().map(|d|{
                    let sockets:Vec<_>=self.dht.iter().map(|node|json!({"addr":node.listen_addr(),"stats":node.stats()})).collect();
                    json!({"addr":d.listen_addr(),"stats":sockets[0]["stats"],"read_only":d.read_only(),"sockets":sockets})
                });
                let info = json!({"engine":"native","peer_limit":self.peer_limit,"session_peer_limit":self.session_peer_limit,
                    "peer_slots_used":self.session_peer_limit-self.peer_slots.available_permits(),"event_stats":true,"storage":self.backend.info(),"read_ahead_bytes":self.read_ahead,"playback_bps":self.playback_bps,"rebuffer_ms":self.rebuffer_ms,"fast_resume":self.fast_resume,"memory":self.memory.stats(),"tcp_encryption":self.encryption,"upload_slots":self.upload_slots,"super_seed":self.super_seed,"webrtc":self.webrtc_backend().is_some(),"webrtc_backend":self.webrtc_backend(),"ut_pex":self.pex,
                    "web_seeds":self.web.is_some(),"http_base":self.http.as_ref().map(|h|&h.base),"listen":self.listen,"announce_port":self.announce,"nat_pmp":self.mapping.as_ref().map(|m|m.status()),"dht":dht,
                    "limits":{"download_bps":self.down.rate(),"upload_bps":self.up.rate()}});
                #[cfg(feature = "webrtc")]
                let info = {
                    let mut info = info;
                    if let Some(stats) = self.rtc.as_ref().and_then(rtc::Settings::window_stats) {
                        info["rtc_window"] = stats;
                    }
                    info
                };
                info
            }
            Command::List => Value::Array(
                self.torrents
                    .lock()
                    .values()
                    .map(|t| t.summary(false))
                    .collect(),
            ),
            Command::Inspect => Layout::parse(data, &self.root)?.inspect(),
            Command::DhtGet { hash, salt } => {
                let salt = hex::decode(salt.unwrap_or_default())?;
                self.dht_node()?
                    .get_item(hash.0.0, &salt)
                    .await?
                    .map(update::as_json)
                    .unwrap_or(Value::Null)
            }
            Command::DhtSubscribe {
                subscription,
                key,
                salt,
            } => {
                self.watch_item(subscription, &key, &salt)?;
                Value::Null
            }
            Command::DhtUnsubscribe { subscription } => {
                self.item_watches.lock().remove(&subscription);
                Value::Null
            }
            Command::DhtPut {
                topic,
                key,
                salt,
                seq,
                sig,
                cas,
            } => {
                let item = update::from_payload(data, key, salt, seq, sig)?;
                let stored = self.publish(&item, cas, topic).await?;
                json!({"hash":hex::encode(item.target()),"stored":stored})
            }
            Command::ResolveUpdate { magnet } => json!(self.resolve_update(&magnet).await?),
            Command::DhtSample { addr, target } => {
                json!(self.dht_sample(addr, target.map(|v| v.0.0)).await?)
            }
            Command::DhtScrape { hash } => json!(self.dht_scrape(hash.0).await?),
            Command::TrackerScrape { announce, hashes } => {
                let hashes: Vec<_> = hashes.into_iter().map(|h| h.0).collect();
                json!(self.tracker_scrape(&announce, &hashes).await?)
            }
            Command::Discover { hash } => {
                self.check_public_hash(hash.0)?;
                self.dht_node()?;
                let mut stream = self.dht_peers(hash.0, None);
                let mut peers = HashSet::from([stream.next().await.context("DHT stopped")?]);
                let _ = timeout(Duration::from_millis(250 * self.dht.len() as u64), async {
                    while peers.len() < 64 {
                        let Some(p) = stream.next().await else { break };
                        peers.insert(p);
                    }
                })
                .await;
                json!({"peers":peers})
            }
            Command::Resolve { magnet, peers } => {
                return Ok(self.resolve(&magnet, &peers.unwrap_or_default()).await?.0);
            }
            Command::Add { .. } | Command::Seed { .. } => {
                let seed = matches!(cmd, Command::Seed { .. });
                let t = self.register(cmd, data, Vec::new(), None).await?;
                let mut result = t.summary(false);
                if seed {
                    result["magnet"] = json!(t.store.layout.magnet()?);
                }
                result
            }
            Command::FeedItem { id, file } => return self.torrent(id)?.feed_item(file).await,
            Command::Metainfo { id } => return Ok(self.torrent(id)?.raw.clone()),
            Command::Status { id } => {
                let t = self.torrent(id)?;
                let mut value = t.summary(true);
                value["magnet"] = json!(t.store.layout.magnet()?);
                value["private"] = json!(t.store.layout.private);
                if let Some(server) = &self.http {
                    server.urls(&t.store.layout, &mut value);
                }
                value
            }
            Command::Peers { id } => self.torrent(id)?.peer_stats(),
            Command::Read {
                id,
                file,
                offset,
                length,
            } => return self.torrent(id)?.read(file, offset, length).await,
            Command::Wait { id } => {
                let t = self.torrent(id)?;
                t.wait(&t.changed, Progress::finished).await?;
                t.summary(false)
            }
            Command::Limits {
                download_bps,
                upload_bps,
            } => self.limits(download_bps, upload_bps)?,
            Command::Remove { id } => {
                self.unregister(id, false).await?;
                json!({})
            }
            Command::Pause { id } | Command::Resume { id } => {
                let _guard = self.mutation().await?;
                let t = self.torrent(id)?;
                let resume = matches!(cmd, Command::Resume { .. });
                if resume {
                    ensure!(t.progress.lock().active.is_none(), "already running");
                }
                // Cancellation, worker startup and events cannot be rolled back.
                if self.state.is_some() {
                    let mut opts = self.options(&t)?;
                    opts.paused = !resume;
                    self.persist(&t, false, &opts)?;
                }
                {
                    let mut p = t.progress.lock();
                    p.policy.queued = false;
                    if t.store.read_only {
                        p.policy.running(resume);
                    }
                    if resume {
                        p.error = None;
                        if t.store.read_only || self.download_slots.load(Ordering::Relaxed) == 0 {
                            p.active = Some(t.removed.child_token());
                        } else {
                            p.policy.queued = true;
                        }
                    } else if let Some(token) = p.active.take() {
                        token.cancel();
                    }
                }
                t.notify_state_change();
                self.events
                    .push(id, if resume { "resumed" } else { "paused" }, json!({}));
                if resume {
                    self.launch(&t);
                }
                self.schedule(false)?;
                json!({})
            }
            Command::Critical {
                id,
                start,
                end,
                enabled,
            } => {
                let _guard = self.mutation().await?;
                let t = self.torrent(id)?;
                ensure!(
                    start <= end && end < t.store.layout.count(),
                    "invalid piece range"
                );
                {
                    let mut p = t.progress.lock();
                    selection::replace(
                        &mut p.picker.critical,
                        selection::Span {
                            start,
                            end,
                            priority: enabled.unwrap_or(true).then_some(1),
                        },
                    )?;
                    p.picker.critical.retain(|s| s.priority.is_some());
                }
                t.work.notify_waiters();
                json!({})
            }
            Command::InvalidatePiece { id, index } => {
                let _guard = self.mutation().await?;
                let changed = self.torrent(id)?.invalidate_piece(index)?;
                json!({"changed":changed})
            }
            Command::Select { id, .. }
            | Command::SelectPieces { id, .. }
            | Command::DeselectPieces { id, .. } => {
                let _guard = self.mutation().await?;
                let t = self.torrent(id)?;
                let layout = &t.store.layout;
                let mut opts = self.options(&t)?;
                let reset_critical = matches!(cmd, Command::Select { .. });
                match cmd {
                    Command::Select { files, .. } => {
                        ensure!(
                            files.iter().all(|&i| i < layout.files.len()),
                            "invalid file index"
                        );
                        opts.selected = Some(files);
                        opts.spans.clear();
                    }
                    Command::SelectPieces { start, end, .. }
                    | Command::DeselectPieces { start, end, .. } => {
                        ensure!(start <= end && end < layout.count(), "invalid piece range");
                        let priority = match cmd {
                            Command::SelectPieces { priority, .. } => Some(priority.unwrap_or(0)),
                            _ => None,
                        };
                        selection::replace(
                            &mut opts.spans,
                            selection::Span {
                                start,
                                end,
                                priority,
                            },
                        )?;
                    }
                    _ => unreachable!(),
                }
                self.persist(&t, false, &opts)?;
                {
                    let mut p = t.progress.lock();
                    let before = p.finished();
                    if reset_critical {
                        p.picker.critical.clear();
                    }
                    p.spans = opts.spans;
                    p.picker.ahead.clear();
                    p.select(layout, opts.selected)?;
                    self.events
                        .push(id, "selection_changed", json!({"finished":p.finished()}));
                    if !before && p.finished() {
                        self.events.push(
                            id,
                            "done",
                            json!({"progress_bytes":p.bytes,"remaining_bytes":0}),
                        );
                    }
                }
                t.notify_state_change();
                t.work.notify_waiters();
                json!({})
            }
        };
        Ok(serde_json::to_vec(&value)?)
    }
}
