use std::{
    collections::HashSet,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rdev::{listen, Event, EventType, Key};
use serde::Serialize;
use tauri::{
    plugin::{Builder, TauriPlugin},
    AppHandle, Emitter, Runtime,
};

use crate::{
    classifier,
    config::InputGuardConfig,
    rate_limiter::SlidingWindowRateLimiter,
    status::{self, InputStatus},
};

// ── Tauri event payloads ──────────────────────────────────────────────────────

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct InputActionPayload {
    action: String,
    /// Wall-clock ms (Unix epoch) captured when the rate limiter admitted this
    /// keystroke — NOT when the consumer happens to process the IPC event. A
    /// consumer that timestamps its own event log should stamp from this value
    /// instead of its own clock, since IPC delivery can lag and bunch up admits
    /// that were really evenly spaced.
    timestamp_ms: u64,
}

/// Wall-clock milliseconds since the Unix epoch — comparable to JS `Date.now()`
/// on the same machine, unlike `Instant` (monotonic-only, no epoch meaning).
fn wall_clock_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Serialize, Clone)]
struct MouseMovePayload {
    x: f64,
    y: f64,
}

// ── Plugin entry point ────────────────────────────────────────────────────────

/// Initialise the typelords-input plugin with the given configuration.
///
/// Spawns a background thread that installs rdev low-level input hooks and
/// emits Tauri events. The thread runs for the lifetime of the process.
///
/// # Emitted Tauri events
/// - `input-action`      `{ action: "normal" | "bad" | "complete", timestampMs: u64 }` — `timestampMs` is the
///   wall-clock admit time (Unix epoch ms), not IPC-delivery time
/// - `global-mousemove`  `{ x: f64, y: f64 }` — throttled
/// - `scale-change`      `i32` (+1 or -1) — Ctrl+Alt+±
/// - `input-status`      `"ok" | "denied" | "secure-input" | "error"` — on change, see `status.rs`
pub fn init<R: Runtime>(config: InputGuardConfig) -> TauriPlugin<R> {
    Builder::new("typelords-input")
        .setup(move |app, _api| {
            let handle = app.clone();
            std::thread::spawn(move || run_listener(handle, config));
            Ok(())
        })
        .build()
}

// ── rdev listener ─────────────────────────────────────────────────────────────

fn run_listener<R: Runtime>(app: AppHandle<R>, config: InputGuardConfig) {
    #[cfg(target_os = "macos")]
    {
        crate::macos_access::spawn_cursor_poll(app.clone(), Duration::from_millis(config.mousemove_throttle_ms));
        crate::macos_access::wait_for_listen_access(&app);
        crate::macos_access::spawn_secure_input_watch(app.clone());
    }
    let status_app = app.clone();
    let throttle = Duration::from_millis(config.mousemove_throttle_ms);

    // All state is owned by this thread — rdev calls the callback sequentially.
    let mut held: HashSet<String> = HashSet::new();
    let mut ctrl = false;
    let mut alt = false;

    let mut rate_limiter = SlidingWindowRateLimiter::new(config.max_keys_per_second);

    // Mouse throttle: Option so the first event always fires.
    let mut last_mouse: Option<Instant> = None;

    let callback = move |event: Event| {
        if released_by_secure_input() {
            held.clear();
            ctrl = false;
            alt = false;
        }
        match event.event_type {
            // ── Key press ────────────────────────────────────────────────────
            EventType::KeyPress(key) => {
                // Track modifier state — modifiers don't generate input-action events.
                match key {
                    Key::ControlLeft | Key::ControlRight => {
                        ctrl = true;
                        return;
                    }
                    Key::Alt | Key::AltGr => {
                        alt = true;
                        return;
                    }
                    _ => {}
                }

                // Suppress dead-key-combo presses: when AltGr is held and the keypress has
                // produced no character yet (name == None), the OS is buffering a dead key.
                // Emit nothing now; the resolved character fires on the subsequent keypress.
                // Windows only: the macOS tap never translates keys (`name` is always None), so
                // there Option+e then e counts as two presses.
                if HAS_KEY_NAMES && alt && event.name.is_none() {
                    return;
                }

                let name = classifier::key_name(&key);

                // Key-repeat suppression: HashSet::insert returns false if already present.
                if !held.insert(name.clone()) {
                    return;
                }

                match classifier::classify(&key, &name, &config, ctrl, alt) {
                    classifier::Classified::InputAction(action) => {
                        if !rate_limiter.allow(Instant::now()) {
                            return;
                        }

                        let timestamp_ms = wall_clock_now_ms();
                        let _ = app.emit(
                            "input-action",
                            InputActionPayload { action: action.to_owned(), timestamp_ms },
                        );
                    }
                    classifier::Classified::ScaleChange(delta) => {
                        let _ = app.emit("scale-change", delta);
                    }
                    classifier::Classified::None => {}
                }
            }

            // ── Key release ──────────────────────────────────────────────────
            EventType::KeyRelease(key) => {
                match key {
                    Key::ControlLeft | Key::ControlRight => ctrl = false,
                    Key::Alt | Key::AltGr => alt = false,
                    _ => {
                        held.remove(&classifier::key_name(&key));
                    }
                }
            }

            // ── Mouse button ─────────────────────────────────────────────────
            EventType::ButtonPress(_) => {
                // Mouse clicks always resolve to "bad"; the button name is discarded.
                // Gated through the same rate limiter as key presses — otherwise
                // clicks are a free, uncapped input-action source.
                if !rate_limiter.allow(Instant::now()) {
                    return;
                }

                let _ = app.emit(
                    "input-action",
                    InputActionPayload { action: "bad".to_owned(), timestamp_ms: wall_clock_now_ms() },
                );
            }

            // ── Mouse move ───────────────────────────────────────────────────
            EventType::MouseMove { x, y } => {
                let now = Instant::now();
                let should_emit = last_mouse
                    .map_or(true, |t| now.duration_since(t) >= throttle);

                if should_emit {
                    last_mouse = Some(now);
                    let _ = app.emit("global-mousemove", MouseMovePayload { x, y });
                }
            }

            _ => {}
        }
    };

    if let Err(e) = listen(callback) {
        eprintln!("[typelords-input] rdev error: {:?}", e);
        status::set(&status_app, InputStatus::Error);
    }
}

/// Whether rdev fills `Event::name` (the translated character). See the dead-key suppression.
const HAS_KEY_NAMES: bool = cfg!(not(target_os = "macos"));

#[cfg(target_os = "macos")]
fn released_by_secure_input() -> bool {
    crate::macos_access::RELEASE_HELD_KEYS.swap(false, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(target_os = "macos"))]
fn released_by_secure_input() -> bool {
    false
}
