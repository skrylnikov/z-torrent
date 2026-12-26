use crate::engine::Command;
use std::path::PathBuf;
use url::Url;

pub fn source(value: &str) -> Option<Command> {
    if value.starts_with("magnet:?") && value.len() <= 65536 {
        return Some(Command::Magnet(value.to_owned()));
    }
    let path = if value.starts_with("file:") {
        Url::parse(value).ok()?.to_file_path().ok()?
    } else {
        PathBuf::from(value)
    };
    (path.extension()?.eq_ignore_ascii_case("torrent") && path.is_file())
        .then_some(Command::File(path))
}

#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(target_os = "macos")]
mod mac {
    use block2::RcBlock;
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_service_management::{SMAppService, SMAppServiceStatus};
    use objc2_uniform_type_identifiers::UTType;

    // Finder launches can inherit only 256 descriptors. The engine keeps a handle
    // per payload file, in addition to peer sockets and media worker pipes.
    pub fn raise_file_limit() {
        use rustix::process::{Resource::Nofile, getrlimit, setrlimit};

        let mut limit = getrlimit(Nofile);
        let Some(current) = limit.current else { return };
        let mut target = limit.maximum.unwrap_or(8192).min(8192);
        while target > current {
            limit.current = Some(target);
            match setrlimit(Nofile, limit) {
                Ok(()) => return,
                // Darwin may enforce a lower per-process ceiling than the hard limit.
                Err(e) if e == rustix::io::Errno::INVAL => target /= 2,
                Err(e) => {
                    eprintln!("Could not raise file descriptor limit from {current}: {e}");
                    return;
                }
            }
        }
    }

    #[test]
    fn finder_file_limit() {
        use rustix::process::{Resource::Nofile, getrlimit, setrlimit};
        // Isolate process-wide limits from concurrent tests.
        if std::env::var_os("ZT_TEST_FD_CHILD").is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "system::mac::finder_file_limit"])
                .env("ZT_TEST_FD_CHILD", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let mut limit = getrlimit(Nofile);
        limit.current = Some(256);
        setrlimit(Nofile, limit).unwrap();
        let file = tempfile::tempfile().unwrap();
        let open_batch = || {
            (0..512)
                .map(|_| file.try_clone())
                .collect::<std::io::Result<Vec<_>>>()
        };
        assert_eq!(
            open_batch().unwrap_err().raw_os_error(),
            Some(rustix::io::Errno::MFILE.raw_os_error())
        );
        raise_file_limit();
        assert_eq!(getrlimit(Nofile).maximum, limit.maximum);
        let handles = open_batch().unwrap();
        assert_eq!(handles.len(), 512);
    }

    pub fn startup() -> bool {
        // Called from the main thread of the bundled app.
        unsafe {
            matches!(
                SMAppService::mainAppService().status(),
                SMAppServiceStatus::Enabled | SMAppServiceStatus::RequiresApproval
            )
        }
    }
    pub fn set_startup(on: bool) -> Result<(), String> {
        unsafe {
            let service = SMAppService::mainAppService();
            if on {
                service.registerAndReturnError()
            } else {
                service.unregisterAndReturnError()
            }
            .map_err(|e| e.localizedDescription().to_string())?;
            if on && service.status() == SMAppServiceStatus::RequiresApproval {
                SMAppService::openSystemSettingsLoginItems();
                return Err(tr!(
                    "Подтвердите автозапуск в настройках macOS.",
                    "Confirm launch at login in macOS settings."
                )
                .into());
            }
        }
        Ok(())
    }
    pub fn associate(magnet: bool, done: impl Fn(Result<(), String>) + Send + Sync + 'static) {
        let app = NSBundle::mainBundle().bundleURL();
        let workspace = NSWorkspace::sharedWorkspace();
        let kind = UTType::typeWithFilenameExtension(&NSString::from_str("torrent"));
        if !magnet && kind.is_none() {
            done(Err(
                tr!("Не найден тип .torrent", "Unknown .torrent type").into()
            ));
            return;
        }
        let callback = RcBlock::new(move |err: *mut NSError| {
            // AppKit supplies a nullable NSError valid for the duration of this callback.
            done(match unsafe { err.as_ref() } {
                None => Ok(()),
                Some(e) => Err(e.localizedDescription().to_string()),
            });
        });
        if magnet {
            workspace.setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(
                &app,
                &NSString::from_str("magnet"),
                Some(&callback),
            );
        } else if let Some(kind) = kind {
            workspace.setDefaultApplicationAtURL_toOpenContentType_completionHandler(
                &app,
                &kind,
                Some(&callback),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_and_magnet_sources() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("пример 1.torrent");
        std::fs::write(&path, []).unwrap();
        let uri = Url::from_file_path(&path).unwrap();
        assert!(matches!(source(uri.as_str()),Some(Command::File(p)) if p==path));
        assert!(matches!(
            source("magnet:?xt=urn:btih:0000000000000000000000000000000000000000"),
            Some(Command::Magnet(_))
        ));
        assert!(source("https://example.org/a.torrent").is_none());
        assert!(source("file:///nonexistent.txt").is_none());
    }
}

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(any(target_os = "linux", all(unix, test)))]
#[cfg_attr(test, allow(dead_code))]
mod linux {
    use std::{fs, io, os::unix::net::UnixDatagram, path::PathBuf, process::Command};
    const ENTRY: &str = "dev.dskr.z-torrent.desktop";

