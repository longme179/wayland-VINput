use std::fmt;
use std::str::FromStr;
use std::time::{Duration, Instant};

use evdev::KeyCode;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::input::KeyBitset;
use crate::types::ModifierMask;

pub const MODIFIER_CANCEL_KEY: u16 = KeyCode::KEY_UNKNOWN.code();

const LEFT_CTRL: u8 = 1 << 0;
const RIGHT_CTRL: u8 = 1 << 1;
const LEFT_SHIFT: u8 = 1 << 2;
const RIGHT_SHIFT: u8 = 1 << 3;
const LEFT_ALT: u8 = 1 << 4;
const RIGHT_ALT: u8 = 1 << 5;
const LEFT_SUPER: u8 = 1 << 6;
const RIGHT_SUPER: u8 = 1 << 7;

const ALL_MODS: ModifierMask = ModifierMask::SHIFT
    .with(ModifierMask::CTRL)
    .with(ModifierMask::ALT)
    .with(ModifierMask::SUPER);

const EMERGENCY_MODS: ModifierMask = ModifierMask::CTRL
    .with(ModifierMask::ALT)
    .with(ModifierMask::SHIFT);

const MODIFIER_ORDER: [(ModifierMask, &str, &str); 4] = [
    (ModifierMask::CTRL, "ctrl", "Ctrl"),
    (ModifierMask::ALT, "alt", "Alt"),
    (ModifierMask::SHIFT, "shift", "Shift"),
    (ModifierMask::SUPER, "super", "Super"),
];

struct HotkeyKeyDef {
    key: KeyCode,
    canonical: &'static str,
    aliases: &'static [&'static str],
    keycap: &'static str,
    allow_standalone: bool,
}

const fn key_def(
    key: KeyCode,
    canonical: &'static str,
    aliases: &'static [&'static str],
    keycap: &'static str,
    allow_standalone: bool,
) -> HotkeyKeyDef {
    HotkeyKeyDef {
        key,
        canonical,
        aliases,
        keycap,
        allow_standalone,
    }
}

