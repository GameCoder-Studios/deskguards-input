//! Pure gamepad state machine: device events in, countable presses out. Button and trigger edges (a held control
//! counts once), stick direction changes (`stick_directions`, default 4) with radial and angular hysteresis and a
//! per-stick minimum interval, and one control on two pads inside
//! a short window merged (one pad seen through two routes).
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use super::controls::{Button, Control, Side};
use crate::config::GamepadConfig;

/// What a device reported, already free of SDL types. Axis values are -1..1 (sticks) or 0..1 (triggers).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadEvent {
    Button { pad: u32, button: Button, down: bool },
    StickX { pad: u32, side: Side, value: f32 },
    StickY { pad: u32, side: Side, value: f32 },
    Trigger { pad: u32, side: Side, value: f32 },
    JoystickButton { pad: u32, down: bool },
    JoystickHat { pad: u32, centered: bool },
    Removed { pad: u32 },
}

#[derive(Default)]
struct Stick {
    x: f32,
    y: f32,
    sector: Option<i32>,
    /// When this stick last counted a press; a change inside `stick_min_interval` only moves `sector`.
    last_press: Option<Instant>,
}

#[derive(Default)]
struct PadState {
    sticks: [Stick; 2],
    triggers_held: [bool; 2],
}

pub struct Tracker {
    sector_rule: SectorRule,
    stick_min_interval: Duration,
    trigger_press: f32,
    trigger_release: f32,
    duplicate_window: Duration,
    pads: HashMap<u32, PadState>,
    last_press: HashMap<Control, (u32, Instant)>,
}

const FULL_TURN_DEG: f32 = 360.0;
const HALF_TURN_DEG: f32 = 180.0;

const fn side_index(side: Side) -> usize {
    match side {
        Side::Left => 0,
        Side::Right => 1,
    }
}

impl Tracker {
    pub fn new(config: &GamepadConfig) -> Self {
        Self {
            sector_rule: SectorRule {
                enter: config.stick_enter_radius,
                leave: config.stick_leave_radius,
                hysteresis: config.stick_sector_hysteresis_deg,
                sectors: config.stick_directions.max(1) as i32,
            },
            stick_min_interval: Duration::from_millis(config.stick_min_interval_ms),
            trigger_press: config.trigger_press,
            trigger_release: config.trigger_release,
            duplicate_window: Duration::from_millis(config.duplicate_window_ms),
            pads: HashMap::new(),
            last_press: HashMap::new(),
        }
    }

    /// The press this event makes, if any, after the duplicate merge.
    pub fn on_event(&mut self, event: PadEvent, now: Instant) -> Option<Control> {
        let (pad, control) = self.press_of(event, now)?;
        if self.is_duplicate(pad, control, now) {
            return None;
        }
        self.last_press.insert(control, (pad, now));
        Some(control)
    }

    fn press_of(&mut self, event: PadEvent, now: Instant) -> Option<(u32, Control)> {
        match event {
            PadEvent::Button { pad, button, down: true } => Some((pad, Control::Button(button))),
            PadEvent::JoystickButton { pad, down: true } => Some((pad, Control::JoystickButton)),
            PadEvent::JoystickHat { pad, centered: false } => Some((pad, Control::JoystickHat)),
            PadEvent::StickX { pad, side, value } => self.move_stick(StickId { pad, side }, now, |stick| stick.x = value),
            PadEvent::StickY { pad, side, value } => self.move_stick(StickId { pad, side }, now, |stick| stick.y = value),
            PadEvent::Trigger { pad, side, value } => self.move_trigger(pad, side, value),
            PadEvent::Removed { pad } => {
                self.pads.remove(&pad);
                None
            }
            PadEvent::Button { .. } | PadEvent::JoystickButton { .. } | PadEvent::JoystickHat { .. } => None,
        }
    }

    /// Another pad made the same press a moment ago: the same physical pad seen through a second route.
    fn is_duplicate(&self, pad: u32, control: Control, now: Instant) -> bool {
        self.last_press
            .get(&control)
            .is_some_and(|&(other_pad, at)| other_pad != pad && now.duration_since(at) < self.duplicate_window)
    }

    fn move_trigger(&mut self, pad: u32, side: Side, value: f32) -> Option<(u32, Control)> {
        let (press, release) = (self.trigger_press, self.trigger_release);
        let held = &mut self.pads.entry(pad).or_default().triggers_held[side_index(side)];
        if !*held && value > press {
            *held = true;
            return Some((pad, Control::Trigger(side)));
        }
        if *held && value < release {
            *held = false;
        }
        None
    }

    /// A direction change counts only when this stick's last counted one is `stick_min_interval` old; a faster
    /// change still moves the stick's direction, so the next change is measured from where it really is.
    fn move_stick(&mut self, id: StickId, now: Instant, apply: impl FnOnce(&mut Stick)) -> Option<(u32, Control)> {
        let StickId { pad, side } = id;
        let (rule, min_interval) = (self.sector_rule, self.stick_min_interval);
        let stick = &mut self.pads.entry(pad).or_default().sticks[side_index(side)];
        apply(stick);
        if !update_sector(stick, rule) {
            return None;
        }
        if stick.last_press.is_some_and(|at| now.duration_since(at) < min_interval) {
            return None;
        }
        stick.last_press = Some(now);
        Some((pad, Control::StickDirection(side)))
    }
}

/// Which stick of which pad.
#[derive(Clone, Copy)]
struct StickId {
    pad: u32,
    side: Side,
}

#[derive(Clone, Copy)]
struct SectorRule {
    enter: f32,
    leave: f32,
    hysteresis: f32,
    sectors: i32,
}

/// True when the stick entered a direction from neutral or moved to another of its `sectors` directions.
/// Returning to neutral counts nothing.
fn update_sector(stick: &mut Stick, rule: SectorRule) -> bool {
    let radius = (stick.x * stick.x + stick.y * stick.y).sqrt();
    let width = FULL_TURN_DEG / rule.sectors as f32;
    let angle = stick.y.atan2(stick.x).to_degrees().rem_euclid(FULL_TURN_DEG);
    let nearest = ((angle / width).round() as i32).rem_euclid(rule.sectors);
    match stick.sector {
        None if radius > rule.enter => {
            stick.sector = Some(nearest);
            true
        }
        None => false,
        Some(_) if radius < rule.leave => {
            stick.sector = None;
            false
        }
        Some(current) => {
            let centre = current as f32 * width;
            let off = ((angle - centre + FULL_TURN_DEG + HALF_TURN_DEG).rem_euclid(FULL_TURN_DEG) - HALF_TURN_DEG).abs();
            if off <= width / 2.0 + rule.hysteresis {
                return false;
            }
            stick.sector = Some(nearest);
            true
        }
    }
}

#[cfg(test)]
#[path = "tracker_tests.rs"]
mod tests;
