use super::{Id20, Result, Stream, ensure};

const HEADER: &[u8] = b"\x13BitTorrent protocol";

pub(super) async fn hello(socket: &mut Stream, hash: Id20, id: Id20, hybrid: bool) -> Result<()> {
    let mut h = [0; 68];
    h[..20].copy_from_slice(HEADER);
    h[25] = 16;
    h[27] = 4;
    if hybrid {
        h[27] |= 16;
    }
    h[28..48].copy_from_slice(&hash.0);
    h[48..].copy_from_slice(&id.0);
    socket.send_in_place(&mut h).await?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(in crate::session::native) struct Features {
    pub(in crate::session::native) extended: bool,
    pub(super) fast: bool,
}

pub(in crate::session::native) async fn handshake(
    socket: &mut Stream,
    id: Id20,
) -> Result<(Id20, Id20, Features)> {
    let mut h = [0; 68];
    socket.read_exact(&mut h).await?;
    ensure!(&h[..20] == HEADER && h[48..] != id.0, "bad handshake");
    Ok((
        Id20::from_bytes(&h[28..48])?,
        Id20::from_bytes(&h[48..])?,
        Features {
            extended: h[25] & 16 != 0,
            fast: h[27] & 4 != 0,
        },
    ))
}

pub(in crate::session::native) async fn connect(
    socket: &mut Stream,
    hash: Id20,
    id: Id20,
    expected: Option<Id20>,
    upgrade: Option<Id20>,
) -> Result<(Id20, Features)> {
    hello(socket, hash, id, upgrade.is_some()).await?;
    let (remote, peer, ext) = handshake(socket, id).await?;
    ensure!(remote == hash || upgrade == Some(remote), "wrong swarm");
    ensure!(expected.is_none_or(|id| id == peer), "wrong peer");
    Ok((remote, ext))
}
