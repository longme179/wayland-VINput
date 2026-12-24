use std::process::Command as ProcessCommand;

use evdev::KeyCode;
use wayland_vinput::cli::{Command, parse_args};
use wayland_vinput::hotkey::{HotkeyOutcome, HotkeyTracker, MODIFIER_CANCEL_KEY, ToggleHotkey};
use wayland_vinput::input::{
    DeviceCapabilities, DeviceRole, IGNORED_DEVICE_NAMES, KeyBitset, LockLedState,
    VIRTUAL_DEVICE_NAME, classify_device, install_panic_ungrab_hook, is_keyboard_device,
    is_pointer_flush_event,
};
use wayland_vinput::loop_runner::SignalFd;
use wayland_vinput::types::ModifierMask;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;

const KEY_ESC: u16 = KeyCode::KEY_ESC.code();
const KEY_TAB: u16 = KeyCode::KEY_TAB.code();
const KEY_LEFTCTRL: u16 = KeyCode::KEY_LEFTCTRL.code();
const KEY_A: u16 = KeyCode::KEY_A.code();
const KEY_GRAVE: u16 = KeyCode::KEY_GRAVE.code();
const KEY_LEFTSHIFT: u16 = KeyCode::KEY_LEFTSHIFT.code();
const KEY_Z: u16 = KeyCode::KEY_Z.code();
const KEY_C: u16 = KeyCode::KEY_C.code();
const KEY_RIGHTSHIFT: u16 = KeyCode::KEY_RIGHTSHIFT.code();
const KEY_LEFTALT: u16 = KeyCode::KEY_LEFTALT.code();
const KEY_SPACE: u16 = KeyCode::KEY_SPACE.code();
const KEY_F12: u16 = KeyCode::KEY_F12.code();
const KEY_RIGHTCTRL: u16 = KeyCode::KEY_RIGHTCTRL.code();
const KEY_RIGHTALT: u16 = KeyCode::KEY_RIGHTALT.code();
const KEY_LEFTMETA: u16 = KeyCode::KEY_LEFTMETA.code();
const KEY_RIGHTMETA: u16 = KeyCode::KEY_RIGHTMETA.code();

const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
const BTN_SIDE: u16 = 0x113;
const BTN_TOUCH: u16 = 0x14a;

const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const REL_WHEEL_HI_RES: u16 = 11;
const REL_HWHEEL_HI_RES: u16 = 12;

fn keyboard_caps(name: &str) -> DeviceCapabilities {
    DeviceCapabilities {
        name: name.to_string(),
        has_ev_key: true,
        has_all_alpha: true,
        has_space: true,
        has_enter: true,
        has_mouse_buttons: false,
        has_touch: false,
        has_scroll_wheel: false,
        has_pointer_axes: false,
    }
}

fn mouse_caps(name: &str) -> DeviceCapabilities {
    DeviceCapabilities {
        name: name.to_string(),
        has_ev_key: true,
        has_all_alpha: false,
        has_space: false,
        has_enter: false,
        has_mouse_buttons: true,
        has_touch: false,
        has_scroll_wheel: true,
        has_pointer_axes: true,
    }
}

fn touchpad_caps(name: &str) -> DeviceCapabilities {
    DeviceCapabilities {
        name: name.to_string(),
        has_ev_key: true,
        has_all_alpha: false,
        has_space: false,
        has_enter: false,
        has_mouse_buttons: true,
        has_touch: true,
        has_scroll_wheel: false,
        has_pointer_axes: true,
    }
}

fn aux_button_caps(name: &str) -> DeviceCapabilities {
    DeviceCapabilities {
        name: name.to_string(),
        has_ev_key: true,
        has_all_alpha: false,
        has_space: false,
        has_enter: false,
        has_mouse_buttons: false,
        has_touch: false,
        has_scroll_wheel: false,
        has_pointer_axes: false,
    }
}

fn parse_slice(args: &[&str]) -> Result<Command, String> {
    parse_args(args.iter().map(|s| (*s).to_string()))
}

#[test]
fn host_device_fixtures_classify_accurately() {
    assert_eq!(VIRTUAL_DEVICE_NAME, "wayland-vinput-passthrough");
    assert!(IGNORED_DEVICE_NAMES.contains(&VIRTUAL_DEVICE_NAME));
    assert!(IGNORED_DEVICE_NAMES.contains(&"Lotus-Uinput-Server"));

    let fixtures = [
        (
            keyboard_caps("AT Translated Set 2 keyboard"),
            DeviceRole::GrabKeyboard,
        ),
        (
            keyboard_caps("ITE Device(8176) Keyboard"),
            DeviceRole::GrabKeyboard,
        ),
        (
            keyboard_caps("Akko3084B-3 Keyboard"),
            DeviceRole::GrabKeyboard,
        ),
        (mouse_caps("Akko3084B-3 Mouse"), DeviceRole::WatchPointer),
        (
            keyboard_caps("Silentium Gen 2 Keyboard"),
            DeviceRole::GrabKeyboard,
        ),
        (mouse_caps("Silentium Gen 2 Mouse"), DeviceRole::WatchPointer),
        (touchpad_caps("ELAN0001 Touchpad"), DeviceRole::WatchPointer),
        (aux_button_caps("Power Button"), DeviceRole::Ignore),
        (
            DeviceCapabilities {
                name: "Lid Switch".to_string(),
                has_ev_key: false,
                has_all_alpha: false,
                has_space: false,
                has_enter: false,
                has_mouse_buttons: false,
                has_touch: false,
                has_scroll_wheel: false,
                has_pointer_axes: false,
            },
            DeviceRole::Ignore,
        ),
        (aux_button_caps("Ideapad extra buttons"), DeviceRole::Ignore),
        (keyboard_caps("Lotus-Uinput-Server"), DeviceRole::Ignore),
        (keyboard_caps(VIRTUAL_DEVICE_NAME), DeviceRole::Ignore),
    ];

    for (caps, expected) in fixtures {
        assert_eq!(
            classify_device(&caps),
            expected,
            "unexpected classification for {}",
            caps.name
        );
    }
}

