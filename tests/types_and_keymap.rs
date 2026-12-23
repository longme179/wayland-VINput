use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::process::Command;

use wayland_vinput::injector::keymap::{
    EVDEV_ENTER, EVDEV_SPACE, EVDEV_TAB, KeySpec, LevelShift, VI_ENTRIES, XKB_KEYCODE_OFFSET,
    build_xkb_keymap, lookup_char, write_keymap_memfd,
};
use wayland_vinput::types::{AppProfile, InputMode, ModifierMask, WindowId};

const EXPECTED_VI_LOWER: &str =
    "àáảãạăằắẳẵặâầấẩẫậèéẻẽẹêềếểễệìíỉĩịòóỏõọôồốổỗộơờớởỡợùúủũụưừứửữựỳýỷỹỵđ";
const EXPECTED_VI_UPPER: &str =
    "ÀÁẢÃẠĂẰẮẲẴẶÂẦẤẨẪẬÈÉẺẼẸÊỀẾỂỄỆÌÍỈĨỊÒÓỎÕỌÔỒỐỔỖỘƠỜỚỞỠỢÙÚỦŨỤƯỪỨỬỮỰỲÝỶỸỴĐ";

#[test]
fn domain_types_behave_as_defined() {
    let win_a = WindowId(1);
    let win_b = WindowId(2);
    assert_ne!(win_a, win_b);
    assert_eq!(win_a.0, 1);

    assert_eq!(InputMode::default(), InputMode::English);
    assert_eq!(InputMode::English.toggle(), InputMode::Vietnamese);
    assert_eq!(InputMode::Vietnamese.toggle(), InputMode::English);

    assert_eq!(AppProfile::AutoEn.default_mode(), InputMode::English);
    assert_eq!(AppProfile::StandardVi.default_mode(), InputMode::Vietnamese);
    assert_eq!(
        AppProfile::BrowserSafe.default_mode(),
        InputMode::Vietnamese
    );

    let mods = ModifierMask::NONE
        .with(ModifierMask::SHIFT)
        .with(ModifierMask::CTRL);
    assert!(!mods.is_empty());
    assert_eq!(mods.count(), 2);
    assert!(mods.contains(ModifierMask::SHIFT));
    assert!(mods.contains(ModifierMask::CTRL));
    assert!(!mods.contains(ModifierMask::ALT));
    assert!(mods.intersects(ModifierMask::CTRL.with(ModifierMask::ALT)));
    assert!(!mods.intersects(ModifierMask::ALT.with(ModifierMask::SUPER)));
    assert!(mods.has_non_shift());
    assert_eq!(mods.xkb_mods_depressed(), (1 << 0) | (1 << 2));

    let shift_only = mods.without(ModifierMask::CTRL);
    assert!(!shift_only.has_non_shift());
    assert_eq!(shift_only.bits(), ModifierMask::SHIFT.bits());
    assert_eq!(shift_only.xkb_mods_depressed(), 1 << 0);

    let all_mods = ModifierMask::SHIFT
        .with(ModifierMask::CTRL)
        .with(ModifierMask::ALT)
        .with(ModifierMask::SUPER);
    assert_eq!(
        all_mods.xkb_mods_depressed(),
        (1 << 0) | (1 << 2) | (1 << 3) | (1 << 6)
    );
}

#[test]
fn all_67_vietnamese_pairs_are_unique_in_range_and_resolvable() {
    assert_eq!(VI_ENTRIES.len(), 67);
    assert_eq!(EXPECTED_VI_LOWER.chars().count(), 67);
    assert_eq!(EXPECTED_VI_UPPER.chars().count(), 67);

    let mut seen_slots = HashSet::new();
    let mut seen_chars = HashSet::new();

    for entry in &VI_ENTRIES {
        assert!(
            entry.evdev_code <= 53,
            "evdev code {} is not a standard printable QWERTY key",
            entry.evdev_code
        );
        assert!(
            matches!(entry.level_shift, LevelShift::Level3 | LevelShift::Level5),
            "unexpected level shift {:?} for '{}'",
            entry.level_shift,
            entry.lower
        );
        let xkb_code = entry.evdev_code + XKB_KEYCODE_OFFSET;
        assert!(
            xkb_code <= 255,
            "XKB code {xkb_code} exceeds valid XWayland range"
        );
        assert!(seen_slots.insert((entry.evdev_code, entry.level_shift.xkb_mod_mask())));
        assert!(seen_chars.insert(entry.lower));
        assert!(seen_chars.insert(entry.upper));

        assert_eq!(entry.lower.to_uppercase().next(), Some(entry.upper));
        assert_eq!(entry.upper.to_lowercase().next(), Some(entry.lower));

        assert_eq!(
            lookup_char(entry.lower),
            Some(KeySpec {
                evdev_code: entry.evdev_code,
                needs_shift: false,
                level_shift: entry.level_shift,
            })
        );
        assert_eq!(
            lookup_char(entry.upper),
            Some(KeySpec {
                evdev_code: entry.evdev_code,
                needs_shift: true,
                level_shift: entry.level_shift,
            })
        );
    }

    for (lower, upper) in EXPECTED_VI_LOWER.chars().zip(EXPECTED_VI_UPPER.chars()) {
        let lower_spec = lookup_char(lower).expect("missing lowercase Vietnamese char");
        let upper_spec = lookup_char(upper).expect("missing uppercase Vietnamese char");
        assert!(!lower_spec.needs_shift);
        assert!(upper_spec.needs_shift);
        assert_eq!(lower_spec.evdev_code, upper_spec.evdev_code);
        assert_eq!(lower_spec.level_shift, upper_spec.level_shift);
    }
}

