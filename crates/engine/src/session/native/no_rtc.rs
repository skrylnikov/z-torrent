//! A closed signaling source lets the TCP/uTP peer loop run without WebRTC.
use super::*;

pub(super) struct Peers {
    pub id: Id20,
    pub notices: Option<tokio::sync::mpsc::Receiver<network::Notice>>,
}

impl Peers {
    pub fn new(n: &Native, _: &[Id20], _: &[String], _: Option<Arc<Torrent>>) -> Self {
        Self {
            id: n.id,
            notices: None,
        }
    }

    pub async fn recv(&mut self) -> Option<(Id20, Id20, Box<dyn network::Socket>)> {
        None
    }
}
