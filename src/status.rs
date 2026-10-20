//! Whether the global hook is actually receiving input, for the host UI to explain when it is not.
//!
//! Without the hook an overlay never sees the cursor or a key, so a failure has to be visible: a
//! failed `listen` used to print to stderr and end its thread with nothing telling the UI.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};

/// Emitted as the `input-status` event on every change, and readable at any time with [`current`]
/// (the first change can fire before the UI subscribes).
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum InputStatus {
    /// The hook is installed (or being installed); input flows.
    Ok,
    /// macOS: Input Monitoring is missing and the host has not asked for it yet (`request_access`): the
    /// first launch defers the system prompt until the player is ready to play, so granting it (which
    /// needs a restart) cannot cut into the tutorial or character creation.
    NotAsked,
    /// macOS: Input Monitoring is not granted. The hook starts by itself once it is.
    Denied,
    /// macOS: another app holds Secure Event Input (a password field, Terminal's Secure Keyboard
    /// Entry), which cuts every event tap off until it is released.
    SecureInput,
    /// The OS refused the hook for another reason.
    Error,
}

pub const INPUT_STATUS_EVENT: &str = "input-status";

static STATUS: Mutex<InputStatus> = Mutex::new(InputStatus::Ok);

pub fn current() -> InputStatus {
    STATUS.lock().map_or(InputStatus::Ok, |status| *status)
}

/// Stores the status and emits it, only when it changed.
pub(crate) fn set<R: Runtime>(app: &AppHandle<R>, status: InputStatus) {
    let Ok(mut stored) = STATUS.lock() else { return };
    if *stored == status {
        return;
    }
    *stored = status;
    drop(stored);
    eprintln!("[typelords-input] status: {status:?}");
    let _ = app.emit(INPUT_STATUS_EVENT, status);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_serialize_as_the_ui_reads_them() {
        let names: Vec<String> = [InputStatus::Ok, InputStatus::NotAsked, InputStatus::Denied, InputStatus::SecureInput, InputStatus::Error]
            .iter()
            .map(|s| serde_json::to_string(s).unwrap())
            .collect();
        assert_eq!(names, ["\"ok\"", "\"not-asked\"", "\"denied\"", "\"secure-input\"", "\"error\""]);
    }
}
