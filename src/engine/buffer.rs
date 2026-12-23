use super::vowel::{
    BaseVowel, Letter, LetterKind, Tone, VowelShape, find_tone_target, is_gi_onset, is_qu_onset,
    telex_tone_key,
};

const UNDO_A: u8 = 1 << 0;
const UNDO_E: u8 = 1 << 1;
const UNDO_O: u8 = 1 << 2;
const UNDO_W: u8 = 1 << 3;
const UNDO_D: u8 = 1 << 4;
const UNDO_TONE: u8 = 1 << 5;
const UNDO_Z: u8 = 1 << 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LastAction {
    #[default]
    None,
    DStroke,
    Circumflex(BaseVowel),
    WShape,
    StandaloneW,
    Tone(Tone),
    ZRemove,
}

#[derive(Debug, Clone, Default)]
pub struct WordBuffer {
    raw: String,
    letters: Vec<Letter>,
    rendered: String,
    tone: Tone,
    raw_locked: bool,
    undone_keys: u8,
    standalone_w_idx: Option<usize>,
    explicit_undo: bool,
    tone_replaced: bool,
    shape_replaced: bool,
    pending_stop_tone: bool,
    last_action: LastAction,
}

impl WordBuffer {
    pub fn from_committed(text: &str) -> Self {
        let mut letters = Vec::with_capacity(text.chars().count());
        for ch in text.chars() {
            if ch == 'đ' || ch == 'Đ' {
                letters.push(Letter::d_stroke(ch == 'Đ'));
            } else if let Some((base, shape, tone, upper)) = super::vowel::decompose_vowel(ch) {
                letters.push(Letter::vowel(base, shape, tone, upper));
            } else {
                letters.push(Letter::consonant(
                    ch.to_ascii_lowercase(),
                    ch.is_uppercase(),
                ));
            }
        }
        Self {
            raw: text.to_string(),
            letters,
            rendered: text.to_string(),
            tone: Tone::None,
            raw_locked: true,
            undone_keys: 0,
            standalone_w_idx: None,
            explicit_undo: false,
            tone_replaced: false,
            shape_replaced: false,
            pending_stop_tone: false,
            last_action: LastAction::None,
        }
    }

    pub fn clear(&mut self) {
        self.raw.clear();
        self.letters.clear();
        self.rendered.clear();
        self.tone = Tone::None;
        self.raw_locked = false;
        self.undone_keys = 0;
        self.standalone_w_idx = None;
        self.explicit_undo = false;
        self.tone_replaced = false;
        self.shape_replaced = false;
        self.pending_stop_tone = false;
        self.last_action = LastAction::None;
    }

