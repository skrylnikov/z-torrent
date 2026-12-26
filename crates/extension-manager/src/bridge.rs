pub(crate) mod queue;
use crate::{MAX, download_slots};
use queue::{Queue, execute};
use serde_json::json;
use std::{env, path::PathBuf, process::Stdio, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    task::JoinHandle,
};
use ztorrent_rust::Client;

pub struct Host(JoinHandle<()>);

impl Host {
    pub(crate) fn is_running(&self) -> bool {
        !self.0.is_finished()
    }

    pub async fn shutdown(mut self) {
        self.0.abort();
        let _ = (&mut self.0).await;
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) fn legacy(client: &Arc<Client>) -> Option<Host> {
    let path = PathBuf::from(env::var_os("ZT_EXTENSION_HOST")?);
    if !path.is_absolute() {
        eprintln!("ZT_EXTENSION_HOST must be an absolute path");
        return None;
    }
    let writable = env::var("ZT_EXTENSION_WRITE").as_deref() == Ok("1");
    let allow_delete = env::var("ZT_EXTENSION_DELETE").as_deref() == Ok("1");
    let slots = download_slots();
    let mut command = Command::new(path);
    command
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    for name in [
        "ZT_EXTENSION_PACKAGE",
        "ZT_EXTENSION_PASSWORD",
        "ZT_EXTENSION_BIND",
        "SYSTEMROOT",
    ] {
        if let Some(value) = env::var_os(name) {
            command.env(name, value);
        }
    }
    let child = command
        .spawn()
        .map_err(|e| eprintln!("Extension host: {e}"))
        .ok()?;
    Some(start(client, child, writable, allow_delete, slots))
}

pub(crate) fn start(
    client: &Arc<Client>,
    mut child: tokio::process::Child,
    writable: bool,
    allow_delete: bool,
    slots: usize,
) -> Host {
    let mut requests = child.stdout.take().expect("piped host stdout");
    let mut replies = child.stdin.take().expect("piped host stdin");
    let client = Arc::downgrade(client);
    Host(tokio::spawn(async move {
        let mut queue = Queue::default();
        loop {
            let opcode = tokio::select! {
                result=queue.tasks.join_next(),if !queue.tasks.is_empty()=>{
                    if let Some(Ok((id,lookup)))=result{queue.finish(id,lookup).await}
                    continue
                }
                result=requests.read_u8()=>match result {Ok(v)=>v,Err(_)=>break},
            };
            let frame = match opcode {
                1 => None,
                2 => {
                    let Ok(len) = requests.read_u32().await else {
                        break;
                    };
                    if len as usize > MAX {
                        break;
                    }
                    let mut buf = vec![0; len as usize];
                    if requests.read_exact(&mut buf).await.is_err() {
                        break;
                    }
                    Some(buf)
                }
                _ => break,
            };
            let Some(session) = client.upgrade() else {
                break;
            };
            let response = match frame {
                None => {
                    let rows = queue.rows(&session);
                    json!({"torrents":rows,"directory":session.download_directory().to_string_lossy(),"writable":writable,"slots":slots})
                }
                Some(_) if !writable => json!({"error":"extension writes disabled"}),
                Some(bytes) => match serde_json::from_slice(&bytes) {
                    Ok(action) => execute(&session, &mut queue, action, allow_delete)
                        .await
                        .unwrap_or_else(|e| json!({"error":e.to_string()})),
                    Err(_) => json!({"error":"invalid extension command"}),
                },
            };
            drop(session);
            let Ok(bytes) = serde_json::to_vec(&response) else {
                break;
            };
            if bytes.len() > MAX
                || replies.write_u32(bytes.len() as u32).await.is_err()
                || replies.write_all(&bytes).await.is_err()
            {
                break;
            }
        }
        let _ = child.kill().await;
        eprintln!("Extension host disconnected");
    }))
}
