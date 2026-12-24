use std::sync::OnceLock;

use super::vowel::{BaseVowel, Letter, LetterKind, Tone, VowelShape, decompose_vowel};

static SYLLABLES: OnceLock<Vec<&'static str>> = OnceLock::new();

fn syllable_dict() -> &'static [&'static str] {
    SYLLABLES
        .get_or_init(|| {
            include_str!("../../../data/vi_syllables.txt")
                .lines()
                .filter(|line| !line.is_empty())
                .collect()
        })
        .as_slice()
}

pub fn syllable_count() -> usize {
    syllable_dict().len()
}

pub fn is_valid_syllable(word: &str) -> bool {
    if word.is_empty() || word.len() > 11 {
        return false;
    }

    let dict = syllable_dict();
    if word.chars().all(|ch| !ch.is_uppercase()) {
        return dict.binary_search(&word).is_ok();
    }

    let mut stack_buf = [0u8; 32];
    let mut len = 0usize;
    for ch in word.chars() {
        let lower = lowercase_vi_char(ch);
        let mut encoded = [0u8; 4];
        let bytes = lower.encode_utf8(&mut encoded).as_bytes();
        if len + bytes.len() > stack_buf.len() {
            return false;
        }
        stack_buf[len..len + bytes.len()].copy_from_slice(bytes);
        len += bytes.len();
    }

    let lowered = std::str::from_utf8(&stack_buf[..len]).unwrap_or("");
    dict.binary_search(&lowered).is_ok()
}

fn lowercase_vi_char(ch: char) -> char {
    if ch.is_ascii() {
        return ch.to_ascii_lowercase();
    }
    if ch == 'Đ' {
        return 'đ';
    }
    if let Some((base, shape, tone, true)) = decompose_vowel(ch) {
        return super::vowel::compose_vowel(base, shape, tone, false).unwrap_or(ch);
    }
    ch
}

#[derive(Clone, Copy)]
struct Slot {
    ascii: char,
    is_vowel: bool,
    is_d_stroke: bool,
    base: Option<BaseVowel>,
    shape: VowelShape,
    tone: Tone,
}

fn parse_slot(ch: char) -> Option<Slot> {
    if ch == 'đ' || ch == 'Đ' {
        return Some(Slot {
            ascii: 'd',
            is_vowel: false,
            is_d_stroke: true,
            base: None,
            shape: VowelShape::Plain,
            tone: Tone::None,
        });
    }
    if let Some((base, shape, tone, _)) = decompose_vowel(ch) {
        return Some(Slot {
            ascii: base.as_ascii(),
            is_vowel: true,
            is_d_stroke: false,
            base: Some(base),
            shape,
            tone,
        });
    }
    if ch.is_ascii_alphabetic() {
        return Some(Slot {
            ascii: ch.to_ascii_lowercase(),
            is_vowel: false,
            is_d_stroke: false,
            base: None,
            shape: VowelShape::Plain,
            tone: Tone::None,
        });
    }
    None
}

pub fn is_valid_vi_prefix(word: &str) -> bool {
    is_valid_vi_prefix_inner(word, false)
}

pub fn is_valid_vi_prefix_ignoring_stop_tone(word: &str) -> bool {
    is_valid_vi_prefix_inner(word, true)
}

pub fn is_valid_vi_prefix_letters(letters: &[Letter], allow_stop_coda_tone: bool) -> bool {
    if letters.is_empty() {
        return true;
    }
    if letters.len() > 7 {
        return false;
    }
    let mut slots = [Slot {
        ascii: '\0',
        is_vowel: false,
        is_d_stroke: false,
        base: None,
        shape: VowelShape::Plain,
        tone: Tone::None,
    }; 8];
    for (idx, letter) in letters.iter().enumerate() {
        slots[idx] = match letter.kind {
            LetterKind::DStroke => Slot {
                ascii: 'd',
                is_vowel: false,
                is_d_stroke: true,
                base: None,
                shape: VowelShape::Plain,
                tone: Tone::None,
            },
            LetterKind::Vowel { base, shape, tone } => Slot {
                ascii: base.as_ascii(),
                is_vowel: true,
                is_d_stroke: false,
                base: Some(base),
                shape,
                tone,
            },
            LetterKind::Consonant(ch) if ch.is_ascii_alphabetic() => Slot {
                ascii: ch.to_ascii_lowercase(),
                is_vowel: false,
                is_d_stroke: false,
                base: None,
                shape: VowelShape::Plain,
                tone: Tone::None,
            },
            LetterKind::Consonant(_) => return false,
        };
    }
    validate_slots(&slots[..letters.len()], allow_stop_coda_tone)
}

