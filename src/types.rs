use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindowId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InputMode {
    #[default]
    English,
    Vietnamese,
}

impl InputMode {
    pub const fn toggle(self) -> Self {
        match self {
            Self::English => Self::Vietnamese,
            Self::Vietnamese => Self::English,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AppProfile {
    AutoEn,
    #[default]
    StandardVi,
    BrowserSafe,
}

impl AppProfile {
    pub const fn default_mode(self) -> InputMode {
        match self {
            Self::AutoEn => InputMode::English,
            Self::StandardVi | Self::BrowserSafe => InputMode::Vietnamese,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModifierMask(pub u8);

impl ModifierMask {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1 << 0);
    pub const CTRL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    pub const fn count(self) -> u32 {
        self.0.count_ones()
    }

    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub const fn has_non_shift(self) -> bool {
        (self.0 & !Self::SHIFT.0) != 0
    }

    pub const fn xkb_mods_depressed(self) -> u32 {
        let mut mods = 0u32;
        if self.contains(Self::SHIFT) {
            mods |= 1 << 0;
        }
        if self.contains(Self::CTRL) {
            mods |= 1 << 2;
        }
        if self.contains(Self::ALT) {
            mods |= 1 << 3;
        }
        if self.contains(Self::SUPER) {
            mods |= 1 << 6;
        }
        mods
    }
}
