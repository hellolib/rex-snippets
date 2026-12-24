use crate::platform::traits::{FileLock, FileSystem};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub struct UnixFileSystem;

struct UnixFileLock {
    file: File,
}

impl FileLock for UnixFileLock {}

impl Drop for UnixFileLock {
    fn drop(&mut self) {
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

impl UnixFileSystem {
    pub fn new() -> Self {
        Self
    }
}

impl FileSystem for UnixFileSystem {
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

    fn write_atomic(&self, path: &Path, data: &[u8], mode: u32) -> std::io::Result<()> {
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
                .mode(mode)
                .open(&tmp_path)?;
            self.set_mode(&tmp_path, mode)?;
            f.write_all(data)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp_path, path)?;
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp_path);
        }
        result
    }

    fn ensure_private_dir(&self, path: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(path)?;
        let meta = std::fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("not a real directory: {}", path.display()),
            ));
        }
        if meta.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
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
            self.ensure_private_dir(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(lock_path)?;
        let _ = self.set_mode(lock_path, 0o600);
        let start = Instant::now();
        loop {
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                return Ok(Box::new(UnixFileLock { file }));
            }
            let err = std::io::Error::last_os_error();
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

    fn mode(&self, path: &Path) -> Option<u32> {
        std::fs::metadata(path)
            .ok()
            .map(|m| m.permissions().mode() & 0o777)
    }
}

impl UnixFileSystem {
    fn set_mode(&self, path: &Path, mode: u32) -> std::io::Result<()> {
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(mode);
        std::fs::set_permissions(path, perms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn write_atomic_preserves_symlink_and_mode() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::write(&target, "old").unwrap();
        let link = dir.path().join("link");
        symlink(&target, &link).unwrap();
        let fs = UnixFileSystem::new();
        fs.write_atomic(&link, b"new", 0o600).unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(fs.mode(&target), Some(0o600));
    }

    #[test]
    fn ensure_private_dir_tightens_mode() {
        let dir = tempfile::tempdir().unwrap();
        let custom = dir.path().join("custom");
        std::fs::create_dir(&custom).unwrap();
        std::fs::set_permissions(&custom, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fs = UnixFileSystem::new();
        fs.ensure_private_dir(&custom).unwrap();
        assert_eq!(fs.mode(&custom), Some(0o700));
    }

    #[test]
    fn lock_exclusive_times_out_and_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("data.lock");
        let fs = UnixFileSystem::new();
        let held = fs
            .lock_exclusive(&lock_path, Duration::from_millis(100))
            .unwrap();
        let err = fs
            .lock_exclusive(&lock_path, Duration::from_millis(60))
            .err()
            .unwrap();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        drop(held);
        fs.lock_exclusive(&lock_path, Duration::from_millis(100))
            .unwrap();
    }
}