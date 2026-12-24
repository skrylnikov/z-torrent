use crate::{io, meta::Meta};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};

struct Handle(u64);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { io::zt_io_close(self.0) }
    }
}

// WebTorrent maps one binary octet to each Unicode code point.
pub(crate) fn binary(raw: &[u8]) -> String {
    raw.iter().map(|&b| char::from(b)).collect()
}

fn local(h: u64, buf: &mut [u8]) -> Option<&str> {
    let n = unsafe { io::zt_io_local(h, buf.as_mut_ptr(), buf.len()) };
    std::str::from_utf8(buf.get(..usize::try_from(n).ok()?)?).ok()
}

fn send(ws: u64, msg: Value) -> Option<()> {
    let bytes = serde_json::to_vec(&msg).ok()?;
    (unsafe { io::zt_io_ws_send(ws, bytes.as_ptr(), bytes.len()) } == 0).then_some(())
}

pub fn join(url: &[u8], meta: &Meta, id: &[u8], seed: bool, initiate: bool) -> Option<u64> {
    let ws = Handle(unsafe { io::zt_io_ws(url.as_ptr(), url.len()) });
    if ws.0 == 0 {
        return None;
    }
    let pc = Handle(unsafe { io::zt_io_rtc(initiate.into()) });
    if pc.0 == 0 {
        return None;
    }
    let mut buffer = vec![0; 65536];
    let hash = binary(&meta.swarm);
    let peer = binary(id);
    let mut offer_id = String::new();
    let mut offers = vec![];
    if initiate {
        let sdp = local(pc.0, &mut buffer)?;
        offer_id = binary(&Sha1::digest(sdp));
        offers.push(json!({"offer_id":offer_id,"offer":{"type":"offer","sdp":sdp}}));
    }
    send(
        ws.0,
        json!({"action":"announce","event":"started","info_hash":hash,
        "peer_id":peer,"left":if seed{0}else{meta.size},"uploaded":0,"downloaded":0,
        "numwant":offers.len(),"offers":offers}),
    )?;
    for _ in 0..16 {
        let n = unsafe { io::zt_io_ws_read(ws.0, buffer.as_mut_ptr(), buffer.len()) };
        let msg: Value = serde_json::from_slice(buffer.get(..usize::try_from(n).ok()?)?).ok()?;
        let kind = if initiate { "answer" } else { "offer" };
        if msg["info_hash"] != hash
            || msg[kind]["type"] != kind
            || (initiate && msg["offer_id"] != offer_id)
        {
            continue;
        }
        let sdp = msg[kind]["sdp"].as_str()?;
        if unsafe { io::zt_io_remote(pc.0, sdp.as_ptr(), sdp.len(), (!initiate).into()) } != 0 {
            return None;
        }
        if !initiate {
            let answer = local(pc.0, &mut buffer)?;
            send(
                ws.0,
                json!({"action":"announce","info_hash":hash,"peer_id":peer,
                "to_peer_id":msg["peer_id"].as_str()?,"offer_id":msg["offer_id"].as_str()?,
                "answer":{"type":"answer","sdp":answer}}),
            )?;
        }
        let h = pc.0;
        std::mem::forget(pc);
        return Some(h);
    }
    None
}
