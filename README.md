# deskguards-input

Tauri v2 plugin that provides **global keyboard, mouse and gamepad input** for Desk Guards. Classifies every keystroke and gamepad press into an action category before emitting it to the frontend — raw key and button names never cross the IPC boundary, and nothing is ever sent to a controller.

The game uses it as a local path dependency. The Rust crate is still named `typelords-input` (`typelords_input` in code), from the game's working title.

---

## What it does

- Installs a low-level OS input hook via [`rdev`](https://crates.io/crates/rdev) in a background thread.
- Classifies each key press into one of three action categories.
- Coalesces mouse-move events (at most one per `mousemove_throttle_ms`, the last position of a movement always delivered) to avoid flooding the IPC bus.
- Supports a Ctrl+Alt+Plus/Minus zoom gesture for scaling the overlay.
- **Windows:** reads gamepads through [SDL3](https://www.libsdl.org/) (`sdl3-sys`, built from source and linked statically) on its own thread, also while another app is focused. Off until the host calls `set_gamepad_enabled(true)`; switching it off shuts SDL down and releases every pad. Read-only: no rumble, LEDs or report-mode changes, and SDL's HIDAPI drivers stay off (`GamepadConfig.use_hidapi`).

---

## Emitted Tauri events

| Event | Payload | When |
|-------|---------|------|
| `input-action` | `{ action: "normal" \| "bad" \| "complete", source: "keyboard" \| "mouse" \| "gamepad", timestampMs: number }` | Any classified key press, mouse click **or** gamepad press that passes the shared rate limiter |
| `global-mousemove` | `{ x: f64, y: f64 }` | Mouse movement and drags, in the OS's global desktop units (Windows: physical px; macOS: points), throttled |
| `scale-change` | `i32` (+1 or -1) | Ctrl+Alt+Plus or Ctrl+Alt+Minus |
| `input-status` | `"ok" \| "denied" \| "secure-input" \| "error"` | On change. `denied`/`secure-input` are macOS only. Read the current value with `typelords_input::current_status()` (the first change can fire before the UI listens) |

`timestampMs` is the wall-clock Unix-epoch time captured **when the rate limiter admitted the event**, not when the renderer processes the IPC. The consumer must stamp its anti-cheat log from this value instead of `Date.now()`, since IPC delivery can lag and bunch up admits that were really evenly spaced.

### Action categories

| Category | Trigger | Game effect |
|----------|---------|-------------|
| `normal` | Regular alphanumeric keys | Standard attack |
| `bad` | Backspace, Delete, arrow keys, mouse clicks | Penalises momentum |
| `complete` | Enter, numpad Enter, `.`, `;` | Triggers super attack when momentum is past the threshold; otherwise a standard attack |

Gamepad defaults (`GamepadConfig`): the south face button (A / Cross, by position) and the right trigger are `complete`; every other button, the d-pad, the left trigger and each **stick direction change** (one of 4 directions entered, with hysteresis, at most one per stick every 300 ms) are `normal`; nothing is `bad`. A held button or trigger counts once. Devices SDL has no mapping for count their buttons and hat.

---

## Integration

Add as a local path dependency in your Tauri app's `Cargo.toml`:

```toml
[dependencies]
typelords-input = { path = "../typelords-input" }
```

Initialise in `lib.rs` before calling `run()`:

```rust
use typelords_input::{init, InputGuardConfig};

tauri::Builder::default()
    .plugin(init(InputGuardConfig::default()))
    // ...
    .run(tauri::generate_context!())
    .expect("error while running tauri application");
```

---

## Configuration

`InputGuardConfig` controls classification rules and rate limiting. All fields have sensible defaults.

```rust
pub struct InputGuardConfig {
    /// Keys that emit "bad". Default: Backspace, Delete, arrow keys.
    pub bad_keys: HashSet<String>,

    /// Keys that emit "complete". Default: Return, KpReturn, Dot, SemiColon.
    pub complete_keys: HashSet<String>,

    /// Maximum input-action events (key presses + mouse clicks combined)
    /// accepted per trailing 1-second window. Default: 15.
    pub max_keys_per_second: u32,

    /// Minimum milliseconds between global-mousemove emissions; the last position always arrives. Default: 8.
    pub mousemove_throttle_ms: u64,

    /// Gamepad mapping and thresholds (Windows): complete/bad control sets, stick and trigger thresholds,
    /// duplicate window (one pad seen twice), use_hidapi (default false), poll_interval_ms (default 8).
    pub gamepad: GamepadConfig,
}
```

Gamepad input is switched with `typelords_input::set_gamepad_enabled(bool)` (a no-op off Windows). Building on Windows needs **CMake** and a C compiler (SDL3 is compiled from source); set `CMAKE=<path to cmake.exe>` if it is not on `PATH`.

Use `InputGuardConfig::default()` for the standard game configuration, or construct it manually to override specific fields.

---

## Source layout

```
src/
├── lib.rs           # Public API: re-exports InputGuardConfig and init()
├── config.rs        # InputGuardConfig struct and Default implementation
├── classifier.rs    # Key classification logic (Classified enum, classify fn)
├── rate_limiter.rs  # SlidingWindowRateLimiter: true trailing-window input cap
├── input_sink.rs    # InputSink: the one input-action emitter, one limiter for every source
├── gamepad/         # Windows: SDL3 thread (mod.rs), pure tracker (tracker.rs), control names (controls.rs), SDL layer (sdl_source.rs)
├── status.rs        # InputStatus + `input-status` event; current_status()
├── macos_access.rs  # macOS: Input Monitoring wait, Secure Event Input watch
└── plugin.rs        # Tauri plugin: spawns rdev listener thread, emits events
vendor_rdev/         # rdev 0.5.3, vendored for the Windows dead-key fix (below)
```

### vendor_rdev (dead keys)

Stock rdev translates every key in the hook with a *consuming* `ToUnicodeEx` call, then
replays the previous dead key on the next press with the **current** modifiers. The kernel
dead-key buffer is shared with the foreground app, so a Shift dead key typed while Shift is
released before the next key breaks system-wide (US-International `~` + `n` → "\`n",
`"` + `u` → "ú"; LatAm AltGr+grave + space → " "). The vendored copy makes exactly one
`ToUnicodeEx` call with `TUE_NOCONSUME` (`src/windows/keyboard.rs`). Regression tests:

```bash
cd vendor_rdev && cargo test --lib windows::keyboard
```

### vendor_rdev (macOS)

Upstream rdev's macOS backend had never been built here. Changes, all marked `deskguards:`:

- **No character translation** (`macos/common.rs` `convert`): `create_string_for_key` calls
  `TISCopyCurrentKeyboardInputSource`, which aborts the process off the main thread (rdev#146/#165),
  and the listener thread is not the main one. `Event::name` is always `None`, so the plugin's
  AltGr dead-key suppression is Windows-only (`HAS_KEY_NAMES`): Option+e then e counts twice.
- `LeftMouseDragged`/`RightMouseDragged` report as `MouseMove` (drags moved the cursor unseen).
- The tap re-enables itself on `TapDisabledByTimeout`/`TapDisabledByUserInput` (`macos/listen.rs`).
- Navigation and keypad keycodes (`macos/keycodes.rs`): forward Delete → `Delete` (`bad`), keypad
  Enter → `KpReturn` (`complete`), Home/End/PageUp/PageDown/Help→`Insert`, `Kp0`-`Kp9` and operators.

### macOS permissions (`macos_access.rs`)

- **Input Monitoring.** Before `listen`, `CGPreflightListenEventAccess`; if missing,
  `CGRequestListenEventAccess` (the system prompt, once), status `denied`, then a 2 s poll until
  granted, then `ok` and the hook starts. Granted per code signature: unsigned dev builds are
  re-prompted after rebuilds, and under `tauri dev` the grant goes to the launching terminal.
- **Cursor without the tap.** While the status is not `ok`, a ~60 Hz poll of the cursor
  (`CGEventCreate(NULL)` location, which needs no permission) emits `global-mousemove`, so the host's
  click-through still follows the cursor. Only keys need Input Monitoring.
- **Secure Event Input** (password fields, Terminal's Secure Keyboard Entry) cuts every tap off. A
  1 s `IsSecureEventInputEnabled` poll sets `secure-input`; on release it sets `ok` and the listener
  forgets held keys and modifiers, whose KeyUps were lost.

### classifier.rs

`classify(key, name, config, ctrl_held, alt_held) -> Classified`

Returns one of:
- `Classified::InputAction("normal" | "bad" | "complete")`
- `Classified::ScaleChange(+1 | -1)` — Ctrl+Alt+Plus/Minus takes priority
- `Classified::None` — modifier-only key press, consumed silently

Key names are normalised: `ControlLeft`/`ControlRight` → `"Control"`, `Alt`/`AltGr` → `"Alt"`.

### plugin.rs

- Spawns a background thread that runs `rdev::listen()` for the process lifetime.
- Key-repeat suppression via a `HashSet` of currently-held keys (KeyDown/KeyUp tracking).
- True sliding-window rate limiter (`SlidingWindowRateLimiter`): caps `input-action` emissions at `max_keys_per_second` within *any* trailing 1-second span. Key presses and mouse clicks share one limiter budget.
- Mouse clicks (`ButtonPress`) classify as `"bad"` and pass through the same rate limiter as keys (previously uncapped).

---

## Building standalone

```bash
cargo build
```

```bash
cargo test
```

The plugin has no binary target — it is a library crate consumed by the Tauri host application.

### Gamepad probe

`cargo run --example gamepad_probe` prints every press the plugin would count, with the pad, its Windows route and the action. Leave its console unfocused to check background delivery. Flags: `--no-hidapi`, `--no-wgi`, `--no-rawinput`, `--no-xinput`, `--for=<seconds>`, `--poll-ms=<ms>`.

### Manual rate-limit testing

`tools/` holds PowerShell scripts (`click-spammer.ps1`, `key-spammer.ps1`) that inject
synthetic clicks/keys through the same OS hooks the plugin listens on, to verify the
`input-action` rate limiter caps combined input at `max_keys_per_second`. See
[`tools/README.md`](tools/README.md).

---

## Notes

- `rdev` on Windows requires no special permissions but may trigger antivirus warnings due to the global keyboard hook. This is expected behaviour for any overlay input capture.
- The plugin thread runs for the entire process lifetime; there is no unregister/teardown API.
- Mouse coordinates are the OS's global desktop units: **physical pixels on Windows** (divide by `window.devicePixelRatio` for CSS px), **points on macOS** (`CGEvent.location`; already CSS px in a WKWebView). The host's `desktopUnits.ts` picks the ratio.
