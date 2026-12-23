use crate::config::DaemonConfig;
use crate::engines::vi_telex::MacroTable;
use crate::engines::{
    CandidateState, DeliveryKind, ENGINE_VI_TELEX, EngineAction, EngineKey, EngineRegistry,
    EngineTapKey, InputEngine, TextDiff,
};
use crate::injector::keymap::{
    ASCII_KEYS, EVDEV_BACKSPACE, EVDEV_CAPSLOCK, EVDEV_ENTER, EVDEV_ESC, EVDEV_LEFT, EVDEV_LEFTALT,
    EVDEV_LEFTCTRL, EVDEV_LEFTMETA, EVDEV_LEFTSHIFT, EVDEV_RIGHT, EVDEV_RIGHTALT, EVDEV_SPACE,
    EVDEV_TAB, lookup_char,
};
use crate::input::KeyBitset;
use crate::types::{AppProfile, InputMode, ModifierMask};

const EVDEV_RIGHTSHIFT: u16 = 54;
const EVDEV_RIGHTCTRL: u16 = 97;
const EVDEV_UP: u16 = 103;
const EVDEV_PAGEUP: u16 = 104;
const EVDEV_DOWN: u16 = 108;
const EVDEV_PAGEDOWN: u16 = 109;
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
    UnicodeCommit(String),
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

fn evdev_to_engine_key(code: u16, shift: bool, caps_lock: bool) -> Option<EngineKey> {
    match code {
        EVDEV_BACKSPACE => Some(EngineKey::Backspace),
        EVDEV_SPACE => Some(EngineKey::Space),
        EVDEV_ENTER => Some(EngineKey::Enter { shift }),
        EVDEV_TAB => Some(EngineKey::Tab { shift }),
        EVDEV_ESC => Some(EngineKey::Escape),
        EVDEV_UP => Some(EngineKey::Up),
        EVDEV_DOWN => Some(EngineKey::Down),
        EVDEV_LEFT => Some(EngineKey::Left),
        EVDEV_RIGHT => Some(EngineKey::Right),
        EVDEV_PAGEUP => Some(EngineKey::PageUp),
        EVDEV_PAGEDOWN => Some(EngineKey::PageDown),
        _ => evdev_to_ascii(code, shift, caps_lock).map(EngineKey::Char),
    }
}

fn repeat_swallowed_passthrough(code: u16, key: EngineKey, out: &mut Vec<OutputOp>) {
    match key {
        EngineKey::Enter { shift } | EngineKey::Tab { shift } => {
            out.push(OutputOp::VkKeyTap {
                evdev_code: code,
                shift,
            });
        }
        EngineKey::Space => {
            out.push(OutputOp::VkKeyTap {
                evdev_code: EVDEV_SPACE,
                shift: false,
            });
        }
        EngineKey::Backspace => {
            out.push(OutputOp::VkKeyTap {
                evdev_code: EVDEV_BACKSPACE,
                shift: false,
            });
        }
        EngineKey::Char(ch) => {
            if let Some(spec) = lookup_char(ch) {
                out.push(OutputOp::VkKeyTap {
                    evdev_code: spec.evdev_code,
                    shift: spec.needs_shift,
                });
            }
        }
        EngineKey::Escape
        | EngineKey::Up
        | EngineKey::Down
        | EngineKey::Left
        | EngineKey::Right
        | EngineKey::PageUp
        | EngineKey::PageDown => {}
    }
}

const fn tap_key_to_evdev(key: EngineTapKey) -> u16 {
    match key {
        EngineTapKey::Enter => EVDEV_ENTER,
        EngineTapKey::Tab => EVDEV_TAB,
    }
}

fn push_text_diff(diff: TextDiff, browser_safe: bool, out: &mut Vec<OutputOp>) {
    if diff.is_empty() {
        return;
    }
    if diff.text.chars().all(|ch| lookup_char(ch).is_some()) {
        out.push(OutputOp::VkDiff {
            backspaces: diff.backspaces,
            text: diff.text,
            browser_safe,
        });
        return;
    }
    if diff.backspaces > 0 {
        out.push(OutputOp::VkDiff {
            backspaces: diff.backspaces,
            text: String::new(),
            browser_safe,
        });
    }
    let mut chunk = String::new();
    let mut chars = diff.text.chars().peekable();
    while let Some(ch) = chars.next() {
        let tap_code = match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                Some(EVDEV_ENTER)
            }
            '\n' => Some(EVDEV_ENTER),
            '\t' => Some(EVDEV_TAB),
            _ if ch.is_control() => continue,
            _ => None,
        };
        if let Some(evdev_code) = tap_code {
            if !chunk.is_empty() {
                out.push(OutputOp::UnicodeCommit(std::mem::take(&mut chunk)));
            }
            out.push(OutputOp::VkKeyTap {
                evdev_code,
                shift: false,
            });
        } else {
            chunk.push(ch);
        }
    }
    if !chunk.is_empty() {
        out.push(OutputOp::UnicodeCommit(chunk));
    }
}

