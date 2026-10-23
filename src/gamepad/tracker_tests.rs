use std::time::{Duration, Instant};

use super::*;

const PAD: u32 = 1;
const OTHER_PAD: u32 = 2;
/// Longer than the default `stick_min_interval_ms`: steps this far apart are never rate-limited.
const SLOW: Duration = Duration::from_secs(1);

fn tracker() -> Tracker {
    Tracker::new(&GamepadConfig::default())
}

fn push_stick(tracker: &mut Tracker, at: Instant, (x, y): (f32, f32)) -> Option<Control> {
    let first = tracker.on_event(PadEvent::StickX { pad: PAD, side: Side::Left, value: x }, at);
    let second = tracker.on_event(PadEvent::StickY { pad: PAD, side: Side::Left, value: y }, at);
    first.or(second)
}

/// A point on the unit circle at `deg` degrees, scaled to `radius`.
fn polar(deg: f32, radius: f32) -> (f32, f32) {
    let rad = deg.to_radians();
    (rad.cos() * radius, rad.sin() * radius)
}

#[test]
fn a_button_counts_on_press_only() {
    let mut t = tracker();
    let now = Instant::now();
    assert_eq!(t.on_event(PadEvent::Button { pad: PAD, button: Button::South, down: true }, now), Some(Control::Button(Button::South)));
    assert_eq!(t.on_event(PadEvent::Button { pad: PAD, button: Button::South, down: false }, now), None);
}

#[test]
fn a_held_trigger_counts_once_and_again_after_release() {
    let mut t = tracker();
    let now = Instant::now();
    let pull = |t: &mut Tracker, value| t.on_event(PadEvent::Trigger { pad: PAD, side: Side::Right, value }, now);
    assert_eq!(pull(&mut t, 0.6), Some(Control::Trigger(Side::Right)));
    assert_eq!(pull(&mut t, 1.0), None, "still held");
    assert_eq!(pull(&mut t, 0.4), None, "between the thresholds stays held");
    assert_eq!(pull(&mut t, 0.1), None, "released");
    assert_eq!(pull(&mut t, 0.7), Some(Control::Trigger(Side::Right)));
}

#[test]
fn a_stick_counts_entering_a_direction_but_not_holding_it() {
    let mut t = tracker();
    let now = Instant::now();
    assert_eq!(push_stick(&mut t, now, polar(0.0, 0.9)), Some(Control::StickDirection(Side::Left)));
    assert_eq!(push_stick(&mut t, now, polar(5.0, 1.0)), None);
    assert_eq!(push_stick(&mut t, now, polar(0.0, 0.6)), None);
}

#[test]
fn returning_to_neutral_counts_nothing_and_the_next_push_counts() {
    let mut t = tracker();
    let now = Instant::now();
    push_stick(&mut t, now, polar(90.0, 0.9));
    assert_eq!(push_stick(&mut t, now, (0.0, 0.0)), None);
    assert_eq!(push_stick(&mut t, now + SLOW, polar(90.0, 0.9)), Some(Control::StickDirection(Side::Left)));
}

#[test]
fn small_wobble_inside_the_dead_zone_counts_nothing() {
    let mut t = tracker();
    let now = Instant::now();
    for deg in [0.0, 90.0, 180.0, 270.0] {
        assert_eq!(push_stick(&mut t, now, polar(deg, 0.3)), None);
    }
}

#[test]
fn a_change_of_direction_counts_past_the_border_margin_only() {
    let mut t = tracker();
    let now = Instant::now();
    push_stick(&mut t, now, polar(0.0, 0.9));
    // Four directions: the border to the next one is at 45°; the 10° margin keeps 50° in the first one.
    assert_eq!(push_stick(&mut t, now + SLOW, polar(50.0, 0.9)), None);
    assert_eq!(push_stick(&mut t, now + SLOW * 2, polar(60.0, 0.9)), Some(Control::StickDirection(Side::Left)));
}

#[test]
fn a_slow_full_circle_counts_each_of_the_four_directions_once() {
    let mut t = tracker();
    let start = Instant::now();
    let presses = (0..=360u32)
        .step_by(5)
        .enumerate()
        .filter(|&(step, deg)| push_stick(&mut t, start + SLOW * step as u32, polar(deg as f32, 0.9)).is_some())
        .count();
    // Entering at 0° plus 3 changes, and back into the starting direction near 360°.
    assert_eq!(presses, 5);
}

