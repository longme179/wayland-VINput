use crate::engine::{BackspaceOutcome, MacroTable, TelexEngine};
use crate::injector::keymap::{
    ASCII_KEYS, EVDEV_BACKSPACE, EVDEV_CAPSLOCK, EVDEV_ENTER, EVDEV_LEFTALT, EVDEV_LEFTCTRL,
    EVDEV_LEFTMETA, EVDEV_LEFTSHIFT, EVDEV_RIGHTALT, EVDEV_SPACE, EVDEV_TAB, lookup_char,
};
use crate::input::KeyBitset;
use crate::types::{AppProfile, InputMode, ModifierMask};

const EVDEV_RIGHTSHIFT: u16 = 54;
const EVDEV_RIGHTCTRL: u16 = 97;
const EVDEV_RIGHTMETA: u16 = 126;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputOp {
    UinputKey {
        code: u16,
        value: i32,
    },
    VkDiff {
        backspaces: usize,
        text: String,
        browser_safe: bool,
    },
    VkKeyTap {
        evdev_code: u16,
        shift: bool,
    },
}

const fn is_modifier_key(code: u16) -> bool {
    matches!(
        code,
        EVDEV_LEFTCTRL
            | EVDEV_RIGHTCTRL
            | EVDEV_LEFTSHIFT
            | EVDEV_RIGHTSHIFT
            | EVDEV_LEFTALT
            | EVDEV_RIGHTALT
            | EVDEV_LEFTMETA
            | EVDEV_RIGHTMETA
    )
}

pub fn evdev_to_ascii(code: u16, shift: bool, caps_lock: bool) -> Option<char> {
    match code {
        EVDEV_SPACE => return Some(' '),
        EVDEV_TAB => return Some('\t'),
        EVDEV_ENTER => return Some('\n'),
        _ => {}
    }

    for entry in &ASCII_KEYS {
        if entry.evdev_code == code {
            let use_upper = if entry.lower.is_ascii_alphabetic() {
                shift ^ caps_lock
            } else {
                shift
            };
            return Some(if use_upper { entry.upper } else { entry.lower });
        }
    }

    None
}

#[derive(Debug, Default)]
pub struct InputRouter {
    engine: TelexEngine,
    swallowed_keys: KeyBitset,
    uinput_held: KeyBitset,
    caps_lock: bool,
}

impl InputRouter {
    pub fn new(macros: MacroTable) -> Self {
        Self::with_options(macros, false)
    }

    pub fn with_options(macros: MacroTable, restore_double_tone_undo: bool) -> Self {
        Self {
            engine: TelexEngine::with_options(macros, restore_double_tone_undo),
            swallowed_keys: KeyBitset::new(),
            uinput_held: KeyBitset::new(),
            caps_lock: false,
        }
    }

    pub fn reload_macros(&mut self, macros: MacroTable) {
        let restore = self.engine.restore_double_tone_undo();
        self.engine = TelexEngine::with_options(macros, restore);
    }

    pub fn reload_config(&mut self, macros: MacroTable, restore_double_tone_undo: bool) {
        self.engine = TelexEngine::with_options(macros, restore_double_tone_undo);
    }

    pub fn set_restore_double_tone_undo(&mut self, enabled: bool) {
        self.engine.set_restore_double_tone_undo(enabled);
    }

    pub fn restore_double_tone_undo(&self) -> bool {
        self.engine.restore_double_tone_undo()
    }

    pub fn flush(&mut self) {
        self.engine.flush();
    }

    pub fn is_composing(&self) -> bool {
        self.engine.is_composing()
    }

    fn emit_uinput(&mut self, code: u16, value: i32, out: &mut Vec<OutputOp>) {
        match value {
            1 => self.uinput_held.set(code),
            0 => self.uinput_held.clear(code),
            _ => {}
        }
        out.push(OutputOp::UinputKey { code, value });
    }

