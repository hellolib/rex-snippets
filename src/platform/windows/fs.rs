use crate::platform::traits::{FileLock, FileSystem};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{GetLastError, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{
    LockFileEx, MoveFileExW, UnlockFileEx, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY,
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows_sys::Win32::System::IO::OVERLAPPED;

pub struct WindowsFileSystem;

pub struct WindowsFileLock {
    file: File,
}

impl FileLock for WindowsFileLock {}

impl Drop for WindowsFileLock {
    fn drop(&mut self) {
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        unsafe {
            UnlockFileEx(
                self.file.as_raw_handle() as HANDLE,
                0,
                u32::MAX,
                u32::MAX,
                &mut overlapped,
            );
        }
    }
}

impl WindowsFileSystem {
    pub fn new() -> Self {
        Self
    }

    fn last_error() -> std::io::Error {
        std::io::Error::from_raw_os_error(unsafe { GetLastError() } as i32)
    }

    fn wide(path: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }
}

impl FileSystem for WindowsFileSystem {
    fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
        let mut f = File::open(path)?;
        let mut s = String::new();
        f.read_to_string(&mut s)?;
        Ok(s)
    }

    fn read_to_string_if_exists(&self, path: &Path) -> std::io::Result<Option<String>> {
        match File::open(path) {
            Ok(mut f) => {
                let meta = f.metadata()?;
                if meta.len() > 16 * 1024 * 1024 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("file too large: {}", path.display()),
                    ));
                }
                let mut s = String::new();
                f.read_to_string(&mut s)?;
                Ok(Some(s))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn write_atomic(&self, path: &Path, data: &[u8], _mode: u32) -> std::io::Result<()> {
        let resolved = self.resolve_symlink_target(path);
        let path = resolved.as_path();
        let parent = path.parent().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no parent")
        })?;
        std::fs::create_dir_all(parent)?;
        let tmp_name = format!(
            ".{}.tmp-{}-{}",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
            std::process::id(),
            uuid::Uuid::new_v4()
        );
        let tmp_path = parent.join(tmp_name);
        let result = (|| -> std::io::Result<()> {
            let mut f = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp_path)?;
            f.write_all(data)?;
            f.sync_all()?;
            drop(f);
            let from = Self::wide(&tmp_path);
            let to = Self::wide(path);
            let ok = unsafe {
                MoveFileExW(
                    from.as_ptr(),
                    to.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            };
            if ok == 0 {
                return Err(Self::last_error());
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp_path);
        }
        result
    }

    fn ensure_private_dir(&self, path: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(path)
    }

    fn remove_file(&self, path: &Path) -> std::io::Result<()> {
        std::fs::remove_file(path)
    }

    fn lock_exclusive(
        &self,
        lock_path: &Path,
        timeout: Duration,
    ) -> std::io::Result<Box<dyn FileLock>> {
        if let Some(parent) = lock_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(lock_path)?;
        let start = Instant::now();
        loop {
            let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
            let ok = unsafe {
                LockFileEx(
                    file.as_raw_handle() as HANDLE,
                    LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
                    0,
                    u32::MAX,
                    u32::MAX,
                    &mut overlapped,
                )
            };
            if ok != 0 {
                return Ok(Box::new(WindowsFileLock { file }));
            }
            let err = Self::last_error();
            if err.kind() != std::io::ErrorKind::WouldBlock {
                return Err(err);
            }
            if start.elapsed() >= timeout {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "timed out waiting for data lock",
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn resolve_symlink_target(&self, path: &Path) -> PathBuf {
        let mut current = path.to_path_buf();
        for _ in 0..16 {
            match std::fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() => match std::fs::read_link(&current) {
                    Ok(target) => {
                        current = if target.is_absolute() {
                            target
                        } else {
                            current
                                .parent()
                                .map(|p| p.join(&target))
                                .unwrap_or(target)
                        };
                    }
                    Err(_) => break,
                },
                _ => break,
            }
        }
        current
    }

    fn mode(&self, _path: &Path) -> Option<u32> {
        None
    }
}