//! Entry point. Subcommands:
//!   panel --socket <path>   ratatui panel TUI
//!   bridge-helper <path>    socket helper for the Lua bridge
//!   probe-bridge <socket>   check whether a bridge is alive
//!   init / uninit [--purge] install/uninstall data dir and init.lua marker
//!   version | -V | --version

use rex_snippets::bridge_helper::run_bridge_helper;
use rex_snippets::paths::Paths;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const MARKER_START: &str = "-- >>> rex-snippets managed load >>>";
const MARKER_END: &str = "-- <<< rex-snippets managed load <<<";

fn usage() -> String {
    format!(
        "rex-snippets {VERSION} - snippet manager plugin for Rex\n\n\
USAGE:\n  rex-snippets panel --socket <path>\n  rex-snippets bridge-helper <socket>\n  \
rex-snippets probe-bridge <socket>\n  rex-snippets init\n  rex-snippets uninit [--purge]\n  \
rex-snippets version\n"
    )
}

fn probe_bridge(socket: &str) -> i32 {
    let result = (|| -> Result<(), String> {
        let mut stream = rex_snippets::platform::current()
            .ipc()
            .connect(Path::new(socket))
            .map_err(|e| format!("connect failed: {e}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
        let req = r#"{"id":"probe","method":"ping","params":{}}"#;
        stream
            .write_all(format!("{req}\n").as_bytes())
            .map_err(|e| format!("write failed: {e}"))?;
        stream.flush().map_err(|e| format!("flush failed: {e}"))?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|e| format!("read failed: {e}"))?;
        let v: serde_json::Value = serde_json::from_str(line.trim())
            .map_err(|e| format!("invalid response: {e}"))?;
        if v.get("ok").and_then(|x| x.as_bool()) == Some(true) {
            Ok(())
        } else {
            Err(format!("bridge not ready: {}", line.trim()))
        }
    })();
    match result {
        Ok(()) => {
            println!("ok");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn init() -> i32 {
    let paths = Paths::from_env();
    match paths.ensure_data_dir() {
        Ok(()) => {
            println!("rex-snippets initialized ({})", paths.data_dir.display());
            0
        }
        Err(e) => {
            eprintln!("init failed: {e}");
            1
        }
    }
}

fn strip_marker_block(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len());
    let mut skipping = false;
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let s = line.trim();
        if s == MARKER_START {
            skipping = true;
            changed = true;
            continue;
        }
        if s == MARKER_END {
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

fn uninit(purge: bool) -> i32 {
    let paths = Paths::from_env();
    // Remove the managed block from init.lua.
    if let Ok(text) = std::fs::read_to_string(&paths.init_lua) {
        let (new_text, changed) = strip_marker_block(&text);
        if changed {
            if let Err(e) = std::fs::write(&paths.init_lua, new_text) {
                eprintln!("uninit failed: write {}: {e}", paths.init_lua.display());
                return 1;
            }
        }
    }
    if purge {
        if let Err(e) = std::fs::remove_dir_all(&paths.data_dir) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("uninit failed: remove {}: {e}", paths.data_dir.display());
                return 1;
            }
        }
    }
    println!("rex-snippets uninitialized");
    0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let code = match args.get(1).map(String::as_str) {
        Some("panel") => {
            let mut socket = String::new();
            let mut it = args.iter().skip(2);
            while let Some(a) = it.next() {
                if a == "--socket" {
                    socket = it.next().cloned().unwrap_or_default();
                }
            }
            if socket.is_empty() {
                eprintln!("panel: --socket is required");
                1
            } else {
                rex_snippets::panel::run_panel(&socket)
            }
        }
        Some("bridge-helper") => match args.get(2) {
            Some(sock) => run_bridge_helper(sock),
            None => {
                eprintln!("bridge-helper: socket path is required");
                1
            }
        },
        Some("probe-bridge") => match args.get(2) {
            Some(sock) => probe_bridge(sock),
            None => {
                eprintln!("probe-bridge: socket path is required");
                1
            }
        },
        Some("init") => init(),
        Some("uninit") => uninit(args.iter().any(|a| a == "--purge")),
        Some("version") | Some("-V") | Some("--version") => {
            println!("rex-snippets {VERSION}");
            0
        }
        Some("-h") | Some("--help") | Some("help") => {
            println!("{}", usage());
            0
        }
        _ => {
            eprint!("{}", usage());
            2
        }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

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
}