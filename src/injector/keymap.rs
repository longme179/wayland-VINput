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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeySpec {
    pub evdev_code: u16,
    pub needs_shift: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViKeyEntry {
    pub evdev_code: u16,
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

const fn vi(evdev_code: u16, lower: char, upper: char) -> ViKeyEntry {
    ViKeyEntry {
        evdev_code,
        lower,
        upper,
    }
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

const fn key_spec(evdev_code: u16, needs_shift: bool) -> KeySpec {
    KeySpec {
        evdev_code,
        needs_shift,
    }
}

pub const SPECIAL_KEYS: [SpecialKeyEntry; 12] = [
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

pub const VI_ENTRIES: [ViKeyEntry; 67] = [
    vi(130, 'à', 'À'),
    vi(131, 'á', 'Á'),
    vi(132, 'ả', 'Ả'),
    vi(133, 'ã', 'Ã'),
    vi(134, 'ạ', 'Ạ'),
    vi(135, 'ă', 'Ă'),
    vi(136, 'ằ', 'Ằ'),
    vi(137, 'ắ', 'Ắ'),
    vi(138, 'ẳ', 'Ẳ'),
    vi(139, 'ẵ', 'Ẵ'),
    vi(140, 'ặ', 'Ặ'),
    vi(141, 'â', 'Â'),
    vi(142, 'ầ', 'Ầ'),
    vi(143, 'ấ', 'Ấ'),
    vi(144, 'ẩ', 'Ẩ'),
    vi(145, 'ẫ', 'Ẫ'),
    vi(146, 'ậ', 'Ậ'),
    vi(147, 'è', 'È'),
    vi(148, 'é', 'É'),
    vi(149, 'ẻ', 'Ẻ'),
    vi(150, 'ẽ', 'Ẽ'),
    vi(151, 'ẹ', 'Ẹ'),
    vi(152, 'ê', 'Ê'),
    vi(153, 'ề', 'Ề'),
    vi(154, 'ế', 'Ế'),
    vi(155, 'ể', 'Ể'),
    vi(156, 'ễ', 'Ễ'),
    vi(157, 'ệ', 'Ệ'),
    vi(158, 'ì', 'Ì'),
    vi(159, 'í', 'Í'),
    vi(160, 'ỉ', 'Ỉ'),
    vi(161, 'ĩ', 'Ĩ'),
    vi(162, 'ị', 'Ị'),
    vi(163, 'ò', 'Ò'),
    vi(164, 'ó', 'Ó'),
    vi(165, 'ỏ', 'Ỏ'),
    vi(166, 'õ', 'Õ'),
    vi(167, 'ọ', 'Ọ'),
    vi(168, 'ô', 'Ô'),
    vi(169, 'ồ', 'Ồ'),
    vi(170, 'ố', 'Ố'),
    vi(171, 'ổ', 'Ổ'),
    vi(172, 'ỗ', 'Ỗ'),
    vi(173, 'ộ', 'Ộ'),
    vi(174, 'ơ', 'Ơ'),
    vi(175, 'ờ', 'Ờ'),
    vi(176, 'ớ', 'Ớ'),
    vi(177, 'ở', 'Ở'),
    vi(178, 'ỡ', 'Ỡ'),
    vi(179, 'ợ', 'Ợ'),
    vi(180, 'ù', 'Ù'),
    vi(181, 'ú', 'Ú'),
    vi(182, 'ủ', 'Ủ'),
    vi(183, 'ũ', 'Ũ'),
    vi(184, 'ụ', 'Ụ'),
    vi(185, 'ư', 'Ư'),
    vi(186, 'ừ', 'Ừ'),
    vi(187, 'ứ', 'Ứ'),
    vi(188, 'ử', 'Ử'),
    vi(189, 'ữ', 'Ữ'),
    vi(190, 'ự', 'Ự'),
    vi(191, 'ỳ', 'Ỳ'),
    vi(192, 'ý', 'Ý'),
    vi(193, 'ỷ', 'Ỷ'),
    vi(194, 'ỹ', 'Ỹ'),
    vi(195, 'ỵ', 'Ỵ'),
    vi(196, 'đ', 'Đ'),
];

pub fn lookup_char(ch: char) -> Option<KeySpec> {
    match ch {
        ' ' => return Some(key_spec(EVDEV_SPACE, false)),
        '\t' => return Some(key_spec(EVDEV_TAB, false)),
        '\n' => return Some(key_spec(EVDEV_ENTER, false)),
        _ => {}
    }

    if ch.is_ascii() {
        for entry in &ASCII_KEYS {
            if entry.lower == ch {
                return Some(key_spec(entry.evdev_code, false));
            }
            if entry.upper == ch {
                return Some(key_spec(entry.evdev_code, true));
            }
        }
        return None;
    }

    for entry in &VI_ENTRIES {
        if entry.lower == ch {
            return Some(key_spec(entry.evdev_code, false));
        }
        if entry.upper == ch {
            return Some(key_spec(entry.evdev_code, true));
        }
    }

    None
}

pub fn build_xkb_keymap() -> String {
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
    for (idx, entry) in VI_ENTRIES.iter().enumerate() {
        let _ = writeln!(
            out,
            "    <V{idx:02}> = {};",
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
    for entry in &SPECIAL_KEYS {
        let _ = writeln!(
            out,
            "    key <{}> {{ symbols[Group1] = [ {} ] }};",
            entry.xkb_name, entry.sym
        );
    }
    for entry in &ASCII_KEYS {
        let _ = writeln!(
            out,
            "    key <{}> {{ symbols[Group1] = [ {}, {} ] }};",
            entry.xkb_name, entry.lower_sym, entry.upper_sym
        );
    }
    for (idx, entry) in VI_ENTRIES.iter().enumerate() {
        let _ = writeln!(
            out,
            "    key <V{idx:02}> {{ symbols[Group1] = [ U{:04X}, U{:04X} ] }};",
            entry.lower as u32, entry.upper as u32
        );
    }
    out.push_str("    modifier_map Shift { <LFSH> };\n");
    out.push_str("    modifier_map Lock { <CAPS> };\n");
    out.push_str("    modifier_map Control { <LCTL> };\n");
    out.push_str("    modifier_map Mod1 { <LALT> };\n");
    out.push_str("    modifier_map Mod4 { <LWIN> };\n");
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
