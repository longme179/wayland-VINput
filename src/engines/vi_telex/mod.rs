pub mod buffer;
pub mod validator;
pub mod vowel;

use std::collections::{HashMap, VecDeque};

use buffer::WordBuffer;

use crate::config::DaemonConfig;
use crate::engines::{
    DeliveryKind, ENGINE_VI_TELEX, EngineAction, EngineDescriptor, EngineKey, EngineTapKey,
    InputEngine,
};
pub use crate::engines::{TextDiff, compute_minimal_diff};

pub const DESCRIPTOR: EngineDescriptor = EngineDescriptor {
    id: ENGINE_VI_TELEX,
    short_badge: "VI",
    display_name: "Vietnamese (Telex)",
    delivery: DeliveryKind::StaticXkb,
    uses_candidates: false,
};

pub const UNDO_MAX_DEPTH: usize = 5;

#[derive(Debug, Clone)]
pub struct CommittedWord {
    pub buffer: WordBuffer,
    pub separator: char,
}

#[derive(Debug, Default)]
pub struct UndoStack {
    entries: VecDeque<CommittedWord>,
}

impl UndoStack {
    pub fn push(&mut self, buffer: WordBuffer, separator: char) {
        if self.entries.len() == UNDO_MAX_DEPTH {
            self.entries.pop_front();
        }
        self.entries.push_back(CommittedWord { buffer, separator });
    }

    pub fn pop(&mut self) -> Option<CommittedWord> {
        self.entries.pop_back()
    }

    pub fn back(&self) -> Option<&CommittedWord> {
        self.entries.back()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct MacroTable {
    entries: HashMap<String, String>,
}

impl MacroTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, trigger: impl Into<String>, replacement: impl Into<String>) {
        let key = trigger.into().to_ascii_lowercase();
        self.entries.insert(key, replacement.into());
    }

    pub fn entries(&self) -> &HashMap<String, String> {
        &self.entries
    }

