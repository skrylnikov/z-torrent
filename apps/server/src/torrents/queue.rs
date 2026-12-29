use serde::Serialize;
use ztorrent_extension_manager::manager::Slot;
use ztorrent_rust::Client;

#[derive(Serialize)]
struct Row {
    known: usize,
    id: String,
    name: String,
    size: usize,
    done: usize,
    down: u64,
    up: u64,
    peers: usize,
    seeds: usize,
    uploaded: u64,
    lifetime: [u64; 2],
    paused: bool,
    queued: bool,
    finished: bool,
    error: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Queue {
    subscriptions: Vec<ztorrent_rust::Subscription>,
    sidebar: Option<Vec<Slot>>,
    statistics: ([u64; 2], Vec<[u64; 2]>),
    rows: Vec<Row>,
    nodes: Option<usize>,
    port: u16,
}

pub(crate) fn snapshot(client: &Client, sidebar: Option<Vec<Slot>>) -> Queue {
    let rows = client
        .queue_snapshot()
        .map(|entry| {
            let id = entry.info_hash();
            let s = entry.status;
            Row {
                known: entry.candidates,
                id,
                name: s.name,
                size: s.total_bytes,
                done: s.progress_bytes,
                down: s.download_bps,
                up: s.upload_bps,
                peers: s.peers,
                seeds: s.seeds,
                uploaded: s.uploaded_bytes,
                lifetime: s.lifetime,
                paused: s.paused,
                queued: s.queued,
                finished: s.finished,
                error: s.error,
            }
        })
        .collect();
    Queue {
        subscriptions: client.subscriptions(),
        sidebar,
        statistics: client.statistics(),
        rows,
        nodes: client.dht_nodes(),
        port: client.local_addr().port(),
    }
}
