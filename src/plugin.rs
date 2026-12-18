use std::{collections::HashSet, sync::Arc, time::Duration};

use rdev::{listen, Event, EventType, Key};
use serde::Serialize;
use tauri::{
    plugin::{Builder, TauriPlugin},
    AppHandle, Emitter, Runtime,
};

use crate::{
    classifier,
    config::InputGuardConfig,
    input_sink::{InputSink, InputSource},
    mouse_coalescer::MouseCoalescer,
    status::{self, InputStatus},
};

const INPUT_ACTION_EVENT: &str = "input-action";

/// The global cursor, from the tap or (macOS, tap unavailable) the cursor poll; one shape for both.
pub(crate) const MOUSE_MOVE_EVENT: &str = "global-mousemove";

#[derive(Serialize, Clone)]
pub(crate) struct MouseMovePayload {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

// ── Plugin entry point ────────────────────────────────────────────────────────

/// Initialise the Desk Guards input plugin with the given configuration.
///
/// Spawns a background thread that installs rdev low-level input hooks and
/// emits Tauri events, and (Windows) the gamepad thread, idle until `set_gamepad_enabled(true)`.
/// Both run for the lifetime of the process and share one rate limiter.
///
/// # Emitted Tauri events
/// - `input-action`      `{ action: "normal" | "bad" | "complete", source: "keyboard" | "mouse" | "gamepad",
///   timestampMs: u64 }` — `timestampMs` is the wall-clock admit time (Unix epoch ms), not IPC-delivery time
/// - `global-mousemove`  `{ x: f64, y: f64 }` — at most one per `mousemove_throttle_ms`, the last position of a
///   movement always delivered (`mouse_coalescer.rs`)
/// - `scale-change`      `i32` (+1 or -1) — Ctrl+Alt+±
/// - `input-status`      `"ok" | "not-asked" | "denied" | "secure-input" | "error"` — on change, see `status.rs`
pub fn init<R: Runtime>(config: InputGuardConfig) -> TauriPlugin<R> {
    Builder::new("typelords-input")
        .setup(move |app, _api| {
            let emitter = app.clone();
            let sink = Arc::new(InputSink::new(config.max_keys_per_second, move |payload| {
                let _ = emitter.emit(INPUT_ACTION_EVENT, payload);
            }));
            #[cfg(windows)]
            crate::gamepad::spawn(Arc::clone(&sink), config.gamepad.clone());
            let handle = app.clone();
            std::thread::spawn(move || run_listener(handle, config, sink));
            Ok(())
        })
        .build()
}

// ── rdev listener ─────────────────────────────────────────────────────────────

fn run_listener<R: Runtime>(app: AppHandle<R>, config: InputGuardConfig, sink: Arc<InputSink>) {
    let throttle = Duration::from_millis(config.mousemove_throttle_ms);
    #[cfg(target_os = "macos")]
    {
        crate::macos_access::spawn_cursor_poll(app.clone(), throttle);
        crate::macos_access::wait_for_listen_access(&app);
        crate::macos_access::spawn_secure_input_watch(app.clone());
    }
    let status_app = app.clone();

    // All state is owned by this thread — rdev calls the callback sequentially.
    let mut held: HashSet<String> = HashSet::new();
    let mut ctrl = false;
    let mut alt = false;

    let mouse_app = app.clone();
    let mouse = MouseCoalescer::spawn(throttle, move |x, y| {
        let _ = mouse_app.emit(MOUSE_MOVE_EVENT, MouseMovePayload { x, y });
    });

    let callback = move |event: Event| {
        if status::take_release_held_keys() {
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
                        sink.submit(action, InputSource::Keyboard);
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
                sink.submit("bad", InputSource::Mouse);
            }

            // ── Mouse move ───────────────────────────────────────────────────
            EventType::MouseMove { x, y } => mouse.push(x, y),

            _ => {}
        }
    };

    if let Err(e) = listen(callback) {
        eprintln!("[deskguards-input] rdev error: {:?}", e);
        status::set(&status_app, InputStatus::Error);
    }
}

/// Whether rdev fills `Event::name` (the translated character). See the dead-key suppression.
const HAS_KEY_NAMES: bool = cfg!(not(target_os = "macos"));

