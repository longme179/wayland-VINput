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

const EVDEV_S: u16 = 31;
const EVDEV_RIGHTSHIFT: u16 = 54;
const EVDEV_KPASTERISK: u16 = 55;
pub const EVDEV_NUMLOCK: u16 = 69;
const EVDEV_KP7: u16 = 71;
const EVDEV_KP8: u16 = 72;
const EVDEV_KP9: u16 = 73;
const EVDEV_KPMINUS: u16 = 74;
const EVDEV_KP4: u16 = 75;
const EVDEV_KP5: u16 = 76;
const EVDEV_KP6: u16 = 77;
const EVDEV_KPPLUS: u16 = 78;
const EVDEV_KP1: u16 = 79;
const EVDEV_KP2: u16 = 80;
const EVDEV_KP3: u16 = 81;
const EVDEV_KP0: u16 = 82;
const EVDEV_KPDOT: u16 = 83;
const EVDEV_KPENTER: u16 = 96;
const EVDEV_RIGHTCTRL: u16 = 97;
const EVDEV_KPSLASH: u16 = 98;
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
    evdev_to_ascii_with_num_lock(code, shift, caps_lock, true)
}

pub fn evdev_to_ascii_with_num_lock(
    code: u16,
    shift: bool,
    caps_lock: bool,
    num_lock: bool,
) -> Option<char> {
    match code {
        EVDEV_SPACE => return Some(' '),
        EVDEV_TAB => return Some('\t'),
        EVDEV_ENTER | EVDEV_KPENTER => return Some('\n'),
        EVDEV_KPASTERISK => return Some('*'),
        EVDEV_KPMINUS => return Some('-'),
        EVDEV_KPPLUS => return Some('+'),
        EVDEV_KPSLASH => return Some('/'),
        EVDEV_KP7 => return (num_lock && !shift).then_some('7'),
        EVDEV_KP8 => return (num_lock && !shift).then_some('8'),
        EVDEV_KP9 => return (num_lock && !shift).then_some('9'),
        EVDEV_KP4 => return (num_lock && !shift).then_some('4'),
        EVDEV_KP5 => return (num_lock && !shift).then_some('5'),
        EVDEV_KP6 => return (num_lock && !shift).then_some('6'),
        EVDEV_KP1 => return (num_lock && !shift).then_some('1'),
        EVDEV_KP2 => return (num_lock && !shift).then_some('2'),
        EVDEV_KP3 => return (num_lock && !shift).then_some('3'),
        EVDEV_KP0 => return (num_lock && !shift).then_some('0'),
        EVDEV_KPDOT => return (num_lock && !shift).then_some('.'),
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

fn evdev_to_engine_key(
    code: u16,
    shift: bool,
    caps_lock: bool,
    num_lock: bool,
) -> Option<EngineKey> {
    match code {
        EVDEV_BACKSPACE => Some(EngineKey::Backspace),
        EVDEV_SPACE => Some(EngineKey::Space),
        EVDEV_ENTER | EVDEV_KPENTER => Some(EngineKey::Enter { shift }),
        EVDEV_TAB => Some(EngineKey::Tab { shift }),
        EVDEV_ESC => Some(EngineKey::Escape),
        EVDEV_UP => Some(EngineKey::Up),
        EVDEV_DOWN => Some(EngineKey::Down),
        EVDEV_LEFT => Some(EngineKey::Left),
        EVDEV_RIGHT => Some(EngineKey::Right),
        EVDEV_PAGEUP => Some(EngineKey::PageUp),
        EVDEV_PAGEDOWN => Some(EngineKey::PageDown),
        _ => evdev_to_ascii_with_num_lock(code, shift, caps_lock, num_lock).map(EngineKey::Char),
    }
}

fn emit_static_vk_passthrough(key: EngineKey, shift: bool, out: &mut Vec<OutputOp>) -> bool {
    match key {
        EngineKey::Enter { shift: false } => {
            out.push(OutputOp::VkKeyTap {
                evdev_code: EVDEV_ENTER,
                shift: false,
            });
            true
        }
        EngineKey::Tab { shift: false } => {
            out.push(OutputOp::VkKeyTap {
                evdev_code: EVDEV_TAB,
                shift: false,
            });
            true
        }
        EngineKey::Space if !shift => {
            out.push(OutputOp::VkKeyTap {
                evdev_code: EVDEV_SPACE,
                shift: false,
            });
            true
        }
        EngineKey::Char(ch) if lookup_char(ch).is_some() => {
            out.push(OutputOp::VkDiff {
                backspaces: 0,
                text: ch.to_string(),
                browser_safe: false,
            });
            true
        }
        _ => false,
    }
}

fn repeat_swallowed_passthrough(key: EngineKey, out: &mut Vec<OutputOp>) {
    match key {
        EngineKey::Enter { shift } => {
            out.push(OutputOp::VkKeyTap {
                evdev_code: EVDEV_ENTER,
                shift,
            });
        }
        EngineKey::Tab { shift } => {
            out.push(OutputOp::VkKeyTap {
                evdev_code: EVDEV_TAB,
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
        EngineKey::Char(_)
        | EngineKey::Escape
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
    swallowed_stale: KeyBitset,
    uinput_held: KeyBitset,
    last_engine: Option<&'static str>,
    caps_lock: bool,
    num_lock: bool,
}

impl InputRouter {
    pub fn from_config(config: &DaemonConfig) -> Self {
        Self {
            registry: EngineRegistry::from_config(config),
            swallowed_keys: KeyBitset::new(),
            swallowed_stale: KeyBitset::new(),
            uinput_held: KeyBitset::new(),
            last_engine: None,
            caps_lock: false,
            num_lock: false,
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

    pub fn set_caps_lock(&mut self, on: bool) {
        self.caps_lock = on;
    }

    pub const fn caps_lock(&self) -> bool {
        self.caps_lock
    }

    pub fn set_num_lock(&mut self, on: bool) {
        self.num_lock = on;
    }

    pub const fn num_lock(&self) -> bool {
        self.num_lock
    }

    pub fn sync_uinput_key(&mut self, code: u16, value: i32) {
        if value == 1 {
            self.swallowed_keys.clear(code);
            self.swallowed_stale.clear(code);
        }
        self.uinput_held.record_key_event(code, value);
    }

    pub fn is_uinput_held(&self, code: u16) -> bool {
        self.uinput_held.contains(code)
    }

    pub fn deactivate_engine(
        &mut self,
        engine_id: Option<&str>,
        profile: AppProfile,
        out: &mut Vec<OutputOp>,
    ) {
        self.swallowed_stale.union_with(self.swallowed_keys);
        self.last_engine = None;
        if let Some(id) = engine_id
            && let Some(engine) = self.registry.get_mut(id)
        {
            let action = engine.deactivate();
            let browser_safe = profile == AppProfile::BrowserSafe;
            push_engine_action(action, browser_safe, out);
        }
        self.registry.flush_all();
    }

    pub fn passthrough_key(
        &mut self,
        code: u16,
        value: i32,
        mods: ModifierMask,
        out: &mut Vec<OutputOp>,
    ) {
        if value == 0 {
            self.swallowed_stale.clear(code);
            if self.uinput_held.contains(code) {
                self.swallowed_keys.clear(code);
                self.emit_uinput(code, 0, out);
                return;
            }
            if self.swallowed_keys.contains(code) {
                self.swallowed_keys.clear(code);
                return;
            }
            self.emit_uinput(code, 0, out);
            return;
        }
        if value == 2 && self.swallowed_keys.contains(code) {
            return;
        }
        if value == 1 && !mods.has_non_shift() {
            if code == EVDEV_CAPSLOCK {
                self.caps_lock = !self.caps_lock;
            } else if code == EVDEV_NUMLOCK {
                self.num_lock = !self.num_lock;
            }
        }
        self.emit_uinput(code, value, out);
    }

    pub fn release_disconnected_key(&mut self, code: u16, out: &mut Vec<OutputOp>) {
        self.swallowed_stale.clear(code);
        if self.uinput_held.contains(code) {
            self.swallowed_keys.clear(code);
            self.emit_uinput(code, 0, out);
            return;
        }
        if self.swallowed_keys.contains(code) {
            self.swallowed_keys.clear(code);
        }
    }

    pub fn is_composing(&self) -> bool {
        self.registry.is_any_composing()
    }

    pub fn is_composing_engine(&self, engine_id: Option<&str>) -> bool {
        engine_id
            .and_then(|id| self.registry.get(id))
            .is_some_and(InputEngine::is_composing)
    }

    pub fn has_flushable_state(&self, engine_id: Option<&str>) -> bool {
        engine_id
            .and_then(|id| self.registry.get(id))
            .is_some_and(InputEngine::has_flushable_state)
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
        if value == 1 {
            self.swallowed_keys.clear(code);
            self.swallowed_stale.clear(code);
        }
        self.uinput_held.record_key_event(code, value);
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
            self.swallowed_stale.clear(code);
            if self.uinput_held.contains(code) {
                self.swallowed_keys.clear(code);
                self.emit_uinput(code, 0, out);
                return;
            }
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
                if mods == ModifierMask::ALT
                    && code == EVDEV_BACKSPACE
                    && let Some(engine_id) = active_engine
                    && let Some(engine) = self.registry.get_mut(engine_id)
                    && engine.descriptor().delivery == DeliveryKind::StaticXkb
                    && let Some(action) = engine.restore_raw_word()
                {
                    self.swallowed_keys.set(code);
                    push_engine_action(action, profile == AppProfile::BrowserSafe, out);
                    return;
                }
                let is_commit_shortcut = mods == ModifierMask::CTRL
                    && matches!(code, EVDEV_ENTER | EVDEV_KPENTER | EVDEV_S);
                if is_commit_shortcut
                    && let Some(engine_id) = active_engine
                    && let Some(engine) = self.registry.get_mut(engine_id)
                    && engine.descriptor().delivery == DeliveryKind::StaticXkb
                {
                    let action = engine.deactivate();
                    push_engine_action(action, profile == AppProfile::BrowserSafe, out);
                } else {
                    self.registry.flush_all();
                }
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

        if code == EVDEV_NUMLOCK {
            if value == 1 {
                self.num_lock = !self.num_lock;
            }
            self.emit_uinput(code, value, out);
            return;
        }

        let Some(engine_id) = active_engine else {
            if self.last_engine.is_some() {
                self.swallowed_stale.union_with(self.swallowed_keys);
                self.last_engine = None;
            }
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
            if self.last_engine.is_some() {
                self.swallowed_stale.union_with(self.swallowed_keys);
                self.last_engine = None;
            }
            if value == 2 && self.swallowed_keys.contains(code) {
                return;
            }
            self.emit_uinput(code, value, out);
            return;
        };

        let descriptor = engine.descriptor();
        if self.last_engine != Some(descriptor.id) {
            self.swallowed_stale.union_with(self.swallowed_keys);
            self.last_engine = Some(descriptor.id);
        }

        if value == 2 && self.swallowed_stale.contains(code) {
            return;
        }

        let delivery = descriptor.delivery;
        let browser_safe = profile == AppProfile::BrowserSafe;
        let shift = mods.contains(ModifierMask::SHIFT);
        let Some(key) = evdev_to_engine_key(code, shift, self.caps_lock, self.num_lock) else {
            if delivery == DeliveryKind::StaticXkb {
                let action = engine.deactivate();
                push_engine_action(action, browser_safe, out);
            } else {
                engine.flush();
            }
            if value == 2 && self.swallowed_keys.contains(code) {
                return;
            }
            self.emit_uinput(code, value, out);
            return;
        };

        if code == EVDEV_KPDOT && delivery == DeliveryKind::UnicodeCommit {
            if !engine.is_composing() {
                if value == 2 && self.swallowed_keys.contains(code) {
                    return;
                }
                self.emit_uinput(code, value, out);
                return;
            }
            let action = engine.handle_key(EngineKey::Space);
            match action {
                EngineAction::CommitUnicode(mut text) => {
                    text.push('.');
                    self.swallowed_keys.set(code);
                    out.push(OutputOp::UnicodeCommit(text));
                }
                other => {
                    push_engine_action(other, browser_safe, out);
                    self.emit_uinput(code, value, out);
                }
            }
            return;
        }

        if matches!(key, EngineKey::Backspace) && delivery == DeliveryKind::StaticXkb {
            if !engine.is_composing() && shift {
                engine.flush();
                if value == 2 && self.swallowed_keys.contains(code) {
                    out.push(OutputOp::VkKeyTap {
                        evdev_code: EVDEV_BACKSPACE,
                        shift: true,
                    });
                } else {
                    self.emit_uinput(code, value, out);
                }
                return;
            }
            let action = engine.handle_key(key);
            self.swallowed_keys.set(code);
            if matches!(action, EngineAction::PassThrough) {
                out.push(OutputOp::VkKeyTap {
                    evdev_code: EVDEV_BACKSPACE,
                    shift,
                });
            } else {
                push_engine_action(action, browser_safe, out);
            }
            return;
        }

        if delivery == DeliveryKind::StaticXkb
            && matches!(
                key,
                EngineKey::Escape
                    | EngineKey::Up
                    | EngineKey::Down
                    | EngineKey::Left
                    | EngineKey::Right
                    | EngineKey::PageUp
                    | EngineKey::PageDown
            )
        {
            let action = engine.deactivate();
            push_engine_action(action, browser_safe, out);
            if value == 2 && self.swallowed_keys.contains(code) {
                repeat_swallowed_passthrough(key, out);
            } else {
                self.emit_uinput(code, value, out);
            }
            return;
        }

        let action = engine.handle_key(key);

        if matches!(action, EngineAction::PassThrough) {
            if delivery == DeliveryKind::StaticXkb && emit_static_vk_passthrough(key, shift, out) {
                self.swallowed_keys.set(code);
            } else if value == 2 && self.swallowed_keys.contains(code) {
                if delivery == DeliveryKind::StaticXkb {
                    repeat_swallowed_passthrough(key, out);
                }
            } else {
                self.emit_uinput(code, value, out);
            }
        } else {
            self.swallowed_keys.set(code);
            push_engine_action(action, browser_safe, out);
        }
    }
}
