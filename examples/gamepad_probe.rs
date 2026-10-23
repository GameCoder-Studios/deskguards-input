//! Gamepad spike probe (docs/plan/PLAN-gamepad-input.md §5 S0). Not shipped.
//!
//! Reads every gamepad through SDL3 with background events on and every controller write off, and
//! prints each press the plugin would count, with the action it would map to. Leave this console
//! unfocused (click another app or game) to check background delivery.
//!
//! `cargo run --example gamepad_probe -- [--no-hidapi] [--no-wgi] [--no-rawinput] [--no-xinput]`

use std::collections::HashMap;
use std::ffi::{c_char, CStr};

use sdl3_sys::everything::*;

const STICK_ENTER_RADIUS: f32 = 0.5;
const STICK_LEAVE_RADIUS: f32 = 0.35;
// Mirrors GamepadConfig's defaults (src/config.rs); the probe cannot reach the plugin's private tracker.
const SECTOR_HYSTERESIS_DEG: f32 = 10.0;
const SECTOR_COUNT: f32 = 4.0;
const STICK_MIN_INTERVAL_NS: u64 = 300_000_000;
const TRIGGER_PRESS: f32 = 0.5;
const TRIGGER_RELEASE: f32 = 0.3;
const AXIS_MAX: f32 = 32767.0;
const WAIT_MS: i32 = 1000;
const NS_PER_SEC: f64 = 1e9;

#[derive(Default)]
struct Stick { x: f32, y: f32, sector: Option<i32>, last_press_ns: Option<u64> }

#[derive(Default)]
struct Probe {
    sticks: HashMap<(u32, bool), Stick>,
    triggers: HashMap<(u32, i32), bool>,
    routes: HashMap<u32, String>,
    presses: u64,
}

fn text(ptr: *const c_char) -> String {
    if ptr.is_null() { return "?".to_owned(); }
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}

fn set_hints(args: &[String]) {
    let mut hints = vec![
        (SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, c"1"),
        (SDL_HINT_JOYSTICK_ENHANCED_REPORTS, c"0"),
        (SDL_HINT_JOYSTICK_HIDAPI_PS5_PLAYER_LED, c"0"),
        (SDL_HINT_JOYSTICK_HIDAPI_SWITCH_HOME_LED, c"0"),
        (SDL_HINT_JOYSTICK_HIDAPI_SWITCH_PLAYER_LED, c"0"),
    ];
    let toggles = [
        ("--no-hidapi", SDL_HINT_JOYSTICK_HIDAPI),
        ("--no-wgi", SDL_HINT_JOYSTICK_WGI),
        ("--no-rawinput", SDL_HINT_JOYSTICK_RAWINPUT),
        ("--no-xinput", SDL_HINT_XINPUT_ENABLED),
    ];
    for (flag, hint) in toggles {
        if args.iter().any(|a| a == flag) { hints.push((hint, c"0")); println!("route off: {flag}"); }
    }
    for (name, value) in hints {
        unsafe { SDL_SetHint(name, value.as_ptr()) };
    }
}

/// D1-D3: south face button and right trigger fire supers, everything else is normal.
/// SDL names the south button "a" on every layout (Nintendo included), so "a" here is positional.
fn action_for(control: &str) -> &'static str {
    if control == "a" || control == "righttrigger" { "complete" } else { "normal" }
}

impl Probe {
    fn press(&mut self, pad: u32, control: &str, timestamp_ns: u64) {
        self.presses += 1;
        let route = self.routes.get(&pad).map(String::as_str).unwrap_or("?");
        let at = timestamp_ns as f64 / NS_PER_SEC;
        println!("[{at:9.3}s] pad {pad} ({route}) {control} -> {}", action_for(control));
    }

    fn on_gamepad_added(&mut self, id: SDL_JoystickID) {
        let pad = unsafe { SDL_OpenGamepad(id) };
        if pad.is_null() { println!("open gamepad {} failed: {}", id.0, text(SDL_GetError())); return; }
        let (name, path) = unsafe { (text(SDL_GetGamepadName(pad)), text(SDL_GetGamepadPath(pad))) };
        let kind = text(unsafe { SDL_GetGamepadStringForType(SDL_GetGamepadType(pad)) });
        let (vendor, product) = unsafe { (SDL_GetGamepadVendor(pad), SDL_GetGamepadProduct(pad)) };
        let is_virtual = unsafe { SDL_IsJoystickVirtual(id) };
        println!("+ gamepad {}: {name} [{kind}] {vendor:04x}:{product:04x} virtual={is_virtual} path={path}", id.0);
        self.routes.insert(id.0, path);
    }

    fn on_joystick_added(&mut self, id: SDL_JoystickID) {
        if unsafe { SDL_IsGamepad(id) } { return; }
        let stick = unsafe { SDL_OpenJoystick(id) };
        if stick.is_null() { return; }
        let (name, path) = unsafe { (text(SDL_GetJoystickName(stick)), text(SDL_GetJoystickPath(stick))) };
        println!("+ joystick (no gamepad mapping) {}: {name} path={path}", id.0);
        self.routes.insert(id.0, path);
    }