const HOTKEY_KEYS: &[HotkeyKeyDef] = &[
    key_def(KeyCode::KEY_A, "a", &[], "A", false),
    key_def(KeyCode::KEY_B, "b", &[], "B", false),
    key_def(KeyCode::KEY_C, "c", &[], "C", false),
    key_def(KeyCode::KEY_D, "d", &[], "D", false),
    key_def(KeyCode::KEY_E, "e", &[], "E", false),
    key_def(KeyCode::KEY_F, "f", &[], "F", false),
    key_def(KeyCode::KEY_G, "g", &[], "G", false),
    key_def(KeyCode::KEY_H, "h", &[], "H", false),
    key_def(KeyCode::KEY_I, "i", &[], "I", false),
    key_def(KeyCode::KEY_J, "j", &[], "J", false),
    key_def(KeyCode::KEY_K, "k", &[], "K", false),
    key_def(KeyCode::KEY_L, "l", &[], "L", false),
    key_def(KeyCode::KEY_M, "m", &[], "M", false),
    key_def(KeyCode::KEY_N, "n", &[], "N", false),
    key_def(KeyCode::KEY_O, "o", &[], "O", false),
    key_def(KeyCode::KEY_P, "p", &[], "P", false),
    key_def(KeyCode::KEY_Q, "q", &[], "Q", false),
    key_def(KeyCode::KEY_R, "r", &[], "R", false),
    key_def(KeyCode::KEY_S, "s", &[], "S", false),
    key_def(KeyCode::KEY_T, "t", &[], "T", false),
    key_def(KeyCode::KEY_U, "u", &[], "U", false),
    key_def(KeyCode::KEY_V, "v", &[], "V", false),
    key_def(KeyCode::KEY_W, "w", &[], "W", false),
    key_def(KeyCode::KEY_X, "x", &[], "X", false),
    key_def(KeyCode::KEY_Y, "y", &[], "Y", false),
    key_def(KeyCode::KEY_Z, "z", &[], "Z", false),
    key_def(KeyCode::KEY_0, "0", &[], "0", false),
    key_def(KeyCode::KEY_1, "1", &[], "1", false),
    key_def(KeyCode::KEY_2, "2", &[], "2", false),
    key_def(KeyCode::KEY_3, "3", &[], "3", false),
    key_def(KeyCode::KEY_4, "4", &[], "4", false),
    key_def(KeyCode::KEY_5, "5", &[], "5", false),
    key_def(KeyCode::KEY_6, "6", &[], "6", false),
    key_def(KeyCode::KEY_7, "7", &[], "7", false),
    key_def(KeyCode::KEY_8, "8", &[], "8", false),
    key_def(KeyCode::KEY_9, "9", &[], "9", false),
    key_def(KeyCode::KEY_SPACE, "space", &[], "Space", false),
    key_def(KeyCode::KEY_TAB, "tab", &[], "Tab", false),
    key_def(KeyCode::KEY_ENTER, "enter", &["return"], "Enter", false),
    key_def(KeyCode::KEY_BACKSPACE, "backspace", &["bksp"], "Backspace", false),
    key_def(KeyCode::KEY_ESC, "esc", &["escape"], "Esc", false),
    key_def(KeyCode::KEY_GRAVE, "grave", &["`", "backtick"], "`", false),
    key_def(KeyCode::KEY_MINUS, "minus", &["-"], "-", false),
    key_def(KeyCode::KEY_EQUAL, "equal", &["="], "=", false),
    key_def(KeyCode::KEY_LEFTBRACE, "leftbrace", &["["], "[", false),
    key_def(KeyCode::KEY_RIGHTBRACE, "rightbrace", &["]"], "]", false),
    key_def(KeyCode::KEY_BACKSLASH, "backslash", &["\\"], "\\", false),
    key_def(KeyCode::KEY_SEMICOLON, "semicolon", &[";"], ";", false),
    key_def(KeyCode::KEY_APOSTROPHE, "apostrophe", &["'"], "'", false),
    key_def(KeyCode::KEY_COMMA, "comma", &[","], ",", false),
    key_def(KeyCode::KEY_DOT, "dot", &[".", "period"], ".", false),
    key_def(KeyCode::KEY_SLASH, "slash", &["/"], "/", false),
    key_def(KeyCode::KEY_F1, "f1", &[], "F1", true),
    key_def(KeyCode::KEY_F2, "f2", &[], "F2", true),
    key_def(KeyCode::KEY_F3, "f3", &[], "F3", true),
    key_def(KeyCode::KEY_F4, "f4", &[], "F4", true),
    key_def(KeyCode::KEY_F5, "f5", &[], "F5", true),
    key_def(KeyCode::KEY_F6, "f6", &[], "F6", true),
    key_def(KeyCode::KEY_F7, "f7", &[], "F7", true),
    key_def(KeyCode::KEY_F8, "f8", &[], "F8", true),
    key_def(KeyCode::KEY_F9, "f9", &[], "F9", true),
    key_def(KeyCode::KEY_F10, "f10", &[], "F10", true),
    key_def(KeyCode::KEY_F11, "f11", &[], "F11", true),
    key_def(KeyCode::KEY_F12, "f12", &[], "F12", true),
    key_def(KeyCode::KEY_PAUSE, "pause", &[], "Pause", true),
    key_def(KeyCode::KEY_SCROLLLOCK, "scrolllock", &[], "ScrollLock", true),
    key_def(KeyCode::KEY_INSERT, "insert", &["ins"], "Insert", true),
    key_def(KeyCode::KEY_CAPSLOCK, "capslock", &["caps"], "CapsLock", true),
    key_def(KeyCode::KEY_HOME, "home", &[], "Home", false),
    key_def(KeyCode::KEY_END, "end", &[], "End", false),
    key_def(KeyCode::KEY_PAGEUP, "pageup", &["pgup"], "PageUp", false),
    key_def(KeyCode::KEY_PAGEDOWN, "pagedown", &["pgdn"], "PageDown", false),
    key_def(KeyCode::KEY_DELETE, "delete", &["del"], "Delete", false),
    key_def(KeyCode::KEY_UP, "up", &[], "Up", false),
    key_def(KeyCode::KEY_DOWN, "down", &[], "Down", false),
    key_def(KeyCode::KEY_LEFT, "left", &[], "Left", false),
    key_def(KeyCode::KEY_RIGHT, "right", &[], "Right", false),
];

fn lookup_key_index_by_token(lower: &str) -> Option<usize> {
    HOTKEY_KEYS
        .iter()
        .position(|def| def.canonical == lower || def.aliases.contains(&lower))
}

fn lookup_key_index_by_code(target: KeyCode) -> Option<usize> {
    HOTKEY_KEYS.iter().position(|def| def.key == target)
}