#[test]
fn classification_handles_partial_capability_combinations() {
    let mut missing_enter = keyboard_caps("Incomplete Keyboard");
    missing_enter.has_enter = false;
    assert_eq!(classify_device(&missing_enter), DeviceRole::Ignore);

    let mut missing_space = keyboard_caps("No Space Keyboard");
    missing_space.has_space = false;
    assert_eq!(classify_device(&missing_space), DeviceRole::Ignore);

    let mut missing_ev_key = keyboard_caps("Broken EvKey");
    missing_ev_key.has_ev_key = false;
    assert_eq!(classify_device(&missing_ev_key), DeviceRole::Ignore);

    let touch_only = DeviceCapabilities {
        name: "Touchscreen".to_string(),
        has_ev_key: true,
        has_all_alpha: false,
        has_space: false,
        has_enter: false,
        has_mouse_buttons: false,
        has_touch: true,
        has_scroll_wheel: false,
        has_pointer_axes: true,
    };
    assert_eq!(classify_device(&touch_only), DeviceRole::WatchPointer);

    let wheel_only = DeviceCapabilities {
        name: "Scroll Dial".to_string(),
        has_ev_key: false,
        has_all_alpha: false,
        has_space: false,
        has_enter: false,
        has_mouse_buttons: false,
        has_touch: false,
        has_scroll_wheel: true,
        has_pointer_axes: false,
    };
    assert_eq!(classify_device(&wheel_only), DeviceRole::WatchPointer);

    let mut kb_with_wheel = keyboard_caps("Keyboard With Volume Wheel");
    kb_with_wheel.has_mouse_buttons = true;
    kb_with_wheel.has_scroll_wheel = true;
    assert!(is_keyboard_device(&kb_with_wheel));
    assert_eq!(classify_device(&kb_with_wheel), DeviceRole::GrabKeyboard);
}

#[test]
fn combo_devices_with_pointer_axes_are_never_grabbed_as_keyboards() {
    let mut dongle_combo = keyboard_caps("Logitech Unifying Receiver");
    dongle_combo.has_mouse_buttons = true;
    dongle_combo.has_scroll_wheel = true;
    dongle_combo.has_pointer_axes = true;
    assert!(!is_keyboard_device(&dongle_combo));
    assert_eq!(classify_device(&dongle_combo), DeviceRole::WatchPointer);

    let mut trackpad_combo = keyboard_caps("Wireless Keyboard Touchpad Combo");
    trackpad_combo.has_touch = true;
    trackpad_combo.has_pointer_axes = true;
    assert!(!is_keyboard_device(&trackpad_combo));
    assert_eq!(classify_device(&trackpad_combo), DeviceRole::WatchPointer);

    let mut axes_only_combo = keyboard_caps("Pointer Axes Keyboard Combo");
    axes_only_combo.has_pointer_axes = true;
    assert!(!is_keyboard_device(&axes_only_combo));
    assert_eq!(classify_device(&axes_only_combo), DeviceRole::Ignore);
}

#[test]
fn pointer_flush_detection_matches_click_touch_and_scroll_rules() {
    for btn in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
        assert!(is_pointer_flush_event(EV_KEY, btn, 1));
        assert!(!is_pointer_flush_event(EV_KEY, btn, 0));
        assert!(!is_pointer_flush_event(EV_KEY, btn, 2));
    }

    assert!(!is_pointer_flush_event(EV_KEY, BTN_TOUCH, 1));
    assert!(!is_pointer_flush_event(EV_KEY, BTN_TOUCH, 0));
    assert!(!is_pointer_flush_event(EV_KEY, BTN_TOUCH, 2));

    assert!(!is_pointer_flush_event(EV_KEY, KEY_A, 1));
    assert!(!is_pointer_flush_event(EV_KEY, BTN_SIDE, 1));

    for wheel in [REL_WHEEL, REL_HWHEEL, REL_WHEEL_HI_RES, REL_HWHEEL_HI_RES] {
        assert!(is_pointer_flush_event(EV_REL, wheel, 1));
        assert!(is_pointer_flush_event(EV_REL, wheel, -1));
        assert!(is_pointer_flush_event(EV_REL, wheel, 120));
        assert!(is_pointer_flush_event(EV_REL, wheel, -120));
        assert!(!is_pointer_flush_event(EV_REL, wheel, 0));
    }

    assert!(!is_pointer_flush_event(EV_REL, REL_X, 15));
    assert!(!is_pointer_flush_event(EV_REL, REL_Y, -8));
    assert!(!is_pointer_flush_event(EV_SYN, 0, 0));
    assert!(!is_pointer_flush_event(EV_ABS, 0, 500));
}

