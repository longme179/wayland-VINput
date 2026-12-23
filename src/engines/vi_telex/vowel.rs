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

    const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Sac,
            2 => Self::Huyen,
            3 => Self::Hoi,
            4 => Self::Nga,
            5 => Self::Nang,
            _ => Self::None,
        }
    }

    pub const fn is_allowed_on_stop_coda(self) -> bool {
        !matches!(self, Self::Huyen | Self::Hoi | Self::Nga)
    }
}

struct VowelRow {
    base: BaseVowel,
    shape: VowelShape,
    lower: [char; 6],
    upper: [char; 6],
}

const VOWEL_TABLE: [VowelRow; 12] = [
    VowelRow {
        base: BaseVowel::A,
        shape: VowelShape::Plain,
        lower: ['a', 'á', 'à', 'ả', 'ã', 'ạ'],
        upper: ['A', 'Á', 'À', 'Ả', 'Ã', 'Ạ'],
    },
    VowelRow {
        base: BaseVowel::A,
        shape: VowelShape::Breve,
        lower: ['ă', 'ắ', 'ằ', 'ẳ', 'ẵ', 'ặ'],
        upper: ['Ă', 'Ắ', 'Ằ', 'Ẳ', 'Ẵ', 'Ặ'],
    },
    VowelRow {
        base: BaseVowel::A,
        shape: VowelShape::Circumflex,
        lower: ['â', 'ấ', 'ầ', 'ẩ', 'ẫ', 'ậ'],
        upper: ['Â', 'Ấ', 'Ầ', 'Ẩ', 'Ẫ', 'Ậ'],
    },
    VowelRow {
        base: BaseVowel::E,
        shape: VowelShape::Plain,
        lower: ['e', 'é', 'è', 'ẻ', 'ẽ', 'ẹ'],
        upper: ['E', 'É', 'È', 'Ẻ', 'Ẽ', 'Ẹ'],
    },
    VowelRow {
        base: BaseVowel::E,
        shape: VowelShape::Circumflex,
        lower: ['ê', 'ế', 'ề', 'ể', 'ễ', 'ệ'],
        upper: ['Ê', 'Ế', 'Ề', 'Ể', 'Ễ', 'Ệ'],
    },
    VowelRow {
        base: BaseVowel::I,
        shape: VowelShape::Plain,
        lower: ['i', 'í', 'ì', 'ỉ', 'ĩ', 'ị'],
        upper: ['I', 'Í', 'Ì', 'Ỉ', 'Ĩ', 'Ị'],
    },
    VowelRow {
        base: BaseVowel::O,
        shape: VowelShape::Plain,
        lower: ['o', 'ó', 'ò', 'ỏ', 'õ', 'ọ'],
        upper: ['O', 'Ó', 'Ò', 'Ỏ', 'Õ', 'Ọ'],
    },
    VowelRow {
        base: BaseVowel::O,
        shape: VowelShape::Circumflex,
        lower: ['ô', 'ố', 'ồ', 'ổ', 'ỗ', 'ộ'],
        upper: ['Ô', 'Ố', 'Ồ', 'Ổ', 'Ỗ', 'Ộ'],
    },
    VowelRow {
        base: BaseVowel::O,
        shape: VowelShape::Horn,
        lower: ['ơ', 'ớ', 'ờ', 'ở', 'ỡ', 'ợ'],
        upper: ['Ơ', 'Ớ', 'Ờ', 'Ở', 'Ỡ', 'Ợ'],
    },
    VowelRow {
        base: BaseVowel::U,
        shape: VowelShape::Plain,
        lower: ['u', 'ú', 'ù', 'ủ', 'ũ', 'ụ'],
        upper: ['U', 'Ú', 'Ù', 'Ủ', 'Ũ', 'Ụ'],
    },
    VowelRow {
        base: BaseVowel::U,
        shape: VowelShape::Horn,
        lower: ['ư', 'ứ', 'ừ', 'ử', 'ữ', 'ự'],
        upper: ['Ư', 'Ứ', 'Ừ', 'Ử', 'Ữ', 'Ự'],
    },
    VowelRow {
        base: BaseVowel::Y,
        shape: VowelShape::Plain,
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

pub fn decompose_vowel(ch: char) -> Option<(BaseVowel, VowelShape, Tone, bool)> {
    for row in &VOWEL_TABLE {
        for col in 0..6 {
            if row.lower[col] == ch {
                return Some((row.base, row.shape, Tone::from_index(col), false));
            }
            if row.upper[col] == ch {
                return Some((row.base, row.shape, Tone::from_index(col), true));
            }
        }
    }
    None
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