    pub fn handle_key(
        &mut self,
        code: u16,
        value: i32,
        mods: ModifierMask,
        mode: InputMode,
        profile: AppProfile,
        out: &mut Vec<OutputOp>,
    ) {
        if value == 0 {
            if self.swallowed_keys.contains(code) {
                self.swallowed_keys.clear(code);
                return;
            }
            self.emit_uinput(code, 0, out);
            return;
        }

        if is_modifier_key(code) {
            self.emit_uinput(code, value, out);
            return;
        }

        if mods.has_non_shift() {
            if value == 2 && self.swallowed_keys.contains(code) {
                return;
            }
            if value == 1 {
                self.engine.flush();
            }
            self.emit_uinput(code, value, out);
            return;
        }

        if code == EVDEV_CAPSLOCK {
            if value == 1 {
                self.caps_lock = !self.caps_lock;
            }
            self.emit_uinput(code, value, out);
            return;
        }

        if mode == InputMode::English {
            if value == 2 && self.swallowed_keys.contains(code) {
                return;
            }
            self.emit_uinput(code, value, out);
            return;
        }

        if value != 1 && value != 2 {
            return;
        }

        if value == 2 && self.uinput_held.contains(code) {
            self.emit_uinput(code, value, out);
            return;
        }

        let browser_safe = profile == AppProfile::BrowserSafe;

        if code == EVDEV_BACKSPACE {
            self.swallowed_keys.set(code);
            match self.engine.feed_backspace() {
                BackspaceOutcome::PassThrough | BackspaceOutcome::RestoredPreviousWord => {
                    out.push(OutputOp::VkKeyTap {
                        evdev_code: EVDEV_BACKSPACE,
                        shift: false,
                    });
                }
                BackspaceOutcome::EmitDiff(diff) => {
                    out.push(OutputOp::VkDiff {
                        backspaces: diff.backspaces,
                        text: diff.text,
                        browser_safe,
                    });
                }
            }
            return;
        }

        if mods.contains(ModifierMask::SHIFT) && matches!(code, EVDEV_ENTER | EVDEV_TAB) {
            let boundary_ch = if code == EVDEV_ENTER { '\n' } else { '\t' };
            if self.engine.is_composing() {
                self.swallowed_keys.set(code);
                let diff = self.engine.commit_boundary(boundary_ch);
                if !diff.is_empty() {
                    out.push(OutputOp::VkDiff {
                        backspaces: diff.backspaces,
                        text: diff.text,
                        browser_safe,
                    });
                }
                out.push(OutputOp::VkKeyTap {
                    evdev_code: code,
                    shift: true,
                });
            } else if value == 2 && self.swallowed_keys.contains(code) {
                out.push(OutputOp::VkKeyTap {
                    evdev_code: code,
                    shift: true,
                });
            } else {
                self.engine.flush();
                self.emit_uinput(code, value, out);
            }
            return;
        }

        if let Some(ch) = evdev_to_ascii(code, mods.contains(ModifierMask::SHIFT), self.caps_lock) {
            if ch.is_ascii_alphabetic() {
                self.swallowed_keys.set(code);
                let diff = self.engine.feed_char(ch);
                if !diff.is_empty() {
                    out.push(OutputOp::VkDiff {
                        backspaces: diff.backspaces,
                        text: diff.text,
                        browser_safe,
                    });
                }
            } else if self.engine.is_composing() {
                self.swallowed_keys.set(code);
                let diff = self.engine.feed_boundary(ch);
                out.push(OutputOp::VkDiff {
                    backspaces: diff.backspaces,
                    text: diff.text,
                    browser_safe,
                });
            } else {
                self.engine.flush();
                if value == 2 && self.swallowed_keys.contains(code) {
                    if let Some(spec) = lookup_char(ch) {
                        out.push(OutputOp::VkKeyTap {
                            evdev_code: spec.evdev_code,
                            shift: spec.needs_shift,
                        });
                    }
                } else {
                    self.emit_uinput(code, value, out);
                }
            }
            return;
        }

        self.engine.flush();
        self.emit_uinput(code, value, out);
    }
}