    fn on_axis(&mut self, event: &SDL_GamepadAxisEvent) {
        let axis = SDL_GamepadAxis(event.axis as i32);
        let value = event.value as f32 / AXIS_MAX;
        if axis == SDL_GAMEPAD_AXIS_LEFT_TRIGGER || axis == SDL_GAMEPAD_AXIS_RIGHT_TRIGGER {
            self.on_trigger(event, axis, value);
            return;
        }
        let left = axis == SDL_GAMEPAD_AXIS_LEFTX || axis == SDL_GAMEPAD_AXIS_LEFTY;
        let stick = self.sticks.entry((event.which.0, left)).or_default();
        if axis == SDL_GAMEPAD_AXIS_LEFTX || axis == SDL_GAMEPAD_AXIS_RIGHTX { stick.x = value } else { stick.y = value }
        if !update_sector(stick) { return; }
        if stick.last_press_ns.is_some_and(|at| event.timestamp.saturating_sub(at) < STICK_MIN_INTERVAL_NS) { return; }
        stick.last_press_ns = Some(event.timestamp);
        let name = if left { "leftstick-direction" } else { "rightstick-direction" };
        self.press(event.which.0, name, event.timestamp);
    }

    fn on_trigger(&mut self, event: &SDL_GamepadAxisEvent, axis: SDL_GamepadAxis, value: f32) {
        let held = self.triggers.entry((event.which.0, axis.0)).or_default();
        if !*held && value > TRIGGER_PRESS {
            *held = true;
            let name = text(unsafe { SDL_GetGamepadStringForAxis(axis) });
            self.press(event.which.0, &name, event.timestamp);
        } else if *held && value < TRIGGER_RELEASE {
            *held = false;
        }
    }
}

/// Returns true when the stick entered a direction from neutral or moved to another sector (§4).
fn update_sector(stick: &mut Stick) -> bool {
    let radius = (stick.x * stick.x + stick.y * stick.y).sqrt();
    let sector_width = 360.0 / SECTOR_COUNT;
    let angle = stick.y.atan2(stick.x).to_degrees().rem_euclid(360.0);
    let nearest = ((angle / sector_width).round() as i32).rem_euclid(SECTOR_COUNT as i32);
    match stick.sector {
        None if radius > STICK_ENTER_RADIUS => { stick.sector = Some(nearest); true }
        None => false,
        Some(_) if radius < STICK_LEAVE_RADIUS => { stick.sector = None; false }
        Some(current) => {
            let centre = current as f32 * sector_width;
            let off = ((angle - centre + 540.0).rem_euclid(360.0) - 180.0).abs();
            if off <= sector_width / 2.0 + SECTOR_HYSTERESIS_DEG { return false; }
            stick.sector = Some(nearest);
            true
        }
    }
}

fn handle(probe: &mut Probe, event: &SDL_Event) {
    let kind = SDL_EventType(unsafe { event.r#type });
    unsafe {
        match kind {
            SDL_EVENT_GAMEPAD_ADDED => probe.on_gamepad_added(event.gdevice.which),
            SDL_EVENT_JOYSTICK_ADDED => probe.on_joystick_added(event.jdevice.which),
            SDL_EVENT_GAMEPAD_REMOVED => println!("- gamepad {}", event.gdevice.which.0),
            SDL_EVENT_GAMEPAD_BUTTON_DOWN => {
                let name = text(SDL_GetGamepadStringForButton(SDL_GamepadButton(event.gbutton.button as i32)));
                probe.press(event.gbutton.which.0, &name, event.gbutton.timestamp);
            }
            SDL_EVENT_GAMEPAD_AXIS_MOTION => probe.on_axis(&event.gaxis),
            SDL_EVENT_JOYSTICK_BUTTON_DOWN if !SDL_IsGamepad(event.jbutton.which) => {
                probe.press(event.jbutton.which.0, &format!("button{}", event.jbutton.button), event.jbutton.timestamp);
            }
            SDL_EVENT_JOYSTICK_HAT_MOTION if !SDL_IsGamepad(event.jhat.which) && event.jhat.value != 0 => {
                probe.press(event.jhat.which.0, &format!("hat{}", event.jhat.hat), event.jhat.timestamp);
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    set_hints(&args);
    if !unsafe { SDL_Init(SDL_INIT_GAMEPAD) } {
        eprintln!("SDL_Init failed: {}", text(SDL_GetError()));
        return;
    }
    let run_for = args.iter().find_map(|a| a.strip_prefix("--for=")).and_then(|s| s.parse::<u64>().ok());
    println!("listening; press buttons with another window focused. Ctrl+C to stop.");
    let started = std::time::Instant::now();
    let mut probe = Probe::default();
    let mut event = SDL_Event::default();
    // --poll-ms=N: drain the queue, then sleep N ms (compared against SDL_WaitEventTimeout for idle CPU).
    let poll_ms = args.iter().find_map(|a| a.strip_prefix("--poll-ms=")).and_then(|s| s.parse::<u64>().ok());
    while run_for.is_none_or(|secs| started.elapsed().as_secs() < secs) {
        if let Some(ms) = poll_ms {
            while unsafe { SDL_PollEvent(&mut event) } { handle(&mut probe, &event); }
            std::thread::sleep(std::time::Duration::from_millis(ms));
        } else if unsafe { SDL_WaitEventTimeout(&mut event, WAIT_MS) } {
            handle(&mut probe, &event);
        }
    }
    println!("done: {} presses", probe.presses);
}
