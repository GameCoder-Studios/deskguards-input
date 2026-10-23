use std::collections::HashSet;

use rdev::Key;

use crate::config::InputGuardConfig;

pub enum Classified {
    /// Resolved action string: "normal" | "bad" | "complete"
    InputAction(&'static str),
    /// Ctrl+Alt+Plus → +1, Ctrl+Alt+Minus → -1
    ScaleChange(i32),
    /// Event consumed silently (modifier-key-only press)
    None,
}

/// Returns the canonical string name for a key.
///
/// Uses rdev's Debug representation as the canonical name, which means strings
/// like "Backspace", "LeftArrow", "Return" etc. match the defaults in
/// `InputGuardConfig` without any extra mapping table.
///
/// Special cases:
/// - ControlLeft / ControlRight both map to "Control" so a single config entry covers both.
/// - Alt / AltGr both map to "Alt".
pub fn key_name(key: &Key) -> String {
    match key {
        Key::ControlLeft | Key::ControlRight => "Control".to_owned(),
        Key::Alt | Key::AltGr => "Alt".to_owned(),
        _ => format!("{:?}", key),
    }
}

/// Classify a key press into the appropriate game event.
///
/// Scale-change combos (Ctrl+Alt+±) take priority over bad/complete classification.
/// Raw key names are never returned — only the resolved category.
pub fn classify(key: &Key, name: &str, config: &InputGuardConfig, ctrl: bool, alt: bool) -> Classified {
    // Ctrl+Alt held: check for scale-change shortcuts before anything else.
    if ctrl && alt {
        match key {
            Key::Equal | Key::KpPlus => return Classified::ScaleChange(1),
            Key::Minus | Key::KpMinus => return Classified::ScaleChange(-1),
            _ => {}
        }
    }

    Classified::InputAction(resolve_action(name, &config.bad_keys, &config.complete_keys))
}

/// The one precedence rule for keys and gamepad controls alike: `bad` wins over `complete`, anything unlisted is
/// `normal`.
pub fn resolve_action(name: &str, bad: &HashSet<String>, complete: &HashSet<String>) -> &'static str {
    if bad.contains(name) {
        "bad"
    } else if complete.contains(name) {
        "complete"
    } else {
        "normal"
    }
}
