//! The SDL3 session behind the gamepad thread: read-only hints (background events on, enhanced reports, LEDs and
//! HIDAPI off), opens pads as they connect, translates SDL events into tracker `PadEvent`s. The only file that
//! touches SDL.
use std::{
    collections::HashMap,
    ffi::{c_char, CStr},
};

use sdl3_sys::everything::*;

use super::{
    controls::{Button, Side},
    tracker::PadEvent,
};
use crate::config::GamepadConfig;

const AXIS_MAX: f32 = 32767.0;

/// One SDL gamepad subsystem, alive while gamepad input is enabled. Dropping it closes every device and shuts
/// SDL down, which releases the pads.
pub struct SdlSession {
    gamepads: HashMap<u32, *mut SDL_Gamepad>,
    joysticks: HashMap<u32, *mut SDL_Joystick>,
}

fn text(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}

/// Background events on; everything that could write to a controller off (plan §3 invariant 1).
fn set_read_only_hints(config: &GamepadConfig) {
    let hidapi = if config.use_hidapi { c"1" } else { c"0" };
    let hints = [
        (SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, c"1"),
        (SDL_HINT_JOYSTICK_ENHANCED_REPORTS, c"0"),
        (SDL_HINT_JOYSTICK_HIDAPI_PS5_PLAYER_LED, c"0"),
        (SDL_HINT_JOYSTICK_HIDAPI_SWITCH_HOME_LED, c"0"),
        (SDL_HINT_JOYSTICK_HIDAPI_SWITCH_PLAYER_LED, c"0"),
        (SDL_HINT_JOYSTICK_HIDAPI, hidapi),
    ];
    for (name, value) in hints {
        unsafe { SDL_SetHint(name, value.as_ptr()) };
    }
}

impl SdlSession {
    pub fn open(config: &GamepadConfig) -> Result<Self, String> {
        set_read_only_hints(config);
        if !unsafe { SDL_Init(SDL_INIT_GAMEPAD) } {
            return Err(text(SDL_GetError()));
        }
        Ok(Self { gamepads: HashMap::new(), joysticks: HashMap::new() })
    }

    /// Every event SDL queued since the last call, translated.
    pub fn drain(&mut self, mut out: impl FnMut(PadEvent)) {
        let mut event = SDL_Event::default();
        while unsafe { SDL_PollEvent(&mut event) } {
            if let Some(pad_event) = self.translate(&event) {
                out(pad_event);
            }
        }
    }