fn push_engine_action(action: EngineAction, browser_safe: bool, out: &mut Vec<OutputOp>) {
    match action {
        EngineAction::PassThrough | EngineAction::Swallow => {}
        EngineAction::EmitDiff(diff) => {
            push_text_diff(diff, browser_safe, out);
        }
        EngineAction::CommitUnicode(text) => {
            if !text.is_empty() {
                out.push(OutputOp::UnicodeCommit(text));
            }
        }
        EngineAction::EmitDiffAndKeyTap { diff, key, shift } => {
            push_text_diff(diff, browser_safe, out);
            out.push(OutputOp::VkKeyTap {
                evdev_code: tap_key_to_evdev(key),
                shift,
            });
        }
    }
}

#[derive(Debug, Default)]
pub struct InputRouter {
    registry: EngineRegistry,
    swallowed_keys: KeyBitset,
    uinput_held: KeyBitset,
    caps_lock: bool,
}

impl InputRouter {
    pub fn from_config(config: &DaemonConfig) -> Self {
        Self {
            registry: EngineRegistry::from_config(config),
            swallowed_keys: KeyBitset::new(),
            uinput_held: KeyBitset::new(),
            caps_lock: false,
        }
    }

    pub fn new(macros: MacroTable) -> Self {
        Self::with_options(macros, false)
    }

    pub fn with_options(macros: MacroTable, restore_double_tone_undo: bool) -> Self {
        let config = DaemonConfig {
            macros: macros.entries().clone(),
            restore_double_tone_undo,
            ..DaemonConfig::default()
        };
        Self::from_config(&config)
    }

    pub fn reload_from_config(&mut self, config: &DaemonConfig) {
        self.registry.reload_settings(config);
        self.registry.flush_all();
    }

    pub fn sync_settings(&mut self, config: &DaemonConfig) {
        self.registry.reload_settings(config);
    }

    pub fn flush(&mut self) {
        self.registry.flush_all();
    }

    pub fn is_composing(&self) -> bool {
        self.registry.is_any_composing()
    }

    pub fn is_composing_engine(&self, engine_id: Option<&str>) -> bool {
        engine_id
            .and_then(|id| self.registry.get(id))
            .is_some_and(InputEngine::is_composing)
    }

    pub fn candidate_state(&self, engine_id: Option<&str>) -> Option<CandidateState> {
        engine_id
            .and_then(|id| self.registry.get(id))
            .and_then(InputEngine::candidate_state)
    }

    pub fn uses_candidates(&self, engine_id: Option<&str>) -> bool {
        engine_id
            .and_then(|id| self.registry.get(id))
            .is_some_and(|engine| engine.descriptor().uses_candidates)
    }

    pub fn select_candidate(
        &mut self,
        engine_id: Option<&str>,
        index: usize,
        profile: AppProfile,
        out: &mut Vec<OutputOp>,
    ) -> bool {
        let Some(id) = engine_id else {
            return false;
        };
        let Some(engine) = self.registry.get_mut(id) else {
            return false;
        };
        let Some(action) = engine.select_candidate(index) else {
            return false;
        };
        let browser_safe = profile == AppProfile::BrowserSafe;
        push_engine_action(action, browser_safe, out);
        true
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
        let active_engine = match mode {
            InputMode::English => None,
            InputMode::Vietnamese => Some(ENGINE_VI_TELEX),
        };
        self.handle_key_for_engine(code, value, mods, active_engine, profile, out);
    }

    pub fn handle_key_for_engine(
        &mut self,
        code: u16,
        value: i32,
        mods: ModifierMask,
        active_engine: Option<&str>,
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
                self.registry.flush_all();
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

        let Some(engine_id) = active_engine else {
            if value == 2 && self.swallowed_keys.contains(code) {
                return;
            }
            self.emit_uinput(code, value, out);
            return;
        };

        if value != 1 && value != 2 {
            return;
        }

        if value == 2 && self.uinput_held.contains(code) {
            self.emit_uinput(code, value, out);
            return;
        }

        let Some(engine) = self.registry.get_mut(engine_id) else {
            if value == 2 && self.swallowed_keys.contains(code) {
                return;
            }
            self.emit_uinput(code, value, out);
            return;
        };

        let delivery = engine.descriptor().delivery;
        let shift = mods.contains(ModifierMask::SHIFT);
        let Some(key) = evdev_to_engine_key(code, shift, self.caps_lock) else {
            engine.flush();
            if value == 2 && self.swallowed_keys.contains(code) {
                return;
            }
            self.emit_uinput(code, value, out);
            return;
        };

        let browser_safe = profile == AppProfile::BrowserSafe;
        let action = engine.handle_key(key);

        if matches!(key, EngineKey::Backspace) && delivery == DeliveryKind::StaticXkb {
            self.swallowed_keys.set(code);
            if matches!(action, EngineAction::PassThrough) {
                out.push(OutputOp::VkKeyTap {
                    evdev_code: EVDEV_BACKSPACE,
                    shift: false,
                });
            } else {
                push_engine_action(action, browser_safe, out);
            }
            return;
        }

        if matches!(action, EngineAction::PassThrough) {
            if value == 2 && self.swallowed_keys.contains(code) {
                repeat_swallowed_passthrough(code, key, out);
            } else {
                self.emit_uinput(code, value, out);
            }
        } else {
            self.swallowed_keys.set(code);
            push_engine_action(action, browser_safe, out);
        }
    }
}
