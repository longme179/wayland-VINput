use std::process::Command as ProcessCommand;

use wayland_vinput::cli::{Command, parse_args};
use wayland_vinput::hotkey::{HotkeyOutcome, HotkeyTracker};
use wayland_vinput::input::{
    DeviceCapabilities, DeviceRole, IGNORED_DEVICE_NAMES, KeyBitset, VIRTUAL_DEVICE_NAME,
    classify_device, install_panic_ungrab_hook, is_pointer_flush_event,
};
use wayland_vinput::loop_runner::SignalFd;
use wayland_vinput::types::ModifierMask;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;

const KEY_ESC: u16 = 1;
const KEY_TAB: u16 = 15;
const KEY_LEFTCTRL: u16 = 29;
const KEY_A: u16 = 30;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_C: u16 = 46;
const KEY_RIGHTSHIFT: u16 = 54;
const KEY_LEFTALT: u16 = 56;
const KEY_RIGHTCTRL: u16 = 97;
const KEY_RIGHTALT: u16 = 100;
const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;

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
    };
    assert_eq!(classify_device(&wheel_only), DeviceRole::WatchPointer);

    let mut combo = keyboard_caps("Combo Keyboard Mouse");
    combo.has_mouse_buttons = true;
    combo.has_scroll_wheel = true;
    assert_eq!(classify_device(&combo), DeviceRole::GrabKeyboard);
}

#[test]
fn pointer_flush_detection_matches_click_touch_and_scroll_rules() {
    for btn in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE, BTN_TOUCH] {
        assert!(is_pointer_flush_event(EV_KEY, btn, 1));
        assert!(!is_pointer_flush_event(EV_KEY, btn, 0));
        assert!(!is_pointer_flush_event(EV_KEY, btn, 2));
    }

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
                HotkeyOutcome::ToggleLanguage,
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
        HotkeyOutcome::ToggleLanguage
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
        HotkeyOutcome::ToggleLanguage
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
