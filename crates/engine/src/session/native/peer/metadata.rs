use super::*;
use crate::meta::item;

const META_MAX: usize = 8 << 20;

async fn fetch_layers(
    socket: &mut Stream,
    input: &mut BytesMut,
    tree: &v2::Tree,
) -> Result<v2::Layers> {
    let mut layers = v2::Layers::new();
    for (f, hash) in tree.files.iter().zip(&tree.roots) {
        let Some(hash) = hash else { continue };
        if f.length <= tree.piece || layers.contains_key(hash) {
            continue;
        }
        let count = f.length.div_ceil(tree.piece);
        const BATCH: usize = 8 * 512;
        let mut data = Vec::new();
        for start in (0..count).step_by(BATCH) {
            let end = (start + BATCH).min(count);
            let mut requests = Vec::new();
            let mut pending = Vec::new();
            for index in (start..end).step_by(512) {
                let len = (count - index).clamp(2, 512).next_power_of_two();
                requests.put_u32(49);
                requests.push(21);
                let offset = requests.len();
                requests.extend_from_slice(hash);
                requests.put_u32((tree.piece / BLOCK).ilog2());
                requests.put_u32(index as u32);
                requests.put_u32(len as u32);
                requests.put_u32(0);
                let header: [u8; 48] = requests[offset..].try_into().unwrap();
                pending.push((header, index, len));
            }
            socket.send_in_place(&mut requests).await?;
            data.resize(end * 32, 0);
            while !pending.is_empty() {
                let msg = next(socket, input, 512 << 10, 64 << 10).await?;
                if !matches!(msg.first(), Some(22 | 23)) {
                    continue;
                }
                let slot = pending
                    .iter()
                    .position(|(header, _, _)| msg.get(1..49) == Some(header.as_slice()))
                    .context("unexpected hash response")?;
                let (_, index, len) = pending.swap_remove(slot);
                ensure!(
                    msg[0] == 22 && msg.len() == 49 + len * 32,
                    "invalid or rejected hash response"
                );
                let size = 32 * len.min(count - index);
                data[index * 32..index * 32 + size].copy_from_slice(&msg[49..49 + size]);
            }
        }
        layers.insert(*hash, data);
    }
    Ok(layers)
}

pub(in crate::session::native) async fn metadata_on(
    mut socket: Stream,
    hash: Id20,
    id: Id20,
    expected: Option<Id20>,
    magnet: &Magnet,
) -> Result<Vec<u8>> {
    let upgrade = magnet.as_id32().map(v2::swarm).filter(|h| *h != hash);
    let (_, features) = connect(&mut socket, hash, id, expected, upgrade).await?;
    fetch_metadata(socket, features, magnet, None).await
}

