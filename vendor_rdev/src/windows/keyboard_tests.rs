//! Dead-key regression tests for the low-level hook's key translation.
//!
//! The kernel keeps ONE pending-dead-key buffer per keyboard layout, shared by every
//! translator. A real key press is translated twice: first by our `WH_KEYBOARD_LL` hook,
//! then by the foreground app's `TranslateMessage`. `press` replays exactly that pair, and
//! the assertions check what the APP ends up typing — the only observable that matters to
//! the user. Tests are `#[serial]` because the buffer is process-global state.

use super::Keyboard;
use serial_test::serial;
use std::ptr::null_mut;
use winapi::shared::minwindef::{BYTE, HKL, UINT};
use winapi::um::winuser::{
    GetKeyboardLayoutList, LoadKeyboardLayoutW, MapVirtualKeyExW, ToUnicodeEx,
    UnloadKeyboardLayout, VK_CONTROL, VK_LCONTROL, VK_LSHIFT, VK_MENU, VK_OEM_3, VK_OEM_7,
    VK_RMENU, VK_SHIFT, VK_SPACE,
};

const US_INTERNATIONAL: &str = "00020409";
const LATIN_AMERICAN: &str = "0000080A";
const KLF_NOTELLSHELL: UINT = 0x80;
const MAPVK_VK_TO_VSC: UINT = 0;
const TUE_NOCONSUME: UINT = 0x4;
const KEY_DOWN: BYTE = 0x80;
const VK_A: UINT = 0x41;
const VK_N: UINT = 0x4E;
const VK_U: UINT = 0x55;
const BUF_LEN: i32 = 32;

type KeyState = [BYTE; 256];

fn released() -> KeyState {
    [0; 256]
}

fn holding(keys: &[i32]) -> KeyState {
    let mut state = released();
    for &vk in keys {
        state[vk as usize] = KEY_DOWN;
    }
    state
}

fn shifted() -> KeyState {
    holding(&[VK_SHIFT, VK_LSHIFT])
}

fn alt_gr() -> KeyState {
    holding(&[VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU])
}

/// A keyboard layout loaded for the duration of one test, unloaded afterwards only if the
/// user did not already have it installed.
struct TestLayout {
    hkl: HKL,
    unload_on_drop: bool,
}

impl TestLayout {
    fn load(klid: &str) -> TestLayout {
        let wide: Vec<u16> = klid.encode_utf16().chain(Some(0)).collect();
        let already_installed = installed_layouts();
        let hkl = unsafe { LoadKeyboardLayoutW(wide.as_ptr(), KLF_NOTELLSHELL) };
        assert!(!hkl.is_null(), "could not load keyboard layout {}", klid);
        let layout = TestLayout {
            hkl,
            unload_on_drop: !already_installed.contains(&hkl),
        };
        layout.flush_pending_dead_key();
        layout
    }

    fn scan_code(&self, vk: UINT) -> UINT {
        unsafe { MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC, self.hkl) }
    }

    /// The foreground app's own (consuming) translation of a key: "" while a dead key is
    /// pending, otherwise the characters it inserts.
    fn app_translate(&self, vk: UINT, mut state: KeyState) -> String {
        let mut buff = [0_u16; BUF_LEN as usize];
        let len = unsafe {
            ToUnicodeEx(vk, self.scan_code(vk), state.as_mut_ptr(), buff.as_mut_ptr(), BUF_LEN, 0, self.hkl)
        };
        if len <= 0 {
            return String::new();
        }
        String::from_utf16(&buff[..len as usize]).unwrap()
    }

    /// Finds the key + modifier combination that is a dead key producing `accent`.
    fn find_dead_key(&self, accent: char) -> (UINT, KeyState) {
        for state in [released(), shifted(), alt_gr()] {
            for vk in 1..=254 {
                if self.is_dead_key_for(vk, state, accent) {
                    return (vk, state);
                }
            }
        }
        panic!("layout has no dead key for {:?}", accent)
    }

    fn is_dead_key_for(&self, vk: UINT, mut state: KeyState, accent: char) -> bool {
        let mut buff = [0_u16; BUF_LEN as usize];
        let len = unsafe {
            ToUnicodeEx(vk, self.scan_code(vk), state.as_mut_ptr(), buff.as_mut_ptr(), BUF_LEN, TUE_NOCONSUME, self.hkl)
        };
        len == -1 && buff[0] == accent as u16
    }

    /// Two consuming SPACE presses resolve any dead key left pending by an earlier test
    /// (or by the user's own typing) so it cannot leak into this one.
    fn flush_pending_dead_key(&self) {
        self.app_translate(VK_SPACE as UINT, released());
        self.app_translate(VK_SPACE as UINT, released());
    }
}

