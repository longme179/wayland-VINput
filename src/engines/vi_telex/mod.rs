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

pub const UNDO_MAX_DEPTH: usize = 12;
const MAX_COMMITTED_SEPS: usize = 8;

#[derive(Debug, Clone)]
pub struct CommittedWord {
    pub buffer: WordBuffer,
    seps: [char; MAX_COMMITTED_SEPS],
    sep_len: u8,
}

impl CommittedWord {
    pub fn new(buffer: WordBuffer, separator: char) -> Self {
        let mut seps = ['\0'; MAX_COMMITTED_SEPS];
        seps[0] = separator;
        Self {
            buffer,
            seps,
            sep_len: 1,
        }
    }

    pub fn seps(&self) -> &[char] {
        &self.seps[..usize::from(self.sep_len)]
    }

    pub fn push_sep(&mut self, ch: char) -> bool {
        let len = usize::from(self.sep_len);
        if len >= MAX_COMMITTED_SEPS {
            return false;
        }
        self.seps[len] = ch;
        self.sep_len += 1;
        true
    }

    pub fn pop_sep(&mut self) -> Option<char> {
        if self.sep_len == 0 {
            return None;
        }
        self.sep_len -= 1;
        Some(self.seps[usize::from(self.sep_len)])
    }
}

#[derive(Debug, Default)]
pub struct UndoStack {
    entries: VecDeque<CommittedWord>,
}

impl UndoStack {
    pub fn push(&mut self, buffer: WordBuffer, separator: char) -> Option<WordBuffer> {
        let evicted = if self.entries.len() == UNDO_MAX_DEPTH {
            self.entries.pop_front().map(|entry| entry.buffer)
        } else {
            None
        };
        self.entries.push_back(CommittedWord::new(buffer, separator));
        evicted
    }

    pub fn pop(&mut self) -> Option<CommittedWord> {
        self.entries.pop_back()
    }

    pub fn back(&self) -> Option<&CommittedWord> {
        self.entries.back()
    }

    pub fn back_mut(&mut self) -> Option<&mut CommittedWord> {
        self.entries.back_mut()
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
    prefix_mask: u8,
}

fn macro_prefix_bit(ch: char) -> u8 {
    match ch {
        ';' => 1 << 0,
        '/' => 1 << 1,
        ':' => 1 << 2,
        _ => 0,
    }
}

pub fn expand_dynamic_tokens(template: &str) -> String {
    if !template.contains('{') {
        return template.to_string();
    }
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&now_secs, &mut tm).is_null() };
    let (year, month, day, hour, min) = if ok {
        (
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
        )
    } else {
        (1970, 1, 1, 0, 0)
    };
    expand_dynamic_tokens_at(template, year, month, day, hour, min)
}

pub fn expand_dynamic_tokens_at(
    template: &str,
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    min: i32,
) -> String {
    if !template.contains('{') {
        return template.to_string();
    }
    let mut out = template.to_string();
    if out.contains("{date}") {
        out = out.replace("{date}", &format!("{day:02}/{month:02}/{year:04}"));
    }
    if out.contains("{date_iso}") {
        out = out.replace("{date_iso}", &format!("{year:04}-{month:02}-{day:02}"));
    }
    if out.contains("{date_vn}") {
        out = out.replace(
            "{date_vn}",
            &format!("ngày {day:02} tháng {month:02} năm {year:04}"),
        );
    }
    if out.contains("{time}") {
        out = out.replace("{time}", &format!("{hour:02}:{min:02}"));
    }
    out
}

