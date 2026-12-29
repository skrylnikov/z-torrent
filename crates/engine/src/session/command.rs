use super::{Strategy, Version};
use anyhow::{Result, ensure};
use librqbit_core::hash_id::Id20;
use serde::Deserialize;
use std::{collections::HashSet, net::SocketAddr, num::NonZeroU32, path::PathBuf};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Command {
    InvalidatePiece {
        id: usize,
        index: usize,
    },
    SelectPieces {
        id: usize,
        start: usize,
        end: usize,
        priority: Option<u32>,
    },
    DeselectPieces {
        id: usize,
        start: usize,
        end: usize,
    },
    Critical {
        id: usize,
        start: usize,
        end: usize,
        enabled: Option<bool>,
    },
    Events {
        include_stats: Option<bool>,
        after: Option<u64>,
        limit: Option<usize>,
        wait: Option<bool>,
    },
    AddPeer {
        id: usize,
        addr: SocketAddr,
    },
    RemovePeer {
        id: usize,
        addr: SocketAddr,
    },
    Info,
    List,
    Inspect,
    Add {
        strategy: Option<Strategy>,
        url_list: Option<Vec<String>>,
        magnet: Option<String>,
        peers: Option<Vec<SocketAddr>>,
        only_files: Option<Vec<usize>>,
        overwrite: Option<bool>,
        paused: Option<bool>,
    },
    Resolve {
        magnet: String,
        peers: Option<Vec<SocketAddr>>,
    },
    DhtGet {
        hash: Id20Hex,
        salt: Option<String>,
    },
    DhtSubscribe {
        subscription: u64,
        key: String,
        salt: String,
    },
    DhtUnsubscribe {
        subscription: u64,
    },
    DhtPut {
        #[serde(default)]
        topic: bool,
        key: Option<String>,
        salt: Option<String>,
        seq: Option<u64>,
        sig: Option<String>,
        cas: Option<u64>,
    },
    ResolveUpdate {
        magnet: String,
    },
    DhtSample {
        addr: SocketAddr,
        target: Option<Id20Hex>,
    },
    DhtScrape {
        hash: Id20Hex,
    },
    TrackerScrape {
        announce: String,
        hashes: Vec<Id20Hex>,
    },
    Discover {
        hash: Id20Hex,
    },
    FeedItem {
        id: usize,
        file: usize,
    },
    Seed {
        feed: Option<super::native::api::FeedOptions>,
        url_list: Option<Vec<String>>,
        version: Option<Version>,
        path: PathBuf,
        trackers: Option<Vec<String>>,
        piece_length: Option<u32>,
    },
    Status {
        id: usize,
    },
    Peers {
        id: usize,
    },
    Wait {
        id: usize,
    },
    Metainfo {
        id: usize,
    },
    Read {
        id: usize,
        file: usize,
        offset: u64,
        length: usize,
    },
    Pause {
        id: usize,
    },
    Resume {
        id: usize,
    },
    Remove {
        id: usize,
    },
    Select {
        id: usize,
        files: HashSet<usize>,
    },
    Limits {
        download_bps: Option<NonZeroU32>,
        upload_bps: Option<NonZeroU32>,
    },
}

#[derive(Deserialize)]
#[serde(try_from = "String")]
pub(super) struct Id20Hex(pub(super) Id20);

impl TryFrom<String> for Id20Hex {
    type Error = anyhow::Error;
    fn try_from(value: String) -> Result<Self> {
        ensure!(
            value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit()),
            "expected 40 hex digits"
        );
        Ok(Self(value.parse()?))
    }
}
