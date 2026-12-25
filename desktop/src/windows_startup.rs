use std::io::Write;
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

pub fn log(message: &str) {
    let Some(root) = dirs::data_local_dir() else {
        return;
    };
    let dir = root.join("z-torrent");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("startup.log"))
    {
        let _ = writeln!(file, "{message}");
    }
}

pub fn failure(message: &str) {
    log(message);
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = "Z-Torrent".encode_utf16().chain([0]).collect();
    // MessageBoxW reads both null-terminated buffers before returning.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn init() {
    log(concat!("Starting Z-Torrent ", env!("CARGO_PKG_VERSION")));
    let original = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        original(info);
        failure(&tf!("Ошибка Z-Torrent\n{info}", "Z-Torrent error\n{info}"));
    }));
}