    fn startup_path() -> PathBuf {
        dirs::config_dir().unwrap().join("autostart").join(ENTRY)
    }
    pub fn startup() -> bool {
        startup_path().is_file()
    }

    fn write_entry(path: PathBuf, handler: bool) -> io::Result<()> {
        let exe = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .map(Ok)
            .unwrap_or_else(std::env::current_exe)?;
        let exe = exe.to_str().ok_or(io::ErrorKind::InvalidData)?;
        if exe.contains(['\n', '\r', '"', '%', '`', '$', '\\']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let args = if handler {
            " %U\nMimeType=application/x-bittorrent;x-scheme-handler/magnet;"
        } else {
            ""
        };
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(
            path,
            format!(
                r#"[Desktop Entry]
Type=Application
Name=Z-Torrent
Exec="{exe}"{args}
Terminal=false
"#
            ),
        )
    }
    pub fn set_startup(on: bool) -> Result<(), String> {
        if on {
            write_entry(startup_path(), false)
        } else {
            fs::remove_file(startup_path())
        }
        .map_err(|e| e.to_string())
    }
    pub fn associate(magnet: bool, done: impl Fn(Result<(), String>)) {
        let mime = if magnet {
            "x-scheme-handler/magnet"
        } else {
            "application/x-bittorrent"
        };
        done(
            write_entry(
                dirs::data_dir().unwrap().join("applications").join(ENTRY),
                true,
            )
            .and_then(|_| {
                Command::new("xdg-mime")
                    .args(["default", ENTRY, mime])
                    .status()
            })
            .and_then(|status| {
                if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other("xdg-mime failed"))
                }
            })
            .map_err(|e| e.to_string()),
        );
    }
    pub fn forward(tx: crate::engine::Sender) -> io::Result<bool> {
        let Some(dir) = dirs::runtime_dir() else {
            return Ok(false);
        };
        let path = dir.join("dev.dskr.z-torrent.sock");
        let sender = UnixDatagram::unbound()?;
        match sender.connect(&path) {
            Ok(()) => {
                for arg in std::env::args().skip(1) {
                    sender.send(arg.as_bytes())?;
                }
                return Ok(true);
            }
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => fs::remove_file(&path)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let socket = UnixDatagram::bind(path)?;
        std::thread::spawn(move || {
            let mut buf = [0; 65537];
            while let Ok(n) = socket.recv(&mut buf) {
                if let Ok(value) = std::str::from_utf8(&buf[..n])
                    && let Some(cmd) = super::source(value)
                    && tx.send(cmd).is_err()
                {
                    break;
                }
            }
        });
        Ok(false)
    }
}

