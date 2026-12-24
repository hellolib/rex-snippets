use crate::model::{SettingsFile, SnippetsFile, DATA_VERSION};
use crate::paths::Paths;
use crate::platform::current;
use crate::platform::traits::FileLock;
use std::path::Path;
use std::time::Duration;

pub struct FileLockGuard {
    _lock: Box<dyn FileLock>,
}

impl FileLockGuard {
    pub fn acquire(lock_path: &Path) -> std::io::Result<Self> {
        let lock = current()
            .fs()
            .lock_exclusive(lock_path, Duration::from_secs(3))?;
        Ok(Self { _lock: lock })
    }
}

pub fn atomic_write(path: &Path, data: &[u8], mode: u32) -> std::io::Result<()> {
    current().fs().write_atomic(path, data, mode)
}

pub fn json_atomic_write<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|e| format!("serialize failed: {e}"))?;
    bytes.push(b'\n');
    atomic_write(path, &bytes, 0o600).map_err(|e| format!("write {} failed: {e}", path.display()))
}

pub fn load_snippets(paths: &Paths) -> Result<SnippetsFile, String> {
    match current().fs().read_to_string_if_exists(&paths.snippets_file) {
        Ok(Some(text)) if !text.trim().is_empty() => {
            let mut file: SnippetsFile = serde_json::from_str(&text)
                .map_err(|e| format!("parse {} failed: {e}", paths.snippets_file.display()))?;
            if file.version == 0 {
                file.version = DATA_VERSION;
            }
            Ok(file)
        }
        Ok(_) => Ok(SnippetsFile::default()),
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
    match current().fs().read_to_string_if_exists(&paths.settings_file) {
        Ok(Some(text)) if !text.trim().is_empty() => serde_json::from_str(&text)
            .map_err(|e| format!("parse {} failed: {e}", paths.settings_file.display())),
        Ok(_) => Ok(SettingsFile::default()),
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&paths.snippets_file)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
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