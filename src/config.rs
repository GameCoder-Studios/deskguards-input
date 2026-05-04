use std::collections::HashSet;
use serde::{Deserialize, Serialize};

/// Configuration injected by the game at plugin startup.
/// Key sets are passed here so the library has no hardcoded gameplay values.
/// `bad_keys` and `complete_keys` use the canonical key name strings returned
/// by `classifier::key_name()`, which mirrors rdev's Debug representation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputGuardConfig {
    /// Keys that resolve to InputAction::Bad (e.g. Backspace, arrow keys).
    pub bad_keys: HashSet<String>,
    /// Keys that resolve to InputAction::Complete and can trigger a super attack.
    pub complete_keys: HashSet<String>,
    /// Maximum input-action events emitted per second. Bursts above this are dropped.
    pub max_keys_per_second: u32,
    /// Minimum milliseconds between global-mousemove emissions (IPC throttle).
    pub mousemove_throttle_ms: u64,
}

impl Default for InputGuardConfig {
    fn default() -> Self {
        Self {
            bad_keys: ["Backspace", "Delete", "LeftArrow", "RightArrow", "UpArrow", "DownArrow"]
                .iter()
                .map(|&s| s.to_owned())
                .collect(),
            complete_keys: ["Return", "KpReturn", "Dot", "SemiColon"]
                .iter()
                .map(|&s| s.to_owned())
                .collect(),
            max_keys_per_second: 15,
            mousemove_throttle_ms: 8,
        }
    }
}