impl MacroTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, trigger: impl Into<String>, replacement: impl Into<String>) {
        let key = trigger.into().to_ascii_lowercase();
        if let Some(first) = key.chars().next() {
            self.prefix_mask |= macro_prefix_bit(first);
        }
        self.entries.insert(key, replacement.into());
    }

    pub fn has_prefix(&self, ch: char) -> bool {
        let bit = macro_prefix_bit(ch);
        bit != 0 && (self.prefix_mask & bit) != 0
    }

    pub fn entries(&self) -> &HashMap<String, String> {
        &self.entries
    }

    pub fn expand(&self, raw_word: &str) -> Option<String> {
        if raw_word.is_empty() || self.entries.is_empty() {
            return None;
        }

        let mut stack_key = [0u8; 32];
        let owned_key;
        let key = if raw_word.is_ascii() && raw_word.len() <= stack_key.len() {
            for (dst, src) in stack_key.iter_mut().zip(raw_word.as_bytes()) {
                *dst = src.to_ascii_lowercase();
            }
            std::str::from_utf8(&stack_key[..raw_word.len()]).unwrap_or("")
        } else {
            owned_key = raw_word.to_ascii_lowercase();
            &owned_key
        };
        let template = self.entries.get(key)?;
        let replacement = expand_dynamic_tokens(template);

        let mut chars = raw_word.chars();
        let first = chars.next()?;
        if macro_prefix_bit(first) != 0 {
            return Some(replacement);
        }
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

        Some(replacement)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackspaceOutcome {
    PassThrough,
    EmitDiff(TextDiff),
    RestoredPreviousWord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum RawTokenKind {
    #[default]
    None,
    EmailOrUrl,
    Formula,
}

#[derive(Debug, Default)]
pub struct TelexEngine {
    active: WordBuffer,
    prev_rendered: String,
    undo_stack: UndoStack,
    macros: MacroTable,
    restore_double_tone_undo: bool,
    raw_token: RawTokenKind,
    after_dot: bool,
}

impl TelexEngine {
    pub fn new(macros: MacroTable) -> Self {
        Self::with_options(macros, false)
    }

    pub fn with_options(macros: MacroTable, restore_double_tone_undo: bool) -> Self {
        Self {
            active: WordBuffer::default(),
            prev_rendered: String::new(),
            undo_stack: UndoStack::default(),
            macros,
            restore_double_tone_undo,
            raw_token: RawTokenKind::None,
            after_dot: false,
        }
    }

    pub fn set_restore_double_tone_undo(&mut self, enabled: bool) {
        self.restore_double_tone_undo = enabled;
    }

    pub fn restore_double_tone_undo(&self) -> bool {
        self.restore_double_tone_undo
    }

    fn snapshot_active(&mut self) {
        self.prev_rendered.clear();
        self.prev_rendered.push_str(self.active.rendered());
    }

    fn record_idle_separator(&mut self, separator: char) {
        let starts_formula = separator == '='
            && self.raw_token == RawTokenKind::None
            && (self.undo_stack.is_empty()
                || self.undo_stack.back().is_some_and(|last| {
                    last.seps().last().is_some_and(|ch| ch.is_whitespace())
                }));
        if let Some(last) = self.undo_stack.back_mut()
            && !last.push_sep(separator)
        {
            self.undo_stack.clear();
        }
        self.after_dot = separator == '.';
        if starts_formula {
            self.raw_token = RawTokenKind::Formula;
        } else if separator == '/'
            && self
                .undo_stack
                .back()
                .is_some_and(|last| last.seps().ends_with(&[':', '/', '/']))
        {
            self.raw_token = RawTokenKind::EmailOrUrl;
        } else if is_raw_token_terminator(self.raw_token, separator) {
            self.raw_token = RawTokenKind::None;
        }
    }

    fn finalize_active_word(&mut self) {
        let restore_double_tone = self
            .active
            .should_restore_double_tone_raw(self.restore_double_tone_undo);
        if restore_double_tone {
            self.active.force_restore_raw();
            return;
        }
        if self.active.is_raw_locked() {
            return;
        }
        let active_word = self.active.active_word();
        if active_word == self.active.raw() {
            return;
        }
        let keep_undo = self.active.has_explicit_undo() && active_word.is_ascii();
        if keep_undo {
            return;
        }
        let valid_vi =
            is_standalone_vi_letter(active_word) || validator::is_valid_syllable(active_word);
        if !valid_vi {
            self.active.force_restore_raw();
        }
    }

    fn can_start_prefixed_macro(&self, ch: char) -> bool {
        self.active.is_empty()
            && self.raw_token == RawTokenKind::None
            && self.macros.has_prefix(ch)
            && (self.undo_stack.is_empty()
                || self.undo_stack.back().is_some_and(|last| {
                    last.seps().last().is_some_and(|sep| {
                        sep.is_whitespace() || matches!(sep, '(' | '[' | '{' | '"' | '\'')
                    })
                }))
    }

    pub fn feed_char(&mut self, ch: char) -> TextDiff {
        if self.can_start_prefixed_macro(ch) {
            self.snapshot_active();
            self.active.push_raw_char(ch);
            return compute_minimal_diff(&self.prev_rendered, self.active.rendered());
        }
        if is_token_taint_char(ch) {
            self.snapshot_active();
            self.active.push_taint_char(ch);
            return compute_minimal_diff(&self.prev_rendered, self.active.rendered());
        }
        if !ch.is_ascii_alphabetic() {
            return self.feed_boundary(ch);
        }

        if self.raw_token != RawTokenKind::None {
            self.snapshot_active();
            self.active.push_raw_char(ch);
            return compute_minimal_diff(&self.prev_rendered, self.active.rendered());
        }

        if self.active.is_empty()
            && self
                .undo_stack
                .back()
                .is_some_and(|last| last.seps() == ['\''])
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
            self.prev_rendered.clear();
            self.prev_rendered.push_str(prev.buffer.rendered());
            self.prev_rendered.push('\'');
            self.active = prev.buffer;
            self.active.push_taint_char('\'');
            self.active.push_taint_char(ch);
            return compute_minimal_diff(&self.prev_rendered, self.active.rendered());
        }

        self.snapshot_active();
        let outcome = self.active.push_char(ch, self.restore_double_tone_undo);

        if !self.active.is_raw_locked() && !self.active.has_explicit_undo() {
            let valid_prefix = validator::is_valid_vi_prefix_letters(
                self.active.letters(),
                outcome.pending_stop_tone,
            );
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

        compute_minimal_diff(&self.prev_rendered, self.active.rendered())
    }

    pub fn commit_boundary(&mut self, separator: char) -> TextDiff {
        let clears_undo = matches!(separator, '\n' | '\r' | '\t');

        if self.active.is_empty() {
            if clears_undo {
                self.undo_stack.clear();
                self.raw_token = RawTokenKind::None;
                self.after_dot = false;
            } else {
                self.record_idle_separator(separator);
            }
            return TextDiff::empty();
        }

        self.snapshot_active();
        let suppress_macro = self.after_dot || self.raw_token != RawTokenKind::None;

        let mut enter_email_or_url = false;
        if separator == '@' {
            self.active.force_restore_raw();
            enter_email_or_url = true;
        } else if separator == '.' && self.active.restore_www_prefix() {
            enter_email_or_url = true;
        }

        if !suppress_macro
            && !enter_email_or_url
            && !self.active.has_explicit_undo()
            && !self.active.has_locked_prefix()
            && let Some(expanded) = self.macros.expand(self.active.raw())
        {
            let diff = compute_minimal_diff(&self.prev_rendered, &expanded);
            if clears_undo {
                self.undo_stack.clear();
                self.raw_token = RawTokenKind::None;
                self.after_dot = false;
            } else {
                self.undo_stack
                    .push(WordBuffer::from_committed(&expanded), separator);
                self.after_dot = separator == '.';
                if is_raw_token_terminator(self.raw_token, separator) {
                    self.raw_token = RawTokenKind::None;
                }
            }
            self.active.clear();
            return diff;
        }

        if !enter_email_or_url {
            self.finalize_active_word();
        }
        let diff = compute_minimal_diff(&self.prev_rendered, self.active.rendered());

        let committed = std::mem::take(&mut self.active);
        if clears_undo {
            self.undo_stack.clear();
            self.active = committed;
            self.active.clear();
            self.raw_token = RawTokenKind::None;
            self.after_dot = false;
        } else {
            if let Some(mut recycled) = self.undo_stack.push(committed, separator) {
                recycled.clear();
                self.active = recycled;
            }
            self.after_dot = separator == '.';
            if enter_email_or_url {
                self.raw_token = RawTokenKind::EmailOrUrl;
            } else if is_raw_token_terminator(self.raw_token, separator) {
                self.raw_token = RawTokenKind::None;
            }
        }

        diff
    }

    pub fn restore_raw_word(&mut self) -> Option<TextDiff> {
        if !self.active.is_empty() {
            if self.active.active_word() == self.active.raw() {
                return None;
            }
            self.snapshot_active();
            self.active.force_restore_raw();
            return Some(compute_minimal_diff(
                &self.prev_rendered,
                self.active.rendered(),
            ));
        }

        let needs_restore = self
            .undo_stack
            .back()
            .is_some_and(|last| last.buffer.active_word() != last.buffer.raw());
        if !needs_restore {
            return None;
        }

        let mut committed = self.undo_stack.pop()?;
        let mut old = committed.buffer.rendered().to_string();
        for &sep in committed.seps() {
            old.push(sep);
        }
        committed.buffer.force_restore_raw();
        let mut new = committed.buffer.rendered().to_string();
        for &sep in committed.seps() {
            new.push(sep);
        }
        self.undo_stack.entries.push_back(committed);
        Some(compute_minimal_diff(&old, &new))
    }

    pub fn feed_boundary(&mut self, ch: char) -> TextDiff {
        let mut diff = self.commit_boundary(ch);
        diff.text.push(ch);
        diff
    }

    pub fn feed_backspace(&mut self) -> BackspaceOutcome {
        if !self.active.is_empty() {
            self.snapshot_active();
            self.active.backspace();
            if self.active.is_raw_locked()
                && !self.active.is_empty()
                && self.active.rendered().is_ascii()
                && validator::is_valid_vi_prefix_letters(self.active.letters(), false)
            {
                self.active.unlock_raw_to_ascii();
            }
            let new = self.active.rendered();
            if is_pop_last_char(&self.prev_rendered, new) {
                return BackspaceOutcome::PassThrough;
            }
            return BackspaceOutcome::EmitDiff(compute_minimal_diff(&self.prev_rendered, new));
        }

        if let Some(last) = self.undo_stack.back_mut() {
            let popped = last.pop_sep();
            if matches!(popped, Some('@' | '/' | '=')) {
                self.raw_token = RawTokenKind::None;
            }
            if last.seps().is_empty() {
                if let Some(committed) = self.undo_stack.pop() {
                    self.active = committed.buffer;
                    self.after_dot = self
                        .undo_stack
                        .back()
                        .is_some_and(|prev| prev.seps().last() == Some(&'.'));
                    return BackspaceOutcome::RestoredPreviousWord;
                }
            } else {
                self.after_dot = last.seps().last() == Some(&'.');
                return BackspaceOutcome::PassThrough;
            }
        }

        BackspaceOutcome::PassThrough
    }

    pub fn flush(&mut self) {
        self.active.clear();
        self.undo_stack.clear();
        self.raw_token = RawTokenKind::None;
        self.after_dot = false;
    }

    pub fn deactivate(&mut self) -> TextDiff {
        if self.active.is_empty() {
            self.flush();
            return TextDiff::empty();
        }

        self.snapshot_active();
        self.finalize_active_word();
        let diff = compute_minimal_diff(&self.prev_rendered, self.active.rendered());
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
                if ch.is_ascii_alphabetic()
                    || is_token_taint_char(ch)
                    || self.can_start_prefixed_macro(ch)
                {
                    EngineAction::EmitDiff(self.feed_char(ch))
                } else if self.is_composing() {
                    EngineAction::EmitDiff(self.feed_boundary(ch))
                } else {
                    self.record_idle_separator(ch);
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
                    self.record_idle_separator(' ');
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

    fn restore_raw_word(&mut self) -> Option<EngineAction> {
        TelexEngine::restore_raw_word(self).map(EngineAction::EmitDiff)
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

    fn has_flushable_state(&self) -> bool {
        TelexEngine::is_composing(self)
            || !self.undo_stack.is_empty()
            || self.raw_token != RawTokenKind::None
            || self.after_dot
    }

    fn reload_settings(&mut self, config: &DaemonConfig) {
        self.macros = config.macro_table();
        self.restore_double_tone_undo = config.restore_double_tone_undo;
    }
}

fn is_raw_token_terminator(kind: RawTokenKind, ch: char) -> bool {
    match kind {
        RawTokenKind::None => false,
        RawTokenKind::EmailOrUrl => {
            ch.is_whitespace() || matches!(ch, ')' | ']' | '>' | ',' | ';' | '"' | '\'')
        }
        RawTokenKind::Formula => !ch.is_ascii_alphanumeric() && ch != '_' && ch != '.',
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
