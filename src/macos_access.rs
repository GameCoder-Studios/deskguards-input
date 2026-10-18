//! macOS gates on a global event tap: Input Monitoring (TCC) and Secure Event Input.
//!
//! Input Monitoring is granted per code signature, so an unsigned dev build is asked again after each
//! rebuild, and under `tauri dev` the grant goes to the terminal that launched it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Runtime};

use crate::status::{self, InputStatus};

const ACCESS_POLL: Duration = Duration::from_secs(2);
const SECURE_INPUT_POLL: Duration = Duration::from_secs(1);

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
}

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn IsSecureEventInputEnabled() -> bool;
}

/// Set when Secure Event Input ends: the KeyUps sent while it was on never reached the tap, so the
/// listener must forget which keys and modifiers it thinks are held.
pub static RELEASE_HELD_KEYS: AtomicBool = AtomicBool::new(false);

/// Blocks until Input Monitoring is granted. The first check shows the system prompt once; after
/// that the status stays `Denied` and the poll waits for the player to flip the switch in System
/// Settings. A grant usually takes effect without a relaunch, so the hook then starts by itself.
pub fn wait_for_listen_access<R: Runtime>(app: &AppHandle<R>) {
    if unsafe { CGPreflightListenEventAccess() } {
        return;
    }
    unsafe { CGRequestListenEventAccess() };
    status::set(app, InputStatus::Denied);
    while !unsafe { CGPreflightListenEventAccess() } {
        std::thread::sleep(ACCESS_POLL);
    }
    status::set(app, InputStatus::Ok);
}

/// Watches Secure Event Input for the life of the process.
pub fn spawn_secure_input_watch<R: Runtime>(app: AppHandle<R>) {
    std::thread::spawn(move || {
        let mut was_secure = false;
        loop {
            let secure = unsafe { IsSecureEventInputEnabled() };
            if secure != was_secure {
                on_secure_input_changed(&app, secure);
                was_secure = secure;
            }
            std::thread::sleep(SECURE_INPUT_POLL);
        }
    });
}

fn on_secure_input_changed<R: Runtime>(app: &AppHandle<R>, secure: bool) {
    if secure {
        status::set(app, InputStatus::SecureInput);
        return;
    }
    RELEASE_HELD_KEYS.store(true, Ordering::Relaxed);
    status::set(app, InputStatus::Ok);
}