#[test]
fn spinning_a_stick_fast_counts_at_most_one_change_per_interval() {
    let mut t = tracker();
    let start = Instant::now();
    assert!(push_stick(&mut t, start, polar(0.0, 0.9)).is_some());
    assert_eq!(push_stick(&mut t, start + Duration::from_millis(50), polar(90.0, 0.9)), None, "inside the interval");
    assert!(push_stick(&mut t, start + Duration::from_millis(400), polar(180.0, 0.9)).is_some());
}

#[test]
fn ten_fast_circles_are_capped_by_the_stick_interval() {
    let mut t = tracker();
    let start = Instant::now();
    let turns = 10;
    let step_ms = 10;
    // 5° every 10 ms: one turn per 0.72 s, ten turns in 7.2 s.
    let presses = (0..turns * 72)
        .filter(|&step| push_stick(&mut t, start + Duration::from_millis(step * step_ms), polar((step * 5) as f32, 0.9)).is_some())
        .count();
    assert!(presses <= 25, "{presses} presses in 7.2 s of spinning");
    assert!(presses >= 20, "spinning still attacks: {presses}");
}

#[test]
fn the_two_sticks_have_separate_intervals() {
    let mut t = tracker();
    let now = Instant::now();
    assert!(push_stick(&mut t, now, polar(0.0, 0.9)).is_some());
    assert_eq!(
        t.on_event(PadEvent::StickX { pad: PAD, side: Side::Right, value: 0.9 }, now),
        Some(Control::StickDirection(Side::Right)),
    );
}

#[test]
fn the_same_press_from_a_second_route_inside_the_window_counts_once() {
    let mut t = tracker();
    let now = Instant::now();
    let press = |pad| PadEvent::Button { pad, button: Button::South, down: true };
    assert!(t.on_event(press(PAD), now).is_some());
    assert_eq!(t.on_event(press(OTHER_PAD), now + Duration::from_millis(10)), None);
    assert!(t.on_event(press(OTHER_PAD), now + Duration::from_millis(100)).is_some());
}

#[test]
fn one_pad_pressing_twice_quickly_counts_twice() {
    let mut t = tracker();
    let now = Instant::now();
    let press = PadEvent::Button { pad: PAD, button: Button::West, down: true };
    assert!(t.on_event(press, now).is_some());
    assert!(t.on_event(press, now + Duration::from_millis(5)).is_some());
}

#[test]
fn an_unmapped_device_counts_buttons_and_hat_changes() {
    let mut t = tracker();
    let now = Instant::now();
    assert_eq!(t.on_event(PadEvent::JoystickButton { pad: PAD, down: true }, now), Some(Control::JoystickButton));
    assert_eq!(t.on_event(PadEvent::JoystickHat { pad: PAD, centered: false }, now), Some(Control::JoystickHat));
    assert_eq!(t.on_event(PadEvent::JoystickHat { pad: PAD, centered: true }, now), None);
}

#[test]
fn a_removed_pad_forgets_its_stick_direction_and_interval() {
    let mut t = tracker();
    let now = Instant::now();
    push_stick(&mut t, now, polar(0.0, 0.9));
    t.on_event(PadEvent::Removed { pad: PAD }, now);
    assert_eq!(push_stick(&mut t, now, polar(0.0, 0.9)), Some(Control::StickDirection(Side::Left)));
}

#[test]
fn one_stick_seen_on_two_pads_counts_once() {
    let mut t = tracker();
    let now = Instant::now();
    let push = |pad| PadEvent::StickX { pad, side: Side::Right, value: 0.9 };
    assert!(t.on_event(push(PAD), now).is_some());
    assert_eq!(t.on_event(push(OTHER_PAD), now + Duration::from_millis(5)), None);
}

#[test]
fn a_removed_pad_forgets_its_held_trigger() {
    let mut t = tracker();
    let now = Instant::now();
    t.on_event(PadEvent::Trigger { pad: PAD, side: Side::Left, value: 1.0 }, now);
    t.on_event(PadEvent::Removed { pad: PAD }, now);
    assert_eq!(t.on_event(PadEvent::Trigger { pad: PAD, side: Side::Left, value: 1.0 }, now), Some(Control::Trigger(Side::Left)));
}