pub(in crate::session::native) async fn fetch_metadata(
    mut socket: Stream,
    features: Features,
    magnet: &Magnet,
    origin: Option<(&Native, SocketAddr)>,
) -> Result<Vec<u8>> {
    ensure!(features.extended, "peer lacks BEP 10");
    let mut input = BytesMut::new();
    let mut out = Vec::new();
    if features.fast {
        out.extend_from_slice(&[0, 0, 0, 1, 15]);
    }
    extension(&mut out, 0, b"d1:md11:ut_metadatai1eee", &[]);
    socket.send_in_place(&mut out).await?;
    let mut info = Vec::new();
    let mut ready = Vec::new();
    let mut remaining = 0;
    loop {
        let msg = next(&mut socket, &mut input, 512 << 10, 64 << 10).await?;
        match &msg[..] {
            [20, 0, dict @ ..] if info.is_empty() => {
                let remote = extension_id(dict, b"ut_metadata").context("missing ut_metadata")?;
                let size = int(dict, b"metadata_size").context("missing metadata size")?;
                ensure!((1..=META_MAX).contains(&size), "invalid metadata size");
                info.resize(size, 0);
                remaining = size.div_ceil(BLOCK);
                ready.resize(remaining, false);
                out.clear();
                for i in 0..remaining {
                    extension(
                        &mut out,
                        remote,
                        format!("d8:msg_typei0e5:piecei{i}ee").as_bytes(),
                        &[],
                    );
                }
                socket.send_in_place(&mut out).await?;
            }
            [20, 1, body @ ..] => {
                let mut body = body;
                let dict = item(&mut body, 0).context("invalid metadata reply")?;
                ensure!(int(dict, b"msg_type") == Some(1), "metadata rejected");
                let i = int(dict, b"piece").context("missing metadata index")?;
                ensure!(
                    i < ready.len() && !ready[i] && body.len() == BLOCK.min(info.len() - i * BLOCK),
                    "invalid metadata block"
                );
                info[i * BLOCK..i * BLOCK + body.len()].copy_from_slice(body);
                ready[i] = true;
                remaining -= 1;
                if remaining == 0 {
                    if let Some(v1) = magnet.as_id20() {
                        ensure!(
                            Sha1::digest(&info)[..] == v1.0 && field(&info, b"pieces").is_some(),
                            "v1 metadata hash mismatch"
                        );
                    }
                    if let Some(v2) = magnet.as_id32() {
                        ensure!(
                            sha2::Sha256::digest(&info)[..] == v2.0
                                && int(&info, b"meta version") == Some(2),
                            "v2 metadata hash mismatch"
                        );
                    }
                    if int(&info, b"meta version") == Some(2) {
                        let tree = v2::Tree::parse(&info)?;
                        // A btih-only handshake stays on v1. Use the verified info
                        // dictionary to reconnect to the same peer for BEP 52 hashes.
                        if magnet.as_id32().is_none()
                            && let Some((client, addr)) = origin
                            && tree.files.iter().any(|file| file.length > tree.piece)
                        {
                            let hash = v2::swarm(Id32::new(sha2::Sha256::digest(&info).into()));
                            drop(socket);
                            let (stream, (_, features)) =
                                client.dial(addr, hash, None, None, None).await?;
                            socket = stream;
                            input.clear();
                            if features.fast {
                                socket.send_in_place(&mut [0, 0, 0, 1, 15]).await?;
                            }
                        }
                        let layers = fetch_layers(&mut socket, &mut input, &tree).await?;
                        return Ok(v2::envelope(&info, &magnet.trackers, &layers));
                    }
                    return Ok(storage::envelope(&info, &magnet.trackers));
                }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    impl network::Socket for tokio::io::DuplexStream {
        fn transport(&self) -> &'static str {
            "test"
        }
    }

    #[tokio::test]
    async fn layer_replies_can_arrive_in_reverse_order() {
        // 512 complete pieces and a one-byte tail require two requests, the last with padding.
        let info = b"d9:file treed1:xd0:d6:lengthi8388609e11:pieces root32:\
                     aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaeee12:meta versioni2e12:piece lengthi16384ee";
        let (io, mut peer) = tokio::io::duplex(32768);
        let mut socket = Stream::plain(Box::new(io));
        let mut input = BytesMut::new();
        let reply = async {
            let mut requests = [0; 2 * 53];
            peer.read_exact(&mut requests).await.unwrap();
            for frame in requests.as_chunks::<53>().0.iter().rev() {
                let len = word(frame, 45) * 32;
                peer.write_u32((49 + len) as u32).await.unwrap();
                peer.write_u8(22).await.unwrap();
                peer.write_all(&frame[5..]).await.unwrap();
                let value = if word(frame, 41) == 0 { 1 } else { 2 };
                peer.write_all(&vec![value; len]).await.unwrap();
            }
        };
        let tree = v2::Tree::parse(info).unwrap();
        let (layers, ()) = timeout(Duration::from_secs(2), async {
            tokio::join!(fetch_layers(&mut socket, &mut input, &tree), reply)
        })
        .await
        .unwrap();
        let layers = layers.unwrap();
        let layer = &layers[&[b'a'; 32]];
        assert_eq!(layer[..512 * 32], [1; 512 * 32]);
        assert_eq!(layer[512 * 32..], [2; 32]);
    }
}