fn is_valid_vi_prefix_inner(word: &str, allow_stop_coda_tone: bool) -> bool {
    if word.is_empty() {
        return true;
    }

    let mut slots = [Slot {
        ascii: '\0',
        is_vowel: false,
        is_d_stroke: false,
        base: None,
        shape: VowelShape::Plain,
        tone: Tone::None,
    }; 8];
    let mut len = 0usize;

    for ch in word.chars() {
        if len >= 7 {
            return false;
        }
        let Some(slot) = parse_slot(ch) else {
            return false;
        };
        slots[len] = slot;
        len += 1;
    }

    validate_slots(&slots[..len], allow_stop_coda_tone)
}

fn validate_slots(slots: &[Slot], allow_stop_coda_tone: bool) -> bool {
    let Some(parts) = split_syllable_parts(slots) else {
        return false;
    };

    if !is_valid_onset(parts.onset) {
        return false;
    }

    if parts.nucleus.is_empty() {
        return true;
    }

    if !is_valid_onset_vowel(parts.onset, parts.is_qu, parts.is_gi, parts.nucleus) {
        return false;
    }

    if !is_valid_nucleus(parts.nucleus, parts.is_qu) {
        return false;
    }

    if parts.coda.is_empty() {
        return true;
    }

    is_valid_coda(
        parts.nucleus,
        parts.coda,
        parts.is_qu,
        parts.is_gi,
        allow_stop_coda_tone,
    )
}

struct SyllableParts<'a> {
    onset: &'a [Slot],
    nucleus: &'a [Slot],
    coda: &'a [Slot],
    is_qu: bool,
    is_gi: bool,
}

fn split_syllable_parts(slots: &[Slot]) -> Option<SyllableParts<'_>> {
    let len = slots.len();
    let mut onset_end = 0usize;
    while onset_end < len && !slots[onset_end].is_vowel {
        onset_end += 1;
    }

    let mut nucleus_end = onset_end;
    while nucleus_end < len && slots[nucleus_end].is_vowel {
        nucleus_end += 1;
    }

    if slots[nucleus_end..].iter().any(|slot| slot.is_vowel) {
        return None;
    }

    let onset = &slots[..onset_end];
    if onset_end == len {
        return Some(SyllableParts {
            onset,
            nucleus: &[],
            coda: &[],
            is_qu: false,
            is_gi: false,
        });
    }

    let mut is_qu = false;
    let mut is_gi = false;
    let mut nuc_start = onset_end;

    if onset.len() == 1 && onset[0].ascii == 'q' && !onset[0].is_d_stroke {
        let first_v = slots[onset_end];
        if first_v.base != Some(BaseVowel::U) || first_v.shape != VowelShape::Plain {
            return None;
        }
        is_qu = true;
        if nucleus_end - onset_end >= 2 {
            nuc_start = onset_end + 1;
        }
    } else if onset.len() == 1 && onset[0].ascii == 'g' && !onset[0].is_d_stroke {
        let first_v = slots[onset_end];
        if first_v.base == Some(BaseVowel::I) && first_v.shape == VowelShape::Plain {
            is_gi = true;
            if nucleus_end - onset_end >= 2 {
                nuc_start = onset_end + 1;
            }
        }
    }

    Some(SyllableParts {
        onset,
        nucleus: &slots[nuc_start..nucleus_end],
        coda: &slots[nucleus_end..],
        is_qu,
        is_gi,
    })
}

fn is_valid_onset(onset: &[Slot]) -> bool {
    match onset.len() {
        0 => true,
        1 => {
            if onset[0].is_d_stroke {
                return true;
            }
            matches!(
                onset[0].ascii,
                'b' | 'c'
                    | 'd'
                    | 'g'
                    | 'h'
                    | 'k'
                    | 'l'
                    | 'm'
                    | 'n'
                    | 'p'
                    | 'q'
                    | 'r'
                    | 's'
                    | 't'
                    | 'v'
                    | 'x'
            )
        }
        2 => {
            if onset[0].is_d_stroke || onset[1].is_d_stroke {
                return false;
            }
            matches!(
                (onset[0].ascii, onset[1].ascii),
                ('c', 'h')
                    | ('g', 'h')
                    | ('k', 'h')
                    | ('k', 'r')
                    | ('n', 'g')
                    | ('n', 'h')
                    | ('p', 'h')
                    | ('t', 'h')
                    | ('t', 'r')
            )
        }
        3 => {
            !onset[0].is_d_stroke
                && !onset[1].is_d_stroke
                && !onset[2].is_d_stroke
                && onset[0].ascii == 'n'
                && onset[1].ascii == 'g'
                && onset[2].ascii == 'h'
        }
        _ => false,
    }
}

