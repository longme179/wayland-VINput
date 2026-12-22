use std::fmt::Write as FmtWrite;
use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;

use rustix::fs::{MemfdFlags, memfd_create};

pub const XKB_KEYCODE_OFFSET: u16 = 8;

pub const EVDEV_ESC: u16 = 1;
pub const EVDEV_BACKSPACE: u16 = 14;
pub const EVDEV_TAB: u16 = 15;
pub const EVDEV_ENTER: u16 = 28;
pub const EVDEV_LEFTCTRL: u16 = 29;
pub const EVDEV_LEFTSHIFT: u16 = 42;
pub const EVDEV_LEFTALT: u16 = 56;
pub const EVDEV_SPACE: u16 = 57;
pub const EVDEV_CAPSLOCK: u16 = 58;
pub const EVDEV_LEFT: u16 = 105;
pub const EVDEV_RIGHT: u16 = 106;
pub const EVDEV_LEFTMETA: u16 = 125;
pub const EVDEV_RIGHTALT: u16 = 100;
pub const EVDEV_LVL5: u16 = 84;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelShift {
    Base,
    Level3,
    Level5,
}

impl LevelShift {
    pub const fn xkb_mod_mask(self) -> u32 {
        match self {
            Self::Base => 0,
            Self::Level3 => 1 << 7,
            Self::Level5 => 1 << 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeySpec {
    pub evdev_code: u16,
    pub needs_shift: bool,
    pub level_shift: LevelShift,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViKeyEntry {
    pub evdev_code: u16,
    pub level_shift: LevelShift,
    pub lower: char,
    pub upper: char,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AsciiKeyEntry {
    pub evdev_code: u16,
    pub xkb_name: &'static str,
    pub lower: char,
    pub upper: char,
    pub lower_sym: &'static str,
    pub upper_sym: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpecialKeyEntry {
    pub evdev_code: u16,
    pub xkb_name: &'static str,
    pub sym: &'static str,
}

const fn ascii(
    evdev_code: u16,
    xkb_name: &'static str,
    lower: char,
    upper: char,
    lower_sym: &'static str,
    upper_sym: &'static str,
) -> AsciiKeyEntry {
    AsciiKeyEntry {
        evdev_code,
        xkb_name,
        lower,
        upper,
        lower_sym,
        upper_sym,
    }
}

const fn special(evdev_code: u16, xkb_name: &'static str, sym: &'static str) -> SpecialKeyEntry {
    SpecialKeyEntry {
        evdev_code,
        xkb_name,
        sym,
    }
}

const fn key_spec(evdev_code: u16, needs_shift: bool, level_shift: LevelShift) -> KeySpec {
    KeySpec {
        evdev_code,
        needs_shift,
        level_shift,
    }
}

pub const SPECIAL_KEYS: [SpecialKeyEntry; 14] = [
    special(EVDEV_ESC, "ESC", "Escape"),
    special(EVDEV_BACKSPACE, "BKSP", "BackSpace"),
    special(EVDEV_TAB, "TAB", "Tab"),
    special(EVDEV_ENTER, "RTRN", "Return"),
    special(EVDEV_LEFTCTRL, "LCTL", "Control_L"),
    special(EVDEV_LEFTSHIFT, "LFSH", "Shift_L"),
    special(EVDEV_LEFTALT, "LALT", "Alt_L"),
    special(EVDEV_SPACE, "SPCE", "space"),
    special(EVDEV_CAPSLOCK, "CAPS", "Caps_Lock"),
    special(EVDEV_LEFT, "LEFT", "Left"),
    special(EVDEV_RIGHT, "RGHT", "Right"),
    special(EVDEV_LEFTMETA, "LWIN", "Super_L"),
    special(EVDEV_RIGHTALT, "LVL3", "ISO_Level3_Shift"),
    special(EVDEV_LVL5, "LVL5", "ISO_Level5_Shift"),
];

pub const ASCII_KEYS: [AsciiKeyEntry; 47] = [
    ascii(41, "TLDE", '`', '~', "grave", "asciitilde"),
    ascii(2, "AE01", '1', '!', "1", "exclam"),
    ascii(3, "AE02", '2', '@', "2", "at"),
    ascii(4, "AE03", '3', '#', "3", "numbersign"),
    ascii(5, "AE04", '4', '$', "4", "dollar"),
    ascii(6, "AE05", '5', '%', "5", "percent"),
    ascii(7, "AE06", '6', '^', "6", "asciicircum"),
    ascii(8, "AE07", '7', '&', "7", "ampersand"),
    ascii(9, "AE08", '8', '*', "8", "asterisk"),
    ascii(10, "AE09", '9', '(', "9", "parenleft"),
    ascii(11, "AE10", '0', ')', "0", "parenright"),
    ascii(12, "AE11", '-', '_', "minus", "underscore"),
    ascii(13, "AE12", '=', '+', "equal", "plus"),
    ascii(16, "AD01", 'q', 'Q', "q", "Q"),
    ascii(17, "AD02", 'w', 'W', "w", "W"),
    ascii(18, "AD03", 'e', 'E', "e", "E"),
    ascii(19, "AD04", 'r', 'R', "r", "R"),
    ascii(20, "AD05", 't', 'T', "t", "T"),
    ascii(21, "AD06", 'y', 'Y', "y", "Y"),
    ascii(22, "AD07", 'u', 'U', "u", "U"),
    ascii(23, "AD08", 'i', 'I', "i", "I"),
    ascii(24, "AD09", 'o', 'O', "o", "O"),
    ascii(25, "AD10", 'p', 'P', "p", "P"),
    ascii(26, "AD11", '[', '{', "bracketleft", "braceleft"),
    ascii(27, "AD12", ']', '}', "bracketright", "braceright"),
    ascii(43, "BKSL", '\\', '|', "backslash", "bar"),
    ascii(30, "AC01", 'a', 'A', "a", "A"),
    ascii(31, "AC02", 's', 'S', "s", "S"),
    ascii(32, "AC03", 'd', 'D', "d", "D"),
    ascii(33, "AC04", 'f', 'F', "f", "F"),
    ascii(34, "AC05", 'g', 'G', "g", "G"),
    ascii(35, "AC06", 'h', 'H', "h", "H"),
    ascii(36, "AC07", 'j', 'J', "j", "J"),
    ascii(37, "AC08", 'k', 'K', "k", "K"),
    ascii(38, "AC09", 'l', 'L', "l", "L"),
    ascii(39, "AC10", ';', ':', "semicolon", "colon"),
    ascii(40, "AC11", '\'', '"', "apostrophe", "quotedbl"),
    ascii(44, "AB01", 'z', 'Z', "z", "Z"),
    ascii(45, "AB02", 'x', 'X', "x", "X"),
    ascii(46, "AB03", 'c', 'C', "c", "C"),
    ascii(47, "AB04", 'v', 'V', "v", "V"),
    ascii(48, "AB05", 'b', 'B', "b", "B"),
    ascii(49, "AB06", 'n', 'N', "n", "N"),
    ascii(50, "AB07", 'm', 'M', "m", "M"),
    ascii(51, "AB08", ',', '<', "comma", "less"),
    ascii(52, "AB09", '.', '>', "period", "greater"),
    ascii(53, "AB10", '/', '?', "slash", "question"),
];

const VI_PAIRS: [(char, char); 67] = [
    ('à', 'À'),
    ('á', 'Á'),
    ('ả', 'Ả'),
    ('ã', 'Ã'),
    ('ạ', 'Ạ'),
    ('ă', 'Ă'),
    ('ằ', 'Ằ'),
    ('ắ', 'Ắ'),
    ('ẳ', 'Ẳ'),
    ('ẵ', 'Ẵ'),
    ('ặ', 'Ặ'),
    ('â', 'Â'),
    ('ầ', 'Ầ'),
    ('ấ', 'Ấ'),
    ('ẩ', 'Ẩ'),
    ('ẫ', 'Ẫ'),
    ('ậ', 'Ậ'),
    ('è', 'È'),
    ('é', 'É'),
    ('ẻ', 'Ẻ'),
    ('ẽ', 'Ẽ'),
    ('ẹ', 'Ẹ'),
    ('ê', 'Ê'),
    ('ề', 'Ề'),
    ('ế', 'Ế'),
    ('ể', 'Ể'),
    ('ễ', 'Ễ'),
    ('ệ', 'Ệ'),
    ('ì', 'Ì'),
    ('í', 'Í'),
    ('ỉ', 'Ỉ'),
    ('ĩ', 'Ĩ'),
    ('ị', 'Ị'),
    ('ò', 'Ò'),
    ('ó', 'Ó'),
    ('ỏ', 'Ỏ'),
    ('õ', 'Õ'),
    ('ọ', 'Ọ'),
    ('ô', 'Ô'),
    ('ồ', 'Ồ'),
    ('ố', 'Ố'),
    ('ổ', 'Ổ'),
    ('ỗ', 'Ỗ'),
    ('ộ', 'Ộ'),
    ('ơ', 'Ơ'),
    ('ờ', 'Ờ'),
    ('ớ', 'Ớ'),
    ('ở', 'Ở'),
    ('ỡ', 'Ỡ'),
    ('ợ', 'Ợ'),
    ('ù', 'Ù'),
    ('ú', 'Ú'),
    ('ủ', 'Ủ'),
    ('ũ', 'Ũ'),
    ('ụ', 'Ụ'),
    ('ư', 'Ư'),
    ('ừ', 'Ừ'),
    ('ứ', 'Ứ'),
    ('ử', 'Ử'),
    ('ữ', 'Ữ'),
    ('ự', 'Ự'),
    ('ỳ', 'Ỳ'),
    ('ý', 'Ý'),
    ('ỷ', 'Ỷ'),
    ('ỹ', 'Ỹ'),
    ('ỵ', 'Ỵ'),
    ('đ', 'Đ'),
];

const fn build_vi_entries() -> [ViKeyEntry; 67] {
    let mut entries = [ViKeyEntry {
        evdev_code: 0,
        level_shift: LevelShift::Base,
        lower: '\0',
        upper: '\0',
    }; 67];
    let mut i = 0;
    while i < 67 {
        let slot = i % ASCII_KEYS.len();
        let level_shift = if i < ASCII_KEYS.len() {
            LevelShift::Level3
        } else {
            LevelShift::Level5
        };
        let (lower, upper) = VI_PAIRS[i];
        entries[i] = ViKeyEntry {
            evdev_code: ASCII_KEYS[slot].evdev_code,
            level_shift,
            lower,
            upper,
        };
        i += 1;
    }
    entries
}

pub const VI_ENTRIES: [ViKeyEntry; 67] = build_vi_entries();

pub fn lookup_char(ch: char) -> Option<KeySpec> {
    match ch {
        ' ' => return Some(key_spec(EVDEV_SPACE, false, LevelShift::Base)),
        '\t' => return Some(key_spec(EVDEV_TAB, false, LevelShift::Base)),
        '\n' => return Some(key_spec(EVDEV_ENTER, false, LevelShift::Base)),
        _ => {}
    }

    if ch.is_ascii() {
        for entry in &ASCII_KEYS {
            if entry.lower == ch {
                return Some(key_spec(entry.evdev_code, false, LevelShift::Base));
            }
            if entry.upper == ch {
                return Some(key_spec(entry.evdev_code, true, LevelShift::Base));
            }
        }
        return None;
    }

    for entry in &VI_ENTRIES {
        if entry.lower == ch {
            return Some(key_spec(entry.evdev_code, false, entry.level_shift));
        }
        if entry.upper == ch {
            return Some(key_spec(entry.evdev_code, true, entry.level_shift));
        }
    }

    None
}

pub fn build_xkb_keymap() -> String {
    build_xkb_keymap_with_group_name("US-Vietnamese")
}

pub fn build_xkb_keymap_with_group_name(group_name: &str) -> String {
    let mut out = String::with_capacity(8192);
    out.push_str("xkb_keymap {\n");

    out.push_str("xkb_keycodes \"(unnamed)\" {\n");
    out.push_str("    minimum = 8;\n");
    out.push_str("    maximum = 255;\n");

    for entry in &SPECIAL_KEYS {
        let _ = writeln!(
            out,
            "    <{}> = {};",
            entry.xkb_name,
            entry.evdev_code + XKB_KEYCODE_OFFSET
        );
    }
    for entry in &ASCII_KEYS {
        let _ = writeln!(
            out,
            "    <{}> = {};",
            entry.xkb_name,
            entry.evdev_code + XKB_KEYCODE_OFFSET
        );
    }
    out.push_str("};\n");

    out.push_str("xkb_types \"(unnamed)\" {\n");
    out.push_str("    include \"complete\"\n");
    out.push_str("};\n");

    out.push_str("xkb_compatibility \"(unnamed)\" {\n");
    out.push_str("    include \"complete\"\n");
    out.push_str("};\n");

    out.push_str("xkb_symbols \"(unnamed)\" {\n");
    let _ = writeln!(out, "    name[Group1]=\"{group_name}\";");
    for entry in &SPECIAL_KEYS {
        let _ = writeln!(
            out,
            "    key <{}> {{ symbols[Group1] = [ {} ] }};",
            entry.xkb_name, entry.sym
        );
    }
    for (slot, entry) in ASCII_KEYS.iter().enumerate() {
        let l3 = VI_ENTRIES[slot];
        let l5 = VI_ENTRIES.get(slot + ASCII_KEYS.len());
        match l5 {
            Some(l5) => {
                let _ = writeln!(
                    out,
                    "    key <{}> {{ type[Group1] = \"EIGHT_LEVEL\", symbols[Group1] = [ {}, {}, U{:04X}, U{:04X}, U{:04X}, U{:04X}, NoSymbol, NoSymbol ] }};",
                    entry.xkb_name,
                    entry.lower_sym,
                    entry.upper_sym,
                    l3.lower as u32,
                    l3.upper as u32,
                    l5.lower as u32,
                    l5.upper as u32,
                );
            }
            None => {
                let _ = writeln!(
                    out,
                    "    key <{}> {{ type[Group1] = \"FOUR_LEVEL\", symbols[Group1] = [ {}, {}, U{:04X}, U{:04X} ] }};",
                    entry.xkb_name,
                    entry.lower_sym,
                    entry.upper_sym,
                    l3.lower as u32,
                    l3.upper as u32,
                );
            }
        }
    }
    out.push_str("    modifier_map Shift { <LFSH> };\n");
    out.push_str("    modifier_map Lock { <CAPS> };\n");
    out.push_str("    modifier_map Control { <LCTL> };\n");
    out.push_str("    modifier_map Mod1 { <LALT> };\n");
    out.push_str("    modifier_map Mod3 { <LVL5> };\n");
    out.push_str("    modifier_map Mod4 { <LWIN> };\n");
    out.push_str("    modifier_map Mod5 { <LVL3> };\n");
    out.push_str("};\n");

    out.push_str("};\n");
    out
}

pub fn write_keymap_memfd(keymap: &str) -> io::Result<(OwnedFd, u32)> {
    let total_len = keymap
        .len()
        .checked_add(1)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "keymap exceeds u32 length"))?;

    let fd =
        memfd_create("wayland-im-vtech-keymap", MemfdFlags::CLOEXEC).map_err(io::Error::from)?;
    let mut file = File::from(fd);
    file.write_all(keymap.as_bytes())?;
    file.write_all(&[0])?;
    file.seek(SeekFrom::Start(0))?;
    Ok((OwnedFd::from(file), total_len))
}