#[test]
fn all_printable_ascii_and_whitespace_resolve_correctly() {
    const SHIFTED_PUNCT: &str = "~!@#$%^&*()_+{}|:\"<>?";

    for byte in 0x20u8..=0x7Eu8 {
        let ch = char::from(byte);
        let spec = lookup_char(ch)
            .unwrap_or_else(|| panic!("printable ASCII 0x{byte:02X} ('{ch}') failed lookup"));
        assert!(
            spec.evdev_code <= 127,
            "ASCII char '{ch}' mapped to non-ASCII evdev code {}",
            spec.evdev_code
        );

        let expected_shift = ch.is_ascii_uppercase() || SHIFTED_PUNCT.contains(ch);
        assert_eq!(
            spec.needs_shift, expected_shift,
            "unexpected needs_shift for '{ch}'"
        );
    }

    assert_eq!(
        lookup_char(' '),
        Some(KeySpec {
            evdev_code: EVDEV_SPACE,
            needs_shift: false,
            level_shift: LevelShift::Base,
        })
    );
    assert_eq!(
        lookup_char('\t'),
        Some(KeySpec {
            evdev_code: EVDEV_TAB,
            needs_shift: false,
            level_shift: LevelShift::Base,
        })
    );
    assert_eq!(
        lookup_char('\n'),
        Some(KeySpec {
            evdev_code: EVDEV_ENTER,
            needs_shift: false,
            level_shift: LevelShift::Base,
        })
    );
    assert_eq!(lookup_char('\0'), None);
    assert_eq!(lookup_char('€'), None);
}

#[test]
fn xkb_keymap_and_memfd_match_contract() {
    let keymap = build_xkb_keymap();
    assert!(!keymap.is_empty());
    assert!(keymap.contains("minimum = 8;"));
    assert!(keymap.contains("maximum = 255;"));
    assert!(keymap.contains("modifier_map Shift { <LFSH> };"));

    assert!(keymap.contains("name[Group1]=\"US-Vietnamese\";"));
    assert!(keymap.contains("modifier_map Mod5 { <LVL3> };"));
    assert!(keymap.contains("modifier_map Mod3 { <LVL5> };"));

    let (fd, size) = write_keymap_memfd(&keymap).expect("memfd creation failed");
    assert_eq!(size as usize, keymap.len() + 1);

    let mut file = File::from(fd);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).expect("memfd read failed");

    let mut expected = keymap.into_bytes();
    expected.push(0);
    assert_eq!(bytes, expected);
}

#[test]
fn cli_dump_xkb_help_and_errors_work() {
    let bin = env!("CARGO_BIN_EXE_wayland-vinput");

    let dump = Command::new(bin)
        .arg("--dump-xkb")
        .output()
        .expect("failed to execute binary");
    assert!(dump.status.success());
    assert_eq!(
        String::from_utf8(dump.stdout).expect("dump-xkb output not UTF-8"),
        build_xkb_keymap()
    );

    let help = Command::new(bin)
        .arg("--help")
        .output()
        .expect("failed to execute binary");
    assert!(help.status.success());
    let help_out = String::from_utf8(help.stdout).expect("help output not UTF-8");
    assert!(help_out.contains("--dump-xkb"));
    assert!(help_out.contains("--poc-type"));
    assert!(help_out.contains("--bench-vk"));

    let bad = Command::new(bin)
        .arg("--unknown-flag")
        .output()
        .expect("failed to execute binary");
    assert!(!bad.status.success());
}
