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
    /// Maximum input-action events emitted per second, keys, clicks and gamepad presses together. Bursts above
    /// this are dropped.
    pub max_keys_per_second: u32,
    /// Minimum milliseconds between global-mousemove emissions (IPC throttle). The last position of a movement
    /// always arrives (trailing edge), so this only bounds the rate: every event is an IPC hop through the
    /// webview and a hover pass on the host's main thread, for a cursor move anywhere on the desktop. A host
    /// that draws at a known frame rate can set it to that rate's frame time (a faster hover is never seen).
    pub mousemove_throttle_ms: u64,
    /// Gamepad presses (Windows). Read only while `set_gamepad_enabled(true)`; off until the host says so.
    pub gamepad: GamepadConfig,
}

/// How gamepad input becomes input actions. Control names are the plugin's own (`gamepad::Control::name`),
/// never SDL's strings: SDL calls the south button "a" on every layout.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GamepadConfig {
    /// Controls that resolve to "complete" (a super when momentum is full).
    pub complete_controls: HashSet<String>,
    /// Controls that resolve to "bad". Everything else is "normal".
    pub bad_controls: HashSet<String>,
    /// A stick enters a direction past this radius (0-1) and leaves it below `stick_leave_radius`.
    pub stick_enter_radius: f32,
    pub stick_leave_radius: f32,
    /// How many directions a stick has (4: up / right / down / left). A full circle counts this many presses.
    pub stick_directions: u32,
    /// How far (degrees) a stick must pass a direction's border before it counts as a new direction.
    pub stick_sector_hysteresis_deg: f32,
    /// One stick counts at most one direction change per this many ms, so spinning it cannot out-hit typing.
    pub stick_min_interval_ms: u64,
    /// A trigger is pressed past this (0-1) and released below `trigger_release`.
    pub trigger_press: f32,
    pub trigger_release: f32,
    /// The same control on two pads within this window counts once (one pad seen through two routes).
    pub duplicate_window_ms: u64,
    /// SDL's HIDAPI drivers (PlayStation / Switch read directly). Off: they can write to a controller or hold
    /// it open, and RawInput still reads those pads.
    pub use_hidapi: bool,
    /// How often the gamepad thread drains SDL's queue. SDL's own wait costs ~8× the CPU of an 8 ms poll.
    pub poll_interval_ms: u64,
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
            gamepad: GamepadConfig::default(),
        }
    }
}

impl Default for GamepadConfig {
    fn default() -> Self {
        Self {
            complete_controls: ["south", "right_trigger"].iter().map(|&s| s.to_owned()).collect(),
            bad_controls: HashSet::new(),
            stick_enter_radius: 0.5,
            stick_leave_radius: 0.35,
            stick_directions: 4,
            stick_sector_hysteresis_deg: 10.0,
            stick_min_interval_ms: 300,
            trigger_press: 0.5,
            trigger_release: 0.3,
            duplicate_window_ms: 40,
            use_hidapi: false,
            poll_interval_ms: 8,
        }
    }
}
