use std::fmt::Write as FmtWrite;
use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;

use rustix::fs::{MemfdFlags, memfd_create};

use super::keymap_table::{ASCII_KEYS, SPECIAL_KEYS, VI_ENTRIES, XKB_KEYCODE_OFFSET};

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
