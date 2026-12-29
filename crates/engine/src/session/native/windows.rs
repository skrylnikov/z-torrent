use std::{
    fs::File,
    io,
    os::windows::{fs::FileExt, io::AsRawHandle},
};
use windows_sys::Win32::Storage::FileSystem::*;

pub(super) fn info(file: &File, allow_links: bool) -> io::Result<(u64, u64, i64)> {
    let mut id = BY_HANDLE_FILE_INFORMATION::default();
    let mut basic = FILE_BASIC_INFO::default();
    // Both output buffers match their Win32 information classes and outlive the calls.
    unsafe {
        if GetFileInformationByHandle(file.as_raw_handle(), &mut id) == 0
            || GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                (&raw mut basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    if (!allow_links && id.nNumberOfLinks != 1)
        || id.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(io::Error::other("shared or redirected download file"));
    }
    Ok((
        id.dwVolumeSerialNumber.into(),
        (u64::from(id.nFileIndexHigh) << 32) | u64::from(id.nFileIndexLow),
        basic.ChangeTime,
    ))
}

pub(super) trait Positioned {
    fn read_exact_at(&self, buf: &mut [u8], pos: u64) -> io::Result<()>;
    fn write_all_at(&self, buf: &[u8], pos: u64) -> io::Result<()>;
}
impl Positioned for File {
    fn read_exact_at(&self, mut buf: &mut [u8], mut pos: u64) -> io::Result<()> {
        while !buf.is_empty() {
            let n = self.seek_read(buf, pos)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            buf = &mut buf[n..];
            pos += n as u64;
        }
        Ok(())
    }
    fn write_all_at(&self, mut buf: &[u8], mut pos: u64) -> io::Result<()> {
        while !buf.is_empty() {
            let n = self.seek_write(buf, pos)?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            buf = &buf[n..];
            pos += n as u64;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_windows_aliases_and_streams() {
        for name in [
            "C:payload",
            "video:stream",
            "aux.txt",
            "Com1",
            "lpt².bin",
            "dir.",
            "dir ",
        ] {
            assert!(
                super::super::storage::component(name.as_bytes()).is_err(),
                "{name}"
            );
        }
        assert!(super::super::storage::component("пример.mp4".as_bytes()).is_ok());
    }
    #[test]
    fn offsets_and_hardlinks() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("zt-windows-{}", rand::random::<u64>()));
        let link = path.with_extension("alias");
        let file = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)?;
        file.write_all_at(b"tail", 4)?;
        file.write_all_at(b"head", 0)?;
        let mut data = [0; 8];
        file.read_exact_at(&mut data, 0)?;
        assert_eq!(&data, b"headtail");
        assert!(info(&file, false).is_ok());
        std::fs::hard_link(&path, &link)?;
        assert!(info(&file, false).is_err());
        assert!(info(&file, true).is_ok());
        drop(file);
        std::fs::remove_file(link)?;
        std::fs::remove_file(path)
    }
}
