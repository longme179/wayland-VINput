use std::collections::BTreeSet;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Location, Modifiers};

use crate::hotkey::ToggleHotkey;

const MODIFIER_ORDER: &[(&str, &str)] = &[
    ("ctrl", "Ctrl"),
    ("alt", "Alt"),
    ("shift", "Shift"),
    ("super", "Super"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecorderOutcome {
    None,
    Preview(Vec<String>),
    Commit {
        hotkey: ToggleHotkey,
        keycaps: Vec<String>,
    },
    Cancel,
    Error(String),
}

#[derive(Debug, Default)]
pub struct ShortcutRecorder {
    active: bool,
    pressed_mod_sides: BTreeSet<(&'static str, u8)>,
    chord_mods: BTreeSet<&'static str>,
    poisoned: bool,
}

impl ShortcutRecorder {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn start(&mut self) {
        self.active = true;
        self.pressed_mod_sides.clear();
        self.chord_mods.clear();
        self.poisoned = false;
    }

    pub fn cancel(&mut self) -> RecorderOutcome {
        self.active = false;
        self.pressed_mod_sides.clear();
        self.chord_mods.clear();
        self.poisoned = false;
        RecorderOutcome::Cancel
    }

    fn ordered_mod_keycaps(mods: &BTreeSet<&'static str>) -> Vec<String> {
        MODIFIER_ORDER
            .iter()
            .filter(|(id, _)| mods.contains(id))
            .map(|(_, label)| (*label).to_string())
            .collect()
    }

    fn modifier_side(key: &Key, location: Location) -> Option<(&'static str, u8)> {
        let side = match location {
            Location::Right => 1,
            _ => 0,
        };
        match key {
            Key::Named(Named::Control) => Some(("ctrl", side)),
            Key::Named(Named::Alt) => Some(("alt", side)),
            Key::Named(Named::Shift) => Some(("shift", side)),
            Key::Named(Named::Super) => Some(("super", side)),
            _ => None,
        }
    }

    fn key_to_canonical(key: &Key) -> Option<String> {
        match key {
            Key::Character(text) => {
                let s = text.as_str();
                if s.len() == 1 {
                    let ch = s.chars().next()?;
                    if ch.is_ascii_alphanumeric() {
                        return Some(ch.to_ascii_lowercase().to_string());
                    }
                    let mapped = match ch {
                        '`' | '~' => "grave",
                        '-' | '_' => "minus",
                        '=' | '+' => "equal",
                        '[' | '{' => "leftbrace",
                        ']' | '}' => "rightbrace",
                        '\\' | '|' => "backslash",
                        ';' | ':' => "semicolon",
                        '\'' | '"' => "apostrophe",
                        ',' | '<' => "comma",
                        '.' | '>' => "dot",
                        '/' | '?' => "slash",
                        ' ' => "space",
                        _ => return None,
                    };
                    return Some(mapped.to_string());
                }
                None
            }
            Key::Named(named) => {
                let mapped = match named {
                    Named::Space => "space",
                    Named::Tab => "tab",
                    Named::Enter => "enter",
                    Named::Escape => "esc",
                    Named::Backspace => "backspace",
                    Named::Delete => "delete",
                    Named::Insert => "insert",
                    Named::Home => "home",
                    Named::End => "end",
                    Named::PageUp => "pageup",
                    Named::PageDown => "pagedown",
                    Named::ArrowUp => "up",
                    Named::ArrowDown => "down",
                    Named::ArrowLeft => "left",
                    Named::ArrowRight => "right",
                    Named::F1 => "f1",
                    Named::F2 => "f2",
                    Named::F3 => "f3",
                    Named::F4 => "f4",
                    Named::F5 => "f5",
                    Named::F6 => "f6",
                    Named::F7 => "f7",
                    Named::F8 => "f8",
                    Named::F9 => "f9",
                    Named::F10 => "f10",
                    Named::F11 => "f11",
                    Named::F12 => "f12",
                    _ => return None,
                };
                Some(mapped.to_string())
            }
            Key::Unidentified => None,
        }
    }

    pub fn on_key_press(
        &mut self,
        key: &Key,
        location: Location,
        modifiers: Modifiers,
    ) -> RecorderOutcome {
        if !self.active {
            return RecorderOutcome::None;
        }

        if let Some(mod_side) = Self::modifier_side(key, location) {
            if self.pressed_mod_sides.is_empty() {
                self.chord_mods.clear();
                self.poisoned = false;
            }
            self.pressed_mod_sides.insert(mod_side);
            self.chord_mods.insert(mod_side.0);
            return RecorderOutcome::Preview(Self::ordered_mod_keycaps(&self.chord_mods));
        }

        let mut effective_mods: BTreeSet<&'static str> = self
            .pressed_mod_sides
            .iter()
            .map(|(m, _)| *m)
            .collect();
        if modifiers.control() {
            effective_mods.insert("ctrl");
        }
        if modifiers.alt() {
            effective_mods.insert("alt");
        }
        if modifiers.shift() {
            effective_mods.insert("shift");
        }
        if modifiers.logo() {
            effective_mods.insert("super");
        }

        let canonical_key = Self::key_to_canonical(key);
        if canonical_key.as_deref() == Some("esc") && effective_mods.is_empty() {
            return self.cancel();
        }

        let Some(canonical_key) = canonical_key else {
            if !self.pressed_mod_sides.is_empty() {
                self.poisoned = true;
            }
            return RecorderOutcome::Error("Unsupported key for shortcut".to_string());
        };

        let mut parts: Vec<String> = MODIFIER_ORDER
            .iter()
            .filter(|(id, _)| effective_mods.contains(id))
            .map(|(id, _)| (*id).to_string())
            .collect();
        parts.push(canonical_key);

        match ToggleHotkey::parse(&parts.join("+")) {
            Ok(hotkey) => {
                self.active = false;
                self.pressed_mod_sides.clear();
                self.chord_mods.clear();
                self.poisoned = false;
                let keycaps = hotkey.keycap_labels();
                RecorderOutcome::Commit { hotkey, keycaps }
            }
            Err(err) => {
                if !self.pressed_mod_sides.is_empty() {
                    self.poisoned = true;
                }
                RecorderOutcome::Error(err)
            }
        }
    }

    pub fn on_key_release(&mut self, key: &Key, location: Location) -> RecorderOutcome {
        if !self.active {
            return RecorderOutcome::None;
        }
        let Some(mod_side) = Self::modifier_side(key, location) else {
            return RecorderOutcome::None;
        };

        self.pressed_mod_sides.remove(&mod_side);
        if !self.pressed_mod_sides.is_empty() {
            if self.poisoned {
                return RecorderOutcome::None;
            }
            return RecorderOutcome::Preview(Self::ordered_mod_keycaps(&self.chord_mods));
        }

        let candidate_mods = std::mem::take(&mut self.chord_mods);
        let was_poisoned = self.poisoned;
        self.poisoned = false;

        if was_poisoned || candidate_mods.is_empty() {
            return RecorderOutcome::None;
        }

        if candidate_mods.len() >= 2 {
            let ordered: Vec<&str> = MODIFIER_ORDER
                .iter()
                .filter(|(id, _)| candidate_mods.contains(id))
                .map(|(id, _)| *id)
                .collect();
            if let Ok(hotkey) = ToggleHotkey::parse(&ordered.join("+")) {
                self.active = false;
                let keycaps = hotkey.keycap_labels();
                return RecorderOutcome::Commit { hotkey, keycaps };
            }
        }

        RecorderOutcome::Error(
            "Press at least two modifiers (e.g. Ctrl+Shift) or a modifier with a key (e.g. Alt+Z)"
                .to_string(),
        )
    }
}
