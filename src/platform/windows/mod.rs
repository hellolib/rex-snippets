pub mod fs;
pub mod ipc;
pub mod signal;

use crate::platform::traits::{
    FileSystem, LocalIpc, Platform, SignalHandler, UrlOpener,
};
use fs::WindowsFileSystem;
use ipc::WindowsLocalIpc;
use signal::WindowsSignalHandler;
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct WindowsUrlOpener;

impl UrlOpener for WindowsUrlOpener {
    fn open(&self, url: &str) -> Result<(), String> {
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

pub(crate) fn runtime_dir(_xdg_runtime_dir: Option<&Path>, home: &Path) -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Local"));
    base.join("Temp").join("rex-snippets")
}

pub struct WindowsPlatform {
    fs: WindowsFileSystem,
    ipc: WindowsLocalIpc,
    signals: WindowsSignalHandler,
    urls: WindowsUrlOpener,
}

impl WindowsPlatform {
    pub fn new() -> Self {
        Self {
            fs: WindowsFileSystem::new(),
            ipc: WindowsLocalIpc::new(),
            signals: WindowsSignalHandler::new(),
            urls: WindowsUrlOpener,
        }
    }
}

impl Platform for WindowsPlatform {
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
    Arc::new(WindowsPlatform::new())
}