#[test]
fn key_bitset_tracks_and_drains_pressed_keys_idempotently() {
    let mut bits = KeyBitset::new();
    assert!(bits.is_empty());

    bits.set(KEY_LEFTCTRL);
    bits.set(KEY_A);
    bits.set(248);
    bits.set(767);
    bits.set(768);
    bits.set(u16::MAX);

    assert!(bits.contains(KEY_LEFTCTRL));
    assert!(bits.contains(KEY_A));
    assert!(bits.contains(248));
    assert!(bits.contains(767));
    assert!(!bits.contains(768));
    assert!(!bits.is_empty());

    bits.clear(KEY_A);
    assert!(!bits.contains(KEY_A));

    let mut drained = Vec::new();
    while let Some(code) = bits.take_next() {
        drained.push(code);
    }
    assert_eq!(drained, vec![KEY_LEFTCTRL, 248, 767]);
    assert!(bits.is_empty());
    assert_eq!(bits.take_next(), None);
}

#[test]
fn ctrl_shift_clean_taps_toggle_in_all_orders_and_sides() {
    let sequences = [
        [
            (KEY_LEFTCTRL, 1),
            (KEY_LEFTSHIFT, 1),
            (KEY_LEFTSHIFT, 0),
            (KEY_LEFTCTRL, 0),
        ],
        [
            (KEY_LEFTCTRL, 1),
            (KEY_LEFTSHIFT, 1),
            (KEY_LEFTCTRL, 0),
            (KEY_LEFTSHIFT, 0),
        ],
        [
            (KEY_LEFTSHIFT, 1),
            (KEY_LEFTCTRL, 1),
            (KEY_LEFTCTRL, 0),
            (KEY_LEFTSHIFT, 0),
        ],
        [
            (KEY_LEFTSHIFT, 1),
            (KEY_LEFTCTRL, 1),
            (KEY_LEFTSHIFT, 0),
            (KEY_LEFTCTRL, 0),
        ],
        [
            (KEY_RIGHTCTRL, 1),
            (KEY_RIGHTSHIFT, 1),
            (KEY_RIGHTSHIFT, 0),
            (KEY_RIGHTCTRL, 0),
        ],
        [
            (KEY_LEFTCTRL, 1),
            (KEY_RIGHTSHIFT, 1),
            (KEY_LEFTCTRL, 0),
            (KEY_RIGHTSHIFT, 0),
        ],
        [
            (KEY_RIGHTSHIFT, 1),
            (KEY_LEFTCTRL, 1),
            (KEY_RIGHTSHIFT, 0),
            (KEY_LEFTCTRL, 0),
        ],
    ];

    let mut tracker = HotkeyTracker::new();
    for seq in sequences {
        let outcomes: Vec<_> = seq
            .iter()
            .map(|&(code, val)| tracker.on_key(code, val))
            .collect();
        assert_eq!(
            outcomes,
            vec![
                HotkeyOutcome::None,
                HotkeyOutcome::None,
                HotkeyOutcome::None,
                HotkeyOutcome::ToggleLanguage { swallow: false },
            ],
            "failed on sequence {seq:?}"
        );
        assert!(tracker.modifiers().is_empty());
    }

    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
}

#[test]
fn poisoned_ctrl_shift_chords_never_toggle() {
    let cases: &[(&str, &[(u16, i32)])] = &[
        (
            "Ctrl+Shift+C",
            &[
                (KEY_LEFTCTRL, 1),
                (KEY_LEFTSHIFT, 1),
                (KEY_C, 1),
                (KEY_C, 0),
                (KEY_LEFTSHIFT, 0),
                (KEY_LEFTCTRL, 0),
            ],
        ),
        (
            "Ctrl+Shift+Tab",
            &[
                (KEY_LEFTCTRL, 1),
                (KEY_LEFTSHIFT, 1),
                (KEY_TAB, 1),
                (KEY_TAB, 0),
                (KEY_LEFTSHIFT, 0),
                (KEY_LEFTCTRL, 0),
            ],
        ),
        (
            "Ctrl+Shift+Super",
            &[
                (KEY_LEFTCTRL, 1),
                (KEY_LEFTSHIFT, 1),
                (KEY_LEFTMETA, 1),
                (KEY_LEFTMETA, 0),
                (KEY_LEFTSHIFT, 0),
                (KEY_LEFTCTRL, 0),
            ],
        ),
        (
            "Ctrl+C then Shift while holding Ctrl",
            &[
                (KEY_LEFTCTRL, 1),
                (KEY_C, 1),
                (KEY_C, 0),
                (KEY_LEFTSHIFT, 1),
                (KEY_LEFTSHIFT, 0),
                (KEY_LEFTCTRL, 0),
            ],
        ),
        (
            "non-modifier held before Ctrl+Shift",
            &[
                (KEY_A, 1),
                (KEY_LEFTCTRL, 1),
                (KEY_LEFTSHIFT, 1),
                (KEY_LEFTSHIFT, 0),
                (KEY_LEFTCTRL, 0),
                (KEY_A, 0),
            ],
        ),
        (
            "Alt+Ctrl release Alt then Shift",
            &[
                (KEY_LEFTALT, 1),
                (KEY_LEFTCTRL, 1),
                (KEY_LEFTALT, 0),
                (KEY_LEFTSHIFT, 1),
                (KEY_LEFTSHIFT, 0),
                (KEY_LEFTCTRL, 0),
            ],
        ),
    ];

    let mut tracker = HotkeyTracker::new();
    for &(label, sequence) in cases {
        for &(code, val) in sequence {
            assert_eq!(
                tracker.on_key(code, val),
                HotkeyOutcome::None,
                "poisoned case '{label}' unexpectedly toggled"
            );
        }
    }

    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_LEFTCTRL, 0),
        HotkeyOutcome::ToggleLanguage { swallow: false }
    );
}

