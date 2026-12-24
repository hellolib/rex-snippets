pub mod traits;
pub use traits::*;

#[cfg(unix)]
mod unix;

#[cfg(unix)]
pub(crate) use unix::platform;

#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "windows")]
pub(crate) use windows::platform;

use std::sync::{Arc, OnceLock};

static PLATFORM: OnceLock<Arc<dyn Platform>> = OnceLock::new();

/// The process-wide platform implementation for the host OS.
pub fn current() -> &'static dyn Platform {
    PLATFORM.get_or_init(default_platform).as_ref()
}

fn default_platform() -> Arc<dyn Platform> {
    #[cfg(any(unix, target_os = "windows"))]
    {
        platform()
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        compile_error!("rex-snippets currently supports Linux, macOS and Windows only")
    }
}