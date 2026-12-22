use crate::input::KeyBitset;
use crate::types::ModifierMask;

const KEY_ESC: u16 = 1;
const KEY_LEFTCTRL: u16 = 29;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_RIGHTSHIFT: u16 = 54;
const KEY_LEFTALT: u16 = 56;
const KEY_RIGHTCTRL: u16 = 97;
const KEY_RIGHTALT: u16 = 100;
const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;

const LEFT_CTRL: u8 = 1 << 0;
const RIGHT_CTRL: u8 = 1 << 1;
const LEFT_SHIFT: u8 = 1 << 2;
const RIGHT_SHIFT: u8 = 1 << 3;
const LEFT_ALT: u8 = 1 << 4;
const RIGHT_ALT: u8 = 1 << 5;
const LEFT_SUPER: u8 = 1 << 6;
const RIGHT_SUPER: u8 = 1 << 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyOutcome {
    None,
    ToggleLanguage,
    EmergencyRelease,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SideModState(u8);

impl SideModState {
    const fn side_bit(code: u16) -> Option<u8> {
        match code {
            KEY_LEFTCTRL => Some(LEFT_CTRL),
            KEY_RIGHTCTRL => Some(RIGHT_CTRL),
            KEY_LEFTSHIFT => Some(LEFT_SHIFT),
            KEY_RIGHTSHIFT => Some(RIGHT_SHIFT),
            KEY_LEFTALT => Some(LEFT_ALT),
            KEY_RIGHTALT => Some(RIGHT_ALT),
            KEY_LEFTMETA => Some(LEFT_SUPER),
            KEY_RIGHTMETA => Some(RIGHT_SUPER),
            _ => None,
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum ToggleState {
    #[default]
    Idle,
    Arming {
        saw_both: bool,
        poisoned: bool,
    },
}

const fn is_ctrl_or_shift(code: u16) -> bool {
    matches!(
        code,
        KEY_LEFTCTRL | KEY_RIGHTCTRL | KEY_LEFTSHIFT | KEY_RIGHTSHIFT
    )
}

#[derive(Debug, Default)]
pub struct HotkeyTracker {
    sides: SideModState,
    non_mod_keys: KeyBitset,
    toggle: ToggleState,
}

impl HotkeyTracker {
    pub const fn new() -> Self {
        Self {
            sides: SideModState(0),
            non_mod_keys: KeyBitset::new(),
            toggle: ToggleState::Idle,
        }
    }

    pub const fn modifiers(&self) -> ModifierMask {
        self.sides.mask()
    }

    pub fn on_key(&mut self, code: u16, value: i32) -> HotkeyOutcome {
        let pressed = match value {
            1 => true,
            0 => false,
            _ => return HotkeyOutcome::None,
        };

        let prev_mods = self.sides.mask();
        let is_modifier = self.sides.update(code, pressed);
        if !is_modifier {
            if pressed {
                self.non_mod_keys.set(code);
            } else {
                self.non_mod_keys.clear(code);
            }
        }

        let mods = self.sides.mask();
        let emergency_mods = ModifierMask::CTRL
            .with(ModifierMask::ALT)
            .with(ModifierMask::SHIFT);
        if pressed && code == KEY_ESC && mods.contains(emergency_mods) {
            self.toggle = ToggleState::Idle;
            return HotkeyOutcome::EmergencyRelease;
        }

        if pressed {
            if is_ctrl_or_shift(code) {
                match self.toggle {
                    ToggleState::Idle => {
                        let had_toggle_mod = prev_mods.contains(ModifierMask::CTRL)
                            || prev_mods.contains(ModifierMask::SHIFT);
                        let clean_entry = !had_toggle_mod
                            && !mods.contains(ModifierMask::ALT)
                            && !mods.contains(ModifierMask::SUPER)
                            && self.non_mod_keys.is_empty();
                        if clean_entry {
                            self.toggle = ToggleState::Arming {
                                saw_both: false,
                                poisoned: false,
                            };
                        }
                    }
                    ToggleState::Arming {
                        ref mut saw_both,
                        poisoned,
                    } => {
                        if !poisoned
                            && mods.contains(ModifierMask::CTRL)
                            && mods.contains(ModifierMask::SHIFT)
                        {
                            *saw_both = true;
                        }
                    }
                }
            } else if let ToggleState::Arming {
                ref mut poisoned, ..
            } = self.toggle
            {
                *poisoned = true;
            }
        } else if let ToggleState::Arming { saw_both, poisoned } = self.toggle
            && !mods.contains(ModifierMask::CTRL)
            && !mods.contains(ModifierMask::SHIFT)
        {
            self.toggle = ToggleState::Idle;
            if saw_both && !poisoned {
                return HotkeyOutcome::ToggleLanguage;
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

    pub fn reset(&mut self) {
        self.sides = SideModState(0);
        self.non_mod_keys.clear_all();
        self.toggle = ToggleState::Idle;
    }
}