#[test]
fn pointer_activity_poisons_ctrl_shift_toggle() {
    let mut tracker = HotkeyTracker::new();
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    tracker.on_pointer_activity();
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 0), HotkeyOutcome::None);
}

#[test]
fn key_repeat_while_holding_ctrl_shift_still_toggles_cleanly() {
    let mut tracker = HotkeyTracker::new();

    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 2), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 2), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 2), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_LEFTCTRL, 0),
        HotkeyOutcome::ToggleLanguage { swallow: false }
    );
}

#[test]
fn left_and_right_modifier_sides_track_independently() {
    let mut tracker = HotkeyTracker::new();

    let pairs = [
        (KEY_LEFTSHIFT, KEY_RIGHTSHIFT, ModifierMask::SHIFT),
        (KEY_LEFTCTRL, KEY_RIGHTCTRL, ModifierMask::CTRL),
        (KEY_LEFTALT, KEY_RIGHTALT, ModifierMask::ALT),
        (KEY_LEFTMETA, KEY_RIGHTMETA, ModifierMask::SUPER),
    ];

    for (left, right, mask) in pairs {
        tracker.on_key(left, 1);
        assert!(tracker.modifiers().contains(mask));

        tracker.on_key(right, 1);
        assert!(tracker.modifiers().contains(mask));

        tracker.on_key(left, 0);
        assert!(
            tracker.modifiers().contains(mask),
            "releasing left side prematurely cleared {mask:?}"
        );

        tracker.on_key(right, 0);
        assert!(!tracker.modifiers().contains(mask));
    }
}

#[test]
fn emergency_release_triggers_on_left_modifiers_and_suppresses_post_release_toggle() {
    let mut tracker = HotkeyTracker::new();

    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_ESC, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_ESC, 2), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_ESC, 1),
        HotkeyOutcome::EmergencyRelease
    );

    assert_eq!(tracker.on_key(KEY_ESC, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 0), HotkeyOutcome::None);

    install_panic_ungrab_hook();
    install_panic_ungrab_hook();
}

#[test]
fn emergency_release_triggers_on_right_modifiers_and_requires_alt() {
    let mut tracker = HotkeyTracker::new();
    tracker.on_key(KEY_RIGHTCTRL, 1);
    tracker.on_key(KEY_RIGHTALT, 1);
    tracker.on_key(KEY_RIGHTSHIFT, 1);
    assert_eq!(
        tracker.on_key(KEY_ESC, 1),
        HotkeyOutcome::EmergencyRelease
    );

    tracker.reset();
    assert!(tracker.modifiers().is_empty());

    tracker.on_key(KEY_LEFTCTRL, 1);
    tracker.on_key(KEY_LEFTSHIFT, 1);
    assert_eq!(tracker.on_key(KEY_ESC, 1), HotkeyOutcome::None);
    tracker.reset();
    assert!(tracker.modifiers().is_empty());
}

#[test]
fn cli_passthrough_args_parse_and_validate() {
    assert_eq!(
        parse_slice(&["--passthrough-test"]),
        Ok(Command::PassthroughTest {
            stats: false,
            duration_secs: None,
        })
    );
    assert_eq!(
        parse_slice(&["--passthrough-test", "--stats"]),
        Ok(Command::PassthroughTest {
            stats: true,
            duration_secs: None,
        })
    );
    assert_eq!(
        parse_slice(&["--passthrough-test", "--duration-secs", "10"]),
        Ok(Command::PassthroughTest {
            stats: false,
            duration_secs: Some(10),
        })
    );
    assert_eq!(
        parse_slice(&["--passthrough-test", "--stats", "--duration-secs", "5"]),
        Ok(Command::PassthroughTest {
            stats: true,
            duration_secs: Some(5),
        })
    );
    assert_eq!(
        parse_slice(&["--passthrough-test", "--duration-secs", "5", "--stats"]),
        Ok(Command::PassthroughTest {
            stats: true,
            duration_secs: Some(5),
        })
    );

    assert!(parse_slice(&["--passthrough-test", "--duration-secs"]).is_err());
    assert!(parse_slice(&["--passthrough-test", "--duration-secs", "0"]).is_err());
    assert!(parse_slice(&["--passthrough-test", "--duration-secs", "abc"]).is_err());
    assert!(parse_slice(&["--passthrough-test", "--bogus"]).is_err());

    let bin = env!("CARGO_BIN_EXE_wayland-vinput");
    let help = ProcessCommand::new(bin)
        .arg("--help")
        .output()
        .expect("failed to run --help");
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).expect("non-UTF8 help output");
    assert!(help_text.contains("--passthrough-test"));
    assert!(help_text.contains("--stats"));
    assert!(help_text.contains("--duration-secs"));

    let bad = ProcessCommand::new(bin)
        .args(["--passthrough-test", "--duration-secs", "0"])
        .output()
        .expect("failed to run invalid passthrough-test");
    assert!(!bad.status.success());
}