fn parse_modifier_token(lower: &str) -> Option<ModifierMask> {
    match lower {
        "ctrl" | "control" => Some(ModifierMask::CTRL),
        "alt" => Some(ModifierMask::ALT),
        "shift" => Some(ModifierMask::SHIFT),
        "super" | "meta" | "win" | "mod" => Some(ModifierMask::SUPER),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToggleHotkeyKind {
    ModifierChord { mods: ModifierMask },
    KeyChord { mods: ModifierMask, key_index: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToggleHotkey(ToggleHotkeyKind);

impl ToggleHotkey {
    pub const DEFAULT: Self = Self(ToggleHotkeyKind::ModifierChord {
        mods: ModifierMask::CTRL.with(ModifierMask::SHIFT),
    });

    pub fn modifier_chord(mods: ModifierMask) -> Result<Self, String> {
        if !mods.without(ALL_MODS).is_empty() {
            return Err("toggle hotkey contains unsupported modifier bits".to_string());
        }
        if mods.count() < 2 {
            return Err(
                "modifier-only toggle hotkey requires at least two modifiers".to_string(),
            );
        }
        Ok(Self(ToggleHotkeyKind::ModifierChord { mods }))
    }

    pub fn key_chord(mods: ModifierMask, key: u16) -> Result<Self, String> {
        let key_index = lookup_key_index_by_code(KeyCode::new(key))
            .ok_or_else(|| format!("unsupported toggle hotkey evdev keycode: {key}"))?;
        Self::from_key_index(mods, key_index)
    }

    fn from_key_index(mods: ModifierMask, key_index: usize) -> Result<Self, String> {
        if !mods.without(ALL_MODS).is_empty() {
            return Err("toggle hotkey contains unsupported modifier bits".to_string());
        }
        let def = &HOTKEY_KEYS[key_index];
        if mods.is_empty() && !def.allow_standalone {
            return Err(format!(
                "key '{}' requires a modifier (e.g. ctrl+{}, alt+{})",
                def.canonical, def.canonical, def.canonical
            ));
        }
        if def.key == KeyCode::KEY_ESC && mods == EMERGENCY_MODS {
            return Err(
                "toggle hotkey cannot collide with emergency ungrab chord (ctrl+alt+shift+esc)"
                    .to_string(),
            );
        }
        Ok(Self(ToggleHotkeyKind::KeyChord { mods, key_index }))
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("toggle hotkey must not be empty".to_string());
        }

        let mut mods = ModifierMask::NONE;
        let mut key_index: Option<usize> = None;

        for part in trimmed.split('+') {
            let token = part.trim();
            if token.is_empty() {
                return Err(format!("invalid empty token in toggle hotkey: {raw:?}"));
            }
            let lower = token.to_ascii_lowercase();
            if let Some(mod_bit) = parse_modifier_token(&lower) {
                if mods.contains(mod_bit) {
                    return Err(format!("duplicate modifier {token:?} in toggle hotkey: {raw:?}"));
                }
                mods = mods.with(mod_bit);
            } else if let Some(idx) = lookup_key_index_by_token(&lower) {
                if key_index.is_some() {
                    return Err(format!(
                        "toggle hotkey must contain at most one non-modifier key: {raw:?}"
                    ));
                }
                key_index = Some(idx);
            } else {
                return Err(format!("unknown key {token:?} in toggle hotkey: {raw:?}"));
            }
        }

        match key_index {
            None => Self::modifier_chord(mods),
            Some(idx) => Self::from_key_index(mods, idx),
        }
    }

    pub const fn modifiers(self) -> ModifierMask {
        match self.0 {
            ToggleHotkeyKind::ModifierChord { mods }
            | ToggleHotkeyKind::KeyChord { mods, .. } => mods,
        }
    }

    pub const fn key_code(self) -> Option<u16> {
        match self.0 {
            ToggleHotkeyKind::ModifierChord { .. } => None,
            ToggleHotkeyKind::KeyChord { key_index, .. } => {
                Some(HOTKEY_KEYS[key_index].key.code())
            }
        }
    }

    pub const fn is_modifier_chord(self) -> bool {
        matches!(self.0, ToggleHotkeyKind::ModifierChord { .. })
    }

    pub const fn is_key_chord(self) -> bool {
        matches!(self.0, ToggleHotkeyKind::KeyChord { .. })
    }

    pub fn keycap_labels(&self) -> Vec<String> {
        let mut labels = Vec::with_capacity(5);
        let mods = self.modifiers();
        for (bit, _, label) in MODIFIER_ORDER {
            if mods.contains(bit) {
                labels.push(label.to_string());
            }
        }
        if let ToggleHotkeyKind::KeyChord { key_index, .. } = self.0 {
            labels.push(HOTKEY_KEYS[key_index].keycap.to_string());
        }
        labels
    }

    pub fn display_label(&self) -> String {
        self.keycap_labels().join("+")
    }
}

impl Default for ToggleHotkey {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl FromStr for ToggleHotkey {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for ToggleHotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mods = self.modifiers();
        let mut first = true;
        for (bit, name, _) in MODIFIER_ORDER {
            if mods.contains(bit) {
                if !first {
                    f.write_str("+")?;
                }
                f.write_str(name)?;
                first = false;
            }
        }
        if let ToggleHotkeyKind::KeyChord { key_index, .. } = self.0 {
            if !first {
                f.write_str("+")?;
            }
            f.write_str(HOTKEY_KEYS[key_index].canonical)?;
        }
        Ok(())
    }
}

impl Serialize for ToggleHotkey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ToggleHotkey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyOutcome {
    None,
    ToggleLanguage { swallow: bool },
    SwallowKey,
    EmergencyRelease,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SideModState(u8);

impl SideModState {
    const fn side_bit(code: u16) -> Option<u8> {
        match KeyCode::new(code) {
            KeyCode::KEY_LEFTCTRL => Some(LEFT_CTRL),
            KeyCode::KEY_RIGHTCTRL => Some(RIGHT_CTRL),
            KeyCode::KEY_LEFTSHIFT => Some(LEFT_SHIFT),
            KeyCode::KEY_RIGHTSHIFT => Some(RIGHT_SHIFT),
            KeyCode::KEY_LEFTALT => Some(LEFT_ALT),
            KeyCode::KEY_RIGHTALT => Some(RIGHT_ALT),
            KeyCode::KEY_LEFTMETA => Some(LEFT_SUPER),
            KeyCode::KEY_RIGHTMETA => Some(RIGHT_SUPER),
            _ => None,
        }
    }

    const fn mod_mask_for_code(code: u16) -> ModifierMask {
        match KeyCode::new(code) {
            KeyCode::KEY_LEFTCTRL | KeyCode::KEY_RIGHTCTRL => ModifierMask::CTRL,
            KeyCode::KEY_LEFTSHIFT | KeyCode::KEY_RIGHTSHIFT => ModifierMask::SHIFT,
            KeyCode::KEY_LEFTALT | KeyCode::KEY_RIGHTALT => ModifierMask::ALT,
            KeyCode::KEY_LEFTMETA | KeyCode::KEY_RIGHTMETA => ModifierMask::SUPER,
            _ => ModifierMask::NONE,
        }
    }

    fn update(&mut self, code: u16, pressed: bool) -> bool {
        let Some(bit) = Self::side_bit(code) else {
            return false;
        };
        if pressed {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
        true
    }

    const fn mask(self) -> ModifierMask {
        let mut mask = ModifierMask::NONE;
        if (self.0 & (LEFT_SHIFT | RIGHT_SHIFT)) != 0 {
            mask = mask.with(ModifierMask::SHIFT);
        }
        if (self.0 & (LEFT_CTRL | RIGHT_CTRL)) != 0 {
            mask = mask.with(ModifierMask::CTRL);
        }
        if (self.0 & (LEFT_ALT | RIGHT_ALT)) != 0 {
            mask = mask.with(ModifierMask::ALT);
        }
        if (self.0 & (LEFT_SUPER | RIGHT_SUPER)) != 0 {
            mask = mask.with(ModifierMask::SUPER);
        }
        mask
    }
}

pub const MODIFIER_CHORD_MAX_TAP: Duration = Duration::from_millis(450);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum ToggleState {
    #[default]
    Idle,
    Arming {
        saw_all: bool,
        poisoned: bool,
        armed_at: Instant,
    },
}

#[derive(Debug, Default)]
pub struct HotkeyTracker {
    sides: SideModState,
    non_mod_keys: KeyBitset,
    toggle: ToggleState,
    toggle_hotkey: ToggleHotkey,
    swallowed_key: Option<u16>,
    capture_suspended: bool,
}

impl HotkeyTracker {
    pub const fn new() -> Self {
        Self::with_toggle(ToggleHotkey::DEFAULT)
    }

    pub const fn with_toggle(toggle_hotkey: ToggleHotkey) -> Self {
        Self {
            sides: SideModState(0),
            non_mod_keys: KeyBitset::new(),
            toggle: ToggleState::Idle,
            toggle_hotkey,
            swallowed_key: None,
            capture_suspended: false,
        }
    }

    pub const fn toggle_hotkey(&self) -> ToggleHotkey {
        self.toggle_hotkey
    }

    pub fn set_toggle_hotkey(&mut self, hotkey: ToggleHotkey) {
        self.toggle_hotkey = hotkey;
        self.toggle = ToggleState::Idle;
    }

    pub fn set_capture_suspended(&mut self, suspended: bool) {
        self.capture_suspended = suspended;
        if suspended {
            self.toggle = ToggleState::Idle;
        }
    }

    pub const fn is_capture_suspended(&self) -> bool {
        self.capture_suspended
    }

    pub const fn modifiers(&self) -> ModifierMask {
        self.sides.mask()
    }

    pub const fn is_arming(&self) -> bool {
        matches!(self.toggle, ToggleState::Arming { .. })
    }

    pub fn on_key(&mut self, code: u16, value: i32) -> HotkeyOutcome {
        self.on_key_at(code, value, Instant::now())
    }

    pub fn on_key_at(&mut self, code: u16, value: i32, now: Instant) -> HotkeyOutcome {
        let pressed = match value {
            1 => true,
            0 => false,
            2 => {
                return if self.swallowed_key == Some(code) {
                    HotkeyOutcome::SwallowKey
                } else {
                    HotkeyOutcome::None
                };
            }
            _ => return HotkeyOutcome::None,
        };

        let prev_mods = self.sides.mask();
        let had_other_non_mod = !self.non_mod_keys.is_empty();
        let is_modifier = self.sides.update(code, pressed);
        if !is_modifier {
            if pressed {
                self.non_mod_keys.set(code);
            } else {
                self.non_mod_keys.clear(code);
            }
        }

        let mods = self.sides.mask();
        if pressed && KeyCode::new(code) == KeyCode::KEY_ESC && mods.contains(EMERGENCY_MODS) {
            self.toggle = ToggleState::Idle;
            self.swallowed_key = None;
            return HotkeyOutcome::EmergencyRelease;
        }

        if !pressed && self.swallowed_key == Some(code) {
            self.swallowed_key = None;
            return HotkeyOutcome::SwallowKey;
        }

        if self.capture_suspended {
            return HotkeyOutcome::None;
        }

        match self.toggle_hotkey.0 {
            ToggleHotkeyKind::ModifierChord { mods: target_mods } => {
                if pressed {
                    let code_mod = SideModState::mod_mask_for_code(code);
                    let is_target_mod = !code_mod.is_empty() && target_mods.contains(code_mod);
                    if is_target_mod {
                        match self.toggle {
                            ToggleState::Idle => {
                                let clean_entry = !prev_mods.intersects(target_mods)
                                    && mods.without(target_mods).is_empty();
                                if clean_entry {
                                    self.toggle = ToggleState::Arming {
                                        saw_all: mods == target_mods,
                                        poisoned: false,
                                        armed_at: now,
                                    };
                                }
                            }
                            ToggleState::Arming {
                                ref mut saw_all,
                                poisoned,
                                ..
                            } => {
                                if !poisoned && mods == target_mods {
                                    *saw_all = true;
                                }
                            }
                        }
                    } else if let ToggleState::Arming {
                        ref mut poisoned, ..
                    } = self.toggle
                    {
                        *poisoned = true;
                    }
                } else if let ToggleState::Arming {
                    saw_all,
                    poisoned,
                    armed_at,
                } = self.toggle
                    && !mods.intersects(target_mods)
                {
                    self.toggle = ToggleState::Idle;
                    if saw_all
                        && !poisoned
                        && self.non_mod_keys.is_empty()
                        && now.saturating_duration_since(armed_at) <= MODIFIER_CHORD_MAX_TAP
                    {
                        return HotkeyOutcome::ToggleLanguage { swallow: false };
                    }
                }
            }
            ToggleHotkeyKind::KeyChord {
                mods: target_mods,
                key_index,
            } => {
                let target_key = HOTKEY_KEYS[key_index].key.code();
                if pressed
                    && !is_modifier
                    && !had_other_non_mod
                    && code == target_key
                    && mods == target_mods
                {
                    self.swallowed_key = Some(code);
                    self.toggle = ToggleState::Idle;
                    return HotkeyOutcome::ToggleLanguage { swallow: true };
                }
            }
        }

        HotkeyOutcome::None
    }

    pub fn on_pointer_activity(&mut self) {
        if let ToggleState::Arming {
            ref mut poisoned, ..
        } = self.toggle
        {
            *poisoned = true;
        }
    }

    pub fn release_disconnected_key(&mut self, code: u16) {
        if !self.sides.update(code, false) {
            self.non_mod_keys.clear(code);
        }
        if self.swallowed_key == Some(code) {
            self.swallowed_key = None;
        }
        self.toggle = ToggleState::Idle;
    }

    pub fn reset(&mut self) {
        self.sides = SideModState(0);
        self.non_mod_keys.clear_all();
        self.toggle = ToggleState::Idle;
        self.swallowed_key = None;
    }
}