    /// The `unsafe` reads are union field reads: SDL guarantees the field matching `type` is the live one.
    fn translate(&mut self, event: &SDL_Event) -> Option<PadEvent> {
        match SDL_EventType(unsafe { event.r#type }) {
            SDL_EVENT_GAMEPAD_ADDED => self.open_gamepad(unsafe { event.gdevice }.which),
            SDL_EVENT_JOYSTICK_ADDED => self.open_joystick(unsafe { event.jdevice }.which),
            SDL_EVENT_GAMEPAD_REMOVED => self.close(unsafe { event.gdevice }.which),
            SDL_EVENT_JOYSTICK_REMOVED => self.close(unsafe { event.jdevice }.which),
            SDL_EVENT_GAMEPAD_BUTTON_DOWN | SDL_EVENT_GAMEPAD_BUTTON_UP => Some(button_event(&unsafe { event.gbutton })),
            SDL_EVENT_GAMEPAD_AXIS_MOTION => axis_event(&unsafe { event.gaxis }),
            SDL_EVENT_JOYSTICK_BUTTON_DOWN | SDL_EVENT_JOYSTICK_BUTTON_UP => self.joystick_button(&unsafe { event.jbutton }),
            SDL_EVENT_JOYSTICK_HAT_MOTION => self.joystick_hat(&unsafe { event.jhat }),
            _ => None,
        }
    }

    /// Only devices opened as plain joysticks: a mapped pad's press also arrives as a joystick event, and its
    /// gamepad event already counted it.
    fn joystick_button(&self, event: &SDL_JoyButtonEvent) -> Option<PadEvent> {
        self.joysticks.contains_key(&event.which.0).then_some(PadEvent::JoystickButton { pad: event.which.0, down: event.down })
    }

    fn joystick_hat(&self, event: &SDL_JoyHatEvent) -> Option<PadEvent> {
        let centered = event.value == SDL_HAT_CENTERED;
        self.joysticks.contains_key(&event.which.0).then_some(PadEvent::JoystickHat { pad: event.which.0, centered })
    }

    fn open_gamepad(&mut self, id: SDL_JoystickID) -> Option<PadEvent> {
        // SDL can announce an open pad again (a mapping update); opening twice would leak a reference.
        if self.gamepads.contains_key(&id.0) {
            return None;
        }
        let pad = unsafe { SDL_OpenGamepad(id) };
        if pad.is_null() {
            eprintln!("[deskguards-input] gamepad {} could not open: {}", id.0, text(SDL_GetError()));
            return None;
        }
        let kind = text(unsafe { SDL_GetGamepadStringForType(SDL_GetGamepadType(pad)) });
        let (vendor, product) = unsafe { (SDL_GetGamepadVendor(pad), SDL_GetGamepadProduct(pad)) };
        let path = text(unsafe { SDL_GetGamepadPath(pad) });
        eprintln!("[deskguards-input] gamepad {} connected: {kind} {vendor:04x}:{product:04x} via {path}", id.0);
        self.gamepads.insert(id.0, pad);
        None
    }

    /// Only devices SDL has no gamepad mapping for: a mapped pad arrives as a gamepad too.
    fn open_joystick(&mut self, id: SDL_JoystickID) -> Option<PadEvent> {
        if self.joysticks.contains_key(&id.0) || unsafe { SDL_IsGamepad(id) } {
            return None;
        }
        let joystick = unsafe { SDL_OpenJoystick(id) };
        if joystick.is_null() {
            return None;
        }
        eprintln!("[deskguards-input] joystick {} connected (no gamepad mapping): {}", id.0, text(unsafe { SDL_GetJoystickName(joystick) }));
        self.joysticks.insert(id.0, joystick);
        None
    }

    /// A mapped pad's removal arrives twice (gamepad and joystick event): only the first finds it open.
    fn close(&mut self, id: SDL_JoystickID) -> Option<PadEvent> {
        let gamepad = self.gamepads.remove(&id.0).map(|pad| unsafe { SDL_CloseGamepad(pad) });
        let joystick = self.joysticks.remove(&id.0).map(|stick| unsafe { SDL_CloseJoystick(stick) });
        if gamepad.is_none() && joystick.is_none() {
            return None;
        }
        eprintln!("[deskguards-input] gamepad {} disconnected", id.0);
        Some(PadEvent::Removed { pad: id.0 })
    }
}

impl Drop for SdlSession {
    fn drop(&mut self) {
        for (_, pad) in self.gamepads.drain() {
            unsafe { SDL_CloseGamepad(pad) };
        }
        for (_, joystick) in self.joysticks.drain() {
            unsafe { SDL_CloseJoystick(joystick) };
        }
        unsafe { SDL_Quit() };
    }
}

fn button_event(event: &SDL_GamepadButtonEvent) -> PadEvent {
    PadEvent::Button { pad: event.which.0, button: button_of(SDL_GamepadButton(event.button as i32)), down: event.down }
}

fn button_of(button: SDL_GamepadButton) -> Button {
    match button {
        SDL_GAMEPAD_BUTTON_SOUTH => Button::South,
        SDL_GAMEPAD_BUTTON_EAST => Button::East,
        SDL_GAMEPAD_BUTTON_WEST => Button::West,
        SDL_GAMEPAD_BUTTON_NORTH => Button::North,
        SDL_GAMEPAD_BUTTON_BACK => Button::Back,
        SDL_GAMEPAD_BUTTON_GUIDE => Button::Guide,
        SDL_GAMEPAD_BUTTON_START => Button::Start,
        SDL_GAMEPAD_BUTTON_LEFT_STICK => Button::LeftStick,
        SDL_GAMEPAD_BUTTON_RIGHT_STICK => Button::RightStick,
        SDL_GAMEPAD_BUTTON_LEFT_SHOULDER => Button::LeftShoulder,
        SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER => Button::RightShoulder,
        SDL_GAMEPAD_BUTTON_DPAD_UP => Button::DpadUp,
        SDL_GAMEPAD_BUTTON_DPAD_DOWN => Button::DpadDown,
        SDL_GAMEPAD_BUTTON_DPAD_LEFT => Button::DpadLeft,
        SDL_GAMEPAD_BUTTON_DPAD_RIGHT => Button::DpadRight,
        _ => Button::Other,
    }
}

fn axis_event(event: &SDL_GamepadAxisEvent) -> Option<PadEvent> {
    let pad = event.which.0;
    let value = event.value as f32 / AXIS_MAX;
    match SDL_GamepadAxis(event.axis as i32) {
        SDL_GAMEPAD_AXIS_LEFTX => Some(PadEvent::StickX { pad, side: Side::Left, value }),
        SDL_GAMEPAD_AXIS_LEFTY => Some(PadEvent::StickY { pad, side: Side::Left, value }),
        SDL_GAMEPAD_AXIS_RIGHTX => Some(PadEvent::StickX { pad, side: Side::Right, value }),
        SDL_GAMEPAD_AXIS_RIGHTY => Some(PadEvent::StickY { pad, side: Side::Right, value }),
        SDL_GAMEPAD_AXIS_LEFT_TRIGGER => Some(PadEvent::Trigger { pad, side: Side::Left, value }),
        SDL_GAMEPAD_AXIS_RIGHT_TRIGGER => Some(PadEvent::Trigger { pad, side: Side::Right, value }),
        _ => None,
    }
}