    pub fn is_empty(&self) -> bool {
        self.letters.is_empty()
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    pub fn rendered(&self) -> &str {
        &self.rendered
    }

    pub fn is_raw_locked(&self) -> bool {
        self.raw_locked
    }

    pub fn has_explicit_undo(&self) -> bool {
        self.explicit_undo
    }

    pub fn has_pending_stop_tone(&self) -> bool {
        self.pending_stop_tone
    }

    pub fn push_char(&mut self, ch: char, restore_double_tone_undo: bool) -> bool {
        self.raw.push(ch);
        self.pending_stop_tone = false;
        let upper = ch.is_ascii_uppercase();
        let lower = ch.to_ascii_lowercase();

        if self.raw_locked {
            self.append_literal(lower, upper);
            self.rebuild_rendered();
            return false;
        }

        let prev_action = self.last_action;
        self.explicit_undo = false;

        let transformed = match lower {
            'd' => self.handle_d(upper, prev_action, restore_double_tone_undo),
            'a' => self.handle_circumflex(BaseVowel::A, UNDO_A, upper, prev_action),
            'e' => self.handle_circumflex(BaseVowel::E, UNDO_E, upper, prev_action),
            'o' => self.handle_o(upper, prev_action),
            'w' => self.handle_w(upper, prev_action),
            's' | 'f' | 'r' | 'x' | 'j' | 'z' => {
                self.handle_tone(lower, upper, prev_action, restore_double_tone_undo)
            }
            _ => {
                self.append_literal(lower, upper);
                self.last_action = LastAction::None;
                false
            }
        };

        if !self.explicit_undo {
            self.normalize_uo_shape();
        }
        self.apply_tone_placement();
        self.rebuild_rendered();
        transformed
    }

    pub fn force_restore_raw(&mut self) {
        self.raw_locked = true;
        self.explicit_undo = false;
        self.tone_replaced = false;
        self.shape_replaced = false;
        self.pending_stop_tone = false;
        self.tone = Tone::None;
        self.standalone_w_idx = None;
        self.last_action = LastAction::None;
        self.letters.clear();
        for ch in self.raw.chars() {
            let upper = ch.is_ascii_uppercase();
            let lower = ch.to_ascii_lowercase();
            self.letters.push(literal_letter(lower, upper));
        }
        self.rendered.clear();
        self.rendered.push_str(&self.raw);
    }

    pub fn backspace(&mut self) {
        let Some(removed) = self.letters.pop() else {
            return;
        };

        if self.letters.is_empty() {
            self.clear();
            return;
        }

        if let Some(w_idx) = self.standalone_w_idx
            && w_idx >= self.letters.len()
        {
            self.standalone_w_idx = None;
        }

        if self.raw_locked {
            self.raw.pop();
        } else {
            let target = removed.base_ascii();
            if let Some(pos) = self
                .raw
                .char_indices()
                .rev()
                .find(|&(_, c)| c.to_ascii_lowercase() == target)
                .map(|(i, _)| i)
            {
                self.raw.remove(pos);
            } else {
                self.raw.pop();
            }
        }

        if find_tone_target(&self.letters).is_none() {
            self.tone = Tone::None;
        }
        self.last_action = LastAction::None;
        self.explicit_undo = false;
        self.pending_stop_tone = false;
        self.apply_tone_placement();
        self.rebuild_rendered();
    }

    fn append_literal(&mut self, lower: char, upper: bool) {
        self.letters.push(literal_letter(lower, upper));
    }

    fn handle_d(&mut self, upper: bool, prev: LastAction, restore_double_tone_undo: bool) -> bool {
        let eligible_onset = !self.letters.is_empty()
            && (self.letters.len() == 1
                || matches!(self.letters[1].kind, LetterKind::Vowel { .. }));
        if (self.undone_keys & UNDO_D) == 0 && eligible_onset {
            match self.letters[0].kind {
                LetterKind::Consonant('d') => {
                    self.letters[0].kind = LetterKind::DStroke;
                    self.last_action = LastAction::DStroke;
                    return true;
                }
                LetterKind::DStroke => {
                    let adjacent_start = self.letters.len() == 1;
                    self.letters[0].kind = LetterKind::Consonant('d');
                    self.letters.push(Letter::consonant('d', upper));
                    self.undone_keys |= UNDO_D;
                    self.explicit_undo = prev == LastAction::DStroke;
                    if self.explicit_undo
                        && (adjacent_start
                            || (!restore_double_tone_undo && self.has_only_plain_letters()))
                    {
                        self.raw.pop();
                    }
                    self.last_action = LastAction::None;
                    return true;
                }
                _ => {}
            }
        }
        self.append_literal('d', upper);
        self.last_action = LastAction::None;
        false
    }

    fn handle_o(&mut self, upper: bool, prev: LastAction) -> bool {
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
            self.letters.push(Letter::vowel(
                BaseVowel::O,
                VowelShape::Horn,
                Tone::None,
                upper,
            ));
            self.last_action = LastAction::WShape;
            return true;
        }
        self.handle_circumflex(BaseVowel::O, UNDO_O, upper, prev)
    }

