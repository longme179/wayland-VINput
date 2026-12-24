#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseVowel {
    A,
    E,
    I,
    O,
    U,
    Y,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VowelShape {
    Plain,
    Circumflex,
    Breve,
    Horn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    None,
    Sac,
    Huyen,
    Hoi,
    Nga,
    Nang,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LetterKind {
    Consonant(char),
    DStroke,
    Vowel {
        base: BaseVowel,
        shape: VowelShape,
        tone: Tone,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Letter {
    pub kind: LetterKind,
    pub upper: bool,
}

impl Letter {
    pub const fn consonant(lower: char, upper: bool) -> Self {
        Self {
            kind: LetterKind::Consonant(lower),
            upper,
        }
    }

    pub const fn d_stroke(upper: bool) -> Self {
        Self {
            kind: LetterKind::DStroke,
            upper,
        }
    }

    pub const fn vowel(base: BaseVowel, shape: VowelShape, tone: Tone, upper: bool) -> Self {
        Self {
            kind: LetterKind::Vowel { base, shape, tone },
            upper,
        }
    }

    pub const fn base_ascii(self) -> char {
        match self.kind {
            LetterKind::Consonant(c) => c,
            LetterKind::DStroke => 'd',
            LetterKind::Vowel { base, .. } => base.as_ascii(),
        }
    }

    pub fn to_char(self) -> char {
        match self.kind {
            LetterKind::Consonant(c) => {
                if self.upper {
                    c.to_ascii_uppercase()
                } else {
                    c
                }
            }
            LetterKind::DStroke => {
                if self.upper {
                    'Đ'
                } else {
                    'đ'
                }
            }
            LetterKind::Vowel { base, shape, tone } => {
                compose_vowel(base, shape, tone, self.upper).unwrap_or(base.as_ascii())
            }
        }
    }
}

impl BaseVowel {
    pub const fn from_ascii(lower: char) -> Option<Self> {
        match lower {
            'a' => Some(Self::A),
            'e' => Some(Self::E),
            'i' => Some(Self::I),
            'o' => Some(Self::O),
            'u' => Some(Self::U),
            'y' => Some(Self::Y),
            _ => None,
        }
    }

    pub const fn as_ascii(self) -> char {
        match self {
            Self::A => 'a',
            Self::E => 'e',
            Self::I => 'i',
            Self::O => 'o',
            Self::U => 'u',
            Self::Y => 'y',
        }
    }
}

impl Tone {
    const fn index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Sac => 1,
            Self::Huyen => 2,
            Self::Hoi => 3,
            Self::Nga => 4,
            Self::Nang => 5,
        }
    }

    pub const fn is_allowed_on_stop_coda(self) -> bool {
        !matches!(self, Self::Huyen | Self::Hoi | Self::Nga)
    }
}

struct VowelRow {
    lower: [char; 6],
    upper: [char; 6],
}

const VOWEL_TABLE: [VowelRow; 12] = [
    VowelRow {
        lower: ['a', 'á', 'à', 'ả', 'ã', 'ạ'],
        upper: ['A', 'Á', 'À', 'Ả', 'Ã', 'Ạ'],
    },
    VowelRow {
        lower: ['ă', 'ắ', 'ằ', 'ẳ', 'ẵ', 'ặ'],
        upper: ['Ă', 'Ắ', 'Ằ', 'Ẳ', 'Ẵ', 'Ặ'],
    },
    VowelRow {
        lower: ['â', 'ấ', 'ầ', 'ẩ', 'ẫ', 'ậ'],
        upper: ['Â', 'Ấ', 'Ầ', 'Ẩ', 'Ẫ', 'Ậ'],
    },
    VowelRow {
        lower: ['e', 'é', 'è', 'ẻ', 'ẽ', 'ẹ'],
        upper: ['E', 'É', 'È', 'Ẻ', 'Ẽ', 'Ẹ'],
    },
    VowelRow {
        lower: ['ê', 'ế', 'ề', 'ể', 'ễ', 'ệ'],
        upper: ['Ê', 'Ế', 'Ề', 'Ể', 'Ễ', 'Ệ'],
    },
    VowelRow {
        lower: ['i', 'í', 'ì', 'ỉ', 'ĩ', 'ị'],
        upper: ['I', 'Í', 'Ì', 'Ỉ', 'Ĩ', 'Ị'],
    },
    VowelRow {
        lower: ['o', 'ó', 'ò', 'ỏ', 'õ', 'ọ'],
        upper: ['O', 'Ó', 'Ò', 'Ỏ', 'Õ', 'Ọ'],
    },
    VowelRow {
        lower: ['ô', 'ố', 'ồ', 'ổ', 'ỗ', 'ộ'],
        upper: ['Ô', 'Ố', 'Ồ', 'Ổ', 'Ỗ', 'Ộ'],
    },
    VowelRow {
        lower: ['ơ', 'ớ', 'ờ', 'ở', 'ỡ', 'ợ'],
        upper: ['Ơ', 'Ớ', 'Ờ', 'Ở', 'Ỡ', 'Ợ'],
    },
    VowelRow {
        lower: ['u', 'ú', 'ù', 'ủ', 'ũ', 'ụ'],
        upper: ['U', 'Ú', 'Ù', 'Ủ', 'Ũ', 'Ụ'],
    },
    VowelRow {
        lower: ['ư', 'ứ', 'ừ', 'ử', 'ữ', 'ự'],
        upper: ['Ư', 'Ứ', 'Ừ', 'Ử', 'Ữ', 'Ự'],
    },
    VowelRow {
        lower: ['y', 'ý', 'ỳ', 'ỷ', 'ỹ', 'ỵ'],
        upper: ['Y', 'Ý', 'Ỳ', 'Ỷ', 'Ỹ', 'Ỵ'],
    },
];

pub const fn compose_vowel(
    base: BaseVowel,
    shape: VowelShape,
    tone: Tone,
    upper: bool,
) -> Option<char> {
    let row_idx = match (base, shape) {
        (BaseVowel::A, VowelShape::Plain) => 0,
        (BaseVowel::A, VowelShape::Breve) => 1,
        (BaseVowel::A, VowelShape::Circumflex) => 2,
        (BaseVowel::E, VowelShape::Plain) => 3,
        (BaseVowel::E, VowelShape::Circumflex) => 4,
        (BaseVowel::I, VowelShape::Plain) => 5,
        (BaseVowel::O, VowelShape::Plain) => 6,
        (BaseVowel::O, VowelShape::Circumflex) => 7,
        (BaseVowel::O, VowelShape::Horn) => 8,
        (BaseVowel::U, VowelShape::Plain) => 9,
        (BaseVowel::U, VowelShape::Horn) => 10,
        (BaseVowel::Y, VowelShape::Plain) => 11,
        _ => return None,
    };
    let row = &VOWEL_TABLE[row_idx];
    let col = tone.index();
    Some(if upper { row.upper[col] } else { row.lower[col] })
}

pub const fn decompose_vowel(ch: char) -> Option<(BaseVowel, VowelShape, Tone, bool)> {
    use BaseVowel::*;
    use Tone::*;
    use VowelShape::*;

    if ch.is_ascii() {
        return match ch {
            'a' => Some((A, Plain, None, false)),
            'A' => Some((A, Plain, None, true)),
            'e' => Some((E, Plain, None, false)),
            'E' => Some((E, Plain, None, true)),
            'i' => Some((I, Plain, None, false)),
            'I' => Some((I, Plain, None, true)),
            'o' => Some((O, Plain, None, false)),
            'O' => Some((O, Plain, None, true)),
            'u' => Some((U, Plain, None, false)),
            'U' => Some((U, Plain, None, true)),
            'y' => Some((Y, Plain, None, false)),
            'Y' => Some((Y, Plain, None, true)),
            _ => Option::None,
        };
    }

    match ch {
        'á' => Some((A, Plain, Sac, false)),
        'à' => Some((A, Plain, Huyen, false)),
        'ả' => Some((A, Plain, Hoi, false)),
        'ã' => Some((A, Plain, Nga, false)),
        'ạ' => Some((A, Plain, Nang, false)),
        'Á' => Some((A, Plain, Sac, true)),
        'À' => Some((A, Plain, Huyen, true)),
        'Ả' => Some((A, Plain, Hoi, true)),
        'Ã' => Some((A, Plain, Nga, true)),
        'Ạ' => Some((A, Plain, Nang, true)),

        'ă' => Some((A, Breve, None, false)),
        'ắ' => Some((A, Breve, Sac, false)),
        'ằ' => Some((A, Breve, Huyen, false)),
        'ẳ' => Some((A, Breve, Hoi, false)),
        'ẵ' => Some((A, Breve, Nga, false)),
        'ặ' => Some((A, Breve, Nang, false)),
        'Ă' => Some((A, Breve, None, true)),
        'Ắ' => Some((A, Breve, Sac, true)),
        'Ằ' => Some((A, Breve, Huyen, true)),
        'Ẳ' => Some((A, Breve, Hoi, true)),
        'Ẵ' => Some((A, Breve, Nga, true)),
        'Ặ' => Some((A, Breve, Nang, true)),

        'â' => Some((A, Circumflex, None, false)),
        'ấ' => Some((A, Circumflex, Sac, false)),
        'ầ' => Some((A, Circumflex, Huyen, false)),
        'ẩ' => Some((A, Circumflex, Hoi, false)),
        'ẫ' => Some((A, Circumflex, Nga, false)),
        'ậ' => Some((A, Circumflex, Nang, false)),
        'Â' => Some((A, Circumflex, None, true)),
        'Ấ' => Some((A, Circumflex, Sac, true)),
        'Ầ' => Some((A, Circumflex, Huyen, true)),
        'Ẩ' => Some((A, Circumflex, Hoi, true)),
        'Ẫ' => Some((A, Circumflex, Nga, true)),
        'Ậ' => Some((A, Circumflex, Nang, true)),

        'é' => Some((E, Plain, Sac, false)),
        'è' => Some((E, Plain, Huyen, false)),
        'ẻ' => Some((E, Plain, Hoi, false)),
        'ẽ' => Some((E, Plain, Nga, false)),
        'ẹ' => Some((E, Plain, Nang, false)),
        'É' => Some((E, Plain, Sac, true)),
        'È' => Some((E, Plain, Huyen, true)),
        'Ẻ' => Some((E, Plain, Hoi, true)),
        'Ẽ' => Some((E, Plain, Nga, true)),
        'Ẹ' => Some((E, Plain, Nang, true)),

        'ê' => Some((E, Circumflex, None, false)),
        'ế' => Some((E, Circumflex, Sac, false)),
        'ề' => Some((E, Circumflex, Huyen, false)),
        'ể' => Some((E, Circumflex, Hoi, false)),
        'ễ' => Some((E, Circumflex, Nga, false)),
        'ệ' => Some((E, Circumflex, Nang, false)),
        'Ê' => Some((E, Circumflex, None, true)),
        'Ế' => Some((E, Circumflex, Sac, true)),
        'Ề' => Some((E, Circumflex, Huyen, true)),
        'Ể' => Some((E, Circumflex, Hoi, true)),
        'Ễ' => Some((E, Circumflex, Nga, true)),
        'Ệ' => Some((E, Circumflex, Nang, true)),

        'í' => Some((I, Plain, Sac, false)),
        'ì' => Some((I, Plain, Huyen, false)),
        'ỉ' => Some((I, Plain, Hoi, false)),
        'ĩ' => Some((I, Plain, Nga, false)),
        'ị' => Some((I, Plain, Nang, false)),
        'Í' => Some((I, Plain, Sac, true)),
        'Ì' => Some((I, Plain, Huyen, true)),
        'Ỉ' => Some((I, Plain, Hoi, true)),
        'Ĩ' => Some((I, Plain, Nga, true)),
        'Ị' => Some((I, Plain, Nang, true)),

        'ó' => Some((O, Plain, Sac, false)),
        'ò' => Some((O, Plain, Huyen, false)),
        'ỏ' => Some((O, Plain, Hoi, false)),
        'õ' => Some((O, Plain, Nga, false)),
        'ọ' => Some((O, Plain, Nang, false)),
        'Ó' => Some((O, Plain, Sac, true)),
        'Ò' => Some((O, Plain, Huyen, true)),
        'Ỏ' => Some((O, Plain, Hoi, true)),
        'Õ' => Some((O, Plain, Nga, true)),
        'Ọ' => Some((O, Plain, Nang, true)),

        'ô' => Some((O, Circumflex, None, false)),
        'ố' => Some((O, Circumflex, Sac, false)),
        'ồ' => Some((O, Circumflex, Huyen, false)),
        'ổ' => Some((O, Circumflex, Hoi, false)),
        'ỗ' => Some((O, Circumflex, Nga, false)),
        'ộ' => Some((O, Circumflex, Nang, false)),
        'Ô' => Some((O, Circumflex, None, true)),
        'Ố' => Some((O, Circumflex, Sac, true)),
        'Ồ' => Some((O, Circumflex, Huyen, true)),
        'Ổ' => Some((O, Circumflex, Hoi, true)),
        'Ỗ' => Some((O, Circumflex, Nga, true)),
        'Ộ' => Some((O, Circumflex, Nang, true)),

        'ơ' => Some((O, Horn, None, false)),
        'ớ' => Some((O, Horn, Sac, false)),
        'ờ' => Some((O, Horn, Huyen, false)),
        'ở' => Some((O, Horn, Hoi, false)),
        'ỡ' => Some((O, Horn, Nga, false)),
        'ợ' => Some((O, Horn, Nang, false)),
        'Ơ' => Some((O, Horn, None, true)),
        'Ớ' => Some((O, Horn, Sac, true)),
        'Ờ' => Some((O, Horn, Huyen, true)),
        'Ở' => Some((O, Horn, Hoi, true)),
        'Ỡ' => Some((O, Horn, Nga, true)),
        'Ợ' => Some((O, Horn, Nang, true)),

        'ú' => Some((U, Plain, Sac, false)),
        'ù' => Some((U, Plain, Huyen, false)),
        'ủ' => Some((U, Plain, Hoi, false)),
        'ũ' => Some((U, Plain, Nga, false)),
        'ụ' => Some((U, Plain, Nang, false)),
        'Ú' => Some((U, Plain, Sac, true)),
        'Ù' => Some((U, Plain, Huyen, true)),
        'Ủ' => Some((U, Plain, Hoi, true)),
        'Ũ' => Some((U, Plain, Nga, true)),
        'Ụ' => Some((U, Plain, Nang, true)),

        'ư' => Some((U, Horn, None, false)),
        'ứ' => Some((U, Horn, Sac, false)),
        'ừ' => Some((U, Horn, Huyen, false)),
        'ử' => Some((U, Horn, Hoi, false)),
        'ữ' => Some((U, Horn, Nga, false)),
        'ự' => Some((U, Horn, Nang, false)),
        'Ư' => Some((U, Horn, None, true)),
        'Ứ' => Some((U, Horn, Sac, true)),
        'Ừ' => Some((U, Horn, Huyen, true)),
        'Ử' => Some((U, Horn, Hoi, true)),
        'Ữ' => Some((U, Horn, Nga, true)),
        'Ự' => Some((U, Horn, Nang, true)),

        'ý' => Some((Y, Plain, Sac, false)),
        'ỳ' => Some((Y, Plain, Huyen, false)),
        'ỷ' => Some((Y, Plain, Hoi, false)),
        'ỹ' => Some((Y, Plain, Nga, false)),
        'ỵ' => Some((Y, Plain, Nang, false)),
        'Ý' => Some((Y, Plain, Sac, true)),
        'Ỳ' => Some((Y, Plain, Huyen, true)),
        'Ỷ' => Some((Y, Plain, Hoi, true)),
        'Ỹ' => Some((Y, Plain, Nga, true)),
        'Ỵ' => Some((Y, Plain, Nang, true)),

        _ => Option::None,
    }
}

pub const fn telex_tone_key(lower: char) -> Option<Tone> {
    match lower {
        's' => Some(Tone::Sac),
        'f' => Some(Tone::Huyen),
        'r' => Some(Tone::Hoi),
        'x' => Some(Tone::Nga),
        'j' => Some(Tone::Nang),
        'z' => Some(Tone::None),
        _ => None,
    }
}

pub fn is_qu_onset(letters: &[Letter]) -> bool {
    matches!(
        letters,
        [
            Letter {
                kind: LetterKind::Consonant('q'),
                ..
            },
            Letter {
                kind: LetterKind::Vowel {
                    base: BaseVowel::U,
                    shape: VowelShape::Plain,
                    ..
                },
                ..
            },
            ..
        ]
    )
}

pub fn is_gi_onset(letters: &[Letter]) -> bool {
    matches!(
        letters,
        [
            Letter {
                kind: LetterKind::Consonant('g'),
                ..
            },
            Letter {
                kind: LetterKind::Vowel {
                    base: BaseVowel::I,
                    shape: VowelShape::Plain,
                    ..
                },
                ..
            },
            ..
        ]
    )
}

pub fn find_tone_target(letters: &[Letter]) -> Option<usize> {
    let mut vowels = [0usize; 8];
    let mut count = 0usize;
    let skip_second = is_qu_onset(letters) || is_gi_onset(letters);

    for (idx, letter) in letters.iter().enumerate() {
        if matches!(letter.kind, LetterKind::Vowel { .. }) && count < vowels.len() {
            vowels[count] = idx;
            count += 1;
        }
    }

    if count == 0 {
        return None;
    }

    let start = if skip_second && count >= 2 && vowels[0] == 1 {
        1
    } else {
        0
    };
    let slice = &vowels[start..count];

    if slice.len() == 1 {
        return Some(slice[0]);
    }

    let mut shaped = [0usize; 4];
    let mut shaped_count = 0usize;
    for &idx in slice {
        if let LetterKind::Vowel { shape, .. } = letters[idx].kind
            && shape != VowelShape::Plain
            && shaped_count < shaped.len()
        {
            shaped[shaped_count] = idx;
            shaped_count += 1;
        }
    }

    if shaped_count >= 2 {
        return Some(shaped[1]);
    }
    if shaped_count == 1 {
        return Some(shaped[0]);
    }

    let has_coda = slice[slice.len() - 1] + 1 < letters.len();
    if slice.len() == 2 {
        if has_coda {
            return Some(slice[1]);
        }
        let pair = (letters[slice[0]].base_ascii(), letters[slice[1]].base_ascii());
        if matches!(
            pair,
            ('o', 'a')
                | ('o', 'e')
                | ('u', 'y')
                | ('i', 'e')
                | ('y', 'e')
                | ('u', 'e')
                | ('u', 'o')
        ) {
            return Some(slice[1]);
        }
        return Some(slice[0]);
    }

    Some(slice[1])
}
