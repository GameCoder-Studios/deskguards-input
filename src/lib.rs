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
