//! The plugin's own names for gamepad controls (positional: south is the bottom face button on every layout) and
//! the control → input-action mapping from `GamepadConfig`.
use crate::{classifier::resolve_action, config::GamepadConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

/// Mapped gamepad buttons, by position. SDL's mapping database puts every supported pad on this layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    South, East, West, North,
    Back, Guide, Start,
    LeftStick, RightStick, LeftShoulder, RightShoulder,
    DpadUp, DpadDown, DpadLeft, DpadRight,
    /// Paddles, share/capture, touchpad click: counted, never named separately.
    Other,
}

/// One countable thing a pad did. Never leaves the plugin: only its action does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    Button(Button),
    Trigger(Side),
    /// A stick entered a direction from neutral or moved to another of its `stick_directions` (default 4).
    StickDirection(Side),
    /// A device SDL has no gamepad mapping for (wheel, flight stick, odd pad): any button.
    JoystickButton,
    /// The same, its hat (d-pad) changing direction.
    JoystickHat,
}

impl Control {
    /// The name `GamepadConfig` sets use.
    pub fn name(self) -> &'static str {
        match self {
            Control::Button(button) => button_name(button),
            Control::Trigger(Side::Left) => "left_trigger",
            Control::Trigger(Side::Right) => "right_trigger",
            Control::StickDirection(Side::Left) => "left_stick_direction",
            Control::StickDirection(Side::Right) => "right_stick_direction",
            Control::JoystickButton => "joystick_button",
            Control::JoystickHat => "joystick_hat",
        }
    }
}

fn button_name(button: Button) -> &'static str {
    match button {
        Button::South => "south",
        Button::East => "east",
        Button::West => "west",
        Button::North => "north",
        Button::Back => "back",
        Button::Guide => "guide",
        Button::Start => "start",
        Button::LeftStick => "left_stick",
        Button::RightStick => "right_stick",
        Button::LeftShoulder => "left_shoulder",
        Button::RightShoulder => "right_shoulder",
        Button::DpadUp => "dpad_up",
        Button::DpadDown => "dpad_down",
        Button::DpadLeft => "dpad_left",
        Button::DpadRight => "dpad_right",
        Button::Other => "other_button",
    }
}

/// The input action a control resolves to, by the same precedence as keys (`classifier::resolve_action`).
pub fn action_of(control: Control, config: &GamepadConfig) -> &'static str {
    resolve_action(control.name(), &config.bad_controls, &config.complete_controls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn south_and_right_trigger_fire_supers_by_default() {
        let config = GamepadConfig::default();
        assert_eq!(action_of(Control::Button(Button::South), &config), "complete");
        assert_eq!(action_of(Control::Trigger(Side::Right), &config), "complete");
    }

    #[test]
    fn everything_else_is_normal_and_nothing_is_bad_by_default() {
        let config = GamepadConfig::default();
        let others = [
            Control::Button(Button::East), Control::Button(Button::DpadUp), Control::Trigger(Side::Left),
            Control::StickDirection(Side::Left), Control::StickDirection(Side::Right),
            Control::JoystickButton, Control::JoystickHat,
        ];
        for control in others {
            assert_eq!(action_of(control, &config), "normal", "{}", control.name());
        }
    }

    #[test]
    fn bad_wins_over_complete_when_a_host_lists_a_control_in_both() {
        let mut config = GamepadConfig::default();
        config.bad_controls.insert("south".to_owned());
        assert_eq!(action_of(Control::Button(Button::South), &config), "bad");
    }

    #[test]
    fn a_host_can_mark_a_control_bad() {
        let mut config = GamepadConfig::default();
        config.bad_controls.insert("east".to_owned());
        assert_eq!(action_of(Control::Button(Button::East), &config), "bad");
    }
}
