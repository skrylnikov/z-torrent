//! A closed signaling source lets the TCP/uTP peer loop run without libdatachannel.
use super::*;

pub(super) struct Peers {
    pub id: Id20,
}

impl Peers {
    pub fn new(n: &Native, _: &[Id20], _: &[String], _: Option<Arc<Torrent>>) -> Self {
        Self { id: n.id }
    }

    pub async fn recv(&mut self) -> Option<(Id20, Id20, Box<dyn network::Socket>)> {
        None
    }
}