fn is_valid_onset_vowel(
    onset: &[Slot],
    is_qu: bool,
    is_gi: bool,
    nucleus: &[Slot],
) -> bool {
    let first = nucleus[0];
    let Some(first_base) = first.base else {
        return false;
    };

    if is_qu {
        if nucleus.len() == 1 && first_base == BaseVowel::U {
            return true;
        }
        return matches!(
            first_base,
            BaseVowel::A | BaseVowel::E | BaseVowel::I | BaseVowel::O | BaseVowel::Y
        );
    }

    if is_gi {
        if nucleus.len() >= 2
            && matches!(
                (nucleus[0].base, nucleus[1].base),
                (Some(BaseVowel::O), Some(BaseVowel::A | BaseVowel::E))
                    | (Some(BaseVowel::U), Some(BaseVowel::E | BaseVowel::Y))
            )
        {
            return false;
        }
        return true;
    }

    match onset.len() {
        1 if !onset[0].is_d_stroke => match onset[0].ascii {
            'c' => {
                if matches!(first_base, BaseVowel::E | BaseVowel::I | BaseVowel::Y) {
                    return false;
                }
                if nucleus.len() >= 2
                    && matches!(
                        (nucleus[0].base, nucleus[1].base),
                        (Some(BaseVowel::O), Some(BaseVowel::A | BaseVowel::E))
                            | (Some(BaseVowel::U), Some(BaseVowel::E | BaseVowel::Y))
                    )
                {
                    return false;
                }
            }
            'k' => {
                if !matches!(first_base, BaseVowel::E | BaseVowel::I | BaseVowel::Y) {
                    return false;
                }
            }
            'g' => {
                if matches!(first_base, BaseVowel::E | BaseVowel::Y) {
                    return false;
                }
                if nucleus.len() >= 2
                    && matches!(
                        (nucleus[0].base, nucleus[1].base),
                        (Some(BaseVowel::O), Some(BaseVowel::E))
                            | (Some(BaseVowel::U), Some(BaseVowel::E | BaseVowel::Y))
                    )
                {
                    return false;
                }
            }
            'p' => {
                if !matches!(
                    first_base,
                    BaseVowel::A | BaseVowel::E | BaseVowel::I | BaseVowel::O | BaseVowel::U
                ) {
                    return false;
                }
                if nucleus.len() >= 2
                    && !(nucleus.len() == 2
                        && matches!(
                            (vowel_key(nucleus[0]), vowel_key(nucleus[1])),
                            ((BaseVowel::O, VowelShape::Plain), (BaseVowel::O, VowelShape::Plain))
                                | (
                                    (BaseVowel::I, VowelShape::Plain),
                                    (BaseVowel::A, VowelShape::Plain)
                                )
                        ))
                {
                    return false;
                }
            }
            'b' | 'm' | 'v' => {
                if nucleus.len() >= 2
                    && matches!(
                        (nucleus[0].base, nucleus[1].base),
                        (Some(BaseVowel::O), Some(BaseVowel::E))
                            | (Some(BaseVowel::U), Some(BaseVowel::E))
                    )
                {
                    return false;
                }
            }
            'd' | 'n' => {
                if nucleus.len() >= 2
                    && matches!(
                        (nucleus[0].base, nucleus[1].base),
                        (Some(BaseVowel::O), Some(BaseVowel::E))
                            | (Some(BaseVowel::U), Some(BaseVowel::E))
                    )
                {
                    return false;
                }
            }
            'r' => {
                if nucleus.len() >= 2
                    && matches!(
                        (nucleus[0].base, nucleus[1].base),
                        (Some(BaseVowel::U), Some(BaseVowel::E))
                    )
                {
                    return false;
                }
            }
            _ => {}
        },
        1 if onset[0].is_d_stroke => {
            if nucleus.len() >= 2
                && matches!(
                    (nucleus[0].base, nucleus[1].base),
                    (Some(BaseVowel::O), Some(BaseVowel::E))
                        | (Some(BaseVowel::U), Some(BaseVowel::E | BaseVowel::Y))
                )
            {
                return false;
            }
        }
        2 => match (onset[0].ascii, onset[1].ascii) {
            ('g', 'h') => {
                if !matches!(first_base, BaseVowel::E | BaseVowel::I) {
                    return false;
                }
            }
            ('k', 'r') => {
                if first_base != BaseVowel::O || nucleus.len() > 1 {
                    return false;
                }
            }
            ('n', 'g') => {
                if matches!(first_base, BaseVowel::E | BaseVowel::I | BaseVowel::Y) {
                    return false;
                }
            }
            ('p', 'h') => {
                if nucleus.len() >= 2
                    && matches!(
                        (nucleus[0].base, nucleus[1].base),
                        (Some(BaseVowel::O), Some(BaseVowel::A | BaseVowel::E))
                            | (Some(BaseVowel::U), Some(BaseVowel::E | BaseVowel::Y))
                    )
                {
                    return false;
                }
            }
            _ => {}
        },
        3 => {
            if !matches!(first_base, BaseVowel::E | BaseVowel::I) {
                return false;
            }
        }
        _ => {}
    }

    true
}

