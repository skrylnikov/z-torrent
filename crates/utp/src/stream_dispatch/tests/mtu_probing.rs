// Modified by Z-Torrent from librqbit-utp 0.7.0.
use std::time::Duration;

use tokio::io::AsyncWriteExt;

use crate::{
    SocketOpts,
    constants::{IPV4_HEADER, UDP_HEADER, UTP_HEADER},
    message::UtpMessage,
    raw::UtpHeader,
    stream_dispatch::tests::make_test_vsock,
};

const NETWORK_HEADERS: usize = (IPV4_HEADER + UDP_HEADER) as usize;

#[tokio::test]
async fn lost_probe_acks_preserve_stream() {
    for fast_start in [false, true] {
        let mut sender = make_test_vsock(
            SocketOpts {
                fast_start,
                ..Default::default()
            },
            false,
        );
        let mut receiver = make_test_vsock(Default::default(), false);
        receiver.vsock.last_consumed_remote_seq_nr = 100.into();
        receiver.vsock.last_sent_ack_nr = 100.into();
        let data: Vec<u8> = (0..10000).map(|i| (i % 251) as u8).collect();
        sender
            .stream
            .as_mut()
            .unwrap()
            .write_all(&data)
            .await
            .unwrap();
        let mut received = Vec::new();
        let mut lost = 0;
        for _ in 0..30 {
            sender.poll_once_assert_pending().await;
            let sent = sender.transport.take_sent();
            let last = &sent.last().unwrap().1;
            let (header, len) = UtpHeader::deserialize(last).unwrap();
            let drop_ack = len > UTP_HEADER as usize && lost < 2;
            if lost == 0 && drop_ack && fast_start {
                assert!(sent.len() >= 8);
            }
            let send_ack = !drop_ack || sent.len() > 1;
            for (_, packet) in sent {
                receiver
                    .tx
                    .try_send(UtpMessage::deserialize(&packet).unwrap())
                    .unwrap();
            }
            receiver.poll_once_assert_pending().await;
            received.extend(receiver.read_all_available().await.unwrap());
            assert!(data.starts_with(&received));
            if received == data {
                break;
            }
            if send_ack {
                sender.env.increment_now(Duration::from_millis(100));
                sender.send_msg(
                    UtpHeader {
                        seq_nr: 1.into(),
                        ack_nr: header.seq_nr - u16::from(drop_ack),
                        wnd_size: 1024 * 1024,
                        ..Default::default()
                    },
                    "",
                );
            }
            // Both the original probe and its retransmission arrived, but their ACKs did not.
            if drop_ack {
                lost += 1;
                if send_ack {
                    sender.poll_once_assert_pending().await;
                    sender.assert_sent_empty();
                }
                sender
                    .env
                    .increment_now(sender.vsock.rtte.retransmission_timeout());
            }
        }
        assert_eq!(lost, 2);
        assert_eq!(received, data);
    }
}

#[tokio::test]
async fn mtu_converges_on_local_errors_and_silent_drops() {
    for local in [true, false] {
        let mut t = make_test_vsock(
            SocketOpts {
                mtu_probe_max_retransmissions: Some(0),
                vsock_tx_bufsize_bytes_initial: Some(non_zero_const!(256 * 1024)),
                ..Default::default()
            },
            false,
        );
        let limit = 1280 - NETWORK_HEADERS;
        if local {
            t.transport.set_max_payload_len(limit);
        }
        let data: Vec<_> = (0..200000).map(|i| (i % 251) as u8).collect();
        t.stream.as_mut().unwrap().write_all(&data).await.unwrap();
        let mut offset = 0;
        let mut failed = 0;
        for _ in 0..100 {
            t.poll_once_assert_pending().await;
            let mut ack = None;
            let mut dropped = false;
            for (_, packet) in t.transport.take_sent() {
                if packet.len() > limit {
                    failed += 1;
                    dropped = !local;
                    continue;
                }
                let msg = UtpMessage::deserialize(&packet).unwrap();
                assert!(data[offset..].starts_with(&msg.data));
                offset += msg.data.len();
                ack = Some(msg.header.seq_nr);
            }
            if offset == data.len() {
                break;
            }
            if let Some(ack_nr) = ack {
                t.env.increment_now(Duration::from_millis(50));
                t.send_msg(
                    UtpHeader {
                        seq_nr: 1.into(),
                        ack_nr,
                        wnd_size: 1024 * 1024,
                        ..Default::default()
                    },
                    "",
                );
            }
            if dropped {
                t.poll_once_assert_pending().await;
                t.assert_sent_empty();
                t.env.increment_now(t.vsock.rtte.retransmission_timeout());
            }
        }
        assert!(failed > 0);
        assert_eq!(offset, data.len());
        assert_eq!(
            usize::from(t.vsock.segment_sizes.mss()) + UTP_HEADER as usize,
            limit
        );
    }
}

#[tokio::test]
async fn reverse_path_does_not_raise_send_mtu() {
    let mut t = make_test_vsock(Default::default(), false);
    let initial = t.vsock.segment_sizes.mss();
    t.send_data(1u16, 100u16, &"a".repeat(1382));
    t.poll_once_assert_pending().await;
    assert_eq!(t.vsock.receive_mss, 1382);
    assert_eq!(t.vsock.segment_sizes.mss(), initial);
}
