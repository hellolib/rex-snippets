use crate::model::{SettingsFile, SnippetsFile, DATA_VERSION};
use crate::paths::Paths;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;

pub struct FileLockGuard {
    _file: File,
}

impl FileLockGuard {
    pub fn acquire(lock_path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = lock_path.parent() {
            crate::paths::ensure_private_dir(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(lock_path)?;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        // Blocking flock: snack-size critical section, contention is rare.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self { _file: file })
    }
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        unsafe {
            libc::flock(self._file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

pub fn atomic_write(path: &Path, data: &[u8], mode: u32) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    crate::paths::ensure_private_dir(parent)?;
    let tmp = path.with_file_name(format!(
        ".{}.tmp-{}-{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("file"),
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(data)?;
        file.sync_all()?;
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

pub fn json_atomic_write<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|e| format!("serialize failed: {e}"))?;
    bytes.push(b'\n');
    atomic_write(path, &bytes, 0o600).map_err(|e| format!("write {} failed: {e}", path.display()))
}

pub fn load_snippets(paths: &Paths) -> Result<SnippetsFile, String> {
    match std::fs::read_to_string(&paths.snippets_file) {
        Ok(text) if !text.trim().is_empty() => {
            let mut file: SnippetsFile = serde_json::from_str(&text)
                .map_err(|e| format!("parse {} failed: {e}", paths.snippets_file.display()))?;
            if file.version == 0 {
                file.version = DATA_VERSION;
            }
            Ok(file)
        }
        Ok(_) => Ok(SnippetsFile::default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(SnippetsFile::default()),
        Err(e) => Err(format!("read {} failed: {e}", paths.snippets_file.display())),
    }
}

pub fn save_snippets(paths: &Paths, file: &SnippetsFile) -> Result<(), String> {
    paths
        .ensure_data_dir()
        .map_err(|e| format!("create data dir failed: {e}"))?;
    let _lock = FileLockGuard::acquire(&paths.lock_file).map_err(|e| format!("lock failed: {e}"))?;
    json_atomic_write(&paths.snippets_file, file)
}

/// Load, mutate, and save under one lock. The closure's error aborts without saving.
pub fn update_snippets<T>(
    paths: &Paths,
    mutate: impl FnOnce(&mut SnippetsFile) -> Result<T, String>,
) -> Result<T, String> {
    paths
        .ensure_data_dir()
        .map_err(|e| format!("create data dir failed: {e}"))?;
    let _lock = FileLockGuard::acquire(&paths.lock_file).map_err(|e| format!("lock failed: {e}"))?;
    let mut file = load_snippets(paths)?;
    let out = mutate(&mut file)?;
    json_atomic_write(&paths.snippets_file, &file)?;
    Ok(out)
}

pub fn load_settings(paths: &Paths) -> Result<SettingsFile, String> {
    match std::fs::read_to_string(&paths.settings_file) {
        Ok(text) if !text.trim().is_empty() => serde_json::from_str(&text)
            .map_err(|e| format!("parse {} failed: {e}", paths.settings_file.display())),
        Ok(_) => Ok(SettingsFile::default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(SettingsFile::default()),
        Err(e) => Err(format!("read {} failed: {e}", paths.settings_file.display())),
    }
}

pub fn save_settings(paths: &Paths, settings: &SettingsFile) -> Result<(), String> {
    paths
        .ensure_data_dir()
        .map_err(|e| format!("create data dir failed: {e}"))?;
    let _lock = FileLockGuard::acquire(&paths.lock_file).map_err(|e| format!("lock failed: {e}"))?;
    json_atomic_write(&paths.settings_file, settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Snippet;

    fn temp_paths() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let vars = vec![
            ("HOME".to_string(), root.to_string_lossy().into_owned()),
            (
                "REX_SNIPPETS_DATA_DIR".to_string(),
                root.join("data").to_string_lossy().into_owned(),
            ),
        ];
        (dir, Paths::resolve(&vars))
    }

    #[test]
    fn missing_file_loads_as_empty() {
        let (_dir, paths) = temp_paths();
        let loaded = load_snippets(&paths).unwrap();
        assert!(loaded.snippets.is_empty());
        assert_eq!(loaded.version, DATA_VERSION);
    }

    #[test]
    fn save_and_load_roundtrip_with_mode_and_no_tmp_leftovers() {
        let (_dir, paths) = temp_paths();
        let mut file = SnippetsFile::default();
        let s = Snippet::new("Demo", "echo hi", vec!["test".into()], "");
        file.snippets.push(s.clone());
        save_snippets(&paths, &file).unwrap();
        let loaded = load_snippets(&paths).unwrap();
        assert_eq!(loaded.snippets, vec![s]);
        let mode = std::fs::metadata(&paths.snippets_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let names: Vec<String> = std::fs::read_dir(&paths.data_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.contains(".tmp-")), "leftover tmp in {names:?}");
    }

    #[test]
    fn update_snippets_mutates_under_lock() {
        let (_dir, paths) = temp_paths();
        update_snippets(&paths, |file| {
            file.snippets.push(Snippet::new("A", "echo a", vec![], ""));
            Ok(())
        })
        .unwrap();
        let id = load_snippets(&paths).unwrap().snippets[0].id.clone();
        let len = update_snippets(&paths, |file| {
            file.snippets.retain(|s| s.id != id);
            Ok(file.snippets.len())
        })
        .unwrap();
        assert_eq!(len, 0);
        assert!(load_snippets(&paths).unwrap().snippets.is_empty());
    }
}