    pub fn expand(&self, raw_word: &str) -> Option<String> {
        if raw_word.is_empty() || self.entries.is_empty() {
            return None;
        }

        let key = raw_word.to_ascii_lowercase();
        let replacement = self.entries.get(&key)?;

        let mut chars = raw_word.chars();
        let first = chars.next()?;
        let char_count = 1 + chars.clone().count();
        let all_upper = first.is_uppercase() && chars.all(|c| !c.is_alphabetic() || c.is_uppercase());

        if all_upper && char_count >= 2 {
            return Some(replacement.to_uppercase());
        }
        if first.is_uppercase() {
            let mut rep_chars = replacement.chars();
            let Some(rep_first) = rep_chars.next() else {
                return Some(String::new());
            };
            let mut out = String::with_capacity(replacement.len());
            for up in rep_first.to_uppercase() {
                out.push(up);
            }
            out.push_str(rep_chars.as_str());
            return Some(out);
        }

        Some(replacement.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackspaceOutcome {
    PassThrough,
    EmitDiff(TextDiff),
    RestoredPreviousWord,
}

#[derive(Debug, Default)]
pub struct TelexEngine {
    active: WordBuffer,
    undo_stack: UndoStack,
    macros: MacroTable,
    restore_double_tone_undo: bool,
}

impl TelexEngine {
    pub fn new(macros: MacroTable) -> Self {
        Self::with_options(macros, false)
    }

    pub fn with_options(macros: MacroTable, restore_double_tone_undo: bool) -> Self {
        Self {
            active: WordBuffer::default(),
            undo_stack: UndoStack::default(),
            macros,
            restore_double_tone_undo,
        }
    }

    pub fn set_restore_double_tone_undo(&mut self, enabled: bool) {
        self.restore_double_tone_undo = enabled;
    }

    pub fn restore_double_tone_undo(&self) -> bool {
        self.restore_double_tone_undo
    }

    pub fn feed_char(&mut self, ch: char) -> TextDiff {
        if is_token_taint_char(ch) {
            let old = self.active.rendered().to_string();
            self.active.push_taint_char(ch);
            return compute_minimal_diff(&old, self.active.rendered());
        }
        if !ch.is_ascii_alphabetic() {
            return self.feed_boundary(ch);
        }

        if self.active.is_empty()
            && self
                .undo_stack
                .back()
                .is_some_and(|last| last.separator == '\'')
            && !self.undo_stack.back().is_some_and(|last| {
                let prev_word = last.buffer.active_word();
                ch == 's'
                    && prev_word.chars().next().is_some_and(char::is_uppercase)
                    && !prev_word.is_ascii()
                    && last.buffer.raw().len() >= 4
                    && (last.buffer.has_tone() || last.buffer.raw().len() >= 5)
                    && validator::is_valid_syllable(prev_word)
            })
            && let Some(prev) = self.undo_stack.pop()
        {
            let mut old = prev.buffer.rendered().to_string();
            old.push('\'');
            self.active = prev.buffer;
            self.active.push_taint_char('\'');
            self.active.push_taint_char(ch);
            return compute_minimal_diff(&old, self.active.rendered());
        }

        let old = self.active.rendered().to_string();
        self.active.push_char(ch, self.restore_double_tone_undo);

        if !self.active.is_raw_locked() && !self.active.has_explicit_undo() {
            let active_word = self.active.active_word();
            let valid_prefix = if self.active.has_pending_stop_tone() {
                validator::is_valid_vi_prefix_ignoring_stop_tone(active_word)
            } else {
                validator::is_valid_vi_prefix(active_word)
            };
            if !valid_prefix {
                if !self.active.has_tone_undo()
                    || self
                        .active
                        .should_restore_double_tone_raw(self.restore_double_tone_undo)
                {
                    self.active.force_restore_raw();
                } else {
                    self.active.lock_without_restoring_raw();
                }
            }
        }

        compute_minimal_diff(&old, self.active.rendered())
    }

    pub fn commit_boundary(&mut self, separator: char) -> TextDiff {
        let clears_undo = matches!(separator, '\n' | '\r' | '\t');

        if self.active.is_empty() {
            self.undo_stack.clear();
            return TextDiff::empty();
        }

        let old = self.active.rendered().to_string();

        if !self.active.has_explicit_undo()
            && !self.active.has_locked_prefix()
            && let Some(expanded) = self.macros.expand(self.active.raw())
        {
            let diff = compute_minimal_diff(&old, &expanded);
            if clears_undo {
                self.undo_stack.clear();
            } else {
                self.undo_stack
                    .push(WordBuffer::from_committed(&expanded), separator);
            }
            self.active.clear();
            return diff;
        }

        let restore_double_tone = self
            .active
            .should_restore_double_tone_raw(self.restore_double_tone_undo);
        let active_word = self.active.active_word();
        let keep_undo =
            self.active.has_explicit_undo() && active_word.is_ascii() && !restore_double_tone;
        let valid_vi =
            is_standalone_vi_letter(active_word) || validator::is_valid_syllable(active_word);
        if restore_double_tone
            || (!self.active.is_raw_locked()
                && !keep_undo
                && active_word != self.active.raw()
                && !valid_vi)
        {
            self.active.force_restore_raw();
        }

        let diff = compute_minimal_diff(&old, self.active.rendered());

        let committed = std::mem::take(&mut self.active);
        if clears_undo {
            self.undo_stack.clear();
        } else {
            self.undo_stack.push(committed, separator);
        }

        diff
    }

    pub fn feed_boundary(&mut self, ch: char) -> TextDiff {
        let mut diff = self.commit_boundary(ch);
        diff.text.push(ch);
        diff
    }

    pub fn feed_backspace(&mut self) -> BackspaceOutcome {
        if !self.active.is_empty() {
            let old = self.active.rendered().to_string();
            self.active.backspace();
            if self.active.is_raw_locked()
                && !self.active.is_empty()
                && self.active.rendered().is_ascii()
                && validator::is_valid_vi_prefix(self.active.rendered())
            {
                self.active.unlock_raw_to_ascii();
            }
            let new = self.active.rendered();
            if is_pop_last_char(&old, new) {
                return BackspaceOutcome::PassThrough;
            }
            return BackspaceOutcome::EmitDiff(compute_minimal_diff(&old, new));
        }

        if let Some(committed) = self.undo_stack.pop() {
            self.active = committed.buffer;
            return BackspaceOutcome::RestoredPreviousWord;
        }

        BackspaceOutcome::PassThrough
    }

    pub fn flush(&mut self) {
        self.active.clear();
        self.undo_stack.clear();
    }

    pub fn deactivate(&mut self) -> TextDiff {
        if self.active.is_empty() {
            self.undo_stack.clear();
            return TextDiff::empty();
        }

        let old = self.active.rendered().to_string();
        let restore_double_tone = self
            .active
            .should_restore_double_tone_raw(self.restore_double_tone_undo);
        let active_word = self.active.active_word();
        let keep_undo =
            self.active.has_explicit_undo() && active_word.is_ascii() && !restore_double_tone;
        let valid_vi =
            is_standalone_vi_letter(active_word) || validator::is_valid_syllable(active_word);
        if restore_double_tone
            || (!self.active.is_raw_locked()
                && !keep_undo
                && active_word != self.active.raw()
                && !valid_vi)
        {
            self.active.force_restore_raw();
        }

        let diff = compute_minimal_diff(&old, self.active.rendered());
        self.flush();
        diff
    }

    pub fn is_composing(&self) -> bool {
        !self.active.is_empty()
    }

    pub fn current_text(&self) -> &str {
        self.active.rendered()
    }
}

impl InputEngine for TelexEngine {
    fn descriptor(&self) -> EngineDescriptor {
        DESCRIPTOR
    }

    fn handle_key(&mut self, key: EngineKey) -> EngineAction {
        match key {
            EngineKey::Char(ch) => {
                if ch.is_ascii_alphabetic() || is_token_taint_char(ch) {
                    EngineAction::EmitDiff(self.feed_char(ch))
                } else if self.is_composing() {
                    EngineAction::EmitDiff(self.feed_boundary(ch))
                } else {
                    self.flush();
                    EngineAction::PassThrough
                }
            }
            EngineKey::Backspace => match self.feed_backspace() {
                BackspaceOutcome::PassThrough | BackspaceOutcome::RestoredPreviousWord => {
                    EngineAction::PassThrough
                }
                BackspaceOutcome::EmitDiff(diff) => EngineAction::EmitDiff(diff),
            },
            EngineKey::Space => {
                if self.is_composing() {
                    EngineAction::EmitDiff(self.feed_boundary(' '))
                } else {
                    self.flush();
                    EngineAction::PassThrough
                }
            }
            EngineKey::Enter { shift } | EngineKey::Tab { shift } => {
                let (separator, tap_key) = if matches!(key, EngineKey::Enter { .. }) {
                    ('\n', EngineTapKey::Enter)
                } else {
                    ('\t', EngineTapKey::Tab)
                };
                if !self.is_composing() {
                    self.flush();
                    EngineAction::PassThrough
                } else if shift {
                    EngineAction::EmitDiffAndKeyTap {
                        diff: self.commit_boundary(separator),
                        key: tap_key,
                        shift: true,
                    }
                } else {
                    EngineAction::EmitDiff(self.feed_boundary(separator))
                }
            }
            EngineKey::Escape
            | EngineKey::Up
            | EngineKey::Down
            | EngineKey::Left
            | EngineKey::Right
            | EngineKey::PageUp
            | EngineKey::PageDown => {
                self.flush();
                EngineAction::PassThrough
            }
        }
    }

    fn flush(&mut self) {
        TelexEngine::flush(self);
    }

    fn deactivate(&mut self) -> EngineAction {
        let diff = TelexEngine::deactivate(self);
        if diff.is_empty() {
            EngineAction::Swallow
        } else {
            EngineAction::EmitDiff(diff)
        }
    }

    fn is_composing(&self) -> bool {
        TelexEngine::is_composing(self)
    }

    fn reload_settings(&mut self, config: &DaemonConfig) {
        self.macros = config.macro_table();
        self.restore_double_tone_undo = config.restore_double_tone_undo;
    }
}

fn is_standalone_vi_letter(word: &str) -> bool {
    matches!(word, "â" | "Â" | "ă" | "Ă" | "đ" | "Đ")
}

fn is_token_taint_char(ch: char) -> bool {
    ch.is_ascii_digit() || ch == '_'
}

fn is_pop_last_char(old: &str, new: &str) -> bool {
    let Some((last_idx, _)) = old.char_indices().next_back() else {
        return false;
    };
    &old[..last_idx] == new
}
