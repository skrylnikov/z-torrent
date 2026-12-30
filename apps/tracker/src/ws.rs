use crate::{App, registry::*};
use axum::{
    extract::{
        ConnectInfo, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr},
    sync::{Arc, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, time::timeout};

const LIMIT: usize = 100_000;
pub async fn upgrade(
    ws: WebSocketUpgrade,
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let ip = app.ip(addr, &headers);
    let dedicated = uri.path() == "/v1/session";
    let Ok(slot) = app.connections.try_acquire_owned() else {
        return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let response =
        ws.max_frame_size(65536)
            .max_message_size(65536)
            .on_upgrade(move |socket| async move {
                let _slot = slot;
                serve(socket, app.reg, ip, dedicated).await;
            });
    ([("x-ztorrent-session", "1")], response).into_response()
}

fn id(value: &Value) -> Result<Id> {
    let s = value.as_str().ok_or("missing id")?;
    let mut chars = s.chars();
    let mut bytes = [0; 20];
    for b in &mut bytes {
        *b = u8::try_from(chars.next().ok_or("short id")?).map_err(|_| "invalid id")?;
    }
    if chars.next().is_some() {
        return Err("long id");
    }
    Ok(bytes)
}

struct Client {
    reg: Arc<Registry>,
    ip: IpAddr,
    owner: Arc<Session>,
    peer_id: Option<Id>,
    joined: HashSet<Id>,
    dedicated: bool,
}

impl Client {
    fn peer(&self, seed: bool, partial: bool) -> Peer {
        Peer {
            id: self.peer_id.unwrap(),
            addr: SocketAddr::new(self.ip, self.owner.port),
            session: Some(self.owner.clone()),
            seed,
            partial,
            seen: Instant::now(),
        }
    }
    fn batch(&mut self, frame: &[u8]) -> Result<Value> {
        let (&op, raw) = frame.split_first().ok_or("empty frame")?;
        if !self.owner.batch
            || !matches!(op, 1 | 2)
            || raw.is_empty()
            || raw.len() > 2048 * 20
            || !raw.len().is_multiple_of(20)
        {
            return Err("invalid batch");
        }
        let peer = self.peer(true, false);
        let hashes = raw.as_chunks::<20>().0;
        let mut ack = json!({"action":"ack","op":op,"count":hashes.len()});
        let mut failed = Vec::new();
        for (index, &hash) in hashes.iter().enumerate() {
            if op == 1 {
                // A full swarm must not disconnect the rest of the library.
                if (self.joined.len() >= LIMIT && !self.joined.contains(&hash))
                    || self
                        .reg
                        .announce(hash, peer.clone(), "started", 0, Transport::Ws)
                        .is_err()
                {
                    failed.push(index);
                } else {
                    self.joined.insert(hash);
                }
            } else if self.joined.remove(&hash) {
                self.reg.remove(hash, &self.owner);
            }
        }
        if !failed.is_empty() {
            ack["failed"] = json!(failed);
        }
        Ok(ack)
    }

    fn receive(&mut self, frame: Message) -> Result<Option<Value>> {
        match frame {
            Message::Binary(b) if self.owner.batch => self.batch(&b).map(Some),
            Message::Ping(b) if self.owner.batch && b.len() == 4 => {
                let load = u32::from_be_bytes(b[..].try_into().unwrap());
                self.owner.connections.store(load.min(1_000_000), Relaxed);
                Ok(None)
            }
            Message::Ping(_) | Message::Pong(_) => Ok(None),
            Message::Close(_) => Err("closed"),
            data => {
                let input: Value =
                    serde_json::from_slice(&data.into_data()).map_err(|_| "invalid json")?;
                match self.handle(&input) {
                    Err(err) => Ok(Some(
                        json!({"action":"announce","info_hash":input["info_hash"],"failure reason":err}),
                    )),
                    result => result,
                }
            }
        }
    }

    fn handle(&mut self, msg: &Value) -> Result<Option<Value>> {
        let action = msg["action"].as_str().ok_or("missing action")?;
        if action == "scrape" && !self.dedicated {
            let input = &msg["info_hash"];
            let hashes = input
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(input));
            if hashes.is_empty() || hashes.len() > MAX_QUERY {
                return Err("invalid scrape size");
            }
            let mut files = json!({});
            for hash in hashes {
                let key = id(hash)?;
                files[binary(key)] = json!(self.reg.stats(key));
            }
            return Ok(Some(
                json!({"action":"scrape","files":files,"flags":{"min_request_interval":120}}),
            ));
        }
        let peer = id(&msg["peer_id"])?;
        if self.peer_id.is_some_and(|p| p != peer) {
            return Err("peer id changed");
        }
        if action == "hello" && self.peer_id.is_none() && msg["version"] == 1 {
            let session = Arc::get_mut(&mut self.owner).ok_or("already registered")?;
            session.port = msg["port"]
                .as_u64()
                .and_then(|v| u16::try_from(v).ok())
                .filter(|p| *p > 0)
                .ok_or("invalid port")?;
            session.tcp = msg["tcp"] != false;
            session.utp = msg["utp"] == true;
            session.streaming = msg["streaming"] == true;
            session.capacity = msg["upload_bps"].as_u64().unwrap_or(0).min(1_000_000_000) as u32;
            *session.connections.get_mut() =
                msg["connections"].as_u64().unwrap_or(0).min(1_000_000) as u32;
            session.batch = true;
            self.peer_id = Some(peer);
            return Ok(Some(
                json!({"action":"ready","version":1,"batch":2048,"heartbeat":30}),
            ));
        }
        if action != "announce" || (self.dedicated && !self.owner.batch) {
            return Err("invalid action");
        }
        let hash = id(&msg["info_hash"])?;
        self.peer_id = Some(peer);
        if msg.get("answer").is_some() || msg.get("candidate").is_some() {
            if !self.joined.contains(&hash) {
                return Ok(None);
            }
            let to = id(&msg["to_peer_id"])?;
            let field = if msg.get("answer").is_some() {
                "answer"
            } else {
                "candidate"
            };
            if !msg[field].is_object() || !msg["offer_id"].is_string() {
                return Err("invalid relay");
            }
            let relay = json!({"action":"announce","peer_id":binary(peer),"info_hash":binary(hash),"offer_id":msg["offer_id"],(field):msg[field]});
            if self.reg.relay(hash, &self.owner, to, relay).is_err() {
                self.reg.dropped.fetch_add(1, Relaxed);
            }
            return Ok(None);
        }
        if self.owner.batch {
            return Err("use binary registration");
        }
        let event = msg["event"].as_str().unwrap_or("");
        if self.joined.len() >= LIMIT && !self.joined.contains(&hash) {
            return Err("session full");
        }
        let offers = msg["offers"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if offers.len() > 100
            || offers
                .iter()
                .any(|o| !o["offer_id"].is_string() || !o["offer"].is_object())
        {
            return Err("invalid offers");
        }
        let p = self.peer(msg["left"] == 0 || event == "completed", event == "paused");
        let (stats, peers) = self
            .reg
            .announce(hash, p, event, offers.len(), Transport::Ws)?;
        if event == "stopped" {
            self.joined.remove(&hash);
        } else {
            self.joined.insert(hash);
        }
        for (offer, p) in offers.iter().zip(peers) {
            let relay = json!({"action":"announce","peer_id":binary(peer),"info_hash":binary(hash),"offer_id":offer["offer_id"],"offer":offer["offer"]});
            if p.session.unwrap().tx.try_send(relay).is_err() {
                self.reg.dropped.fetch_add(1, Relaxed);
            }
        }
        Ok(Some(
            json!({"action":"announce","info_hash":binary(hash),"complete":stats.complete,"incomplete":stats.incomplete,"interval":120}),
        ))
    }
}

async fn serve(mut socket: WebSocket, reg: Arc<Registry>, ip: IpAddr, dedicated: bool) {
    let (tx, mut outbound) = mpsc::channel(64);
    let mut client = Client {
        reg,
        ip,
        owner: Arc::new(Session {
            tx,
            opened: Instant::now(),
            batch: false,
            port: 0,
            capacity: 0,
            connections: 0.into(),
            streaming: false,
            tcp: false,
            utp: false,
        }),
        peer_id: None,
        joined: HashSet::new(),
        dedicated,
    };
    let mut last = Instant::now();
    loop {
        let idle = if client.owner.batch || client.peer_id.is_none() {
            90
        } else {
            300
        };
        let msg = tokio::select! {
            _ = tokio::time::sleep_until((last + Duration::from_secs(idle)).into()) => break,
            Some(msg) = outbound.recv() => msg,
            frame = socket.recv() => {
                last = Instant::now();
                let Some(Ok(frame)) = frame else { break };
                match client.receive(frame) {
                    Ok(Some(msg)) => msg,
                    Ok(None) => continue,
                    Err(_) => break,
                }
            }
        };
        if !matches!(
            timeout(
                Duration::from_secs(10),
                socket.send(Message::Text(msg.to_string().into()))
            )
            .await,
            Ok(Ok(()))
        ) {
            break;
        }
    }
    drop(outbound);
    for (i, hash) in client.joined.drain().enumerate() {
        client.reg.remove(hash, &client.owner);
        if i % 1024 == 1023 {
            tokio::task::yield_now().await;
        }
    }
}