#[test]
fn signal_fd_initializes_and_drains_empty_without_blocking() {
    let sfd = SignalFd::new().expect("failed to initialize SignalFd");
    assert_eq!(sfd.drain_signal().expect("drain_signal failed"), None);
}

#[test]
fn toggle_hotkey_parse_display_keycaps_and_serde_round_trips() {
    let default_hotkey = ToggleHotkey::default();
    assert_eq!(default_hotkey, ToggleHotkey::DEFAULT);
    assert_eq!(default_hotkey.to_string(), "ctrl+shift");
    assert_eq!(default_hotkey.keycap_labels(), vec!["Ctrl", "Shift"]);
    assert_eq!(default_hotkey.display_label(), "Ctrl+Shift");
    assert!(default_hotkey.is_modifier_chord());
    assert!(!default_hotkey.is_key_chord());
    assert_eq!(
        default_hotkey.modifiers(),
        ModifierMask::CTRL.with(ModifierMask::SHIFT)
    );
    assert_eq!(default_hotkey.key_code(), None);
    assert_eq!(ToggleHotkey::parse("ctrl+shift"), Ok(default_hotkey));

    let cases: Vec<(&str, ToggleHotkey, &str, &[&str], &str)> = vec![
        (
            "ctrl+shift",
            ToggleHotkey::modifier_chord(ModifierMask::CTRL.with(ModifierMask::SHIFT)).unwrap(),
            "ctrl+shift",
            &["Ctrl", "Shift"],
            "Ctrl+Shift",
        ),
        (
            "Shift+Control",
            ToggleHotkey::modifier_chord(ModifierMask::CTRL.with(ModifierMask::SHIFT)).unwrap(),
            "ctrl+shift",
            &["Ctrl", "Shift"],
            "Ctrl+Shift",
        ),
        (
            "alt+shift",
            ToggleHotkey::modifier_chord(ModifierMask::ALT.with(ModifierMask::SHIFT)).unwrap(),
            "alt+shift",
            &["Alt", "Shift"],
            "Alt+Shift",
        ),
        (
            "ctrl+alt",
            ToggleHotkey::modifier_chord(ModifierMask::CTRL.with(ModifierMask::ALT)).unwrap(),
            "ctrl+alt",
            &["Ctrl", "Alt"],
            "Ctrl+Alt",
        ),
        (
            "super+shift",
            ToggleHotkey::modifier_chord(ModifierMask::SUPER.with(ModifierMask::SHIFT)).unwrap(),
            "shift+super",
            &["Shift", "Super"],
            "Shift+Super",
        ),
        (
            "shift+alt+ctrl",
            ToggleHotkey::modifier_chord(
                ModifierMask::CTRL
                    .with(ModifierMask::ALT)
                    .with(ModifierMask::SHIFT),
            )
            .unwrap(),
            "ctrl+alt+shift",
            &["Ctrl", "Alt", "Shift"],
            "Ctrl+Alt+Shift",
        ),
        (
            " Alt + Z ",
            ToggleHotkey::key_chord(ModifierMask::ALT, KEY_Z).unwrap(),
            "alt+z",
            &["Alt", "Z"],
            "Alt+Z",
        ),
        (
            "ctrl+space",
            ToggleHotkey::key_chord(ModifierMask::CTRL, KEY_SPACE).unwrap(),
            "ctrl+space",
            &["Ctrl", "Space"],
            "Ctrl+Space",
        ),
        (
            "shift+ctrl+space",
            ToggleHotkey::key_chord(ModifierMask::CTRL.with(ModifierMask::SHIFT), KEY_SPACE)
                .unwrap(),
            "ctrl+shift+space",
            &["Ctrl", "Shift", "Space"],
            "Ctrl+Shift+Space",
        ),
        (
            "Alt+`",
            ToggleHotkey::key_chord(ModifierMask::ALT, KEY_GRAVE).unwrap(),
            "alt+grave",
            &["Alt", "`"],
            "Alt+`",
        ),
        (
            "Meta+Space",
            ToggleHotkey::key_chord(ModifierMask::SUPER, KEY_SPACE).unwrap(),
            "super+space",
            &["Super", "Space"],
            "Super+Space",
        ),
        (
            "f12",
            ToggleHotkey::key_chord(ModifierMask::NONE, KEY_F12).unwrap(),
            "f12",
            &["F12"],
            "F12",
        ),
        (
            "pause",
            ToggleHotkey::key_chord(ModifierMask::NONE, KeyCode::KEY_PAUSE.code()).unwrap(),
            "pause",
            &["Pause"],
            "Pause",
        ),
        (
            "scrolllock",
            ToggleHotkey::key_chord(ModifierMask::NONE, KeyCode::KEY_SCROLLLOCK.code()).unwrap(),
            "scrolllock",
            &["ScrollLock"],
            "ScrollLock",
        ),
        (
            "insert",
            ToggleHotkey::key_chord(ModifierMask::NONE, KeyCode::KEY_INSERT.code()).unwrap(),
            "insert",
            &["Insert"],
            "Insert",
        ),
        (
            "capslock",
            ToggleHotkey::key_chord(ModifierMask::NONE, KeyCode::KEY_CAPSLOCK.code()).unwrap(),
            "capslock",
            &["CapsLock"],
            "CapsLock",
        ),
        (
            "Win+Return",
            ToggleHotkey::key_chord(ModifierMask::SUPER, KeyCode::KEY_ENTER.code()).unwrap(),
            "super+enter",
            &["Super", "Enter"],
            "Super+Enter",
        ),
        (
            "Mod+Escape",
            ToggleHotkey::key_chord(ModifierMask::SUPER, KEY_ESC).unwrap(),
            "super+esc",
            &["Super", "Esc"],
            "Super+Esc",
        ),
    ];

    for (raw, expected, canonical, expected_keycaps, expected_display) in cases {
        let parsed = ToggleHotkey::parse(raw)
            .unwrap_or_else(|err| panic!("expected {raw:?} to parse, got error: {err}"));
        assert_eq!(parsed, expected, "parsed mismatch for {raw:?}");
        assert_eq!(parsed.to_string(), canonical, "canonical mismatch for {raw:?}");
        assert_eq!(
            parsed.keycap_labels(),
            expected_keycaps
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>(),
            "keycaps mismatch for {raw:?}"
        );
        assert_eq!(parsed.display_label(), expected_display);
        assert_eq!(parsed.is_key_chord(), parsed.key_code().is_some());
        assert_eq!(parsed.is_modifier_chord(), parsed.key_code().is_none());

        let json = serde_json::to_string(&parsed).expect("serialize ToggleHotkey");
        assert_eq!(json, format!("\"{canonical}\""));
        let reparsed: ToggleHotkey =
            serde_json::from_str(&json).expect("deserialize ToggleHotkey");
        assert_eq!(reparsed, parsed);
    }

    for f_num in 1..=12 {
        let raw = format!("f{f_num}");
        let parsed = ToggleHotkey::parse(&raw).expect("standalone function key");
        assert_eq!(parsed.to_string(), raw);
        assert_eq!(parsed.display_label(), format!("F{f_num}"));
        assert!(parsed.is_key_chord());
        assert!(parsed.modifiers().is_empty());
    }
}