fn vowel_key(slot: Slot) -> (BaseVowel, VowelShape) {
    (slot.base.unwrap_or(BaseVowel::A), slot.shape)
}

fn is_valid_nucleus(nucleus: &[Slot], is_qu: bool) -> bool {
    use BaseVowel::*;
    use VowelShape::*;

    match nucleus.len() {
        1 => true,
        2 => {
            let v0 = vowel_key(nucleus[0]);
            let v1 = vowel_key(nucleus[1]);
            (is_qu && v0 == (Y, Plain) && v1 == (U, Plain))
                || matches!(
                    (v0, v1),
                    ((A, Plain), (I | O | U | Y, Plain))
                        | ((A, Circumflex), (U | Y, Plain))
                        | ((E, Plain), (O | U, Plain))
                        | ((E, Circumflex), (U, Plain))
                        | ((I, Plain), (A | E | U, Plain))
                        | ((I, Plain), (E, Circumflex))
                        | ((O, Plain), (A | E | I | O, Plain))
                        | ((O, Plain), (A, Breve))
                        | ((O, Circumflex), (I, Plain))
                        | ((O, Horn), (I, Plain))
                        | ((U, Plain), (A | E | I | O | U | Y, Plain))
                        | ((U, Plain), (A | E | O, Circumflex))
                        | ((U, Plain), (O, Horn))
                        | ((U, Horn), (A | I | U, Plain))
                        | ((U, Horn), (O, Horn))
                        | ((Y, Plain), (E, Plain | Circumflex))
                )
        }
        3 => {
            if is_qu {
                return false;
            }
            let v0 = vowel_key(nucleus[0]);
            let v1 = vowel_key(nucleus[1]);
            let v2 = vowel_key(nucleus[2]);
            matches!(
                (v0, v1, v2),
                ((I, Plain), (E, Plain | Circumflex), (U, Plain))
                    | ((Y, Plain), (E, Plain | Circumflex), (U, Plain))
                    | ((O, Plain), (A, Plain), (I | O | Y, Plain))
                    | ((O, Plain), (E, Plain), (O, Plain))
                    | ((U, Plain), (A, Plain | Circumflex), (Y, Plain))
                    | ((U, Plain), (E, Plain | Circumflex), (U, Plain))
                    | ((U, Plain), (O, Plain | Circumflex), (I, Plain))
                    | ((U, Plain), (O, Plain), (U, Plain))
                    | ((U, Plain), (Y, Plain), (A | U, Plain))
                    | ((U, Plain), (Y, Plain), (E, Plain | Circumflex))
                    | ((U, Horn), (O, Horn), (I | U, Plain))
            )
        }
        _ => false,
    }
}

fn nucleus_takes_coda(nucleus: &[Slot], is_qu: bool) -> bool {
    use BaseVowel::*;
    use VowelShape::*;

    match nucleus.len() {
        1 => {
            let (b, _) = vowel_key(nucleus[0]);
            b != Y || is_qu
        }
        2 => {
            let v0 = vowel_key(nucleus[0]);
            let v1 = vowel_key(nucleus[1]);
            matches!(
                (v0, v1),
                ((I, Plain), (E, Plain | Circumflex))
                    | ((Y, Plain), (E, Plain | Circumflex))
                    | ((O, Plain), (A, Plain | Breve))
                    | ((O, Plain), (E | O, Plain))
                    | ((U, Plain), (A | E | O, Plain | Circumflex))
                    | ((U, Plain), (Y, Plain))
                    | ((U, Horn), (O, Horn))
            )
        }
        3 => {
            let v0 = vowel_key(nucleus[0]);
            let v1 = vowel_key(nucleus[1]);
            let v2 = vowel_key(nucleus[2]);
            matches!((v0, v1, v2), ((U, Plain), (Y, Plain), (E, Plain | Circumflex)))
        }
        _ => false,
    }
}

