//! Platform capability traits. Business modules depend on these traits (through
//! `crate::platform::current()`), never on a concrete OS module.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Opaque ownership token for a held file lock. Dropping it releases the lock.
pub trait FileLock: Send + Sync {}

/// Secure file-system operations used by panel state files.
pub trait FileSystem: Send + Sync {
    fn read_to_string(&self, path: &Path) -> std::io::Result<String>;
    fn read_to_string_if_exists(&self, path: &Path) -> std::io::Result<Option<String>>;
    fn write_atomic(&self, path: &Path, data: &[u8], mode: u32) -> std::io::Result<()>;
    fn ensure_private_dir(&self, path: &Path) -> std::io::Result<()>;
    fn remove_file(&self, path: &Path) -> std::io::Result<()>;
    fn lock_exclusive(
        &self,
        lock_path: &Path,
        timeout: Duration,
    ) -> std::io::Result<Box<dyn FileLock>>;
    fn resolve_symlink_target(&self, path: &Path) -> PathBuf;
    fn mode(&self, path: &Path) -> Option<u32>;
}

pub trait IpcStream: Read + Write + Send {
    fn clone_stream(&self) -> std::io::Result<Box<dyn IpcStream>>;
    fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()>;
    fn set_write_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()>;
}

pub trait IpcListener: Send {
    fn accept_stream(&self) -> std::io::Result<Box<dyn IpcStream>>;
    fn set_nonblocking_listener(&self, nonblocking: bool) -> std::io::Result<()>;
}

/// Local control socket capability used by the panel/bridge protocol.
pub trait LocalIpc: Send + Sync {
    fn prepare_runtime_dir(&self, dir: &Path) -> Result<(), String>;
    fn connect(&self, socket: &Path) -> std::io::Result<Box<dyn IpcStream>>;
    fn bind_listener(&self, socket: &Path) -> std::io::Result<Box<dyn IpcListener>>;
}

pub trait UrlOpener: Send + Sync {
    fn open(&self, url: &str) -> Result<(), String>;
}

pub trait SignalHandler: Send + Sync {
    fn install_shutdown_handlers(&self);
    fn shutdown_requested(&self) -> bool;
}

/// Aggregate of all platform capabilities.
pub trait Platform: Send + Sync {
    fn fs(&self) -> &dyn FileSystem;
    fn ipc(&self) -> &dyn LocalIpc;
    fn signals(&self) -> &dyn SignalHandler;
    fn urls(&self) -> &dyn UrlOpener;
    fn runtime_dir(&self, xdg_runtime_dir: Option<&Path>, home: &Path) -> PathBuf;
}