#[test]
fn toggle_hotkey_parse_rejects_invalid_and_unsafe_inputs() {
    assert!(ToggleHotkey::modifier_chord(ModifierMask::NONE).is_err());
    assert!(ToggleHotkey::modifier_chord(ModifierMask::CTRL).is_err());
    assert!(ToggleHotkey::modifier_chord(ModifierMask(0xff)).is_err());
    assert!(ToggleHotkey::key_chord(ModifierMask::NONE, KEY_Z).is_err());
    assert!(ToggleHotkey::key_chord(ModifierMask::ALT, 9999).is_err());
    assert!(ToggleHotkey::key_chord(ModifierMask(0x80), KEY_Z).is_err());
    assert!(
        ToggleHotkey::key_chord(
            ModifierMask::CTRL
                .with(ModifierMask::ALT)
                .with(ModifierMask::SHIFT),
            KEY_ESC,
        )
        .is_err()
    );

    let invalid_cases = [
        "",
        "   ",
        "+",
        "ctrl+",
        "+z",
        "ctrl++z",
        "ctrl+ +z",
        "ctrl",
        "shift",
        "alt",
        "super",
        "control",
        "meta",
        "z",
        "a",
        "0",
        "space",
        "enter",
        "tab",
        "backspace",
        "esc",
        "escape",
        "grave",
        "`",
        "up",
        "delete",
        "home",
        "ctrl+ctrl+z",
        "control+ctrl+shift",
        "super+meta",
        "ctrl+a+b",
        "alt+z+space",
        "f1+f2",
        "ctrl+bogus",
        "hyper+z",
        "ctrl+alt+shift+esc",
        "Shift+Control+Alt+Escape",
    ];

    for raw in invalid_cases {
        assert!(
            ToggleHotkey::parse(raw).is_err(),
            "expected {raw:?} to be rejected"
        );
        let json = serde_json::to_string(raw).expect("encode json string");
        assert!(
            serde_json::from_str::<ToggleHotkey>(&json).is_err(),
            "expected serde to reject {raw:?}"
        );
    }
}

