use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use tokio::task::{AbortHandle, JoinSet};
use ztorrent_rust::{AddOptions, Client, Error, ResolvedMagnet, SeedLimits, Torrent};
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Action {
    Add {
        metainfo: Option<String>,
        magnet: Option<String>,
        paused: bool,
        labels: Vec<String>,
        directory: Option<PathBuf>,
    },
    Pause {
        ids: Vec<usize>,
    },
    Resume {
        ids: Vec<usize>,
    },
    Remove {
        ids: Vec<usize>,
        #[serde(default)]
        delete: bool,
    },
    Move {
        ids: Vec<usize>,
        direction: String,
    },
    Set {
        ids: Vec<usize>,
        labels: Option<Vec<String>>,
        ratio: Option<f64>,
        ratio_mode: Option<u8>,
        idle: Option<u32>,
        idle_mode: Option<u8>,
    },
}

struct Pending {
    id: usize,
    hash: String,
    name: String,
    folder: PathBuf,
    paused: bool,
    labels: Vec<String>,
    rank: i64,
    limits: SeedLimits,
    error: Option<String>,
    task: AbortHandle,
}
impl Pending {
    fn row(&self) -> Value {
        json!({"id":self.id,"hash":self.hash,"name":self.name,"folder":self.folder,
            "size":0,"done":0,"files":0,"paused":self.paused,"finished":false,
            "sent":0,"received":0,"down":0,"up":0,"labels":self.labels,"error":self.error,
            "rank":self.rank,"limits":self.limits,"seeded":0,"pending":true})
    }
}

#[derive(Default)]
pub(crate) struct Queue {
    pending: BTreeMap<usize, Pending>,
    pub(super) tasks: JoinSet<(usize, Result<ResolvedMagnet, Error>)>,
}

impl Queue {
    pub(super) async fn finish(&mut self, id: usize, resolved: Result<ResolvedMagnet, Error>) {
        let Some(mut pending) = self.pending.remove(&id) else {
            return;
        };
        let result = match resolved {
            Ok(m) => {
                m.register(
                    pending.paused,
                    pending.labels.clone(),
                    pending.limits,
                    pending.rank,
                )
                .await
            }
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            pending.error = Some(e.to_string());
            pending.paused = true;
            self.pending.insert(id, pending);
        }
    }

    pub(crate) fn rows(&self, client: &Client) -> Vec<Value> {
        let mut rows: Vec<_> = client
            .torrents()
            .iter()
            .filter_map(|t| row(t).ok())
            .chain(self.pending.values().map(Pending::row))
            .collect();
        rows.sort_by_key(|r| (r["rank"].as_i64(), r["id"].as_u64()));
        for (i, r) in rows.iter_mut().enumerate() {
            r["position"] = json!(i)
        }
        rows
    }
}

fn setting<T: Copy>(
    current: Option<T>,
    mode: Option<u8>,
    value: Option<T>,
) -> Result<Option<T>, Error> {
    match mode {
        Some(0 | 2) => Ok(None),
        Some(1) => value
            .or(current)
            .map(Some)
            .ok_or_else(|| Error::msg("missing seed limit")),
        None => Ok(value.or(current)),
        _ => Err(Error::msg("invalid seed mode")),
    }
}

pub(crate) fn row(torrent: &Torrent) -> Result<Value, Error> {
    let s = torrent.status()?;
    let (limits, seeded, rank, queued) = torrent.transfer_policy()?;
    Ok(json!({
        "hash":torrent.info_hash()?, "name":s.name,"folder":torrent.download_directory()?.to_string_lossy(),
        "id":torrent.session_id(),"files":torrent.file_count()?,"labels":torrent.labels()?,
        "size":s.total_bytes,"done":s.progress_bytes,"up":s.upload_bps,
        "down":s.download_bps,"received":s.lifetime[0],"sent":s.lifetime[1],
        "limits":limits,"seeded":seeded,"rank":rank,"queued":queued,"paused":s.paused,"finished":s.finished,"error":s.error
    }))
}

