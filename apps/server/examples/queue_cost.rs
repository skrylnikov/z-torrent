//! Run with cargo run --release -p z-torrent-server --example queue_cost
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};
#[path = "../src/torrents/queue.rs"]
mod queue;
use ztorrent_rust::{AddOptions, Client, Status};
struct Count;
static CALLS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
#[global_allocator]
static ALLOC: Count = Count;
// SAFETY: all allocations and frees are forwarded to System with the original layout.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(size, Relaxed);
        unsafe { System.realloc(p, l, size) }
    }
}
#[cfg(unix)]
fn micros() -> u64 {
    unsafe extern "C" {
        fn clock() -> std::ffi::c_long;
    }
    // POSIX clock() measures process CPU time in millionths of a second.
    unsafe { clock() as u64 }
}
#[cfg(not(unix))]
fn micros() -> u64 {
    unimplemented!("process CPU measurement requires POSIX clock()")
}
fn measure<T>(n: usize, label: &str, mut f: impl FnMut() -> T) {
    let runs = 10000 / n;
    black_box(f());
    let mut samples = [0; 7];
    let mut counts = (0, 0);
    for sample in &mut samples {
        CALLS.store(0, Relaxed);
        BYTES.store(0, Relaxed);
        let start = micros();
        for _ in 0..runs {
            black_box(f());
        }
        *sample = micros() - start;
        counts = (CALLS.load(Relaxed) / runs, BYTES.load(Relaxed) / runs);
    }
    samples.sort_unstable();
    println!(
        "{n} {label}: {:.2} us CPU, {} allocations, {} bytes",
        samples[3] as f64 / runs as f64,
        counts.0,
        counts.1
    );
}

fn desktop(client: &Client) -> impl Sized {
    let mut rows: Vec<_> = client
        .queue_snapshot()
        .map(|entry| (entry.session_id, entry.status, entry.candidates))
        .collect();
    rows.sort_unstable_by_key(|row| std::cmp::Reverse(row.0));
    let mut counts = [rows.len(), 0, 0, 0];
    for (_, s, _) in &rows {
        counts[if s.paused {
            3
        } else if s.finished {
            2
        } else {
            1
        }] += 1;
    }
    let rows: Arc<[(usize, Status, usize)]> = rows.into();
    (rows, client.statistics(), counts)
}
fn server(client: &Client) -> Vec<u8> {
    serde_json::to_vec(&queue::snapshot(client, Some(Vec::new()))).unwrap()
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let client = Client::builder()
        .download_dir(root.path().join("files"))
        .state_dir(root.path().join("state"))
        .listen(([127, 0, 0, 1], 0).into())
        .dht(false)
        .trackers(false)
        .build_sqlite()
        .await?;
    let mut last = 0;
    for n in [100, 500, 1000] {
        for i in last..n {
            let name = format!("sample-{i:04}.bin");
            let raw = format!(
                "d4:infod6:lengthi1e4:name{}:{}12:piece lengthi16384e6:pieces20:01234567890123456789ee",
                name.len(),
                name
            );
            client
                .add_with(
                    raw.as_bytes(),
                    AddOptions {
                        paused: true,
                        ..Default::default()
                    },
                )
                .await?;
        }
        last = n;
        assert_eq!(client.queue_snapshot().len(), n);
        measure(n, "desktop", || desktop(&client));
        measure(n, "server", || server(&client));
    }
    client.shutdown().await?;
    Ok(())
}
