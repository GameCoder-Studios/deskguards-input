use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use rdev::{listen, Event, EventType, Key};
use serde::Serialize;
use tauri::{
    plugin::{Builder, TauriPlugin},
    AppHandle, Emitter, Runtime,
};

use crate::{classifier, config::InputGuardConfig};

// ── Tauri event payloads ──────────────────────────────────────────────────────

#[derive(Serialize, Clone)]
struct InputActionPayload {
    action: String,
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
/// - `input-action`      `{ action: "normal" | "bad" | "complete" }`
/// - `global-mousemove`  `{ x: f64, y: f64 }` — throttled
/// - `scale-change`      `i32` (+1 or -1) — Ctrl+Alt+±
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
    let throttle = Duration::from_millis(config.mousemove_throttle_ms);

    // All state is owned by this thread — rdev calls the callback sequentially.
    let mut held: HashSet<String> = HashSet::new();
    let mut ctrl = false;
    let mut alt = false;

    // Sliding-window rate limiter: count events in the current 1-second window.
    let mut window_start = Instant::now();
    let mut window_count: u32 = 0;

    // Mouse throttle: Option so the first event always fires.
    let mut last_mouse: Option<Instant> = None;

    let callback = move |event: Event| {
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
                if alt && event.name.is_none() {
                    // TODO(debug-log): remove after the dead-key fix is confirmed.
                    eprintln!("[typelords-input] dead-key combo buffered by OS — suppressing press");
                    return;
                }

                let name = classifier::key_name(&key);

                // Key-repeat suppression: HashSet::insert returns false if already present.
                if !held.insert(name.clone()) {
                    return;
                }

                match classifier::classify(&key, &name, &config, ctrl, alt) {
                    classifier::Classified::InputAction(action) => {
                        // Sliding-window rate limit — reset counter each second.
                        let now = Instant::now();
                        if now.duration_since(window_start) >= Duration::from_secs(1) {
                            window_start = now;
                            window_count = 0;
                        }
                        if window_count >= config.max_keys_per_second {
                            return;
                        }
                        window_count += 1;

                        let _ = app.emit(
                            "input-action",
                            InputActionPayload { action: action.to_owned() },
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
                let _ = app.emit(
                    "input-action",
                    InputActionPayload { action: "bad".to_owned() },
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
    }
}