#[test]
fn key_chord_toggles_and_swallows_press_repeat_and_release() {
    let alt_z = ToggleHotkey::parse("alt+z").expect("parse alt+z");
    let mut tracker = HotkeyTracker::with_toggle(alt_z);
    assert_eq!(tracker.toggle_hotkey(), alt_z);

    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_Z, 1),
        HotkeyOutcome::ToggleLanguage { swallow: true }
    );
    assert_eq!(tracker.on_key(KEY_Z, 2), HotkeyOutcome::SwallowKey);
    assert_eq!(tracker.on_key(KEY_Z, 0), HotkeyOutcome::SwallowKey);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);

    assert_eq!(tracker.on_key(KEY_RIGHTALT, 1), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_Z, 1),
        HotkeyOutcome::ToggleLanguage { swallow: true }
    );
    assert_eq!(tracker.on_key(KEY_RIGHTALT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_Z, 2), HotkeyOutcome::SwallowKey);
    assert_eq!(tracker.on_key(KEY_Z, 0), HotkeyOutcome::SwallowKey);

    assert_eq!(tracker.on_key(KEY_Z, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_Z, 0), HotkeyOutcome::None);

    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_Z, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_Z, 2), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_Z, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 0), HotkeyOutcome::None);

    let ctrl_space = ToggleHotkey::parse("ctrl+space").expect("parse ctrl+space");
    tracker.set_toggle_hotkey(ctrl_space);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_SPACE, 1),
        HotkeyOutcome::ToggleLanguage { swallow: true }
    );
    assert_eq!(tracker.on_key(KEY_SPACE, 2), HotkeyOutcome::SwallowKey);
    assert_eq!(tracker.on_key(KEY_SPACE, 0), HotkeyOutcome::SwallowKey);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 0), HotkeyOutcome::None);
}

#[test]
fn standalone_function_key_chord_requires_exact_empty_modifiers_and_swallows() {
    let f12 = ToggleHotkey::parse("f12").expect("parse f12");
    let mut tracker = HotkeyTracker::with_toggle(f12);

    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_F12, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_F12, 2), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_F12, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);

    assert_eq!(
        tracker.on_key(KEY_F12, 1),
        HotkeyOutcome::ToggleLanguage { swallow: true }
    );
    assert_eq!(tracker.on_key(KEY_F12, 2), HotkeyOutcome::SwallowKey);
    assert_eq!(tracker.on_key(KEY_F12, 0), HotkeyOutcome::SwallowKey);
}

#[test]
fn generalized_modifier_chords_support_alt_shift_and_three_mod_chords_with_poisoning() {
    let alt_shift = ToggleHotkey::parse("alt+shift").expect("parse alt+shift");
    let mut tracker = HotkeyTracker::with_toggle(alt_shift);

    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_LEFTALT, 0),
        HotkeyOutcome::ToggleLanguage { swallow: false }
    );

    assert_eq!(tracker.on_key(KEY_RIGHTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_RIGHTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_RIGHTALT, 0), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_RIGHTSHIFT, 0),
        HotkeyOutcome::ToggleLanguage { swallow: false }
    );

    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_A, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_A, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);

    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    tracker.on_pointer_activity();
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);

    let three_mod = ToggleHotkey::parse("ctrl+alt+shift").expect("parse ctrl+alt+shift");
    tracker.set_toggle_hotkey(three_mod);

    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 0), HotkeyOutcome::None);

    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_LEFTCTRL, 0),
        HotkeyOutcome::ToggleLanguage { swallow: false }
    );
}

#[test]
fn capture_suspended_suppresses_toggles_but_preserves_emergency_release_and_swallowed_keyup() {
    let mut tracker = HotkeyTracker::new();
    assert!(!tracker.is_capture_suspended());

    tracker.set_capture_suspended(true);
    assert!(tracker.is_capture_suspended());
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 0), HotkeyOutcome::None);

    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_ESC, 1),
        HotkeyOutcome::EmergencyRelease
    );
    tracker.reset();
    assert!(tracker.is_capture_suspended());
    assert_eq!(tracker.toggle_hotkey(), ToggleHotkey::default());

    let alt_z = ToggleHotkey::parse("alt+z").expect("parse alt+z");
    tracker.set_toggle_hotkey(alt_z);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_Z, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_Z, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);

    tracker.set_capture_suspended(false);
    assert!(!tracker.is_capture_suspended());
    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_Z, 1),
        HotkeyOutcome::ToggleLanguage { swallow: true }
    );
    tracker.set_capture_suspended(true);
    assert_eq!(tracker.on_key(KEY_Z, 0), HotkeyOutcome::SwallowKey);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);
}

