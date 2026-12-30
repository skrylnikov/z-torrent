// Modified by Z-Torrent from librqbit-utp 0.7.0.
use std::time::Duration;

use crate::{
    raw::{Type::*, UtpHeader},
    stream_dispatch::tests::make_test_vsock,
    test_util::setup_test_logging,
};

#[tokio::test]
async fn test_delayed_ack_sent_once() {
    setup_test_logging();

    let mut t = make_test_vsock(Default::default(), false);
    t.poll_once_assert_pending().await;
    t.assert_sent_empty();

    t.send_msg(
        UtpHeader {
            htype: ST_DATA,
            seq_nr: 1.into(),
            ack_nr: t.vsock.seq_nr,
            ..Default::default()
        },
        "hello",
    );
    t.poll_once_assert_pending().await;
    assert_eq!(&t.read_all_available().await.unwrap(), b"hello");
    t.assert_sent_empty();

    // Pretend it's 1 second later.
    t.env.increment_now(Duration::from_secs(1));
    t.poll_once_assert_pending().await;
    assert_eq!(&t.read_all_available().await.unwrap(), b"");
    // Assert an ACK was sent.
    let sent = t.take_sent();
    assert_eq!(sent, vec![cmphead! {ST_STATE, ack_nr=1}]);

    // Assert nothing else is sent later.
    t.env.increment_now(Duration::from_secs(1));
    t.poll_once_assert_pending().await;
    t.assert_sent_empty();
}

#[tokio::test]
async fn fast_start_ack_budget_is_per_stream() {
    for fast_start in [false, true] {
        let mut t = make_test_vsock(
            crate::SocketOpts {
                fast_start,
                ..Default::default()
            },
            false,
        );
        assert_eq!(
            t.vsock.fast_ack_bytes_left,
            if fast_start { 65536 } else { 0 }
        );
        if fast_start {
            t.vsock.fast_ack_bytes_left = 6;
        }
        for seq in 1..=2u16 {
            t.send_data(seq, 100u16, "hello");
            t.poll_once_assert_pending().await;
            t.assert_sent_empty();
            t.env.increment_now(Duration::from_millis(5));
            t.poll_once_assert_pending().await;
            if !fast_start || seq == 2 {
                t.assert_sent_empty();
                t.env.increment_now(Duration::from_millis(35));
                t.poll_once_assert_pending().await;
            }
            assert_eq!(t.take_sent(), vec![cmphead!(ST_STATE, ack_nr = seq)]);
        }
        assert_eq!(t.vsock.fast_ack_bytes_left, 0);
    }
}
