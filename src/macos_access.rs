//! macOS gates on a global event tap: Input Monitoring (TCC) and Secure Event Input.
//!
//! Input Monitoring is granted per code signature, so an unsigned dev build is asked again after each
//! rebuild, and under `tauri dev` the grant goes to the terminal that launched it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use core_graphics::event::CGEvent;
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};

use crate::status::{self, InputStatus};

const ACCESS_POLL: Duration = Duration::from_secs(2);
const SECURE_INPUT_POLL: Duration = Duration::from_secs(1);
/// ~60 Hz: the hover hit-test needs no more, and the poll runs only while the tap is out.
const CURSOR_POLL_MIN: Duration = Duration::from_millis(16);

#[derive(Serialize, Clone)]
struct CursorPayload {
    x: f64,
    y: f64,
}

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

/// While the tap delivers nothing (Input Monitoring denied, Secure Event Input on), polls the cursor and
/// emits `global-mousemove` itself. Reading the cursor position needs no permission, and without it the
/// overlay would never learn the cursor left an open window: it would stay non-click-through over the
/// whole desktop, System Settings included. Keys still need the tap.
pub fn spawn_cursor_poll<R: Runtime>(app: AppHandle<R>, throttle: Duration) {
    let interval = throttle.max(CURSOR_POLL_MIN);
    std::thread::spawn(move || {
        let mut last: Option<(f64, f64)> = None;
        loop {
            std::thread::sleep(interval);
            if status::current() == InputStatus::Ok {
                last = None;
                continue;
            }
            let Some(point) = cursor_location() else { continue };
            if last.is_none() {
                eprintln!("[typelords-input] tap unavailable: polling the cursor ({:?})", status::current());
            }
            if last == Some(point) {
                continue;
            }
            last = Some(point);
            let _ = app.emit("global-mousemove", CursorPayload { x: point.0, y: point.1 });
        }
    });
}

/// The cursor in global points, top-left origin, the same space as the tap's `MouseMoved`.
fn cursor_location() -> Option<(f64, f64)> {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
    let point = CGEvent::new(source).ok()?.location();
    Some((point.x, point.y))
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