#[test]
fn key_bitset_records_events_and_computes_disconnect_difference() {
    let mut disconnected = KeyBitset::new();
    disconnected.record_key_event(KEY_LEFTSHIFT, 1);
    disconnected.record_key_event(KEY_A, 1);
    disconnected.record_key_event(KEY_A, 2);
    disconnected.record_key_event(KEY_C, 1);
    disconnected.record_key_event(KEY_C, 0);
    assert!(disconnected.contains(KEY_LEFTSHIFT));
    assert!(disconnected.contains(KEY_A));
    assert!(!disconnected.contains(KEY_C));

    let mut remaining_kb = KeyBitset::new();
    remaining_kb.record_key_event(KEY_LEFTSHIFT, 1);

    let mut still_held = KeyBitset::new();
    still_held.union_with(remaining_kb);

    let mut to_release = disconnected.difference(still_held);
    let mut released = Vec::new();
    while let Some(code) = to_release.take_next() {
        released.push(code);
    }
    assert_eq!(released, vec![KEY_A]);
}

#[test]
fn key_chord_requires_no_other_non_mod_key_and_disconnect_resets_state() {
    assert_eq!(MODIFIER_CANCEL_KEY, KeyCode::KEY_UNKNOWN.code());
    assert!(
        (KeyCode::KEY_ESC.code()..=KeyCode::KEY_MICMUTE.code()).contains(&MODIFIER_CANCEL_KEY)
    );

    let alt_z = ToggleHotkey::parse("alt+z").expect("parse alt+z");
    let mut tracker = HotkeyTracker::with_toggle(alt_z);

    assert_eq!(tracker.on_key(KEY_A, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_Z, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_Z, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTALT, 0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_A, 0), HotkeyOutcome::None);

    assert_eq!(tracker.on_key(KEY_LEFTALT, 1), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key(KEY_Z, 1),
        HotkeyOutcome::ToggleLanguage { swallow: true }
    );
    tracker.release_disconnected_key(KEY_Z);
    tracker.release_disconnected_key(KEY_LEFTALT);
    assert!(tracker.modifiers().is_empty());
    assert_eq!(tracker.on_key(KEY_Z, 0), HotkeyOutcome::None);

    let f12 = ToggleHotkey::parse("f12").expect("parse f12");
    tracker.set_toggle_hotkey(f12);
    assert_eq!(tracker.on_key(KEY_A, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_F12, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_F12, 0), HotkeyOutcome::None);
    tracker.release_disconnected_key(KEY_A);
    assert_eq!(
        tracker.on_key(KEY_F12, 1),
        HotkeyOutcome::ToggleLanguage { swallow: true }
    );
    assert_eq!(tracker.on_key(KEY_F12, 0), HotkeyOutcome::SwallowKey);

    tracker.set_toggle_hotkey(ToggleHotkey::DEFAULT);
    assert_eq!(tracker.on_key(KEY_LEFTCTRL, 1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key(KEY_LEFTSHIFT, 1), HotkeyOutcome::None);
    tracker.release_disconnected_key(KEY_LEFTSHIFT);
    tracker.release_disconnected_key(KEY_LEFTCTRL);
    assert!(tracker.modifiers().is_empty());
}

#[test]
fn lock_led_state_merges_capslock_and_numlock_across_keyboards() {
    let mut combined = LockLedState::default();
    combined.merge(LockLedState {
        caps_lock: None,
        num_lock: None,
    });
    assert_eq!(combined, LockLedState::default());

    combined.merge(LockLedState {
        caps_lock: Some(false),
        num_lock: Some(true),
    });
    assert_eq!(
        combined,
        LockLedState {
            caps_lock: Some(false),
            num_lock: Some(true),
        }
    );

    combined.merge(LockLedState {
        caps_lock: Some(true),
        num_lock: Some(false),
    });
    assert_eq!(
        combined,
        LockLedState {
            caps_lock: Some(true),
            num_lock: Some(true),
        }
    );
}

#[test]
fn p30_modifier_chord_rollover_and_tap_timeout() {
    use std::time::{Duration, Instant};
    use wayland_vinput::hotkey::MODIFIER_CHORD_MAX_TAP;

    let mut tracker = HotkeyTracker::new();
    let t0 = Instant::now();

    assert_eq!(tracker.on_key_at(KEY_A, 1, t0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key_at(KEY_LEFTCTRL, 1, t0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key_at(KEY_A, 0, t0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key_at(KEY_LEFTSHIFT, 1, t0), HotkeyOutcome::None);
    assert_eq!(tracker.on_key_at(KEY_LEFTSHIFT, 0, t0), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key_at(KEY_LEFTCTRL, 0, t0 + Duration::from_millis(80)),
        HotkeyOutcome::ToggleLanguage { swallow: false }
    );

    let t1 = t0 + Duration::from_secs(1);
    assert_eq!(tracker.on_key_at(KEY_LEFTCTRL, 1, t1), HotkeyOutcome::None);
    assert_eq!(tracker.on_key_at(KEY_LEFTSHIFT, 1, t1), HotkeyOutcome::None);
    assert_eq!(
        tracker.on_key_at(
            KEY_LEFTSHIFT,
            0,
            t1 + MODIFIER_CHORD_MAX_TAP + Duration::from_millis(50)
        ),
        HotkeyOutcome::None
    );
    assert_eq!(
        tracker.on_key_at(
            KEY_LEFTCTRL,
            0,
            t1 + MODIFIER_CHORD_MAX_TAP + Duration::from_millis(60)
        ),
        HotkeyOutcome::None
    );
}
