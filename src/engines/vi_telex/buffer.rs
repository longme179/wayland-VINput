use super::vowel::{
    BaseVowel, Letter, LetterKind, Tone, VowelShape, find_tone_target, is_gi_onset, is_qu_onset,
    telex_tone_key,
};

const UNDO_A: usize = 0;
const UNDO_E: usize = 1;
const UNDO_O: usize = 2;
const UNDO_W: usize = 3;
const UNDO_D: usize = 4;
const UNDO_TONE: usize = 5;
const UNDO_Z: usize = 6;
const UNDO_COUNT: usize = 7;
const UNDO_NONE: u8 = u8::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LastAction {
    #[default]
    None,
    DStroke,
    Circumflex(BaseVowel),
    WShape,
    UoAutoHorn,
    StandaloneW,
    Tone(Tone),
    ZRemove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DoubleToneUndo {
    ch: char,
    raw_byte: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PushOutcome {
    pub transformed: bool,
    pub pending_stop_tone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ComposeState {
    tone: Tone,
    raw_locked: bool,
    undone_at: [u8; UNDO_COUNT],
    standalone_w_idx: Option<usize>,
    standalone_w_dropped: bool,
    explicit_undo: bool,
    tone_undo: Option<DoubleToneUndo>,
    tone_replaced: bool,
    shape_replaced: bool,
    last_action: LastAction,
}

impl Default for ComposeState {
    fn default() -> Self {
        Self {
            tone: Tone::None,
            raw_locked: false,
            undone_at: [UNDO_NONE; UNDO_COUNT],
            standalone_w_idx: None,
            standalone_w_dropped: false,
            explicit_undo: false,
            tone_undo: None,
            tone_replaced: false,
            shape_replaced: false,
            last_action: LastAction::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RawOrigin {
    Letter(usize),
    Shape(usize),
    UoShape(usize, usize),
    DStroke,
    Tone(Tone),
    ZRemove,
}

#[derive(Debug, Clone, Default)]
pub struct WordBuffer {
    raw: String,
    raw_origins: Vec<RawOrigin>,
    locked_prefix: String,
    letters: Vec<Letter>,
    rendered: String,
    state: ComposeState,
}

impl WordBuffer {
    pub fn from_committed(text: &str) -> Self {
        let (prefix, tail) = match text.rfind(|c: char| !is_vi_or_ascii_letter(c)) {
            Some(idx) => {
                let split = idx + text[idx..].chars().next().map_or(0, char::len_utf8);
                (&text[..split], &text[split..])
            }
            None => ("", text),
        };

        let mut letters = Vec::with_capacity(tail.chars().count());
        let mut detected_tone = Tone::None;
        for ch in tail.chars() {
            let letter = letter_from_char(ch);
            if let LetterKind::Vowel { tone, .. } = letter.kind
                && tone != Tone::None
            {
                detected_tone = tone;
            }
            letters.push(letter);
        }

        let editable_tail = !tail.is_empty() && super::validator::is_valid_vi_prefix(tail);
        let raw_origins = if editable_tail {
            (0..letters.len()).map(RawOrigin::Letter).collect()
        } else {
            Vec::new()
        };

        Self {
            raw: tail.to_string(),
            raw_origins,
            locked_prefix: prefix.to_string(),
            letters,
            rendered: text.to_string(),
            state: ComposeState {
                tone: detected_tone,
                raw_locked: !editable_tail,
                ..ComposeState::default()
            },
        }
    }

    pub fn clear(&mut self) {
        self.raw.clear();
        self.raw_origins.clear();
        self.locked_prefix.clear();
        self.letters.clear();
        self.rendered.clear();
        self.state = ComposeState::default();
    }

    pub fn is_empty(&self) -> bool {
        self.letters.is_empty() && self.locked_prefix.is_empty()
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    pub fn rendered(&self) -> &str {
        &self.rendered
    }

    pub fn letters(&self) -> &[Letter] {
        &self.letters
    }

    pub fn active_word(&self) -> &str {
        &self.rendered[self.locked_prefix.len()..]
    }

    pub fn has_locked_prefix(&self) -> bool {
        !self.locked_prefix.is_empty()
    }

    pub fn has_tone(&self) -> bool {
        self.state.tone != Tone::None
    }

    pub fn is_raw_locked(&self) -> bool {
        self.state.raw_locked
    }

    pub fn has_explicit_undo(&self) -> bool {
        self.state.explicit_undo
    }

    pub fn has_tone_undo(&self) -> bool {
        self.state.tone_undo.is_some()
    }

    pub fn lock_without_restoring_raw(&mut self) {
        let tone_undo = self.state.tone_undo;
        let skip_byte = tone_undo.map(|u| u.raw_byte);
        self.raw_origins.clear();
        self.state = ComposeState {
            raw_locked: true,
            tone_undo,
            ..ComposeState::default()
        };
        self.letters.clear();
        self.rendered.clear();
        self.rendered.push_str(&self.locked_prefix);
        for (byte_idx, ch) in self.raw.char_indices() {
            if skip_byte == Some(byte_idx) {
                continue;
            }
            self.letters.push(letter_from_char(ch));
            self.rendered.push(ch);
        }
    }

    pub fn should_restore_double_tone_raw(&self, restore_double_tone_undo: bool) -> bool {
        let Some(tone_undo) = self.state.tone_undo else {
            return false;
        };
        let undo_ch = tone_undo.ch;
        if !self.active_word().is_ascii() {
            return false;
        }
        let mut lower_buf = [0u8; 32];
        if self.raw.len() > lower_buf.len() || !self.raw.is_ascii() {
            return false;
        }
        for (dst, src) in lower_buf.iter_mut().zip(self.raw.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        let lower_raw = std::str::from_utf8(&lower_buf[..self.raw.len()]).unwrap_or("");
        if undo_ch == 'w' {
            return lower_raw.contains("owwo");
        }
        if undo_ch == 'd' && self.state.explicit_undo {
            return false;
        }
        if restore_double_tone_undo {
            return true;
        }
        if ENGLISH_DOUBLE_TONE_WORDS.binary_search(&lower_raw).is_ok() {
            return true;
        }
        let bytes = lower_raw.as_bytes();
        let target = undo_ch as u8;
        match undo_ch {
            'f' | 's' => {
                if (undo_ch == 's' && lower_raw.starts_with("pass") && lower_raw.len() >= 6)
                    || (undo_ch == 'f'
                        && ((lower_raw.starts_with("off") && lower_raw.len() >= 5)
                            || lower_raw.ends_with("ffs")))
                {
                    return true;
                }
                for idx in 1..bytes.len().saturating_sub(2) {
                    if bytes[idx] == target
                        && bytes[idx + 1] == target
                        && is_ascii_vowel(bytes[idx - 1])
                        && (is_ascii_vowel(bytes[idx + 2])
                            || (bytes[idx + 2] == b'l'
                                && bytes.get(idx + 3).copied().is_some_and(is_ascii_vowel)))
                    {
                        return true;
                    }
                }
            }
            'r' => {
                if self.raw == "ARR" || lower_raw.ends_with("rrs") {
                    return true;
                }
                if !lower_raw.ends_with("rre") {
                    for idx in 1..bytes.len().saturating_sub(2) {
                        if bytes[idx] == b'r'
                            && bytes[idx + 1] == b'r'
                            && is_ascii_vowel(bytes[idx - 1])
                            && is_ascii_vowel(bytes[idx + 2])
                        {
                            return true;
                        }
                    }
                }
            }
            _ => {}
        }
        false
    }

    pub fn push_raw_char(&mut self, ch: char) {
        if !self.state.raw_locked {
            if !self.is_empty() {
                self.force_restore_raw();
            } else {
                self.state.raw_locked = true;
            }
        }
        self.state.tone_undo = None;
        self.raw.push(ch);
        let upper = ch.is_ascii_uppercase();
        let lower = ch.to_ascii_lowercase();
        self.append_literal(lower, upper);
        self.rendered.push(ch);
    }

    pub fn restore_www_prefix(&mut self) -> bool {
        if !self.state.standalone_w_dropped
            || !self.locked_prefix.is_empty()
            || self.letters.len() != 2
            || !self.active_word().eq_ignore_ascii_case("ww")
        {
            return false;
        }
        let upper = self.letters[0].upper;
        let w_char = if upper { 'W' } else { 'w' };
        self.letters.insert(0, Letter::consonant('w', upper));
        self.raw.insert(0, w_char);
        self.raw_origins.clear();
        self.state = ComposeState {
            raw_locked: true,
            ..ComposeState::default()
        };
        self.rendered.clear();
        self.rendered.push_str(&self.raw);
        true
    }

    pub fn push_taint_char(&mut self, ch: char) {
        if !self.state.raw_locked {
            if !self.is_empty() {
                self.force_restore_raw();
            } else {
                self.state.raw_locked = true;
            }
        }
        self.state.tone_undo = None;
        self.raw.push(ch);
        self.letters.push(Letter::consonant(ch, false));
        self.rendered.push(ch);
    }

    pub fn push_char(&mut self, ch: char, restore_double_tone_undo: bool) -> PushOutcome {
        let upper = ch.is_ascii_uppercase();
        let lower = ch.to_ascii_lowercase();

        if self.state.raw_locked {
            self.raw.push(ch);
            self.append_literal(lower, upper);
            self.rendered.push(ch);
            return PushOutcome {
                transformed: false,
                pending_stop_tone: false,
            };
        }

        if upper && self.letters.last().is_some_and(|prev| !prev.upper) {
            self.force_restore_raw();
            self.raw.push(ch);
            self.append_literal(lower, true);
            self.rendered.push(ch);
            return PushOutcome {
                transformed: false,
                pending_stop_tone: false,
            };
        }

        let prev_action = self.state.last_action;
        self.state.explicit_undo = false;

        let transformed = match lower {
            'd' => self.handle_d(ch, upper, prev_action),
            'a' => self.handle_circumflex(ch, BaseVowel::A, UNDO_A, upper, prev_action),
            'e' => self.handle_circumflex(ch, BaseVowel::E, UNDO_E, upper, prev_action),
            'o' => self.handle_o(ch, upper, prev_action),
            'w' => self.handle_w(ch, upper, prev_action),
            's' | 'f' | 'r' | 'x' | 'j' | 'z' => {
                self.handle_tone(ch, lower, upper, prev_action, restore_double_tone_undo)
            }
            _ => {
                self.append_literal_with_raw(ch, lower, upper);
                self.state.last_action = LastAction::None;
                false
            }
        };

        if !self.state.explicit_undo {
            self.normalize_uo_shape();
        }
        self.apply_tone_placement();
        let pending_stop_tone = !self.state.tone.is_allowed_on_stop_coda()
            && self.has_stop_coda()
            && match self.state.tone {
                Tone::Huyen => {
                    transformed
                        || matches!(lower, 'c' | 'p')
                        || (lower == 'h' && self.has_ch_coda())
                }
                Tone::Hoi => {
                    matches!(
                        self.state.last_action,
                        LastAction::Tone(Tone::Hoi)
                            | LastAction::WShape
                            | LastAction::UoAutoHorn
                            | LastAction::DStroke
                    ) || (matches!(self.state.last_action, LastAction::Circumflex(_))
                        && self.vowel_count() >= 2)
                        || (lower == 'h' && self.has_ch_coda())
                }
                Tone::Nga => {
                    matches!(
                        self.state.last_action,
                        LastAction::Tone(Tone::Nga)
                            | LastAction::Circumflex(_)
                            | LastAction::WShape
                            | LastAction::UoAutoHorn
                            | LastAction::DStroke
                    ) || (lower == 'h' && self.has_ch_coda())
                }
                _ => false,
            };
        self.rebuild_rendered();
        PushOutcome {
            transformed,
            pending_stop_tone,
        }
    }

    pub fn force_restore_raw(&mut self) {
        let keep_www = self.state.standalone_w_dropped
            && self.locked_prefix.is_empty()
            && self.letters.len() == 2
            && self.active_word().eq_ignore_ascii_case("ww");
        self.raw_origins.clear();
        self.state = ComposeState {
            raw_locked: true,
            standalone_w_dropped: keep_www,
            ..ComposeState::default()
        };
        self.letters.clear();
        for ch in self.raw.chars() {
            self.letters.push(letter_from_char(ch));
        }
        self.rendered.clear();
        self.rendered.push_str(&self.locked_prefix);
        self.rendered.push_str(&self.raw);
    }

    pub fn unlock_raw_to_ascii(&mut self) {
        if !self.state.raw_locked
            || !self.locked_prefix.is_empty()
            || self.rendered.is_empty()
            || !self.rendered.is_ascii()
        {
            return;
        }
        self.raw.clear();
        self.raw.push_str(&self.rendered);
        self.raw_origins.clear();
        self.raw_origins
            .extend((0..self.letters.len()).map(RawOrigin::Letter));
        self.state = ComposeState::default();
    }

    pub fn backspace(&mut self) {
        if self.letters.pop().is_none() {
            if self.locked_prefix.pop().is_none() {
                return;
            }
            if self.locked_prefix.is_empty() {
                self.clear();
                return;
            }
            self.state.last_action = LastAction::None;
            self.state.explicit_undo = false;
            self.rebuild_rendered();
            return;
        }

        if self.letters.is_empty() && self.locked_prefix.is_empty() {
            self.clear();
            return;
        }

        let removed_idx = self.letters.len();

        if let Some(w_idx) = self.state.standalone_w_idx
            && w_idx >= removed_idx
        {
            self.state.standalone_w_idx = None;
        }

        for slot in &mut self.state.undone_at {
            if *slot != UNDO_NONE && usize::from(*slot) >= removed_idx {
                *slot = UNDO_NONE;
            }
        }
        if !self.is_undone(UNDO_TONE) && !self.is_undone(UNDO_W) && !self.is_undone(UNDO_D) {
            self.state.tone_undo = None;
        }

        if self.state.raw_locked {
            self.raw.pop();
            if !self.letters.iter().any(|l| {
                matches!(
                    l.kind,
                    LetterKind::Vowel { tone, .. } if tone != Tone::None
                )
            }) {
                self.state.tone = Tone::None;
            }
            self.state.last_action = LastAction::None;
            self.state.explicit_undo = false;
            self.rebuild_rendered();
            return;
        }

        let lost_tone = find_tone_target(&self.letters).is_none();
        if lost_tone {
            self.state.tone = Tone::None;
            self.state.tone_replaced = false;
        }
        if !self.has_any_shaped_vowel() {
            self.state.shape_replaced = false;
        }

        self.sync_raw_after_backspace(removed_idx, lost_tone);
        self.state.last_action = self.reconstruct_last_action();
        self.state.explicit_undo = false;
        self.apply_tone_placement();
        self.rebuild_rendered();
    }

    fn is_undone(&self, slot: usize) -> bool {
        self.state.undone_at[slot] != UNDO_NONE
    }

    fn mark_undone(&mut self, slot: usize, letter_idx: usize) {
        self.state.undone_at[slot] = letter_idx.min(usize::from(u8::MAX - 1)) as u8;
    }

    fn push_raw(&mut self, ch: char, origin: RawOrigin) {
        self.raw.push(ch);
        self.raw_origins.push(origin);
    }

    fn retag_raw(&mut self, pred: impl Fn(RawOrigin) -> bool, new_origin: RawOrigin) {
        for origin in &mut self.raw_origins {
            if pred(*origin) {
                *origin = new_origin;
            }
        }
    }

    fn sync_raw_after_backspace(&mut self, removed_idx: usize, lost_tone: bool) {
        let letters = &self.letters;
        let raw_origins = &mut self.raw_origins;
        let mut idx = 0usize;
        let mut write_origin = 0usize;
        self.raw.retain(|_| {
            let origin = raw_origins[idx];
            idx += 1;
            let kept = match origin {
                RawOrigin::Letter(i) | RawOrigin::Shape(i) => (i < removed_idx).then_some(origin),
                RawOrigin::UoShape(u_idx, o_idx) => {
                    let u_is_horn = matches!(
                        letters.get(u_idx).map(|l| l.kind),
                        Some(LetterKind::Vowel {
                            shape: VowelShape::Horn,
                            ..
                        })
                    );
                    if o_idx < removed_idx {
                        Some(origin)
                    } else if o_idx == removed_idx
                        && u_is_horn
                        && self.state.standalone_w_idx != Some(u_idx)
                    {
                        Some(RawOrigin::Shape(u_idx))
                    } else {
                        None
                    }
                }
                RawOrigin::DStroke => (removed_idx > 0).then_some(origin),
                RawOrigin::Tone(_) | RawOrigin::ZRemove => (!lost_tone).then_some(origin),
            };
            if let Some(updated) = kept {
                raw_origins[write_origin] = updated;
                write_origin += 1;
                true
            } else {
                false
            }
        });
        raw_origins.truncate(write_origin);
    }

    fn reconstruct_last_action(&self) -> LastAction {
        match self.raw_origins.last().copied() {
            Some(RawOrigin::DStroke) => LastAction::DStroke,
            Some(RawOrigin::Shape(idx)) => match self.letters.get(idx).map(|l| l.kind) {
                Some(LetterKind::Vowel {
                    base,
                    shape: VowelShape::Circumflex,
                    ..
                }) => LastAction::Circumflex(base),
                Some(LetterKind::Vowel {
                    shape: VowelShape::Breve | VowelShape::Horn,
                    ..
                }) => LastAction::WShape,
                _ => LastAction::None,
            },
            Some(RawOrigin::UoShape(_, _)) => LastAction::WShape,
            Some(RawOrigin::Letter(idx)) if self.state.standalone_w_idx == Some(idx) => {
                LastAction::StandaloneW
            }
            Some(RawOrigin::Tone(tone)) if self.state.tone == tone => LastAction::Tone(tone),
            Some(RawOrigin::ZRemove) if self.state.tone == Tone::None => LastAction::ZRemove,
            _ => LastAction::None,
        }
    }

    fn append_literal(&mut self, lower: char, upper: bool) {
        self.letters.push(literal_letter(lower, upper));
    }

    fn append_literal_with_raw(&mut self, ch: char, lower: char, upper: bool) {
        let idx = self.letters.len();
        self.letters.push(literal_letter(lower, upper));
        self.push_raw(ch, RawOrigin::Letter(idx));
    }

    fn handle_d(&mut self, ch: char, upper: bool, prev: LastAction) -> bool {
        if self.is_undone(UNDO_D) {
            if self.state.tone_undo.is_some_and(|u| u.ch == 'd') {
                self.state.tone_undo = None;
                self.append_literal('d', upper);
            } else {
                self.append_literal_with_raw(ch, 'd', upper);
            }
            self.state.last_action = LastAction::None;
            return false;
        }
        let eligible_onset = !self.letters.is_empty()
            && (self.letters.len() == 1
                || matches!(self.letters[1].kind, LetterKind::Vowel { .. }));
        if eligible_onset {
            match self.letters[0].kind {
                LetterKind::Consonant('d') => {
                    self.letters[0].kind = LetterKind::DStroke;
                    self.push_raw(ch, RawOrigin::DStroke);
                    self.state.last_action = LastAction::DStroke;
                    return true;
                }
                LetterKind::DStroke => {
                    let adjacent_start = self.letters.len() == 1;
                    self.letters[0].kind = LetterKind::Consonant('d');
                    let new_idx = self.letters.len();
                    self.letters.push(Letter::consonant('d', upper));
                    self.mark_undone(UNDO_D, new_idx);
                    self.retag_raw(|o| o == RawOrigin::DStroke, RawOrigin::Letter(new_idx));
                    self.state.explicit_undo = prev == LastAction::DStroke;
                    let drop_key = self.state.explicit_undo && adjacent_start;
                    if self.state.explicit_undo
                        && !adjacent_start
                        && self.has_only_plain_letters()
                    {
                        self.state.tone_undo = Some(DoubleToneUndo {
                            ch: 'd',
                            raw_byte: self.raw.len(),
                        });
                    }
                    if !drop_key {
                        self.push_raw(ch, RawOrigin::Letter(new_idx));
                    }
                    self.state.last_action = LastAction::None;
                    return true;
                }
                _ => {}
            }
        }
        self.append_literal_with_raw(ch, 'd', upper);
        self.state.last_action = LastAction::None;
        false
    }

    fn handle_o(&mut self, ch: char, upper: bool, prev: LastAction) -> bool {
        if let Some(last) = self.letters.last()
            && matches!(
                last.kind,
                LetterKind::Vowel {
                    base: BaseVowel::U,
                    shape: VowelShape::Horn,
                    ..
                }
            )
        {
            let u_idx = self.letters.len() - 1;
            let o_idx = self.letters.len();
            if self.state.standalone_w_idx != Some(u_idx) {
                self.set_vowel_shape(u_idx, VowelShape::Plain);
                self.retag_raw(
                    |o| o == RawOrigin::Shape(u_idx),
                    RawOrigin::UoShape(u_idx, o_idx),
                );
            }
            self.letters.push(Letter::vowel(
                BaseVowel::O,
                VowelShape::Horn,
                Tone::None,
                upper,
            ));
            self.push_raw(ch, RawOrigin::Letter(o_idx));
            self.state.last_action = if self.state.standalone_w_idx != Some(u_idx) || u_idx > 0 {
                LastAction::UoAutoHorn
            } else {
                LastAction::WShape
            };
            return true;
        }
        self.handle_circumflex(ch, BaseVowel::O, UNDO_O, upper, prev)
    }

    fn handle_circumflex(
        &mut self,
        ch: char,
        target: BaseVowel,
        undo_slot: usize,
        upper: bool,
        prev: LastAction,
    ) -> bool {
        if self.is_undone(undo_slot) {
            self.append_literal_with_raw(ch, target.as_ascii(), upper);
            self.state.last_action = LastAction::None;
            return false;
        }

        if let Some(idx) = self.find_vowel_index(target, |s| s == VowelShape::Circumflex) {
            self.set_vowel_shape(idx, VowelShape::Plain);
            let new_idx = self.letters.len();
            self.append_literal(target.as_ascii(), upper);
            self.mark_undone(undo_slot, new_idx);
            self.retag_raw(|o| o == RawOrigin::Shape(idx), RawOrigin::Letter(new_idx));
            self.state.explicit_undo =
                prev == LastAction::Circumflex(target) && !self.state.shape_replaced;
            let adjacent_vowel = idx + 1 == new_idx;
            if !(self.state.explicit_undo && adjacent_vowel) {
                self.push_raw(ch, RawOrigin::Letter(new_idx));
            }
            self.state.last_action = LastAction::None;
            return true;
        }

        if let Some(idx) = self.find_vowel_index(target, |shape| match target {
            BaseVowel::A => matches!(shape, VowelShape::Plain | VowelShape::Breve),
            BaseVowel::O => matches!(shape, VowelShape::Plain | VowelShape::Horn),
            BaseVowel::E => shape == VowelShape::Plain,
            _ => false,
        }) && self.can_circumflex_at(idx, target)
        {
            if matches!(
                self.vowel_shape_at(idx),
                VowelShape::Breve | VowelShape::Horn
            ) {
                self.state.shape_replaced = true;
            }
            let allow_unhorn_u = self.state.standalone_w_idx != Some(idx.wrapping_sub(1))
                || idx + 1 < self.letters.len();
            if target == BaseVowel::O
                && idx > 0
                && allow_unhorn_u
                && matches!(
                    self.letters[idx - 1].kind,
                    LetterKind::Vowel {
                        base: BaseVowel::U,
                        shape: VowelShape::Horn,
                        ..
                    }
                )
            {
                self.set_vowel_shape(idx - 1, VowelShape::Plain);
                if self.state.standalone_w_idx == Some(idx - 1) {
                    self.state.standalone_w_idx = None;
                }
            }
            self.set_vowel_shape(idx, VowelShape::Circumflex);
            self.push_raw(ch, RawOrigin::Shape(idx));
            self.state.last_action = LastAction::Circumflex(target);
            return true;
        }

        self.append_literal_with_raw(ch, target.as_ascii(), upper);
        self.state.last_action = LastAction::None;
        false
    }

    fn can_circumflex_at(&self, idx: usize, target: BaseVowel) -> bool {
        let prev_vowel = idx.checked_sub(1).and_then(|i| {
            if i == 1 && (is_qu_onset(&self.letters) || is_gi_onset(&self.letters)) {
                return None;
            }
            match self.letters[i].kind {
                LetterKind::Vowel { base, shape, .. } => Some((base, shape)),
                _ => None,
            }
        });
        let next_vowel = self.letters.get(idx + 1).and_then(|l| match l.kind {
            LetterKind::Vowel { base, shape, .. } => Some((base, shape)),
            _ => None,
        });

        match target {
            BaseVowel::A => {
                if matches!(
                    prev_vowel,
                    Some((BaseVowel::O | BaseVowel::I, _))
                        | Some((BaseVowel::U, VowelShape::Horn))
                ) {
                    return false;
                }
                !matches!(next_vowel, Some((BaseVowel::I | BaseVowel::O, _)))
            }
            BaseVowel::E => {
                if matches!(prev_vowel, Some((BaseVowel::O, _))) {
                    return false;
                }
                !matches!(next_vowel, Some((BaseVowel::O, _)))
            }
            BaseVowel::O => {
                if matches!(prev_vowel, Some((BaseVowel::A | BaseVowel::E, _))) {
                    return false;
                }
                !matches!(next_vowel, Some((BaseVowel::A | BaseVowel::E, _)))
            }
            _ => false,
        }
    }

    fn handle_w(&mut self, ch: char, upper: bool, prev: LastAction) -> bool {
        if self.is_undone(UNDO_W) {
            self.append_literal_with_raw(ch, 'w', upper);
            self.state.last_action = LastAction::None;
            return false;
        }
        if self.try_toggle_uo_horn(ch, upper, prev)
            || self.try_undo_standalone_w(ch, prev)
            || self.try_undo_w_shape(ch, upper, prev)
            || self.try_shape_single_vowel(ch)
            || self.try_insert_standalone_w(ch, upper)
        {
            return true;
        }
        self.append_literal_with_raw(ch, 'w', upper);
        self.state.last_action = LastAction::None;
        false
    }

    fn try_toggle_uo_horn(&mut self, ch: char, upper: bool, prev: LastAction) -> bool {
        let Some(u_idx) = self.find_uo_pair() else {
            return false;
        };
        let o_idx = u_idx + 1;
        let o_shape = self.vowel_shape_at(o_idx);
        if o_shape == VowelShape::Horn {
            if prev == LastAction::UoAutoHorn {
                self.push_raw(ch, RawOrigin::Shape(o_idx));
                self.state.last_action = LastAction::WShape;
                return true;
            }
            let was_standalone_w = self.state.standalone_w_idx == Some(u_idx);
            if was_standalone_w {
                let orig_upper = self.letters[u_idx].upper;
                self.letters[u_idx] = Letter::consonant('w', orig_upper);
                self.state.standalone_w_idx = None;
            } else {
                self.set_vowel_shape(u_idx, VowelShape::Plain);
            }
            self.set_vowel_shape(o_idx, VowelShape::Plain);
            let new_idx = self.letters.len();
            self.append_literal('w', upper);
            self.mark_undone(UNDO_W, new_idx);
            self.retag_raw(
                |o| {
                    matches!(o, RawOrigin::UoShape(u, o2) if u == u_idx && o2 == o_idx)
                        || o == RawOrigin::Shape(u_idx)
                        || o == RawOrigin::Shape(o_idx)
                },
                RawOrigin::Letter(new_idx),
            );
            self.state.explicit_undo = prev == LastAction::WShape && !self.state.shape_replaced;
            if !(self.state.explicit_undo && !was_standalone_w) {
                self.push_raw(ch, RawOrigin::Letter(new_idx));
            }
            self.state.last_action = LastAction::None;
        } else {
            if o_shape == VowelShape::Circumflex {
                self.state.shape_replaced = true;
            }
            self.set_vowel_shape(u_idx, VowelShape::Plain);
            self.set_vowel_shape(o_idx, VowelShape::Horn);
            self.push_raw(ch, RawOrigin::UoShape(u_idx, o_idx));
            self.state.last_action = LastAction::WShape;
        }
        true
    }

    fn try_undo_standalone_w(&mut self, ch: char, prev: LastAction) -> bool {
        let Some(w_idx) = self.state.standalone_w_idx else {
            return false;
        };
        let orig_upper = self.letters[w_idx].upper;
        self.letters[w_idx] = Letter::consonant('w', orig_upper);
        self.state.standalone_w_idx = None;
        self.mark_undone(UNDO_W, w_idx);
        self.state.explicit_undo = prev == LastAction::StandaloneW;
        if self.state.explicit_undo && self.letters.len() == 1 {
            self.state.standalone_w_dropped = true;
        }
        if !self.state.explicit_undo {
            self.push_raw(ch, RawOrigin::Letter(w_idx));
        }
        self.state.last_action = LastAction::None;
        if find_tone_target(&self.letters).is_none() {
            self.state.tone = Tone::None;
        }
        true
    }

    fn try_undo_w_shape(&mut self, ch: char, upper: bool, prev: LastAction) -> bool {
        let Some(idx) = self.letters.iter().rposition(|l| {
            matches!(
                l.kind,
                LetterKind::Vowel {
                    shape: VowelShape::Breve | VowelShape::Horn,
                    ..
                }
            )
        }) else {
            return false;
        };
        self.set_vowel_shape(idx, VowelShape::Plain);
        let new_idx = self.letters.len();
        self.append_literal('w', upper);
        self.mark_undone(UNDO_W, new_idx);
        self.retag_raw(
            |o| o == RawOrigin::Shape(idx) || matches!(o, RawOrigin::UoShape(u, _) if u == idx),
            RawOrigin::Letter(new_idx),
        );
        self.state.explicit_undo = prev == LastAction::WShape && !self.state.shape_replaced;
        if self.state.explicit_undo && self.has_only_plain_letters() {
            self.state.tone_undo = Some(DoubleToneUndo {
                ch: 'w',
                raw_byte: self.raw.len(),
            });
            self.push_raw(ch, RawOrigin::Letter(new_idx));
        } else if !self.state.explicit_undo {
            self.push_raw(ch, RawOrigin::Letter(new_idx));
        }
        self.state.last_action = LastAction::None;
        true
    }

    fn try_shape_single_vowel(&mut self, ch: char) -> bool {
        let Some((idx, new_shape)) = self.find_w_shape_target() else {
            return false;
        };
        if self.vowel_shape_at(idx) == VowelShape::Circumflex {
            self.state.shape_replaced = true;
        }
        self.set_vowel_shape(idx, new_shape);
        self.push_raw(ch, RawOrigin::Shape(idx));
        self.state.last_action = LastAction::WShape;
        true
    }

    fn try_insert_standalone_w(&mut self, ch: char, upper: bool) -> bool {
        let can_standalone = !self
            .letters
            .iter()
            .any(|l| matches!(l.kind, LetterKind::Vowel { .. }))
            || (self.letters.len() == 2 && is_gi_onset(&self.letters));
        if !can_standalone {
            return false;
        }
        let idx = self.letters.len();
        self.letters.push(Letter::vowel(
            BaseVowel::U,
            VowelShape::Horn,
            Tone::None,
            upper,
        ));
        self.push_raw(ch, RawOrigin::Letter(idx));
        self.state.standalone_w_idx = Some(idx);
        self.state.last_action = LastAction::StandaloneW;
        true
    }

    fn find_uo_pair(&self) -> Option<usize> {
        let qu = is_qu_onset(&self.letters);
        for i in 0..self.letters.len().saturating_sub(1) {
            if qu && i == 1 {
                continue;
            }
            let is_u = matches!(
                self.letters[i].kind,
                LetterKind::Vowel {
                    base: BaseVowel::U,
                    shape: VowelShape::Plain | VowelShape::Horn,
                    ..
                }
            );
            let is_o = matches!(
                self.letters[i + 1].kind,
                LetterKind::Vowel {
                    base: BaseVowel::O,
                    shape: VowelShape::Plain | VowelShape::Horn | VowelShape::Circumflex,
                    ..
                }
            );
            if is_u && is_o {
                return Some(i);
            }
        }
        None
    }

    fn find_w_shape_target(&self) -> Option<(usize, VowelShape)> {
        let qu = is_qu_onset(&self.letters);
        let gi = is_gi_onset(&self.letters);
        let mut vowels = [0usize; 8];
        let mut count = 0usize;
        for (i, l) in self.letters.iter().enumerate() {
            if matches!(l.kind, LetterKind::Vowel { .. }) {
                if (qu || gi) && i == 1 {
                    continue;
                }
                if count < vowels.len() {
                    vowels[count] = i;
                    count += 1;
                }
            }
        }

        let slice = &vowels[..count];
        match slice.len() {
            0 => None,
            1 => {
                let idx = slice[0];
                match self.letters[idx].kind {
                    LetterKind::Vowel {
                        base: BaseVowel::A,
                        shape: VowelShape::Plain | VowelShape::Circumflex,
                        ..
                    } => Some((idx, VowelShape::Breve)),
                    LetterKind::Vowel {
                        base: BaseVowel::O,
                        shape: VowelShape::Plain | VowelShape::Circumflex,
                        ..
                    } => Some((idx, VowelShape::Horn)),
                    LetterKind::Vowel {
                        base: BaseVowel::U,
                        shape: VowelShape::Plain,
                        ..
                    } => Some((idx, VowelShape::Horn)),
                    _ => None,
                }
            }
            2 => {
                let b0 = self.letters[slice[0]].base_ascii();
                let b1 = self.letters[slice[1]].base_ascii();
                let s0 = self.vowel_shape_at(slice[0]);
                let s1 = self.vowel_shape_at(slice[1]);
                match (b0, s0, b1, s1) {
                    ('o', VowelShape::Plain, 'a', VowelShape::Plain) => {
                        Some((slice[1], VowelShape::Breve))
                    }
                    ('u', VowelShape::Plain, 'a' | 'i' | 'u', VowelShape::Plain) => {
                        Some((slice[0], VowelShape::Horn))
                    }
                    (
                        'o',
                        VowelShape::Plain | VowelShape::Circumflex,
                        'i',
                        VowelShape::Plain,
                    ) => Some((slice[0], VowelShape::Horn)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn handle_tone(
        &mut self,
        ch: char,
        lower: char,
        upper: bool,
        prev: LastAction,
        restore_double_tone_undo: bool,
    ) -> bool {
        let Some(new_tone) = telex_tone_key(lower) else {
            self.append_literal_with_raw(ch, lower, upper);
            self.state.last_action = LastAction::None;
            return false;
        };

        if find_tone_target(&self.letters).is_none() {
            self.append_literal_with_raw(ch, lower, upper);
            self.state.last_action = LastAction::None;
            return false;
        }

        if new_tone == Tone::None {
            if !self.is_undone(UNDO_Z) && self.state.tone != Tone::None {
                self.state.tone = Tone::None;
                self.push_raw(ch, RawOrigin::ZRemove);
                self.state.last_action = LastAction::ZRemove;
                return true;
            }
            if prev == LastAction::ZRemove {
                let new_idx = self.letters.len();
                self.append_literal('z', upper);
                self.mark_undone(UNDO_Z, new_idx);
                self.retag_raw(|o| o == RawOrigin::ZRemove, RawOrigin::Letter(new_idx));
                self.state.explicit_undo = true;
                self.state.last_action = LastAction::None;
                return true;
            }
            self.append_literal_with_raw(ch, 'z', upper);
            self.state.last_action = LastAction::None;
            return false;
        }

        if self.is_undone(UNDO_TONE) {
            if self.state.tone_undo.is_some_and(|u| u.ch == lower) {
                self.state.tone_undo = None;
                self.append_literal(lower, upper);
            } else {
                self.append_literal_with_raw(ch, lower, upper);
            }
            self.state.last_action = LastAction::None;
            return false;
        }

        if self.state.tone == new_tone {
            self.state.tone = Tone::None;
            let new_idx = self.letters.len();
            self.append_literal(lower, upper);
            self.mark_undone(UNDO_TONE, new_idx);
            self.retag_raw(
                |o| matches!(o, RawOrigin::Tone(_) | RawOrigin::ZRemove),
                RawOrigin::Letter(new_idx),
            );
            self.state.explicit_undo = prev == LastAction::Tone(new_tone) && !self.state.tone_replaced;
            if self.state.explicit_undo && self.has_only_plain_letters() {
                self.state.tone_undo = Some(DoubleToneUndo {
                    ch: lower,
                    raw_byte: self.raw.len(),
                });
            }
            let drop_key = self.state.explicit_undo
                && !restore_double_tone_undo
                && self.has_only_plain_letters();
            if !drop_key || self.state.tone_undo.is_some() {
                self.push_raw(ch, RawOrigin::Letter(new_idx));
            }
            self.state.last_action = LastAction::None;
            return true;
        }

        if self.state.tone != Tone::None {
            self.state.tone_replaced = true;
        }
        self.state.tone = new_tone;
        self.push_raw(ch, RawOrigin::Tone(new_tone));
        self.state.last_action = LastAction::Tone(new_tone);
        true
    }

    fn normalize_uo_shape(&mut self) {
        if let Some(u_idx) = self.find_uo_pair()
            && u_idx + 2 < self.letters.len()
            && self.vowel_shape_at(u_idx) == VowelShape::Plain
            && self.vowel_shape_at(u_idx + 1) == VowelShape::Horn
        {
            self.set_vowel_shape(u_idx, VowelShape::Horn);
        }
    }

    fn has_stop_coda(&self) -> bool {
        let Some(last_vowel_idx) = self
            .letters
            .iter()
            .rposition(|l| matches!(l.kind, LetterKind::Vowel { .. }))
        else {
            return false;
        };
        match &self.letters[last_vowel_idx + 1..] {
            [l] => matches!(l.kind, LetterKind::Consonant('c' | 'p' | 't')),
            [l0, l1] => matches!(
                (l0.kind, l1.kind),
                (LetterKind::Consonant('c'), LetterKind::Consonant('h'))
            ),
            _ => false,
        }
    }

    fn has_ch_coda(&self) -> bool {
        let Some(last_vowel_idx) = self
            .letters
            .iter()
            .rposition(|l| matches!(l.kind, LetterKind::Vowel { .. }))
        else {
            return false;
        };
        matches!(
            &self.letters[last_vowel_idx + 1..],
            [
                Letter {
                    kind: LetterKind::Consonant('c'),
                    ..
                },
                Letter {
                    kind: LetterKind::Consonant('h'),
                    ..
                }
            ]
        )
    }

    fn vowel_count(&self) -> usize {
        self.letters
            .iter()
            .filter(|l| matches!(l.kind, LetterKind::Vowel { .. }))
            .count()
    }

    fn has_any_shaped_vowel(&self) -> bool {
        self.letters.iter().any(|l| {
            matches!(
                l.kind,
                LetterKind::Vowel { shape, .. } if shape != VowelShape::Plain
            )
        })
    }

    fn find_vowel_index(
        &self,
        target: BaseVowel,
        matches_shape: impl Fn(VowelShape) -> bool,
    ) -> Option<usize> {
        let qu = is_qu_onset(&self.letters);
        let gi = is_gi_onset(&self.letters);
        self.letters.iter().enumerate().rev().find_map(|(i, l)| {
            if (qu || gi) && i == 1 {
                return None;
            }
            match l.kind {
                LetterKind::Vowel { base, shape, .. }
                    if base == target && matches_shape(shape) =>
                {
                    Some(i)
                }
                _ => None,
            }
        })
    }

    fn vowel_shape_at(&self, idx: usize) -> VowelShape {
        match self.letters[idx].kind {
            LetterKind::Vowel { shape, .. } => shape,
            _ => VowelShape::Plain,
        }
    }

    fn set_vowel_shape(&mut self, idx: usize, new_shape: VowelShape) {
        if let LetterKind::Vowel { shape, .. } = &mut self.letters[idx].kind {
            *shape = new_shape;
        }
    }

    fn has_only_plain_letters(&self) -> bool {
        self.state.tone == Tone::None
            && self.letters.iter().all(|l| {
                matches!(
                    l.kind,
                    LetterKind::Consonant(_)
                        | LetterKind::Vowel {
                            shape: VowelShape::Plain,
                            ..
                        }
                )
            })
    }

    fn apply_tone_placement(&mut self) {
        for letter in &mut self.letters {
            if let LetterKind::Vowel { tone, .. } = &mut letter.kind {
                *tone = Tone::None;
            }
        }
        if self.state.tone != Tone::None
            && let Some(target_idx) = find_tone_target(&self.letters)
            && let LetterKind::Vowel { tone, .. } = &mut self.letters[target_idx].kind
        {
            *tone = self.state.tone;
        }
    }

    fn rebuild_rendered(&mut self) {
        self.rendered.clear();
        self.rendered.push_str(&self.locked_prefix);
        for letter in &self.letters {
            self.rendered.push(letter.to_char());
        }
    }
}

fn is_vi_or_ascii_letter(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || matches!(ch, 'đ' | 'Đ')
        || super::vowel::decompose_vowel(ch).is_some()
}

fn letter_from_char(ch: char) -> Letter {
    if ch == 'đ' || ch == 'Đ' {
        Letter::d_stroke(ch == 'Đ')
    } else if let Some((base, shape, tone, upper)) = super::vowel::decompose_vowel(ch) {
        Letter::vowel(base, shape, tone, upper)
    } else {
        literal_letter(ch.to_ascii_lowercase(), ch.is_uppercase())
    }
}

fn literal_letter(lower: char, upper: bool) -> Letter {
    if let Some(base) = BaseVowel::from_ascii(lower) {
        Letter::vowel(base, VowelShape::Plain, Tone::None, upper)
    } else {
        Letter::consonant(lower, upper)
    }
}

fn is_ascii_vowel(b: u8) -> bool {
    matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y')
}

const ENGLISH_DOUBLE_TONE_WORDS: &[&str] = &[
    "arrange",
    "array",
    "arrive",
    "arrow",
    "baffle",
    "bass",
    "bless",
    "bliss",
    "blurr",
    "borrow",
    "boss",
    "buff",
    "buss",
    "carry",
    "chess",
    "class",
    "cliff",
    "correct",
    "cross",
    "cuff",
    "current",
    "cuss",
    "daddy",
    "diddle",
    "diddy",
    "diff",
    "dodder",
    "doddle",
    "dress",
    "duddy",
    "err",
    "error",
    "fuss",
    "glass",
    "grass",
    "gross",
    "guess",
    "hajj",
    "hiss",
    "interrupt",
    "kiss",
    "lass",
    "less",
    "loss",
    "mass",
    "mess",
    "mirror",
    "miss",
    "moss",
    "muffle",
    "muss",
    "narrow",
    "off",
    "offline",
    "offset",
    "pass",
    "password",
    "press",
    "puff",
    "purr",
    "riff",
    "ruffle",
    "sass",
    "shuffle",
    "sniff",
    "sorry",
    "staff",
    "stiff",
    "stress",
    "stuff",
    "tariff",
    "terrible",
    "tiff",
    "tomorrow",
    "toss",
    "truss",
    "waffle",
];
