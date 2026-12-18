//! macOS gates on a global event tap: Input Monitoring (TCC) and Secure Event Input.
//!
//! Input Monitoring is granted per code signature, so an unsigned dev build is asked again after each
//! rebuild, and under `tauri dev` the grant goes to the terminal that launched it.

use std::path::PathBuf;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use core_graphics::event::CGEvent;
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::plugin::{MouseMovePayload, MOUSE_MOVE_EVENT};

use crate::status::{self, InputStatus};

const ACCESS_POLL: Duration = Duration::from_secs(2);
const SECURE_INPUT_POLL: Duration = Duration::from_secs(1);
/// ~60 Hz: the hover hit-test needs no more, and the poll runs only while the tap is out.
const CURSOR_POLL_MIN: Duration = Duration::from_millis(16);


#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
}

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn IsSecureEventInputEnabled() -> bool;
}


/// Input Monitoring's own page in System Settings (macOS 12+ accepts the `Privacy_ListenEvent` anchor).
const INPUT_MONITORING_SETTINGS: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent";

/// Opens System Settings at Input Monitoring, where the player turns the game on.
pub fn open_input_monitoring_settings() -> Result<(), String> {
    let status = std::process::Command::new("/usr/bin/open").arg(INPUT_MONITORING_SETTINGS).status().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(format!("open exited with {status}")) }
}

/// Set by the host (`request_access`) once the player is ready to be asked; the listener waits on it.
static ACCESS_REQUESTED: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// The host is ready for the Input Monitoring prompt (tutorial done, a character exists). Idempotent.
pub fn request_access() {
    let (requested, wake) = &ACCESS_REQUESTED;
    *requested.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
    wake.notify_all();
}

fn wait_until_requested() {
    let (requested, wake) = &ACCESS_REQUESTED;
    let mut asked = requested.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    while !*asked {
        asked = wake.wait(asked).unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

/// Blocks until Input Monitoring is granted. Without it the status is `NotAsked` until the host calls
/// `request_access`: granting needs a game restart, which must not land in the middle of the tutorial.
/// Then the system prompt, which has its own "Open System Settings" button (the in-game notice offers the
/// page too, for a player who dismissed it). After that the status stays `Denied` and the poll waits.
pub fn wait_for_listen_access<R: Runtime>(app: &AppHandle<R>) {
    if unsafe { CGPreflightListenEventAccess() } {
        return;
    }
    status::set(app, InputStatus::NotAsked);
    wait_until_requested();
    if unsafe { CGPreflightListenEventAccess() } {
        status::set(app, InputStatus::Ok);
        return;
    }
    forget_grants_of_previous_builds(app);
    unsafe { CGRequestListenEventAccess() };
    status::set(app, InputStatus::Denied);
    while !unsafe { CGPreflightListenEventAccess() } {
        std::thread::sleep(ACCESS_POLL);
    }
    status::set(app, InputStatus::Ok);
}

/// macOS keeps an ad-hoc build's grant under that build's code hash, and every build has a new one. After
/// an update the old entry still shows as ON in System Settings but no longer applies, and macOS shows no
/// prompt because the app is "already listed". So the first time a build asks, its stale entries are
/// removed (`tccutil reset`, allowed for any app without privileges) and the prompt appears again. A
/// build that already asked keeps its answer: a deliberate Deny is not asked again at every launch.
fn forget_grants_of_previous_builds<R: Runtime>(app: &AppHandle<R>) {
    let (Some(marker), Some(build)) = (asked_marker(app), build_identity()) else { return };
    if !needs_reset(std::fs::read_to_string(&marker).ok().as_deref(), &build) {
        return;
    }
    let bundle_id = &app.config().identifier;
    match std::process::Command::new("/usr/bin/tccutil").args(["reset", "ListenEvent", bundle_id]).output() {
        Ok(out) if out.status.success() => eprintln!("[deskguards-input] cleared previous builds' Input Monitoring entries"),
        Ok(out) => eprintln!("[deskguards-input] tccutil reset failed: {}", String::from_utf8_lossy(&out.stderr).trim()),
        Err(error) => eprintln!("[deskguards-input] could not run tccutil: {error}"),
    }
    if let Some(dir) = marker.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&marker, &build);
}

/// Which build last asked for Input Monitoring, in the app's data dir.
fn asked_marker<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|dir| dir.join("input-access-asked.txt"))
}

/// The running executable's size and modification time: changes with every build Steam installs.
fn build_identity() -> Option<String> {
    let metadata = std::env::current_exe().ok()?.metadata().ok()?;
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(format!("{}-{modified}", metadata.len()))
}

fn needs_reset(asked_by: Option<&str>, build: &str) -> bool {
    asked_by.map(str::trim) != Some(build)
}

/// While the tap delivers no mouse moves (Input Monitoring not granted yet, or the tap failed), polls the
/// cursor and emits `global-mousemove` itself. Reading the cursor position needs no permission, and
/// without it the overlay would never learn the cursor left an open window: it would stay
/// non-click-through over the whole desktop, System Settings included. Keys still need the tap. Not during
/// Secure Event Input, which cuts keys only (the tap still reports the mouse). Sleeps while the hook works.
pub fn spawn_cursor_poll<R: Runtime>(app: AppHandle<R>, throttle: Duration) {
    let interval = throttle.max(CURSOR_POLL_MIN);
    std::thread::spawn(move || {
        let Ok(source) = CGEventSource::new(CGEventSourceStateID::CombinedSessionState) else { return };
        let mut last: Option<(f64, f64)> = None;
        loop {
            if tap_reports_the_mouse(status::current()) {
                last = None;
                status::wait_while(tap_reports_the_mouse);
                continue;
            }
            std::thread::sleep(interval);
            let Some(point) = cursor_location(&source) else { continue };
            if last.is_none() {
                eprintln!("[deskguards-input] tap unavailable: polling the cursor ({:?})", status::current());
            }
            if last == Some(point) {
                continue;
            }
            last = Some(point);
            let _ = app.emit(MOUSE_MOVE_EVENT, MouseMovePayload { x: point.0, y: point.1 });
        }
    });
}

fn tap_reports_the_mouse(status: InputStatus) -> bool {
    matches!(status, InputStatus::Ok | InputStatus::SecureInput)
}

/// The cursor in global points, top-left origin, the same space as the tap's `MouseMoved`.
fn cursor_location(source: &CGEventSource) -> Option<(f64, f64)> {
    let point = CGEvent::new(source.clone()).ok()?.location();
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
    if !secure {
        status::request_release_held_keys();
    }
    status::set_secure_input(app, secure);
}

#[cfg(test)]
mod tests {
    use super::needs_reset;

    #[test]
    fn a_new_build_clears_old_grants_once() {
        assert!(needs_reset(None, "93191680-1792527000"));
        assert!(needs_reset(Some("93191680-1792000000"), "93191680-1792527000"));
        assert!(!needs_reset(Some("93191680-1792527000\n"), "93191680-1792527000"));
    }
}