    fn handle_circumflex(
        &mut self,
        target: BaseVowel,
        undo_bit: u8,
        upper: bool,
        prev: LastAction,
    ) -> bool {
        if (self.undone_keys & undo_bit) != 0 {
            self.append_literal(target.as_ascii(), upper);
            self.last_action = LastAction::None;
            return false;
        }

        if let Some(idx) = self.find_vowel_index(target, |s| s == VowelShape::Circumflex) {
            self.set_vowel_shape(idx, VowelShape::Plain);
            self.append_literal(target.as_ascii(), upper);
            self.undone_keys |= undo_bit;
            self.explicit_undo = prev == LastAction::Circumflex(target) && !self.shape_replaced;
            if self.explicit_undo {
                self.raw.pop();
            }
            self.last_action = LastAction::None;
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
                self.shape_replaced = true;
            }
            if target == BaseVowel::O
                && idx > 0
                && self.standalone_w_idx != Some(idx - 1)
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
            }
            self.set_vowel_shape(idx, VowelShape::Circumflex);
            self.last_action = LastAction::Circumflex(target);
            return true;
        }

        self.append_literal(target.as_ascii(), upper);
        self.last_action = LastAction::None;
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

    fn handle_w(&mut self, upper: bool, prev: LastAction) -> bool {
        if (self.undone_keys & UNDO_W) != 0 {
            self.append_literal('w', upper);
            self.last_action = LastAction::None;
            return false;
        }
        if self.try_toggle_uo_horn(upper, prev)
            || self.try_undo_standalone_w(prev)
            || self.try_undo_w_shape(upper, prev)
            || self.try_shape_single_vowel()
            || self.try_insert_standalone_w(upper)
        {
            return true;
        }
        self.append_literal('w', upper);
        self.last_action = LastAction::None;
        false
    }

    fn try_toggle_uo_horn(&mut self, upper: bool, prev: LastAction) -> bool {
        let Some(u_idx) = self.find_uo_pair() else {
            return false;
        };
        let o_shape = self.vowel_shape_at(u_idx + 1);
        if o_shape == VowelShape::Horn {
            let was_standalone_w = self.standalone_w_idx == Some(u_idx);
            if was_standalone_w {
                let orig_upper = self.letters[u_idx].upper;
                self.letters[u_idx] = Letter::consonant('w', orig_upper);
                self.standalone_w_idx = None;
            } else {
                self.set_vowel_shape(u_idx, VowelShape::Plain);
            }
            self.set_vowel_shape(u_idx + 1, VowelShape::Plain);
            self.append_literal('w', upper);
            self.undone_keys |= UNDO_W;
            self.explicit_undo = prev == LastAction::WShape && !self.shape_replaced;
            if self.explicit_undo && !was_standalone_w {
                self.raw.pop();
            }
            self.last_action = LastAction::None;
        } else {
            if o_shape == VowelShape::Circumflex {
                self.shape_replaced = true;
            }
            self.set_vowel_shape(u_idx, VowelShape::Plain);
            self.set_vowel_shape(u_idx + 1, VowelShape::Horn);
            self.last_action = LastAction::WShape;
        }
        true
    }

    fn try_undo_standalone_w(&mut self, prev: LastAction) -> bool {
        let Some(w_idx) = self.standalone_w_idx else {
            return false;
        };
        let orig_upper = self.letters[w_idx].upper;
        self.letters[w_idx] = Letter::consonant('w', orig_upper);
        self.standalone_w_idx = None;
        self.undone_keys |= UNDO_W;
        self.explicit_undo = prev == LastAction::StandaloneW;
        if self.explicit_undo {
            self.raw.pop();
        }
        self.last_action = LastAction::None;
        if find_tone_target(&self.letters).is_none() {
            self.tone = Tone::None;
        }
        true
    }

    fn try_undo_w_shape(&mut self, upper: bool, prev: LastAction) -> bool {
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
        self.append_literal('w', upper);
        self.undone_keys |= UNDO_W;
        self.explicit_undo = prev == LastAction::WShape && !self.shape_replaced;
        if self.explicit_undo {
            self.raw.pop();
        }
        self.last_action = LastAction::None;
        true
    }

    fn try_shape_single_vowel(&mut self) -> bool {
        let Some((idx, new_shape)) = self.find_w_shape_target() else {
            return false;
        };
        if self.vowel_shape_at(idx) == VowelShape::Circumflex {
            self.shape_replaced = true;
        }
        self.set_vowel_shape(idx, new_shape);
        self.last_action = LastAction::WShape;
        true
    }

    fn try_insert_standalone_w(&mut self, upper: bool) -> bool {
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
        self.standalone_w_idx = Some(idx);
        self.last_action = LastAction::StandaloneW;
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
        lower: char,
        upper: bool,
        prev: LastAction,
        restore_double_tone_undo: bool,
    ) -> bool {
        let Some(new_tone) = telex_tone_key(lower) else {
            self.append_literal(lower, upper);
            self.last_action = LastAction::None;
            return false;
        };

        if find_tone_target(&self.letters).is_none() {
            self.append_literal(lower, upper);
            self.last_action = LastAction::None;
            return false;
        }

        if new_tone == Tone::None {
            if (self.undone_keys & UNDO_Z) == 0 && self.tone != Tone::None {
                self.tone = Tone::None;
                self.last_action = LastAction::ZRemove;
                return true;
            }
            if prev == LastAction::ZRemove {
                self.append_literal('z', upper);
                self.undone_keys |= UNDO_Z;
                self.explicit_undo = true;
                self.raw.pop();
                self.last_action = LastAction::None;
                return true;
            }
            self.append_literal('z', upper);
            self.last_action = LastAction::None;
            return false;
        }

        if (self.undone_keys & UNDO_TONE) != 0 {
            self.append_literal(lower, upper);
            self.last_action = LastAction::None;
            return false;
        }

        if self.tone == new_tone {
            self.tone = Tone::None;
            self.append_literal(lower, upper);
            self.undone_keys |= UNDO_TONE;
            self.explicit_undo = prev == LastAction::Tone(new_tone) && !self.tone_replaced;
            if self.explicit_undo && !restore_double_tone_undo && self.has_only_plain_letters() {
                self.raw.pop();
            }
            self.last_action = LastAction::None;
            return true;
        }

        if self.tone != Tone::None {
            self.tone_replaced = true;
        }
        self.tone = new_tone;
        if !new_tone.is_allowed_on_stop_coda() && self.has_stop_coda() {
            self.pending_stop_tone = true;
        }
        self.last_action = LastAction::Tone(new_tone);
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
        self.tone == Tone::None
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
        if self.tone != Tone::None
            && let Some(target_idx) = find_tone_target(&self.letters)
            && let LetterKind::Vowel { tone, .. } = &mut self.letters[target_idx].kind
        {
            *tone = self.tone;
        }
    }

    fn rebuild_rendered(&mut self) {
        self.rendered.clear();
        for letter in &self.letters {
            self.rendered.push(letter.to_char());
        }
    }
}

fn literal_letter(lower: char, upper: bool) -> Letter {
    if let Some(base) = BaseVowel::from_ascii(lower) {
        Letter::vowel(base, VowelShape::Plain, Tone::None, upper)
    } else {
        Letter::consonant(lower, upper)
    }
}