#[cfg(windows)]
pub use windows::*;
#[cfg(windows)]
mod windows {
    use std::{fs, io, path::Path, process::Command, time::Duration};
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    fn key(path: &str) -> io::Result<RegKey> {
        RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(path)
            .map(|p| p.0)
    }
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    pub fn startup() -> bool {
        key(RUN)
            .and_then(|k| k.get_value::<String, _>("Z-Torrent"))
            .is_ok()
    }
    pub fn set_startup(on: bool) -> Result<(), String> {
        key(RUN)
            .and_then(|k| {
                if on {
                    k.set_value(
                        "Z-Torrent",
                        &format!("\"{}\"", std::env::current_exe()?.display()),
                    )
                } else {
                    k.delete_value("Z-Torrent")
                }
            })
            .map_err(|e| e.to_string())
    }
    fn register(magnet: bool) -> io::Result<()> {
        let (kind, ext, id) = if magnet {
            ("URLAssociations", "magnet", "ZTorrent.Magnet")
        } else {
            ("FileAssociations", ".torrent", "ZTorrent.Torrent")
        };
        let caps = r"Software\Z-Torrent\Capabilities";
        key(caps)?.set_value("ApplicationName", &"Z-Torrent")?;
        key(caps)?.set_value("ApplicationDescription", &"Z-Torrent BitTorrent client")?;
        let path = format!(r"Software\Classes\{id}");
        let class = key(&path)?;
        class.set_value("", &id)?;
        if magnet {
            class.set_value("URL Protocol", &"")?;
        }
        key(&format!(r"{path}\shell\open\command"))?.set_value(
            "",
            &format!(r#""{}" "%1""#, std::env::current_exe()?.display()),
        )?;
        key(&format!(r"{caps}\{kind}"))?.set_value(ext, &id)?;
        key(r"Software\RegisteredApplications")?.set_value("Z-Torrent", &caps)?;
        Command::new("explorer.exe")
            .arg("ms-settings:defaultapps?registeredAppUser=Z-Torrent")
            .spawn()?;
        Ok(())
    }
    pub fn associate(magnet: bool, done: impl Fn(Result<(), String>)) {
        done(register(magnet).map_err(|e| e.to_string()))
    }

    pub fn forward(tx: crate::engine::Sender) -> io::Result<bool> {
        let dir = dirs::data_local_dir()
            .ok_or(io::ErrorKind::NotFound)?
            .join("z-torrent/inbox");
        fs::create_dir_all(&dir)?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("owner"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                for arg in std::env::args().skip(1) {
                    if super::source(&arg).is_none() {
                        continue;
                    }
                    let arg = if Path::new(&arg).is_file() {
                        fs::canonicalize(arg)?.to_string_lossy().into_owned()
                    } else {
                        arg
                    };
                    let tmp = tempfile::NamedTempFile::new_in(&dir)?;
                    fs::write(tmp.path(), arg)?;
                    let ready = tmp.path().with_extension("ready");
                    tmp.persist_noclobber(ready)?;
                }
                return Ok(true);
            }
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
        std::thread::spawn(move || {
            let _guard = lock;
            while !tx.is_closed() {
                if let Ok(files) = fs::read_dir(&dir) {
                    for entry in files.flatten() {
                        let path = entry.path();
                        if path.extension().is_none_or(|s| s != "ready") {
                            continue;
                        }
                        if let Ok(value) = fs::read_to_string(&path)
                            && let Some(cmd) = super::source(&value)
                            && tx.send(cmd).is_err()
                        {
                            return;
                        }
                        let _ = fs::remove_file(path);
                    }
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        Ok(false)
    }
}
