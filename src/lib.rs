mod classifier;
mod mouse_coalescer;
mod plugin;
mod rate_limiter;
mod status;
#[cfg(target_os = "macos")]
mod macos_access;

pub mod config;

pub use config::InputGuardConfig;
pub use plugin::init;
pub use status::{current as current_status, InputStatus};

/// The host is ready for the access prompt (macOS: Input Monitoring). Until then a launch without access
/// stays `NotAsked`, with no prompt. Elsewhere access needs no prompt and this does nothing.
pub fn request_access() {
    #[cfg(target_os = "macos")]
    macos_access::request_access();
}

/// Opens the OS page where the player grants the hook (macOS: System Settings, Input Monitoring).
/// Elsewhere there is no such page and this reports so.
pub fn open_access_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return macos_access::open_input_monitoring_settings();
    #[cfg(not(target_os = "macos"))]
    Err("no input-access settings on this platform".to_string())
}