pub(super) async fn execute(
    client: &Client,
    queue: &mut Queue,
    action: Action,
    allow_delete: bool,
) -> Result<Value, Error> {
    let jobs = client.torrents();
    let ids = match action {
        Action::Add {
            metainfo,
            magnet,
            paused,
            labels,
            directory,
        } => {
            let base = client.download_directory();
            let subfolder = match directory {
                None => None,
                Some(path) if path == base => None,
                Some(path) if path.parent() == Some(base.as_path()) => {
                    let name = path
                        .file_name()
                        .and_then(|v| v.to_str())
                        .filter(|s| {
                            s.len() <= 150
                                && !s.starts_with('.')
                                && !s.chars().any(char::is_control)
                        })
                        .ok_or_else(|| Error::msg("invalid category folder"))?;
                    Some(name.to_owned())
                }
                _ => {
                    return Err(Error::msg(
                        "expected the download directory or a direct category folder",
                    ));
                }
            };
            let options = AddOptions {
                paused,
                ..Default::default()
            };
            let torrent = match (metainfo, magnet) {
                (Some(data), None) => {
                    let bytes = STANDARD.decode(data)?;
                    client
                        .add_labeled(bytes.as_slice(), options, labels, subfolder)
                        .await?
                }
                (None, Some(uri)) if uri.starts_with("magnet:?") => {
                    let folder = base.join(subfolder.as_deref().unwrap_or(""));
                    let lookup = client.prepare_magnet(uri, subfolder)?;
                    if let Some(existing) = queue
                        .rows(client)
                        .into_iter()
                        .find(|t| t["hash"] == lookup.info_hash())
                    {
                        return Ok(json!({"torrent":existing,"duplicate":true}));
                    }
                    if queue.pending.len() >= 64 {
                        return Err(Error::msg("too many pending magnets"));
                    }
                    let id = lookup.session_id();
                    let name = lookup.name().to_owned();
                    let hash = lookup.info_hash().to_owned();
                    let task = queue.tasks.spawn(async move {
                        let result = tokio::time::timeout(
                            std::time::Duration::from_secs(120),
                            lookup.resolve(),
                        )
                        .await
                        .unwrap_or_else(|_| Err(Error::msg("metadata timeout")));
                        (id, result)
                    });
                    let pending = Pending {
                        id,
                        hash,
                        name,
                        folder,
                        paused,
                        labels,
                        task,
                        error: None,
                        rank: 0,
                        limits: SeedLimits::default(),
                    };
                    let reply = json!({"torrent":pending.row(),"duplicate":false});
                    queue.pending.insert(id, pending);
                    return Ok(reply);
                }
                _ => return Err(Error::msg("expected metainfo or a magnet URI")),
            };
            let duplicate = jobs.iter().any(|t| t.session_id() == torrent.session_id());
            return Ok(json!({"torrent":row(&torrent)?,"duplicate":duplicate}));
        }
        Action::Pause { ref ids }
        | Action::Resume { ref ids }
        | Action::Remove { ref ids, .. }
        | Action::Set { ref ids, .. }
        | Action::Move { ref ids, .. } => ids,
    };
    if ids.is_empty() || ids.len() > 1024 {
        return Err(Error::msg("expected 1 to 1024 torrent IDs"));
    }
    if matches!(action, Action::Remove { delete: true, .. }) && !allow_delete {
        return Err(Error::msg("file deletion disabled"));
    }
    let jobs: BTreeMap<_, _> = jobs.into_iter().map(|t| (t.session_id(), t)).collect();
    if ids
        .iter()
        .any(|id| !jobs.contains_key(id) && !queue.pending.contains_key(id))
    {
        return Err(Error::msg("unknown torrent"));
    }
    if let Action::Move { direction, .. } = &action {
        let mut order: Vec<_> = queue
            .rows(client)
            .iter()
            .map(|t| t["id"].as_u64().unwrap() as usize)
            .collect();
        match direction.as_str() {
            "top" => order.sort_by_key(|id| !ids.contains(id)),
            "bottom" => order.sort_by_key(|id| ids.contains(id)),
            "up" | "down" => {
                let down = direction == "down";
                if down {
                    order.reverse()
                }
                for i in 1..order.len() {
                    if ids.contains(&order[i]) && !ids.contains(&order[i - 1]) {
                        order.swap(i, i - 1)
                    }
                }
                if down {
                    order.reverse()
                }
            }
            _ => return Err(Error::msg("invalid queue direction")),
        }
        let count = order.len() as i64;
        for (pos, id) in order.into_iter().enumerate() {
            let rank = pos as i64 - count;
            if let Some(t) = jobs.get(&id) {
                let (limits, _, old, _) = t.transfer_policy()?;
                if old != rank {
                    t.set_transfer_policy(limits, rank).await?;
                }
            } else if let Some(p) = queue.pending.get_mut(&id) {
                p.rank = rank
            }
        }
        return Ok(json!({}));
    }
    for id in ids {
        if let Action::Set {
            labels,
            ratio,
            ratio_mode,
            idle,
            idle_mode,
            ..
        } = &action
        {
            let current = if let Some(t) = jobs.get(id) {
                t.transfer_policy()?.0
            } else {
                queue.pending[id].limits
            };
            let limits = SeedLimits {
                ratio: setting(current.ratio, *ratio_mode, *ratio)?,
                idle: setting(current.idle, *idle_mode, *idle)?,
            };
            limits.validate()?;
            if let Some(p) = queue.pending.get_mut(id) {
                p.limits = limits;
                if let Some(labels) = labels {
                    p.labels.clone_from(labels)
                }
            } else {
                let t = &jobs[id];
                if let Some(labels) = labels {
                    t.set_labels(labels.clone()).await?
                }
                if limits != current {
                    t.set_transfer_policy(limits, t.transfer_policy()?.2)
                        .await?
                }
            }
        } else if let Some(p) = queue.pending.get_mut(id) {
            match action {
                Action::Remove { .. } => {
                    p.task.abort();
                    queue.pending.remove(id);
                }
                Action::Pause { .. } => p.paused = true,
                Action::Resume { .. } if p.error.is_none() => p.paused = false,
                _ => return Err(Error::msg("remove and re-add the failed magnet")),
            }
        } else {
            let t = &jobs[id];
            match action {
                Action::Pause { .. } => t.pause().await?,
                Action::Resume { .. } => {
                    if t.status()?.paused && !t.transfer_policy()?.3 {
                        t.resume().await?
                    }
                }
                Action::Remove { delete: true, .. } => t.remove_with_files().await?,
                Action::Remove { delete: false, .. } => t.remove().await?,
                _ => unreachable!(),
            }
        }
    }
    Ok(json!({}))
}
