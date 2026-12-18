//! Gamepad input (Windows): one thread that owns SDL while gamepad input is enabled and shuts it down (devices
//! released) when disabled. Every counted press goes through the shared `InputSink` as source `gamepad`.
mod controls;
mod sdl_source;
mod tracker;

use std::{
    sync::{Arc, Condvar, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use crate::{
    config::GamepadConfig,
    input_sink::{InputSink, InputSource},
};
use sdl_source::SdlSession;
use tracker::Tracker;

/// Off until the host turns it on (it reads the player's saved choice first), so a player who switched
/// gamepad input off never has a pad opened, not even for the first seconds of a launch.
struct Switch {
    enabled: Mutex<bool>,
    changed: Condvar,
}

fn switch() -> &'static Switch {
    static SWITCH: OnceLock<Switch> = OnceLock::new();
    SWITCH.get_or_init(|| Switch { enabled: Mutex::new(false), changed: Condvar::new() })
}

/// Turns gamepad input on or off. Off closes SDL within one poll interval and releases every pad.
pub fn set_enabled(enabled: bool) {
    let switch = switch();
    *switch.enabled.lock().unwrap_or_else(PoisonError::into_inner) = enabled;
    switch.changed.notify_all();
}

/// A poisoned lock still holds a valid bool; recovering it keeps the switch working after a panic elsewhere.
fn is_enabled() -> bool {
    *switch().enabled.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wait_for(wanted: bool) {
    let switch = switch();
    let guard = switch.enabled.lock().unwrap_or_else(PoisonError::into_inner);
    drop(switch.changed.wait_while(guard, |enabled| *enabled != wanted));
}

/// Starts the gamepad thread for the process lifetime. It idles on the switch while gamepad input is off.
pub(crate) fn spawn(sink: Arc<InputSink>, config: GamepadConfig) {
    let spawned = std::thread::Builder::new().name("deskguards-gamepad".to_owned()).spawn(move || loop {
        wait_for(/*wanted=*/true);
        run_session(&sink, &config);
    });
    if let Err(error) = spawned {
        eprintln!("[deskguards-input] gamepad thread did not start: {error}");
    }
}

/// One enabled stretch: SDL open, polled every `poll_interval_ms` until the switch goes off.
fn run_session(sink: &InputSink, config: &GamepadConfig) {
    let mut session = match SdlSession::open(config) {
        Ok(session) => session,
        Err(error) => {
            eprintln!("[deskguards-input] gamepad input unavailable: {error}");
            wait_for(/*wanted=*/false);
            return;
        }
    };
    eprintln!("[deskguards-input] gamepad input on");
    let mut tracker = Tracker::new(config);
    let poll = Duration::from_millis(config.poll_interval_ms);
    while is_enabled() {
        session.drain(|event| {
            let Some(control) = tracker.on_event(event, Instant::now()) else { return };
            sink.submit(controls::action_of(control, config), InputSource::Gamepad);
        });
        std::thread::sleep(poll);
    }
    eprintln!("[deskguards-input] gamepad input off");
}
