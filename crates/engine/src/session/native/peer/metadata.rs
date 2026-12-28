use super::*;
use crate::meta::item;

const META_MAX: usize = 8 << 20;

async fn fetch_layers(
    socket: &mut Stream,
    input: &mut BytesMut,
    info: &[u8],
) -> Result<v2::Layers> {
    let tree = v2::Tree::parse(info)?;
    let mut layers = v2::Layers::new();
    for (f, hash) in tree.files.iter().zip(&tree.roots) {
        let Some(hash) = hash else { continue };
        if f.length <= tree.piece || layers.contains_key(hash) {
            continue;
        }
        let count = f.length.div_ceil(tree.piece);
        let mut data = Vec::new();
        for index in (0..count).step_by(512) {
            let len = (count - index).clamp(2, 512).next_power_of_two();
            let mut request = Vec::with_capacity(53);
            request.put_u32(49);
            request.push(21);
            request.extend_from_slice(hash);
            request.put_u32((tree.piece / BLOCK).ilog2());
            request.put_u32(index as u32);
            request.put_u32(len as u32);
            request.put_u32(0);
            let expected: [u8; 48] = request[5..].try_into().unwrap();
            socket.send_in_place(&mut request).await?;
            loop {
                let msg = next(socket, input, 512 << 10, 64 << 10).await?;
                if !matches!(msg.first(), Some(22 | 23)) {
                    continue;
                }
                ensure!(
                    msg[0] == 22 && msg.len() == 49 + len * 32 && msg[1..49] == expected,
                    "invalid or rejected hash response"
                );
                data.extend_from_slice(&msg[49..49 + 32 * len.min(count - index)]);
                break;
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
    fetch_metadata(socket, features, magnet).await
}

pub(in crate::session::native) async fn fetch_metadata(
    mut socket: Stream,
    features: Features,
    magnet: &Magnet,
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
                        let layers = fetch_layers(&mut socket, &mut input, &info).await?;
                        return Ok(v2::envelope(&info, &magnet.trackers, &layers));
                    }
                    return Ok(storage::envelope(&info, &magnet.trackers));
                }
            }
            _ => (),
        }
    }
}
