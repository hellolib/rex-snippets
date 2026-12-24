//! Data-dir, plugin-Lua and init.lua marker management used by `init`/`uninit`/`presence`.

use crate::paths::Paths;
use crate::platform::current;
use std::path::Path;

pub const INIT_LUA_START: &str = "-- >>> rex-snippets managed load >>>";
pub const INIT_LUA_END: &str = "-- <<< rex-snippets managed load <<<";
const INIT_LUA_BODY: &str = "require(\"rex-snippets\").setup{}";

const PLUGIN_INIT_LUA: &str = include_str!("../lua/init.lua");
const PLUGIN_BRIDGE_LUA: &str = include_str!("../lua/bridge.lua");

pub fn ensure_data_dir(paths: &Paths) -> Result<(), String> {
    current()
        .fs()
        .ensure_private_dir(&paths.data_dir)
        .map_err(|e| format!("create data dir failed: {e}"))
}

/// Write the embedded Lua plugin next to the data dir so Rex can load it even
/// when the installer script was not the one that put it there (Windows and
/// manual binary installs).
pub fn install_plugin_lua(paths: &Paths) -> Result<(), String> {
    let fs = current().fs();
    fs.ensure_private_dir(&paths.code_dir)
        .map_err(|e| format!("create code dir failed: {e}"))?;
    for (name, content) in [
        ("init.lua", PLUGIN_INIT_LUA),
        ("bridge.lua", PLUGIN_BRIDGE_LUA),
    ] {
        let target = paths.code_dir.join(name);
        let existing = fs
            .read_to_string_if_exists(&target)
            .map_err(|e| format!("read {} failed: {e}", target.display()))?;
        if existing.as_deref() == Some(content) {
            continue;
        }
        fs.write_atomic(&target, content.as_bytes(), 0o644)
            .map_err(|e| format!("write {} failed: {e}", target.display()))?;
    }
    Ok(())
}

/// Ensure `paths.init_lua` carries the managed `require("rex-snippets")` block.
pub fn ensure_init_lua(paths: &Paths) -> Result<(), String> {
    let fs = current().fs();
    let actual = fs.resolve_symlink_target(&paths.init_lua);
    let existing = fs
        .read_to_string_if_exists(&actual)
        .map_err(|e| format!("read {} failed: {e}", actual.display()))?
        .unwrap_or_default();
    if existing.contains(INIT_LUA_START) && existing.contains(INIT_LUA_END) {
        return Ok(());
    }
    let mode = fs.mode(&actual).unwrap_or(0o644);
    let mut content = existing;
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(INIT_LUA_START);
    content.push('\n');
    content.push_str(INIT_LUA_BODY);
    content.push('\n');
    content.push_str(INIT_LUA_END);
    content.push('\n');
    if let Some(parent) = actual.parent() {
        fs.ensure_private_dir(parent)
            .map_err(|e| format!("create {} failed: {e}", parent.display()))?;
    }
    fs.write_atomic(&actual, content.as_bytes(), mode)
        .map_err(|e| format!("write {} failed: {e}", actual.display()))
}

pub fn strip_marker_block(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len());
    let mut skipping = false;
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let s = line.trim();
        if s == INIT_LUA_START {
            skipping = true;
            changed = true;
            continue;
        }
        if s == INIT_LUA_END {
            skipping = false;
            changed = true;
            continue;
        }
        if !skipping {
            out.push_str(line);
        }
    }
    (out, changed)
}

/// Remove the managed block from init.lua; optionally purge the data dir.
pub fn uninit(paths: &Paths, purge: bool) -> Result<(), String> {
    let fs = current().fs();
    if let Ok(text) = fs.read_to_string_if_exists(&paths.init_lua) {
        if let Some(text) = text {
            let (new_text, changed) = strip_marker_block(&text);
            if changed {
                let mode = fs.mode(&paths.init_lua).unwrap_or(0o644);
                fs.write_atomic(&paths.init_lua, new_text.as_bytes(), mode)
                    .map_err(|e| format!("write {} failed: {e}", paths.init_lua.display()))?;
            }
        }
    }
    if purge {
        if paths.data_dir.exists() {
            std::fs::remove_dir_all(&paths.data_dir)
                .map_err(|e| format!("remove {} failed: {e}", paths.data_dir.display()))?;
        }
    }
    Ok(())
}

pub fn ensure_ready(paths: &Paths) -> Result<(), String> {
    ensure_data_dir(paths)?;
    install_plugin_lua(paths)?;
    ensure_init_lua(paths)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let vars = vec![
            ("HOME".to_string(), dir.path().to_string_lossy().into_owned()),
            (
                "REX_SNIPPETS_DATA_DIR".to_string(),
                dir.path().join("data").to_string_lossy().into_owned(),
            ),
        ];
        (dir, Paths::resolve(&vars))
    }

    #[test]
    fn strip_marker_block_removes_only_managed_lines() {
        let input = "require(\"ssh\")\n-- >>> rex-snippets managed load >>>\nrequire(\"rex-snippets\").setup{}\n-- <<< rex-snippets managed load <<<\nrequire(\"rex-ssh\").setup{}\n";
        let (out, changed) = strip_marker_block(input);
        assert!(changed);
        assert_eq!(out, "require(\"ssh\")\nrequire(\"rex-ssh\").setup{}\n");
    }

    #[test]
    fn strip_marker_block_noop_without_markers() {
        let (out, changed) = strip_marker_block("require(\"ssh\")\n");
        assert!(!changed);
        assert_eq!(out, "require(\"ssh\")\n");
    }

    #[test]
    fn embedded_plugin_lua_matches_repo_files() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("lua");
        assert_eq!(
            PLUGIN_INIT_LUA,
            std::fs::read_to_string(root.join("init.lua")).unwrap()
        );
        assert_eq!(
            PLUGIN_BRIDGE_LUA,
            std::fs::read_to_string(root.join("bridge.lua")).unwrap()
        );
    }

    #[test]
    fn uninit_strips_marker_and_keeps_data_unless_purge() {
        let (_dir, paths) = temp_paths();
        ensure_ready(&paths).unwrap();
        uninit(&paths, false).unwrap();
        let lua = std::fs::read_to_string(&paths.init_lua).unwrap();
        assert!(!lua.contains(INIT_LUA_START));
        assert!(paths.data_dir.exists());
        uninit(&paths, true).unwrap();
        assert!(!paths.data_dir.exists());
    }

    #[test]
    fn ensure_ready_writes_plugin_lua_and_marker_once() {
        let (_dir, paths) = temp_paths();
        ensure_ready(&paths).unwrap();
        let init = std::fs::read_to_string(paths.code_dir.join("init.lua")).unwrap();
        assert!(init.contains("rex-snippets"));
        let lua = std::fs::read_to_string(&paths.init_lua).unwrap();
        assert!(lua.contains(INIT_LUA_START) && lua.contains(INIT_LUA_END));
        ensure_ready(&paths).unwrap();
        let lua_again = std::fs::read_to_string(&paths.init_lua).unwrap();
        assert_eq!(lua, lua_again, "managed block must be idempotent");
    }
}