// Driven by benchmarks/native/utp.py. The relay connects the two UDP sockets.
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use z_torrent_utp::{CongestionConfig, CongestionControllerKind as Kind, SocketOpts, UtpSocketUdp};

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let port: u16 = std::env::args().nth(1).expect("relay port").parse()?;
    let kind = match std::env::args().nth(2).as_deref() {
        None | Some("cubic") => Kind::Cubic,
        Some("paced") => Kind::PacedCubic,
        Some("hybrid") => Kind::Hybrid,
        Some("bbr") => Kind::Bbr,
        Some("ledbat") => Kind::Ledbat,
        Some(name) => anyhow::bail!("unknown controller {name}"),
    };
    let bind = ([127, 0, 0, 1], 0).into();
    let opts = SocketOpts {
        fast_start: true,
        congestion: CongestionConfig {
            kind,
            tracing: false,
        },
        ..Default::default()
    };
    let seed = UtpSocketUdp::new_udp_with_opts(bind, opts.clone(), Default::default()).await?;
    let client = UtpSocketUdp::new_udp_with_opts(bind, opts, Default::default()).await?;
    let payload: Vec<u8> = (0..1 << 20).map(|i| (i % 251) as u8).collect();
    let mut copy = vec![0; payload.len()];
    println!("{}", seed.bind_addr().port());
    std::io::stdin().read_line(&mut String::new())?;
    let start = Instant::now();
    let (mut rx, mut tx) =
        tokio::try_join!(client.connect(([127, 0, 0, 1], port).into()), seed.accept())?;
    rx.write_u8(1).await?;
    assert_eq!(tx.read_u8().await?, 1);
    let send = tx.write_all(&payload);
    let receive = async {
        let mut offset = 0;
        for end in [32768, 262144, copy.len()] {
            rx.read_exact(&mut copy[offset..end]).await?;
            println!("{}", start.elapsed().as_millis());
            offset = end;
        }
        Ok::<_, std::io::Error>(())
    };
    tokio::try_join!(send, receive)?;
    anyhow::ensure!(copy == payload, "µTP payload mismatch");
    Ok(())
}
