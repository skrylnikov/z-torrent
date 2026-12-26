use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use ztorrent_rust::Error;
pub(super) const HOST: &str = if cfg!(windows) {
    "ztorrent-extension-host.exe"
} else {
    "ztorrent-extension-host"
};

const LIMIT: usize = 32 << 20;
const RELEASE: &str = "https://github.com/skrylnikov/z-torrent/releases/download/extensions-v0.1.1";

pub(super) fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

pub(super) fn verify(path: &Path, expected: &str) -> Result<(), Error> {
    let stat = path.symlink_metadata()?;
    if !stat.is_file() || stat.len() > LIMIT as u64 || digest(&fs::read(path)?) != expected {
        return Err(Error::msg("Missing or modified extension file"));
    }
    Ok(())
}

pub(super) fn write(path: &Path, bytes: &[u8], executable: bool) -> Result<(), Error> {
    let mut random = [0; 12];
    getrandom::fill(&mut random)?;
    let tmp = path.with_extension(digest(&random));
    let mut opts = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(if executable { 0o700 } else { 0o600 });
    }
    #[cfg(not(unix))]
    let _ = executable;
    let mut file = opts.create_new(true).write(true).open(&tmp)?;
    let result = (|| -> Result<(), Error> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

async fn fetch(name: &str, limit: usize) -> Result<Vec<u8>, Error> {
    let response = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(60))
        .build()?
        .get(format!("{RELEASE}/{name}"))
        .send()
        .await?
        .error_for_status()?;
    bounded_body(response, limit).await
}

async fn bounded_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if data.len() + chunk.len() > limit {
            return Err(Error::msg("Extension download too large"));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

// Only application-controlled paths or the fixed release are native code sources.
pub(super) fn local_asset(name: &str) -> Result<Option<PathBuf>, Error> {
    let mut dirs = vec![
        env::current_exe()?
            .parent()
            .unwrap()
            .join("extension-assets"),
    ];
    if cfg!(debug_assertions) {
        dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/target/release"));
    }
    for dir in dirs {
        let path = dir.join(name);
        if path.is_file() && path.metadata()?.len() <= LIMIT as u64 {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

pub(super) async fn asset(name: &str) -> Result<Vec<u8>, Error> {
    if let Some(path) = local_asset(name)? {
        return Ok(fs::read(path)?);
    }
    let file = if name == HOST {
        format!("{HOST}-{}-{}", env::consts::OS, env::consts::ARCH)
    } else {
        name.into()
    };
    let sums = String::from_utf8(fetch("SHA256SUMS", 16384).await?)?;
    let bytes = fetch(&file, LIMIT).await?;
    if !sums
        .lines()
        .any(|line| line == format!("{}  {file}", digest(&bytes)))
    {
        return Err(Error::msg("Unexpected release checksum"));
    }
    Ok(bytes)
}
