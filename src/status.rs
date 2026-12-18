//! Whether the global hook is actually receiving input, for the host UI to explain when it is not.
//!
//! Without the hook an overlay never sees the cursor or a key, so a failure has to be visible: a
//! failed `listen` used to print to stderr and end its thread with nothing telling the UI.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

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
    /// macOS: Input Monitoring is not granted. The hook starts once it is; in practice macOS applies a new
    /// grant to the next launch, so the player restarts the game.
    Denied,
    /// macOS: another app holds Secure Event Input (a password field, Terminal's Secure Keyboard
    /// Entry), which cuts every event tap off until it is released.
    SecureInput,
    /// The OS refused the hook for another reason.
    Error,
}

pub const INPUT_STATUS_EVENT: &str = "input-status";

static STATUS: Mutex<InputStatus> = Mutex::new(InputStatus::Ok);
/// Signalled on every change, so a thread can sleep while the status stays in some states (`wait_while`).
static CHANGED: Condvar = Condvar::new();
/// Set when Secure Event Input ends: the KeyUps sent while it was on never reached the tap, so the
/// listener must forget which keys and modifiers it thinks are held (`take_release_held_keys`).
static RELEASE_HELD_KEYS: AtomicBool = AtomicBool::new(false);

fn lock() -> MutexGuard<'static, InputStatus> {
    STATUS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn current() -> InputStatus {
    *lock()
}

/// Blocks while `holds(status)`, so a fallback only runs while the hook cannot do its job.
pub(crate) fn wait_while(holds: fn(InputStatus) -> bool) {
    let _status = CHANGED.wait_while(lock(), |status| holds(*status)).unwrap_or_else(PoisonError::into_inner);
}

pub(crate) fn request_release_held_keys() {
    RELEASE_HELD_KEYS.store(true, Ordering::Relaxed);
}

/// Whether the held keys must be forgotten (once per request). Only ever set on macOS.
pub(crate) fn take_release_held_keys() -> bool {
    RELEASE_HELD_KEYS.swap(false, Ordering::Relaxed)
}

/// Stores the status and emits it, only when it changed.
pub(crate) fn set<R: Runtime>(app: &AppHandle<R>, status: InputStatus) {
    store(app, &mut lock(), status);
}

/// Secure Event Input toggles only between `Ok` and `SecureInput`: it must never hide a failed or
/// missing hook (`Error`, `Denied`) by reporting `Ok` when it ends.
pub(crate) fn set_secure_input<R: Runtime>(app: &AppHandle<R>, secure: bool) {
    let mut stored = lock();
    match (*stored, secure) {
        (InputStatus::Ok, true) => store(app, &mut stored, InputStatus::SecureInput),
        (InputStatus::SecureInput, false) => store(app, &mut stored, InputStatus::Ok),
        _ => {}
    }
}

/// Emits under the lock, so two writers cannot emit in the opposite order to how they stored.
fn store<R: Runtime>(app: &AppHandle<R>, stored: &mut InputStatus, status: InputStatus) {
    if *stored == status {
        return;
    }
    *stored = status;
    CHANGED.notify_all();
    eprintln!("[deskguards-input] status: {status:?}");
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