impl Drop for TestLayout {
    fn drop(&mut self) {
        self.flush_pending_dead_key();
        if self.unload_on_drop {
            unsafe { UnloadKeyboardLayout(self.hkl) };
        }
    }
}

fn installed_layouts() -> Vec<HKL> {
    unsafe {
        let count = GetKeyboardLayoutList(0, null_mut());
        let mut layouts: Vec<HKL> = vec![null_mut(); count as usize];
        GetKeyboardLayoutList(count, layouts.as_mut_ptr());
        layouts
    }
}

/// What one physical key press produces: the name our hook reports, and the text the
/// foreground app types after the hook has run.
struct Press {
    hook_name: Option<String>,
    typed: String,
}

fn press(keyboard: &mut Keyboard, layout: &TestLayout, vk: UINT, state: KeyState) -> Press {
    // Mirrors `set_global_state`: the hook sees the modifiers held at THIS press.
    keyboard.last_state = state;
    let hook_name = unsafe { keyboard.translate_with_layout(vk, layout.scan_code(vk), layout.hkl) };
    let typed = layout.app_translate(vk, state);
    Press { hook_name, typed }
}

fn type_dead_key_then(layout: &TestLayout, dead_key: (UINT, KeyState), vk: UINT) -> String {
    let mut keyboard = Keyboard::new().unwrap();
    let accent = press(&mut keyboard, layout, dead_key.0, dead_key.1);
    assert_eq!(accent.hook_name, None, "a dead key must report no name");
    let base = press(&mut keyboard, layout, vk, released());
    accent.typed + &base.typed
}

#[test]
#[serial]
fn us_international_tilde_then_n_types_enye() {
    let layout = TestLayout::load(US_INTERNATIONAL);
    // Shift+` is the tilde dead key; Shift is released before `n`, as in normal typing.
    let typed = type_dead_key_then(&layout, (VK_OEM_3 as UINT, shifted()), VK_N);
    assert_eq!(typed, "ñ");
}

#[test]
#[serial]
fn us_international_diaeresis_then_u_types_u_umlaut() {
    let layout = TestLayout::load(US_INTERNATIONAL);
    let typed = type_dead_key_then(&layout, (VK_OEM_7 as UINT, shifted()), VK_U);
    assert_eq!(typed, "ü");
}

#[test]
#[serial]
fn us_international_acute_then_a_types_a_acute() {
    let layout = TestLayout::load(US_INTERNATIONAL);
    let typed = type_dead_key_then(&layout, (VK_OEM_7 as UINT, released()), VK_A);
    assert_eq!(typed, "á");
}

#[test]
#[serial]
fn latin_american_alt_gr_grave_then_space_types_one_grave() {
    let layout = TestLayout::load(LATIN_AMERICAN);
    let dead_grave = layout.find_dead_key('`');
    let typed = type_dead_key_then(&layout, dead_grave, VK_SPACE as UINT);
    assert_eq!(typed, "`");
}

#[test]
#[serial]
fn plain_key_reports_its_character() {
    let layout = TestLayout::load(US_INTERNATIONAL);
    let mut keyboard = Keyboard::new().unwrap();
    let pressed = press(&mut keyboard, &layout, VK_A, released());
    assert_eq!(pressed.hook_name.as_deref(), Some("a"));
    assert_eq!(pressed.typed, "a");
}