#[derive(Clone, Copy)]
enum Coda {
    C,
    Ch,
    K,
    M,
    N,
    Ng,
    Nh,
    P,
    T,
}

impl Coda {
    fn parse(slots: &[Slot]) -> Option<Self> {
        if slots.iter().any(|slot| slot.is_d_stroke) {
            return None;
        }
        match slots.len() {
            1 => match slots[0].ascii {
                'c' => Some(Self::C),
                'k' => Some(Self::K),
                'm' => Some(Self::M),
                'n' => Some(Self::N),
                'p' => Some(Self::P),
                't' => Some(Self::T),
                _ => None,
            },
            2 => match (slots[0].ascii, slots[1].ascii) {
                ('c', 'h') => Some(Self::Ch),
                ('n', 'g') => Some(Self::Ng),
                ('n', 'h') => Some(Self::Nh),
                _ => None,
            },
            _ => None,
        }
    }

    const fn allows_tone(self, tone: Tone) -> bool {
        match self {
            Self::C | Self::Ch | Self::K | Self::P | Self::T => tone.is_allowed_on_stop_coda(),
            Self::M | Self::N | Self::Ng | Self::Nh => true,
        }
    }
}

fn is_valid_coda(
    nucleus: &[Slot],
    coda: &[Slot],
    is_qu: bool,
    _is_gi: bool,
    allow_stop_coda_tone: bool,
) -> bool {
    use BaseVowel::*;
    use VowelShape::*;

    if !nucleus_takes_coda(nucleus, is_qu) {
        return false;
    }

    let Some(coda_kind) = Coda::parse(coda) else {
        return false;
    };

    if !allow_stop_coda_tone && !nucleus.iter().all(|slot| coda_kind.allows_tone(slot.tone)) {
        return false;
    }

    let last = vowel_key(nucleus[nucleus.len() - 1]);
    let single = nucleus.len() == 1;

    match coda_kind {
        Coda::K => single && last == (A, Breve),
        Coda::Ch => {
            if single {
                matches!(last, (A | E | I, Plain) | (E, Circumflex))
                    || (is_qu && last == (Y, Plain))
            } else {
                matches!(
                    (vowel_key(nucleus[0]), last),
                    ((O, Plain), (A, Plain))
                        | ((U, Plain), (E, Plain | Circumflex))
                        | ((U, Plain), (Y, Plain))
                )
            }
        }
        Coda::Nh => {
            if single {
                matches!(last, (A | E | I, Plain) | (E, Circumflex))
                    || (is_qu && last == (Y, Plain))
            } else {
                matches!(
                    (vowel_key(nucleus[0]), last),
                    ((O, Plain), (A | E, Plain))
                        | ((U, Plain), (E, Plain | Circumflex))
                        | ((U, Plain), (Y, Plain))
                )
            }
        }
        Coda::Ng => {
            if single {
                !matches!(last, (I | Y, Plain) | (O, Horn))
            } else if nucleus.len() == 2 {
                !matches!(
                    (vowel_key(nucleus[0]), last),
                    ((O, Plain), (E, Plain))
                        | ((U, Plain), (E, Plain | Circumflex))
                        | ((U, Plain), (Y, Plain))
                )
            } else {
                false
            }
        }
        Coda::C => {
            if single {
                last != (O, Horn)
            } else {
                nucleus.len() == 2 && last != (E, Plain)
                    || matches!(
                        (vowel_key(nucleus[0]), last),
                        ((I | O | U, Plain), (E, Plain | Circumflex))
                    )
            }
        }
        Coda::M | Coda::P => {
            if nucleus.len() == 3 {
                return false;
            }
            if nucleus.len() == 2 {
                matches!(
                    (vowel_key(nucleus[0]), last),
                    ((I | Y, Plain), (E, Plain | Circumflex))
                        | ((U, Plain), (O, Plain | Circumflex))
                        | ((U, Horn), (O, Horn))
                        | ((O, Plain), (A, Plain | Breve))
                        | ((O, Plain), (E, Plain))
                        | ((U, Plain), (Y, Plain))
                )
            } else {
                !matches!(last, (Y, Plain))
            }
        }
        Coda::N | Coda::T => true,
    }
}
