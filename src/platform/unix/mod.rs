pub mod fs;
pub mod ipc;
pub mod signal;

use crate::platform::traits::{FileSystem, LocalIpc, Platform, SignalHandler, UrlOpener};
use fs::UnixFileSystem;
use ipc::UnixLocalIpc;
use signal::UnixSignalHandler;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct UnixUrlOpener;

impl UnixUrlOpener {
    fn program() -> &'static str {
        #[cfg(target_os = "macos")]
        {
            "open"
        }
        #[cfg(not(target_os = "macos"))]
        {
            "xdg-open"
        }
    }
}

impl UrlOpener for UnixUrlOpener {
    fn open(&self, url: &str) -> Result<(), String> {
        let mut child = std::process::Command::new(Self::program())
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

pub(crate) fn runtime_dir(xdg_runtime_dir: Option<&Path>, _home: &Path) -> PathBuf {
    match xdg_runtime_dir {
        Some(dir) => dir.join("rex-snippets"),
        None => std::env::temp_dir().join(format!("rex-snippets-{}", unsafe { libc::getuid() })),
    }
}

pub struct UnixPlatform {
    fs: UnixFileSystem,
    ipc: UnixLocalIpc,
    signals: UnixSignalHandler,
    urls: UnixUrlOpener,
}

impl UnixPlatform {
    pub fn new() -> Self {
        Self {
            fs: UnixFileSystem::new(),
            ipc: UnixLocalIpc::new(),
            signals: UnixSignalHandler::new(),
            urls: UnixUrlOpener,
        }
    }
}

impl Platform for UnixPlatform {
    fn fs(&self) -> &dyn FileSystem {
        &self.fs
    }

    fn ipc(&self) -> &dyn LocalIpc {
        &self.ipc
    }

    fn signals(&self) -> &dyn SignalHandler {
        &self.signals
    }

    fn urls(&self) -> &dyn UrlOpener {
        &self.urls
    }

    fn runtime_dir(&self, xdg_runtime_dir: Option<&Path>, home: &Path) -> PathBuf {
        runtime_dir(xdg_runtime_dir, home)
    }
}

pub fn platform() -> Arc<dyn Platform> {
    Arc::new(UnixPlatform::new())
}