//! Private, short-lived HLS bridge for AVI streams unsupported by AVFoundation.
use axum::{Router, extract::Path, http::StatusCode, routing::get};
use std::{fmt::Write as _, io, net::TcpListener, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    process::Command,
    sync::{Semaphore, oneshot},
    time::timeout,
};

const STEP: usize = 6;
pub struct Bridge {
    pub url: String,
    _stop: oneshot::Sender<()>,
}

impl Bridge {
    pub fn new(source: String) -> io::Result<Self> {
        let bin = ["/opt/homebrew/bin", "/usr/local/bin"]
            .into_iter()
            .find(|dir| {
                ["ffmpeg", "ffprobe"]
                    .iter()
                    .all(|tool| std::path::Path::new(dir).join(tool).is_file())
            })
            .ok_or_else(|| io::Error::other("AVI requires FFmpeg and ffprobe"))?;
        let socket = TcpListener::bind("127.0.0.1:0")?;
        socket.set_nonblocking(true)?;
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| io::Error::other("Random source unavailable"))?;
        let key = format!("/{:032x}", u128::from_le_bytes(bytes));
        let url = format!("http://{}{key}/index.m3u8", socket.local_addr()?);
        let (stop, rx) = oneshot::channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        std::thread::Builder::new()
            .name("avi-stream".into())
            .spawn(move || {
                runtime.block_on(async move {
                    tokio::select! {
                        _=rx=>(),
                        _=serve(socket,bin,source,key)=>(),
                    }
                });
            })?;
        Ok(Self { url, _stop: stop })
    }
}

fn input(tool: String, source: &str, start: usize) -> Command {
    let mut cmd = Command::new(tool);
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "http,tcp",
            "-f",
            "avi",
        ]);
    if start > 0 {
        cmd.arg("-ss").arg(start.to_string());
    }
    cmd.args(["-i", source]);
    cmd
}

fn playlist(duration: f64) -> String {
    let mut body = format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{STEP}\n#EXT-X-PLAYLIST-TYPE:VOD\n"
    );
    for start in (0..duration.ceil() as usize).step_by(STEP) {
        let length = (duration - start as f64).min(STEP as f64);
        writeln!(body, "#EXTINF:{length:.6},\n{start}.ts").unwrap();
    }
    body.push_str("#EXT-X-ENDLIST\n");
    body
}

async fn serve(socket: TcpListener, bin: &str, source: String, key: String) -> Option<()> {
    let listener = tokio::net::TcpListener::from_std(socket).ok()?;
    let probe = input(format!("{bin}/ffprobe"), &source, 0)
        .args(["-show_entries", "format=duration", "-of", "csv=p=0"])
        .output();
    let result = timeout(Duration::from_secs(15), probe).await.ok()?.ok()?;
    let duration = std::str::from_utf8(&result.stdout)
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()?;
    if !(duration > 0. && duration <= 86400.) {
        return None;
    }
    let slots = Arc::new(Semaphore::new(2));
    let binary = format!("{bin}/ffmpeg");
    let router = Router::new()
        .route(
            &format!("{key}/index.m3u8"),
            get(move || async move {
                (
                    [("content-type", "application/vnd.apple.mpegurl")],
                    playlist(duration),
                )
            }),
        )
        .route(
            &format!("{key}/{{file}}"),
            get(move |Path(file): Path<String>| {
                let slots = slots.clone();
                let source = source.clone();
                let binary = binary.clone();
                async move {
                    let start = file
                        .strip_suffix(".ts")
                        .and_then(|n| n.parse::<usize>().ok())
                        .filter(|&n| (n as f64) < duration && n % STEP == 0)
                        .ok_or(StatusCode::NOT_FOUND)?;
                    let _permit = slots
                        .acquire()
                        .await
                        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
                    let output = input(binary, &source, start)
                        .args([
                            "-t",
                            &STEP.to_string(),
                            "-map",
                            "0:v:0",
                            "-map",
                            "0:a:0?",
                            "-c:v",
                            "libx264",
                            "-preset",
                            "veryfast",
                            "-threads",
                            "3",
                            "-pix_fmt",
                            "yuv420p",
                            "-c:a",
                            "aac",
                            "-ac",
                            "2",
                            "-b:a",
                            "160k",
                            "-output_ts_offset",
                            &start.to_string(),
                            "-mpegts_flags",
                            "+initial_discontinuity",
                            "-f",
                            "mpegts",
                            "pipe:1",
                        ])
                        .output();
                    let result = timeout(Duration::from_secs(30), output)
                        .await
                        .map_err(|_| StatusCode::GATEWAY_TIMEOUT)?
                        .map_err(|_| StatusCode::BAD_GATEWAY)?;
                    if !result.status.success() || result.stdout.is_empty() {
                        return Err(StatusCode::BAD_GATEWAY);
                    }
                    Ok(([("content-type", "video/mp2t")], result.stdout))
                }
            }),
        );
    axum::serve(listener, router).await.ok()
}

#[test]
fn fractional_last_segment() {
    let body = playlist(12.25);
    assert_eq!(body.matches("#EXTINF:").count(), 3);
    assert!(body.ends_with("#EXTINF:0.250000,\n12.ts\n#EXT-X-ENDLIST\n"));
    assert_eq!(playlist(12.).matches("#EXTINF:").count(), 2);
}
