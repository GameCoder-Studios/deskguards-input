mod classifier;
mod plugin;
mod rate_limiter;
mod status;
#[cfg(target_os = "macos")]
mod macos_access;

pub mod config;

pub use config::InputGuardConfig;
pub use plugin::init;
pub use status::{current as current_status, InputStatus, INPUT_STATUS_EVENT};

/// Opens the OS page where the player grants the hook (macOS: System Settings, Input Monitoring).
/// Elsewhere there is no such page and this reports so.
pub fn open_access_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return macos_access::open_input_monitoring_settings();
    #[cfg(not(target_os = "macos"))]
    Err("no input-access settings on this platform".to_string())
}
