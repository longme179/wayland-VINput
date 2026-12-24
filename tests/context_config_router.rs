use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::Command as ProcessCommand;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use wayland_vinput::cli::{Command, parse_args};
use wayland_vinput::config::{
    BrowserSafeStrategy, ConfigError, DaemonConfig, default_config_path, load_config,
    parse_config_str, save_config_atomic, serialize_config, update_config_atomic,
};
use wayland_vinput::context::{ContextDelta, NiriEvent, NiriIpc, NiriWindow, WindowContext};
use wayland_vinput::engine::MacroTable;
use wayland_vinput::engines::{ENGINE_VI_TELEX, ENGINE_ZH_PINYIN, zh_pinyin};
use wayland_vinput::hotkey::ToggleHotkey;
use wayland_vinput::injector::keymap::{
    EVDEV_BACKSPACE, EVDEV_CAPSLOCK, EVDEV_ENTER, EVDEV_ESC, EVDEV_LEFT, EVDEV_LEFTALT,
    EVDEV_LEFTCTRL, EVDEV_LEFTMETA, EVDEV_LEFTSHIFT, EVDEV_RIGHTALT, EVDEV_SPACE, EVDEV_TAB,
    LevelShift, lookup_char,
};
use wayland_vinput::injector::virtual_kb::{VkModOp, VkModifierState, XKB_MOD_LOCK};
use wayland_vinput::injector::{
    DeliveryCore, InjectorError, PhysicalModState, StaticVkBackend, UnicodeVkBackend,
};
use wayland_vinput::router::{
    EVDEV_NUMLOCK, InputRouter, OutputOp, evdev_to_ascii, evdev_to_ascii_with_num_lock,
};
use wayland_vinput::types::{AppProfile, InputMode, ModifierMask, WindowId};

static UNIQUE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_path(label: &str, ext: &str) -> PathBuf {
    let seq = UNIQUE_COUNTER.fetch_add(1, Ordering::Relaxed);
    env::temp_dir().join(format!(
        "wayland-vinput-{label}-{}-{seq}.{ext}",
        std::process::id()
    ))
}

fn parse_slice(args: &[&str]) -> Result<Command, String> {
    parse_args(args.iter().map(|s| (*s).to_string()))
}

fn char_to_key(ch: char) -> (u16, bool) {
    let spec = lookup_char(ch).unwrap_or_else(|| panic!("no evdev mapping for {ch:?}"));
    (spec.evdev_code, spec.needs_shift)
}

fn apply_vk_ops(ops: &[OutputOp], screen: &mut String) {
    for op in ops {
        match op {
            OutputOp::VkDiff {
                backspaces, text, ..
            } => {
                for _ in 0..*backspaces {
                    screen.pop();
                }
                screen.push_str(text);
            }
            OutputOp::VkKeyTap {
                evdev_code, shift, ..
            } => {
                if *evdev_code == EVDEV_BACKSPACE {
                    screen.pop();
                } else if let Some(ch) = evdev_to_ascii(*evdev_code, *shift, false) {
                    screen.push(ch);
                }
            }
            OutputOp::UnicodeCommit(text) => screen.push_str(text),
            OutputOp::UinputKey { .. } => {}
        }
    }
}

fn type_ascii_with_router(
    router: &mut InputRouter,
    text: &str,
    mode: InputMode,
    profile: AppProfile,
) -> (Vec<OutputOp>, String) {
    let mut all_ops = Vec::new();
    let mut screen = String::new();
    let mut shift_held = false;

    for ch in text.chars() {
        let (code, needs_shift) = char_to_key(ch);
        if needs_shift && !shift_held {
            router.handle_key(
                EVDEV_LEFTSHIFT,
                1,
                ModifierMask::SHIFT,
                mode,
                profile,
                &mut all_ops,
            );
            shift_held = true;
        } else if !needs_shift && shift_held {
            router.handle_key(
                EVDEV_LEFTSHIFT,
                0,
                ModifierMask::NONE,
                mode,
                profile,
                &mut all_ops,
            );
            shift_held = false;
        }

        let mods = if shift_held {
            ModifierMask::SHIFT
        } else {
            ModifierMask::NONE
        };
        let start = all_ops.len();
        router.handle_key(code, 1, mods, mode, profile, &mut all_ops);
        router.handle_key(code, 0, mods, mode, profile, &mut all_ops);
        apply_vk_ops(&all_ops[start..], &mut screen);
    }

    if shift_held {
        router.handle_key(
            EVDEV_LEFTSHIFT,
            0,
            ModifierMask::NONE,
            mode,
            profile,
            &mut all_ops,
        );
    }

    (all_ops, screen)
}

#[test]
fn config_defaults_and_full_toml_parsing_behave_as_specified() {
    let defaults = DaemonConfig::default();
    assert_eq!(defaults.default_profile, AppProfile::StandardVi);
    assert_eq!(
        defaults.browser_safe_strategy,
        BrowserSafeStrategy::SpaceBackspace
    );
    assert!(!defaults.restore_double_tone_undo);
    assert_eq!(defaults.toggle_hotkey, ToggleHotkey::default());
    assert_eq!(defaults.profile_for_app("kitty"), AppProfile::AutoEn);
    assert_eq!(defaults.profile_for_app("Kitty"), AppProfile::AutoEn);
    assert_eq!(
        defaults.profile_for_app("io.github.longme179.WaylandVinput"),
        AppProfile::AutoEn
    );
    assert_eq!(
        defaults.profile_for_app("IO.GITHUB.LONGME179.WAYLANDVINPUT"),
        AppProfile::AutoEn
    );
    assert_eq!(
        defaults.profile_for_app("steam_app_1245620"),
        AppProfile::AutoEn
    );
    assert_eq!(
        defaults.profile_for_app("STEAM_APP_730"),
        AppProfile::AutoEn
    );
    assert_eq!(
        defaults.profile_for_app("steam_other"),
        AppProfile::StandardVi
    );
    assert_eq!(defaults.profile_for_app("helium"), AppProfile::BrowserSafe);
    assert_eq!(defaults.profile_for_app("FIREFOX"), AppProfile::BrowserSafe);
    assert_eq!(
        defaults.profile_for_app("org.telegram.desktop"),
        AppProfile::StandardVi
    );
    assert!(defaults.macros.is_empty());

    assert_eq!(parse_config_str("").expect("empty TOML"), defaults);

    if let Some(path) = default_config_path() {
        assert!(path.ends_with("wayland-vinput/config.toml"));
    }

    let raw = r#"
default_profile = "auto-en"
browser_safe_strategy = "shift-left"
restore_double_tone_undo = true
toggle_hotkey = "Alt+Z"

[profiles]
auto_en = ["kitty", "steam_app_*", "overlap"]
browser_safe = ["helium", "overlap", "prio_vi"]
standard_vi = ["org.telegram.desktop", "prio_vi"]

[macros]
ko = "không"
dc = "được"
"#;
    let parsed = parse_config_str(raw).expect("valid full TOML");
    assert_eq!(parsed.default_profile, AppProfile::AutoEn);
    assert_eq!(parsed.browser_safe_strategy, BrowserSafeStrategy::ShiftLeft);
    assert!(parsed.restore_double_tone_undo);
    assert_eq!(
        parsed.toggle_hotkey,
        ToggleHotkey::parse("alt+z").expect("alt+z")
    );
    assert_eq!(parsed.profile_for_app("prio_vi"), AppProfile::StandardVi);
    assert_eq!(parsed.profile_for_app("PRIO_VI"), AppProfile::StandardVi);
    assert_eq!(parsed.profile_for_app("overlap"), AppProfile::BrowserSafe);
    assert_eq!(
        parsed.profile_for_app("steam_app_999"),
        AppProfile::AutoEn
    );
    assert_eq!(parsed.profile_for_app("unknown-app"), AppProfile::AutoEn);

    let table = parsed.macro_table();
    assert_eq!(table.expand("ko").as_deref(), Some("không"));
    assert_eq!(table.expand("Dc").as_deref(), Some("Được"));

    let partial = parse_config_str("[macros]\nvn = \"Việt Nam\"\n").expect("partial TOML");
    assert_eq!(partial.default_profile, defaults.default_profile);
    assert_eq!(partial.toggle_hotkey, ToggleHotkey::default());
    assert_eq!(partial.auto_en_apps, defaults.auto_en_apps);
    assert_eq!(partial.browser_safe_apps, defaults.browser_safe_apps);
    assert_eq!(partial.macros.get("vn").map(String::as_str), Some("Việt Nam"));
}

#[test]
fn config_errors_distinguish_parse_and_io_failures() {
    assert!(matches!(
        parse_config_str("default_profile = ["),
        Err(ConfigError::Parse(_))
    ));
    assert!(matches!(
        parse_config_str("default_profile = \"nonexistent\""),
        Err(ConfigError::Parse(_))
    ));
    assert!(matches!(
        parse_config_str("browser_safe_strategy = \"magic\""),
        Err(ConfigError::Parse(_))
    ));
    assert!(matches!(
        parse_config_str("restore_double_tone_undo = \"yes\""),
        Err(ConfigError::Parse(_))
    ));
    assert!(matches!(
        parse_config_str("toggle_hotkey = \"ctrl\""),
        Err(ConfigError::Parse(_))
    ));
    assert!(matches!(
        parse_config_str("toggle_hotkey = \"z\""),
        Err(ConfigError::Parse(_))
    ));
    assert!(matches!(
        parse_config_str("toggle_hotkey = \"ctrl+alt+shift+esc\""),
        Err(ConfigError::Parse(_))
    ));
    assert!(matches!(
        parse_config_str("toggle_hotkey = 42"),
        Err(ConfigError::Parse(_))
    ));

    let missing = unique_temp_path("missing-cfg", "toml");
    assert!(matches!(
        load_config(Some(&missing)),
        Err(ConfigError::Io(_))
    ));

    let valid_path = unique_temp_path("valid-cfg", "toml");
    fs::write(
        &valid_path,
        "browser_safe_strategy = \"shift-left\"\n[macros]\ntk = \"thanks\"\n",
    )
    .expect("write temp config");
    let loaded = load_config(Some(&valid_path)).expect("load valid temp config");
    let _ = fs::remove_file(&valid_path);
    assert_eq!(loaded.browser_safe_strategy, BrowserSafeStrategy::ShiftLeft);
    assert_eq!(loaded.macros.get("tk").map(String::as_str), Some("thanks"));

    let bad_path = unique_temp_path("bad-cfg", "toml");
    fs::write(&bad_path, "default_profile = 123\n").expect("write bad temp config");
    let bad_res = load_config(Some(&bad_path));
    let _ = fs::remove_file(&bad_path);
    assert!(matches!(bad_res, Err(ConfigError::Parse(_))));
}

#[test]
fn serialize_config_round_trips_deterministically_and_includes_all_sections() {
    let default_cfg = DaemonConfig::default();
    let default_toml = serialize_config(&default_cfg).expect("serialize default config");
    for needle in [
        "default_profile",
        "browser_safe_strategy",
        "restore_double_tone_undo",
        "toggle_hotkey = \"ctrl+shift\"",
        "enabled_engines",
        "\"vi-telex\"",
        "[profiles]",
        "auto_en",
        "browser_safe",
        "standard_vi",
        "[macros]",
    ] {
        assert!(
            default_toml.contains(needle),
            "missing {needle} in serialized TOML:\n{default_toml}"
        );
    }
    assert_eq!(
        parse_config_str(&default_toml).expect("round-trip default config"),
        default_cfg
    );

    let mut custom = DaemonConfig {
        default_profile: AppProfile::AutoEn,
        browser_safe_strategy: BrowserSafeStrategy::ShiftLeft,
        restore_double_tone_undo: true,
        toggle_hotkey: ToggleHotkey::parse("ctrl+space").expect("ctrl+space"),
        enabled_engines: vec![ENGINE_VI_TELEX.to_string()],
        auto_en_apps: vec!["kitty".to_string(), "steam_app_*".to_string()],
        browser_safe_apps: vec!["helium".to_string()],
        standard_vi_apps: vec!["org.telegram.desktop".to_string()],
        macros: Default::default(),
    };
    custom.macros.insert("vn".to_string(), "Việt Nam".to_string());
    custom.macros.insert("dc".to_string(), "được".to_string());
    custom.macros.insert("ko".to_string(), "không".to_string());

    let toml_a = serialize_config(&custom).expect("serialize custom config 1");
    let toml_b = serialize_config(&custom).expect("serialize custom config 2");
    assert_eq!(toml_a, toml_b);

    let dc_pos = toml_a.find("dc = ").expect("macro dc");
    let ko_pos = toml_a.find("ko = ").expect("macro ko");
    let vn_pos = toml_a.find("vn = ").expect("macro vn");
    assert!(dc_pos < ko_pos && ko_pos < vn_pos);

    assert_eq!(
        parse_config_str(&toml_a).expect("round-trip custom config"),
        custom
    );
}

#[test]
fn save_config_atomic_creates_dirs_overwrites_and_leaves_no_temp_files() {
    let root = unique_temp_path("atomic-cfg", "dir");
    let cfg_path = root.join("nested").join("config.toml");

    let mut first = DaemonConfig::default();
    first.restore_double_tone_undo = true;
    first.macros.insert("ko".to_string(), "không".to_string());
    save_config_atomic(&cfg_path, &first).expect("save first config");
    assert_eq!(load_config(Some(&cfg_path)).expect("load first"), first);

    let mut second = first.clone();
    second.browser_safe_strategy = BrowserSafeStrategy::ShiftLeft;
    second.set_app_profile("helium", AppProfile::StandardVi);
    save_config_atomic(&cfg_path, &second).expect("overwrite config atomically");
    assert_eq!(load_config(Some(&cfg_path)).expect("load second"), second);

    let parent = cfg_path.parent().expect("config parent");
    let mut entries: Vec<String> = fs::read_dir(parent)
        .expect("read config dir")
        .map(|entry| entry.expect("dir entry").file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        vec![".config.toml.lock".to_string(), "config.toml".to_string()]
    );

    let mut fallback = DaemonConfig::default();
    fallback.macros.insert("stale".to_string(), "old".to_string());
    let merged = update_config_atomic(&cfg_path, &fallback, |cfg| {
        cfg.macros.insert("vn".to_string(), "Việt Nam".to_string());
    })
    .expect("update_config_atomic merges with disk");
    assert_eq!(merged.browser_safe_strategy, BrowserSafeStrategy::ShiftLeft);
    assert_eq!(merged.macros.get("ko").map(String::as_str), Some("không"));
    assert_eq!(merged.macros.get("vn").map(String::as_str), Some("Việt Nam"));
    assert!(!merged.macros.contains_key("stale"));

    let dir_target = root.join("as-dir");
    fs::create_dir_all(&dir_target).expect("create target directory");
    let err = save_config_atomic(&dir_target, &second);
    assert!(matches!(err, Err(ConfigError::Io(_))));
    let root_entries: Vec<String> = fs::read_dir(&root)
        .expect("read root dir")
        .map(|entry| entry.expect("root entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        root_entries.iter().all(|name| !name.contains(".tmp.")),
        "leftover temp files after failed atomic save: {root_entries:?}"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn daemon_config_and_window_context_set_app_profile_updates_lists_and_open_windows() {
    let mut cfg = DaemonConfig::default();
    assert!(!cfg.set_app_profile("", AppProfile::AutoEn));
    assert!(!cfg.set_app_profile("   \t ", AppProfile::StandardVi));

    assert!(cfg.set_app_profile("  KITTY  ", AppProfile::BrowserSafe));
    assert_eq!(cfg.profile_for_app("kitty"), AppProfile::BrowserSafe);
    assert!(
        cfg.auto_en_apps
            .iter()
            .all(|entry| !entry.eq_ignore_ascii_case("kitty"))
    );
    assert!(cfg.browser_safe_apps.iter().any(|entry| entry == "KITTY"));

    assert!(cfg.set_app_profile("kitty", AppProfile::StandardVi));
    assert_eq!(cfg.profile_for_app("kitty"), AppProfile::StandardVi);
    assert!(
        cfg.browser_safe_apps
            .iter()
            .all(|entry| !entry.eq_ignore_ascii_case("kitty"))
    );
    assert!(cfg.standard_vi_apps.iter().any(|entry| entry == "kitty"));

    assert!(cfg.set_app_profile("steam_app_730", AppProfile::StandardVi));
    assert_eq!(cfg.profile_for_app("steam_app_730"), AppProfile::StandardVi);
    assert_eq!(cfg.profile_for_app("steam_app_999"), AppProfile::AutoEn);
    assert!(cfg.auto_en_apps.iter().any(|entry| entry == "steam_app_*"));

    let mut ctx = WindowContext::new(DaemonConfig::default());
    ctx.apply_event(NiriEvent::WindowsChanged(vec![
        NiriWindow {
            id: WindowId(1),
            app_id: "helium".to_string(),
            title: String::new(),
            is_focused: true,
        },
        NiriWindow {
            id: WindowId(2),
            app_id: "kitty".to_string(),
            title: String::new(),
            is_focused: false,
        },
    ]));
    assert_eq!(ctx.active_profile(), AppProfile::BrowserSafe);
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);
    assert!(!ctx.restore_double_tone_undo());
    assert_eq!(ctx.config().default_profile, AppProfile::StandardVi);

    assert!(!ctx.set_app_profile("   ", AppProfile::AutoEn));
    assert!(!ctx.set_app_profile("helium", AppProfile::BrowserSafe));

    assert_eq!(ctx.cycle_active_engine(), None);
    assert!(!ctx.set_app_profile("helium", AppProfile::BrowserSafe));
    assert_eq!(ctx.active_mode(), InputMode::English);

    assert!(ctx.set_app_profile("HELIUM", AppProfile::StandardVi));
    assert_eq!(ctx.active_profile(), AppProfile::StandardVi);
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    assert!(ctx.set_app_profile("helium", AppProfile::AutoEn));
    assert_eq!(ctx.active_profile(), AppProfile::AutoEn);
    assert_eq!(ctx.active_mode(), InputMode::English);

    assert!(ctx.set_app_profile("helium", AppProfile::BrowserSafe));
    assert_eq!(ctx.active_profile(), AppProfile::BrowserSafe);
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    assert!(!ctx.set_app_profile("kitty", AppProfile::StandardVi));
    assert_eq!(ctx.active_profile(), AppProfile::BrowserSafe);
    ctx.apply_event(NiriEvent::WindowFocusChanged(Some(WindowId(2))));
    assert_eq!(ctx.active_profile(), AppProfile::StandardVi);
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    assert!(ctx.set_restore_double_tone_undo(true));
    assert!(ctx.restore_double_tone_undo());
    assert!(ctx.config().restore_double_tone_undo);
    assert!(!ctx.set_restore_double_tone_undo(true));
    assert!(ctx.set_restore_double_tone_undo(false));
    assert!(!ctx.restore_double_tone_undo());

    let alt_z = ToggleHotkey::parse("alt+z").expect("alt+z");
    assert_eq!(ctx.toggle_hotkey(), ToggleHotkey::default());
    assert!(ctx.set_toggle_hotkey(alt_z));
    assert_eq!(ctx.toggle_hotkey(), alt_z);
    assert!(!ctx.set_toggle_hotkey(alt_z));
    assert!(ctx.set_toggle_hotkey(ToggleHotkey::default()));
    assert_eq!(ctx.toggle_hotkey(), ToggleHotkey::default());
}

#[test]
fn niri_ipc_json_parser_handles_real_26_04_payloads() {
    use wayland_vinput::context::parse_niri_line;

    assert_eq!(parse_niri_line(r#"{"Ok":"Handled"}"#), None);
    assert_eq!(parse_niri_line(r#"{"Err":"unsupported"}"#), None);
    assert_eq!(parse_niri_line("   "), None);
    assert_eq!(parse_niri_line("not json"), None);

    let windows_line = r#"{"WindowsChanged":{"windows":[{"id":3,"title":"Helium","app_id":"helium","pid":1200,"workspace_id":1,"is_focused":false,"is_floating":false,"is_urgent":false,"layout":{"pos_in_scrolling_layout":[1,1]}},{"id":4,"title":"Scratch","app_id":null,"pid":1201,"workspace_id":1,"is_focused":true}]}}"#;
    assert_eq!(
        parse_niri_line(windows_line),
        Some(NiriEvent::WindowsChanged(vec![
            NiriWindow {
                id: WindowId(3),
                app_id: "helium".to_string(),
                title: "Helium".to_string(),
                is_focused: false,
            },
            NiriWindow {
                id: WindowId(4),
                app_id: String::new(),
                title: "Scratch".to_string(),
                is_focused: true,
            },
        ]))
    );

    let opened_line = r#"{"WindowOpenedOrChanged":{"window":{"id":9,"title":"Editor","app_id":"antigravity-app","is_focused":true,"workspace_id":2}}}"#;
    assert_eq!(
        parse_niri_line(opened_line),
        Some(NiriEvent::WindowOpenedOrChanged(NiriWindow {
            id: WindowId(9),
            app_id: "antigravity-app".to_string(),
            title: "Editor".to_string(),
            is_focused: true,
        }))
    );

    assert_eq!(
        parse_niri_line(r#"{"WindowFocusChanged":{"id":3}}"#),
        Some(NiriEvent::WindowFocusChanged(Some(WindowId(3))))
    );
    assert_eq!(
        parse_niri_line(r#"{"WindowFocusChanged":{"id":null}}"#),
        Some(NiriEvent::WindowFocusChanged(None))
    );
    assert_eq!(
        parse_niri_line(r#"{"WindowClosed":{"id":3}}"#),
        Some(NiriEvent::WindowClosed(WindowId(3)))
    );
    assert_eq!(
        parse_niri_line(r#"{"OverviewOpenedOrClosed":{"is_open":true}}"#),
        Some(NiriEvent::OverviewOpenedOrClosed(true))
    );
    assert_eq!(
        parse_niri_line(r#"{"OverviewOpenedOrClosed":{"is_open":false}}"#),
        Some(NiriEvent::OverviewOpenedOrClosed(false))
    );
    assert_eq!(
        parse_niri_line(r#"{"WorkspacesChanged":{"workspaces":[]}}"#),
        Some(NiriEvent::Other)
    );
}

#[test]
fn niri_ipc_socket_reassembles_partial_chunks_and_detects_eof() {
    let sock_path = unique_temp_path("niri-mock", "sock");
    let _ = fs::remove_file(&sock_path);
    let listener = UnixListener::bind(&sock_path).expect("bind mock niri socket");

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept client");
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
        let mut req = String::new();
        reader.read_line(&mut req).expect("read EventStream request");
        assert_eq!(req, "\"EventStream\"\n");

        stream
            .write_all(b"{\"Ok\":\"Handled\"}\n{\"WindowsChanged\":{\"windows\":[{\"id\":1,")
            .expect("write chunk 1");
        stream.flush().expect("flush chunk 1");
        thread::sleep(Duration::from_millis(25));

        stream
            .write_all(
                b"\"app_id\":\"helium\",\"is_focused\":true}]}}\n{\"WindowFocusChanged\":{\"id\":1}}\n{\"WorkspacesChanged\":{\"workspaces\":[]}}\n",
            )
            .expect("write chunk 2");
        stream.flush().expect("flush chunk 2");
        thread::sleep(Duration::from_millis(25));
    });

    let mut ipc = NiriIpc::connect(&sock_path).expect("connect NiriIpc");
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut saw_eof = false;

    while Instant::now() < deadline {
        let open = ipc.drain_events(&mut events).expect("drain_events");
        if !open {
            saw_eof = true;
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    server.join().expect("mock niri server thread");
    let _ = fs::remove_file(&sock_path);

    assert!(saw_eof, "expected EOF when mock server closed socket");
    assert_eq!(
        events,
        vec![
            NiriEvent::WindowsChanged(vec![NiriWindow {
                id: WindowId(1),
                app_id: "helium".to_string(),
                title: String::new(),
                is_focused: true,
            }]),
            NiriEvent::WindowFocusChanged(Some(WindowId(1))),
            NiriEvent::Other,
        ]
    );
}

#[test]
fn window_context_tracks_per_window_modes_profiles_overview_and_reload() {
    let mut ctx = WindowContext::new(DaemonConfig::default());
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);
    assert_eq!(ctx.active_profile(), AppProfile::StandardVi);
    assert_eq!(ctx.active_window_id(), None);

    let delta = ctx.apply_event(NiriEvent::WindowsChanged(vec![
        NiriWindow {
            id: WindowId(1),
            app_id: "kitty".to_string(),
            title: String::new(),
            is_focused: true,
        },
        NiriWindow {
            id: WindowId(2),
            app_id: "helium".to_string(),
            title: String::new(),
            is_focused: false,
        },
        NiriWindow {
            id: WindowId(3),
            app_id: "org.telegram.desktop".to_string(),
            title: String::new(),
            is_focused: false,
        },
    ]));
    assert_eq!(
        delta,
        ContextDelta {
            focus_changed: true,
            mode_changed: true,
        }
    );
    assert_eq!(ctx.active_window_id(), Some(WindowId(1)));
    assert_eq!(ctx.active_app_id(), "kitty");
    assert_eq!(ctx.active_profile(), AppProfile::AutoEn);
    assert_eq!(ctx.active_mode(), InputMode::English);

    assert_eq!(ctx.cycle_active_engine(), Some(ENGINE_VI_TELEX));
    assert!(!ctx.set_active_mode(InputMode::Vietnamese));
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    let delta = ctx.apply_event(NiriEvent::WindowFocusChanged(Some(WindowId(2))));
    assert_eq!(
        delta,
        ContextDelta {
            focus_changed: true,
            mode_changed: false,
        }
    );
    assert_eq!(ctx.active_app_id(), "helium");
    assert_eq!(ctx.active_profile(), AppProfile::BrowserSafe);
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    assert_eq!(ctx.cycle_active_engine(), None);

    let delta = ctx.apply_event(NiriEvent::WindowFocusChanged(Some(WindowId(3))));
    assert_eq!(
        delta,
        ContextDelta {
            focus_changed: true,
            mode_changed: true,
        }
    );
    assert_eq!(ctx.active_profile(), AppProfile::StandardVi);
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    let delta = ctx.apply_event(NiriEvent::WindowsChanged(vec![
        NiriWindow {
            id: WindowId(1),
            app_id: "kitty".to_string(),
            title: String::new(),
            is_focused: true,
        },
        NiriWindow {
            id: WindowId(2),
            app_id: "helium".to_string(),
            title: String::new(),
            is_focused: false,
        },
        NiriWindow {
            id: WindowId(3),
            app_id: "org.telegram.desktop".to_string(),
            title: String::new(),
            is_focused: false,
        },
    ]));
    assert!(delta.focus_changed);
    assert!(!delta.mode_changed);
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    ctx.apply_event(NiriEvent::WindowFocusChanged(Some(WindowId(2))));
    assert_eq!(ctx.active_mode(), InputMode::English);

    ctx.apply_event(NiriEvent::WindowFocusChanged(Some(WindowId(3))));
    let open_overview = ctx.apply_event(NiriEvent::OverviewOpenedOrClosed(true));
    assert_eq!(
        open_overview,
        ContextDelta {
            focus_changed: true,
            mode_changed: true,
        }
    );
    assert_eq!(ctx.active_mode(), InputMode::English);

    let close_overview = ctx.apply_event(NiriEvent::OverviewOpenedOrClosed(false));
    assert_eq!(
        close_overview,
        ContextDelta {
            focus_changed: false,
            mode_changed: true,
        }
    );
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    ctx.apply_event(NiriEvent::WindowClosed(WindowId(2)));
    ctx.apply_event(NiriEvent::WindowOpenedOrChanged(NiriWindow {
        id: WindowId(2),
        app_id: "helium".to_string(),
        title: String::new(),
        is_focused: true,
    }));
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    let new_cfg = parse_config_str(
        "browser_safe_strategy = \"shift-left\"\n[profiles]\nbrowser_safe = []\nauto_en = [\"helium\"]\n",
    )
    .expect("parse reload config");
    ctx.reload_config(new_cfg);
    assert_eq!(ctx.browser_safe_strategy(), BrowserSafeStrategy::ShiftLeft);
    assert_eq!(ctx.active_profile(), AppProfile::AutoEn);
    assert_eq!(ctx.active_mode(), InputMode::English);
}

#[test]
fn evdev_to_ascii_maps_letters_digits_shift_capslock_and_whitespace() {
    let (key_a, _) = char_to_key('a');
    let (key_1, _) = char_to_key('1');

    assert_eq!(evdev_to_ascii(key_a, false, false), Some('a'));
    assert_eq!(evdev_to_ascii(key_a, true, false), Some('A'));
    assert_eq!(evdev_to_ascii(key_a, false, true), Some('A'));
    assert_eq!(evdev_to_ascii(key_a, true, true), Some('a'));

    assert_eq!(evdev_to_ascii(key_1, false, false), Some('1'));
    assert_eq!(evdev_to_ascii(key_1, false, true), Some('1'));
    assert_eq!(evdev_to_ascii(key_1, true, false), Some('!'));
    assert_eq!(evdev_to_ascii(key_1, true, true), Some('!'));

    assert_eq!(evdev_to_ascii(EVDEV_SPACE, false, false), Some(' '));
    assert_eq!(evdev_to_ascii(EVDEV_TAB, false, false), Some('\t'));
    assert_eq!(evdev_to_ascii(EVDEV_ENTER, false, false), Some('\n'));
    assert_eq!(evdev_to_ascii(EVDEV_LEFT, false, false), None);
    assert_eq!(evdev_to_ascii(EVDEV_ESC, false, false), None);
}

#[test]
fn router_en_mode_passes_all_keys_directly_to_uinput() {
    let mut router = InputRouter::new(MacroTable::new());
    let (ops, _) = type_ascii_with_router(
        &mut router,
        "tuongwr ",
        InputMode::English,
        AppProfile::AutoEn,
    );

    assert!(!ops.is_empty());
    assert!(
        ops.iter()
            .all(|op| matches!(op, OutputOp::UinputKey { .. }))
    );
    assert!(!router.is_composing());
}

#[test]
fn router_vi_mode_serializes_word_on_vk_and_swallows_key_releases() {
    let mut router = InputRouter::new(MacroTable::new());
    let (ops, screen) = type_ascii_with_router(
        &mut router,
        "tuongwr ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );

    assert_eq!(screen, "tưởng ");
    assert!(!router.is_composing());
    assert!(
        ops.iter()
            .all(|op| matches!(op, OutputOp::VkDiff { browser_safe: false, .. })),
        "expected pure VkDiff stream without interleaved UinputKey, got {ops:?}"
    );
    assert!(ops.iter().any(|op| matches!(
        op,
        OutputOp::VkDiff {
            backspaces,
            browser_safe: false,
            ..
        } if *backspaces > 0
    )));
}

#[test]
fn router_browser_safe_marks_diffs_and_shortcuts_flush_to_uinput() {
    let mut router = InputRouter::new(MacroTable::new());
    let (ops, screen) = type_ascii_with_router(
        &mut router,
        "tuongwr ",
        InputMode::Vietnamese,
        AppProfile::BrowserSafe,
    );
    assert_eq!(screen, "tưởng ");
    assert!(ops.iter().any(|op| matches!(
        op,
        OutputOp::VkDiff {
            backspaces,
            browser_safe: true,
            ..
        } if *backspaces > 0
    )));

    let (key_c, _) = char_to_key('c');
    let (key_a, _) = char_to_key('a');
    let mut out = Vec::new();

    router.handle_key(
        key_a,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    router.handle_key(
        key_a,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    assert!(router.is_composing());

    let shortcuts = [
        (EVDEV_LEFTCTRL, ModifierMask::CTRL, key_c),
        (EVDEV_LEFTMETA, ModifierMask::SUPER, EVDEV_SPACE),
        (EVDEV_LEFTALT, ModifierMask::ALT, EVDEV_TAB),
    ];
    for (mod_code, mod_mask, key_code) in shortcuts {
        router.handle_key(
            key_a,
            1,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );
        router.handle_key(
            key_a,
            0,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );
        assert!(router.is_composing());

        out.clear();
        router.handle_key(
            mod_code,
            1,
            mod_mask,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );
        router.handle_key(
            key_code,
            1,
            mod_mask,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );
        router.handle_key(
            key_code,
            0,
            mod_mask,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );
        router.handle_key(
            mod_code,
            0,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );

        assert!(!router.is_composing());
        assert_eq!(
            out,
            vec![
                OutputOp::UinputKey {
                    code: mod_code,
                    value: 1,
                },
                OutputOp::UinputKey {
                    code: key_code,
                    value: 1,
                },
                OutputOp::UinputKey {
                    code: key_code,
                    value: 0,
                },
                OutputOp::UinputKey {
                    code: mod_code,
                    value: 0,
                },
            ]
        );
    }
}

#[test]
fn router_handles_shift_capslock_macros_backspace_navigation_and_mid_hold_switches() {
    let mut macros = MacroTable::new();
    macros.insert("ko", "không");
    let mut router = InputRouter::new(macros);

    let (ops, screen) = type_ascii_with_router(
        &mut router,
        "Vietej",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(screen, "Việt");
    assert!(ops.contains(&OutputOp::UinputKey {
        code: EVDEV_LEFTSHIFT,
        value: 1,
    }));
    assert!(ops.contains(&OutputOp::UinputKey {
        code: EVDEV_LEFTSHIFT,
        value: 0,
    }));

    router.flush();
    let (_, macro_screen) = type_ascii_with_router(
        &mut router,
        "ko ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(macro_screen, "không ");

    let mut reloaded_cfg = DaemonConfig::default();
    reloaded_cfg
        .macros
        .insert("dc".to_string(), "được".to_string());
    router.reload_from_config(&reloaded_cfg);
    let (_, reloaded_macro_screen) = type_ascii_with_router(
        &mut router,
        "dc ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(reloaded_macro_screen, "được ");

    let mut caps_ops = Vec::new();
    router.handle_key(
        EVDEV_CAPSLOCK,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut caps_ops,
    );
    router.handle_key(
        EVDEV_CAPSLOCK,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut caps_ops,
    );
    let (_, caps_screen) = type_ascii_with_router(
        &mut router,
        "vietej",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(caps_screen, "VIỆT");
    router.handle_key(
        EVDEV_CAPSLOCK,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut caps_ops,
    );
    router.handle_key(
        EVDEV_CAPSLOCK,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut caps_ops,
    );
    router.flush();

    let (_, mut screen) = type_ascii_with_router(
        &mut router,
        "tuongwr ",
        InputMode::Vietnamese,
        AppProfile::BrowserSafe,
    );
    assert_eq!(screen, "tưởng ");

    let mut bs_ops = Vec::new();
    router.handle_key(
        EVDEV_BACKSPACE,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::BrowserSafe,
        &mut bs_ops,
    );
    router.handle_key(
        EVDEV_BACKSPACE,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::BrowserSafe,
        &mut bs_ops,
    );
    assert_eq!(
        bs_ops,
        vec![OutputOp::VkKeyTap {
            evdev_code: EVDEV_BACKSPACE,
            shift: false,
        }]
    );
    apply_vk_ops(&bs_ops, &mut screen);
    assert_eq!(screen, "tưởng");
    assert!(router.is_composing());

    let (key_s, _) = char_to_key('s');
    let mut edit_ops = Vec::new();
    router.handle_key(
        key_s,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::BrowserSafe,
        &mut edit_ops,
    );
    router.handle_key(
        key_s,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::BrowserSafe,
        &mut edit_ops,
    );
    apply_vk_ops(&edit_ops, &mut screen);
    assert_eq!(screen, "tướng");
    assert!(matches!(
        edit_ops.as_slice(),
        [OutputOp::VkDiff {
            browser_safe: true,
            ..
        }]
    ));

    let mut nav_ops = Vec::new();
    router.handle_key(
        EVDEV_LEFT,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut nav_ops,
    );
    router.handle_key(
        EVDEV_LEFT,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut nav_ops,
    );
    assert!(!router.is_composing());
    assert_eq!(
        nav_ops,
        vec![
            OutputOp::UinputKey {
                code: EVDEV_LEFT,
                value: 1,
            },
            OutputOp::UinputKey {
                code: EVDEV_LEFT,
                value: 0,
            },
        ]
    );

    let (key_a, _) = char_to_key('a');
    let mut hold_ops = Vec::new();
    router.handle_key(
        key_a,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut hold_ops,
    );
    router.handle_key(
        key_a,
        2,
        ModifierMask::NONE,
        InputMode::English,
        AppProfile::AutoEn,
        &mut hold_ops,
    );
    router.handle_key(
        key_a,
        0,
        ModifierMask::NONE,
        InputMode::English,
        AppProfile::AutoEn,
        &mut hold_ops,
    );
    assert!(
        hold_ops
            .iter()
            .all(|op| !matches!(op, OutputOp::UinputKey { .. }))
    );

    let mut en_hold_ops = Vec::new();
    router.handle_key(
        key_a,
        1,
        ModifierMask::NONE,
        InputMode::English,
        AppProfile::AutoEn,
        &mut en_hold_ops,
    );
    router.handle_key(
        key_a,
        2,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut en_hold_ops,
    );
    router.handle_key(
        key_a,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut en_hold_ops,
    );
    assert_eq!(
        en_hold_ops,
        vec![
            OutputOp::UinputKey {
                code: key_a,
                value: 1,
            },
            OutputOp::UinputKey {
                code: key_a,
                value: 2,
            },
            OutputOp::UinputKey {
                code: key_a,
                value: 0,
            },
        ]
    );

    router.flush();
    let (_, mut bs_diff_screen) = type_ascii_with_router(
        &mut router,
        "hoaf",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(bs_diff_screen, "hoà");
    let mut tone_bs_ops = Vec::new();
    router.handle_key(
        EVDEV_BACKSPACE,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut tone_bs_ops,
    );
    router.handle_key(
        EVDEV_BACKSPACE,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut tone_bs_ops,
    );
    apply_vk_ops(&tone_bs_ops, &mut bs_diff_screen);
    assert_eq!(bs_diff_screen, "hò");
    assert_eq!(
        tone_bs_ops,
        vec![OutputOp::VkDiff {
            backspaces: 2,
            text: "ò".to_string(),
            browser_safe: false,
        }]
    );

    let mut esc_ops = Vec::new();
    assert!(router.is_composing());
    router.handle_key(
        EVDEV_ESC,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut esc_ops,
    );
    router.handle_key(
        EVDEV_ESC,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut esc_ops,
    );
    assert!(!router.is_composing());
    assert_eq!(
        esc_ops,
        vec![
            OutputOp::UinputKey {
                code: EVDEV_ESC,
                value: 1,
            },
            OutputOp::UinputKey {
                code: EVDEV_ESC,
                value: 0,
            },
        ]
    );
}

#[test]
fn router_repeated_space_after_word_stays_serialized_and_clears_undo() {
    let mut router = InputRouter::new(MacroTable::new());
    let (_, mut screen) = type_ascii_with_router(
        &mut router,
        "xin",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(screen, "xin");

    let mut ops = Vec::new();
    router.handle_key(
        EVDEV_SPACE,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut ops,
    );
    router.handle_key(
        EVDEV_SPACE,
        2,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut ops,
    );
    router.handle_key(
        EVDEV_SPACE,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut ops,
    );
    apply_vk_ops(&ops, &mut screen);
    assert_eq!(screen, "xin  ");
    assert_eq!(
        ops,
        vec![
            OutputOp::VkDiff {
                backspaces: 0,
                text: " ".to_string(),
                browser_safe: false,
            },
            OutputOp::VkKeyTap {
                evdev_code: EVDEV_SPACE,
                shift: false,
            },
        ]
    );

    let mut bs_ops = Vec::new();
    router.handle_key(
        EVDEV_BACKSPACE,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut bs_ops,
    );
    router.handle_key(
        EVDEV_BACKSPACE,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut bs_ops,
    );
    assert!(!router.is_composing());
}

#[test]
fn router_shift_enter_and_shift_tab_preserve_shift_and_order() {
    for (key_code, boundary_label) in [(EVDEV_ENTER, "Enter"), (EVDEV_TAB, "Tab")] {
        let mut router = InputRouter::new(MacroTable::new());

        let (_, screen) = type_ascii_with_router(
            &mut router,
            "xin",
            InputMode::Vietnamese,
            AppProfile::StandardVi,
        );
        assert_eq!(screen, "xin");
        assert!(router.is_composing());

        let mut ops = Vec::new();
        router.handle_key(
            EVDEV_LEFTSHIFT,
            1,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut ops,
        );
        router.handle_key(
            key_code,
            1,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut ops,
        );
        router.handle_key(
            key_code,
            2,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut ops,
        );
        router.handle_key(
            key_code,
            0,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut ops,
        );
        router.handle_key(
            EVDEV_LEFTSHIFT,
            0,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut ops,
        );

        assert!(!router.is_composing(), "Shift+{boundary_label} must commit");
        assert_eq!(
            ops,
            vec![
                OutputOp::UinputKey {
                    code: EVDEV_LEFTSHIFT,
                    value: 1,
                },
                OutputOp::VkKeyTap {
                    evdev_code: key_code,
                    shift: true,
                },
                OutputOp::VkKeyTap {
                    evdev_code: key_code,
                    shift: true,
                },
                OutputOp::UinputKey {
                    code: EVDEV_LEFTSHIFT,
                    value: 0,
                },
            ],
            "plain composing word Shift+{boundary_label} ops mismatch"
        );

        let mut bs_ops = Vec::new();
        router.handle_key(
            EVDEV_BACKSPACE,
            1,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut bs_ops,
        );
        router.handle_key(
            EVDEV_BACKSPACE,
            0,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut bs_ops,
        );
        assert!(
            !router.is_composing(),
            "Shift+{boundary_label} must clear undo stack"
        );

        let (_, mut restore_screen) = type_ascii_with_router(
            &mut router,
            "use",
            InputMode::Vietnamese,
            AppProfile::BrowserSafe,
        );
        assert_eq!(restore_screen, "ué");

        let mut restore_ops = Vec::new();
        router.handle_key(
            key_code,
            1,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::BrowserSafe,
            &mut restore_ops,
        );
        router.handle_key(
            key_code,
            0,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::BrowserSafe,
            &mut restore_ops,
        );
        assert!(!router.is_composing());
        assert_eq!(
            restore_ops,
            vec![
                OutputOp::VkDiff {
                    backspaces: 1,
                    text: "se".to_string(),
                    browser_safe: true,
                },
                OutputOp::VkKeyTap {
                    evdev_code: key_code,
                    shift: true,
                },
            ],
            "raw-restore Shift+{boundary_label} must emit VkDiff before VkKeyTap"
        );
        apply_vk_ops(&restore_ops[..1], &mut restore_screen);
        assert_eq!(restore_screen, "use");

        let mut macros = MacroTable::new();
        macros.insert("ko", "không");
        let mut macro_router = InputRouter::new(macros);
        let (_, mut macro_screen) = type_ascii_with_router(
            &mut macro_router,
            "ko",
            InputMode::Vietnamese,
            AppProfile::StandardVi,
        );
        assert_eq!(macro_screen, "ko");
        let mut macro_ops = Vec::new();
        macro_router.handle_key(
            key_code,
            1,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut macro_ops,
        );
        macro_router.handle_key(
            key_code,
            0,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut macro_ops,
        );
        assert!(!macro_router.is_composing());
        assert_eq!(
            macro_ops,
            vec![
                OutputOp::VkDiff {
                    backspaces: 1,
                    text: "hông".to_string(),
                    browser_safe: false,
                },
                OutputOp::VkKeyTap {
                    evdev_code: key_code,
                    shift: true,
                },
            ],
            "macro Shift+{boundary_label} must expand before VkKeyTap"
        );
        apply_vk_ops(&macro_ops[..1], &mut macro_screen);
        assert_eq!(macro_screen, "không");

        let mut idle_router = InputRouter::new(MacroTable::new());
        let _ = type_ascii_with_router(
            &mut idle_router,
            "xin ",
            InputMode::Vietnamese,
            AppProfile::StandardVi,
        );
        assert!(!idle_router.is_composing());

        let mut idle_ops = Vec::new();
        idle_router.handle_key(
            key_code,
            1,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut idle_ops,
        );
        idle_router.handle_key(
            key_code,
            2,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut idle_ops,
        );
        idle_router.handle_key(
            key_code,
            0,
            ModifierMask::SHIFT,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut idle_ops,
        );
        assert_eq!(
            idle_ops,
            vec![
                OutputOp::UinputKey {
                    code: key_code,
                    value: 1,
                },
                OutputOp::UinputKey {
                    code: key_code,
                    value: 2,
                },
                OutputOp::UinputKey {
                    code: key_code,
                    value: 0,
                },
            ],
            "idle Shift+{boundary_label} must pass through uinput"
        );
        let mut idle_bs = Vec::new();
        idle_router.handle_key(
            EVDEV_BACKSPACE,
            1,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut idle_bs,
        );
        idle_router.handle_key(
            EVDEV_BACKSPACE,
            0,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut idle_bs,
        );
        assert!(
            !idle_router.is_composing(),
            "idle Shift+{boundary_label} must flush previous undo stack"
        );
    }
}

#[test]
fn router_restore_double_tone_undo_config_and_reload() {
    let mut cfg = DaemonConfig {
        restore_double_tone_undo: true,
        ..DaemonConfig::default()
    };
    let mut router = InputRouter::from_config(&cfg);

    let (_, coffee_true) = type_ascii_with_router(
        &mut router,
        "coffee ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(coffee_true, "coffee ");

    let (_, loook_true) = type_ascii_with_router(
        &mut router,
        "loook ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(loook_true, "look ");

    let _ = type_ascii_with_router(
        &mut router,
        "a",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert!(router.is_composing());
    cfg.macros.insert("ko".to_string(), "không".to_string());
    router.reload_from_config(&cfg);
    assert!(!router.is_composing());
    let (_, buffer_after_macro_reload) = type_ascii_with_router(
        &mut router,
        "buffer ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(buffer_after_macro_reload, "buffer ");
    let (_, ko_after_macro_reload) = type_ascii_with_router(
        &mut router,
        "ko ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(ko_after_macro_reload, "không ");

    cfg.macros.clear();
    cfg.restore_double_tone_undo = false;
    router.reload_from_config(&cfg);
    let (_, turrn_false) = type_ascii_with_router(
        &mut router,
        "turrn ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(turrn_false, "turn ");

    let _ = type_ascii_with_router(
        &mut router,
        "a",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert!(router.is_composing());
    cfg.restore_double_tone_undo = true;
    router.sync_settings(&cfg);
    assert!(router.is_composing());
    router.flush();
    let (_, office_true) = type_ascii_with_router(
        &mut router,
        "office ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(office_true, "office ");
}

#[test]
fn cli_daemon_and_no_args_parse_and_validate() {
    assert_eq!(
        parse_slice(&[]),
        Ok(Command::Daemon {
            config: None,
            socket: None,
            stats: false,
            duration_secs: None,
        })
    );
    assert_eq!(
        parse_slice(&["daemon"]),
        Ok(Command::Daemon {
            config: None,
            socket: None,
            stats: false,
            duration_secs: None,
        })
    );
    assert_eq!(
        parse_slice(&[
            "daemon",
            "--config",
            "/tmp/custom.toml",
            "--stats",
            "--duration-secs",
            "30",
        ]),
        Ok(Command::Daemon {
            config: Some(PathBuf::from("/tmp/custom.toml")),
            socket: None,
            stats: true,
            duration_secs: Some(30),
        })
    );
    assert_eq!(
        parse_slice(&["daemon", "--duration-secs", "5", "--config", "cfg.toml"]),
        Ok(Command::Daemon {
            config: Some(PathBuf::from("cfg.toml")),
            socket: None,
            stats: false,
            duration_secs: Some(5),
        })
    );

    assert!(parse_slice(&["daemon", "--config"]).is_err());
    assert!(parse_slice(&["daemon", "--duration-secs"]).is_err());
    assert!(parse_slice(&["daemon", "--duration-secs", "0"]).is_err());
    assert!(parse_slice(&["daemon", "--duration-secs", "nope"]).is_err());
    assert!(parse_slice(&["daemon", "--bogus"]).is_err());

    let bin = env!("CARGO_BIN_EXE_wayland-vinput");
    let help = ProcessCommand::new(bin)
        .arg("--help")
        .output()
        .expect("run --help");
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).expect("UTF-8 help");
    assert!(help_text.contains("daemon"));
    assert!(help_text.contains("--config"));
}

#[test]
fn enabled_engines_config_validation_context_cycling_and_router_dispatch() {
    let defaults = DaemonConfig::default();
    assert_eq!(defaults.enabled_engines, vec![ENGINE_VI_TELEX.to_string()]);
    assert_eq!(defaults.default_enabled_engine(), Some(ENGINE_VI_TELEX));

    assert!(matches!(
        parse_config_str("enabled_engines = []\n"),
        Err(ConfigError::InvalidValue(_))
    ));
    assert!(matches!(
        parse_config_str("enabled_engines = [\"unknown-engine\"]\n"),
        Err(ConfigError::InvalidValue(_))
    ));
    assert!(matches!(
        parse_config_str("enabled_engines = [\"\"]\n"),
        Err(ConfigError::InvalidValue(_))
    ));

    let deduped = parse_config_str("enabled_engines = [\"vi-telex\", \"vi-telex\"]\n")
        .expect("deduplicated enabled_engines");
    assert_eq!(deduped.enabled_engines, vec![ENGINE_VI_TELEX.to_string()]);

    let mut cfg = DaemonConfig::default();
    assert_eq!(
        cfg.set_enabled_engines(vec![ENGINE_VI_TELEX.to_string()]),
        Ok(false)
    );
    assert!(cfg.set_enabled_engines(vec![]).is_err());
    assert!(cfg.set_enabled_engines(vec!["bogus".to_string()]).is_err());

    let mut ctx = WindowContext::new(DaemonConfig::default());
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));
    assert_eq!(ctx.enabled_engines(), &[ENGINE_VI_TELEX.to_string()]);
    assert_eq!(ctx.cycle_active_engine(), None);
    assert_eq!(ctx.active_engine(), None);
    assert_eq!(ctx.active_mode(), InputMode::English);
    assert_eq!(ctx.cycle_active_engine(), Some(ENGINE_VI_TELEX));
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));
    assert_eq!(ctx.active_mode(), InputMode::Vietnamese);

    assert_eq!(ctx.set_active_engine(Some(ENGINE_VI_TELEX)), Ok(false));
    assert_eq!(ctx.set_active_engine(None), Ok(true));
    assert_eq!(ctx.active_engine(), None);
    assert_eq!(ctx.set_active_engine(Some(ENGINE_VI_TELEX)), Ok(true));
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));
    assert!(ctx.set_active_engine(Some("unknown-engine")).is_err());
    assert_eq!(
        ctx.set_enabled_engines(vec![ENGINE_VI_TELEX.to_string()]),
        Ok(false)
    );
    assert!(ctx.set_enabled_engines(vec![]).is_err());
    assert!(!ctx.set_normalized_enabled_engines(vec![ENGINE_VI_TELEX.to_string()]));

    let mut router = InputRouter::from_config(ctx.config());
    assert!(!router.uses_candidates(Some(ENGINE_VI_TELEX)));
    assert!(!router.uses_candidates(None));
    assert_eq!(router.candidate_state(Some(ENGINE_VI_TELEX)), None);
    assert!(!router.is_composing_engine(Some(ENGINE_VI_TELEX)));

    let mut ops = Vec::new();
    let (key_a, _) = char_to_key('a');
    router.handle_key_for_engine(
        key_a,
        1,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut ops,
    );
    router.handle_key_for_engine(
        key_a,
        0,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut ops,
    );
    assert!(router.is_composing_engine(Some(ENGINE_VI_TELEX)));
    assert!(!router.is_composing_engine(None));
    assert!(!router.select_candidate(Some(ENGINE_VI_TELEX), 0, AppProfile::StandardVi, &mut ops));

    for nav_code in [103u16, 104, 106, 108, 109] {
        ops.clear();
        router.handle_key_for_engine(
            key_a,
            1,
            ModifierMask::NONE,
            Some(ENGINE_VI_TELEX),
            AppProfile::StandardVi,
            &mut ops,
        );
        router.handle_key_for_engine(
            key_a,
            0,
            ModifierMask::NONE,
            Some(ENGINE_VI_TELEX),
            AppProfile::StandardVi,
            &mut ops,
        );
        assert!(router.is_composing_engine(Some(ENGINE_VI_TELEX)));

        ops.clear();
        router.handle_key_for_engine(
            nav_code,
            1,
            ModifierMask::NONE,
            Some(ENGINE_VI_TELEX),
            AppProfile::StandardVi,
            &mut ops,
        );
        router.handle_key_for_engine(
            nav_code,
            0,
            ModifierMask::NONE,
            Some(ENGINE_VI_TELEX),
            AppProfile::StandardVi,
            &mut ops,
        );
        assert!(!router.is_composing_engine(Some(ENGINE_VI_TELEX)));
        assert_eq!(
            ops,
            vec![
                OutputOp::UinputKey {
                    code: nav_code,
                    value: 1,
                },
                OutputOp::UinputKey {
                    code: nav_code,
                    value: 0,
                },
            ]
        );
    }

    ops.clear();
    router.handle_key_for_engine(
        key_a,
        1,
        ModifierMask::NONE,
        Some("unloaded-engine"),
        AppProfile::StandardVi,
        &mut ops,
    );
    router.handle_key_for_engine(
        key_a,
        0,
        ModifierMask::NONE,
        Some("unloaded-engine"),
        AppProfile::StandardVi,
        &mut ops,
    );
    assert_eq!(
        ops,
        vec![
            OutputOp::UinputKey {
                code: key_a,
                value: 1,
            },
            OutputOp::UinputKey {
                code: key_a,
                value: 0,
            },
        ]
    );

    assert!(
        !zh_pinyin::dict::is_loaded(),
        "default vi-telex setup must never lazily load Chinese Pinyin dictionary"
    );

    let multi_cfg = parse_config_str("enabled_engines = [\"vi-telex\", \"zh-pinyin\"]\n")
        .expect("parse multi-engine config");
    assert_eq!(
        multi_cfg.enabled_engines,
        vec![ENGINE_VI_TELEX.to_string(), ENGINE_ZH_PINYIN.to_string()]
    );
    let serialized_multi = serialize_config(&multi_cfg).expect("serialize multi-engine config");
    assert_eq!(
        parse_config_str(&serialized_multi).expect("round-trip multi-engine config"),
        multi_cfg
    );

    let mut multi_ctx = WindowContext::new(multi_cfg);
    assert_eq!(multi_ctx.active_engine(), Some(ENGINE_VI_TELEX));
    assert_eq!(multi_ctx.cycle_active_engine(), Some(ENGINE_ZH_PINYIN));
    assert_eq!(multi_ctx.cycle_active_engine(), None);
    assert_eq!(multi_ctx.cycle_active_engine(), Some(ENGINE_VI_TELEX));
    assert_eq!(
        multi_ctx.set_active_engine(Some(ENGINE_ZH_PINYIN)),
        Ok(true)
    );
    assert_eq!(multi_ctx.active_engine(), Some(ENGINE_ZH_PINYIN));
    assert_eq!(
        multi_ctx.set_enabled_engines(vec![ENGINE_VI_TELEX.to_string()]),
        Ok(true)
    );
    assert_eq!(multi_ctx.active_engine(), None);
    assert!(multi_ctx.set_active_engine(Some(ENGINE_ZH_PINYIN)).is_err());
    assert!(!zh_pinyin::dict::is_loaded());
}

#[test]
fn router_non_xkb_macro_expands_via_unicode_commit_preserving_boundary() {
    let mut macros = MacroTable::new();
    macros.insert("vnd", "100₫");
    macros.insert("em", "—");
    macros.insert("dc", "được");
    macros.insert("ml", "a₫\r\nb");

    let mut router = InputRouter::new(macros);

    let (dc_ops, dc_screen) =
        type_ascii_with_router(&mut router, "dc ", InputMode::Vietnamese, AppProfile::StandardVi);
    assert_eq!(dc_screen, "được ");
    assert!(
        dc_ops
            .iter()
            .all(|op| !matches!(op, OutputOp::UnicodeCommit(_))),
        "XKB-encodable macro must stay on fast VkDiff path: {dc_ops:?}"
    );

    let mut ops = Vec::new();
    for ch in "vnd".chars() {
        let (code, shift) = char_to_key(ch);
        let mods = if shift {
            ModifierMask::SHIFT
        } else {
            ModifierMask::NONE
        };
        router.handle_key(code, 1, mods, InputMode::Vietnamese, AppProfile::StandardVi, &mut ops);
        router.handle_key(code, 0, mods, InputMode::Vietnamese, AppProfile::StandardVi, &mut ops);
    }
    ops.clear();
    router.handle_key(
        EVDEV_SPACE,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut ops,
    );
    router.handle_key(
        EVDEV_SPACE,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut ops,
    );
    assert_eq!(
        ops,
        vec![
            OutputOp::VkDiff {
                backspaces: 3,
                text: String::new(),
                browser_safe: false,
            },
            OutputOp::UnicodeCommit("100₫ ".to_string()),
        ]
    );

    ops.clear();
    for ch in "em".chars() {
        let (code, _) = char_to_key(ch);
        router.handle_key(
            code,
            1,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::BrowserSafe,
            &mut ops,
        );
        router.handle_key(
            code,
            0,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::BrowserSafe,
            &mut ops,
        );
    }
    ops.clear();
    router.handle_key(
        EVDEV_ENTER,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::BrowserSafe,
        &mut ops,
    );
    router.handle_key(
        EVDEV_ENTER,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::BrowserSafe,
        &mut ops,
    );
    assert_eq!(
        ops,
        vec![
            OutputOp::VkDiff {
                backspaces: 2,
                text: String::new(),
                browser_safe: true,
            },
            OutputOp::UnicodeCommit("—".to_string()),
            OutputOp::VkKeyTap {
                evdev_code: EVDEV_ENTER,
                shift: false,
            },
        ]
    );

    ops.clear();
    for ch in "ml".chars() {
        let (code, _) = char_to_key(ch);
        router.handle_key(
            code,
            1,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut ops,
        );
        router.handle_key(
            code,
            0,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut ops,
        );
    }
    ops.clear();
    router.handle_key(
        EVDEV_SPACE,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut ops,
    );
    router.handle_key(
        EVDEV_SPACE,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut ops,
    );
    assert_eq!(
        ops,
        vec![
            OutputOp::VkDiff {
                backspaces: 2,
                text: String::new(),
                browser_safe: false,
            },
            OutputOp::UnicodeCommit("a₫".to_string()),
            OutputOp::VkKeyTap {
                evdev_code: EVDEV_ENTER,
                shift: false,
            },
            OutputOp::UnicodeCommit("b ".to_string()),
        ]
    );
}

#[test]
fn p23_context_overview_ignores_cycle_and_layer_shell_defaults_to_english() {
    let cfg = DaemonConfig {
        enabled_engines: vec![ENGINE_VI_TELEX.to_string(), ENGINE_ZH_PINYIN.to_string()],
        ..DaemonConfig::default()
    };
    let mut ctx = WindowContext::new(cfg);
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));

    ctx.apply_event(NiriEvent::WindowsChanged(vec![
        NiriWindow {
            id: WindowId(1),
            app_id: "helium".to_string(),
            title: String::new(),
            is_focused: true,
        },
        NiriWindow {
            id: WindowId(2),
            app_id: "kitty".to_string(),
            title: String::new(),
            is_focused: false,
        },
    ]));
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));

    ctx.apply_event(NiriEvent::OverviewOpenedOrClosed(true));
    assert_eq!(ctx.active_engine(), None);
    assert_eq!(ctx.cycle_active_engine(), None);
    assert_eq!(ctx.set_active_engine(Some(ENGINE_ZH_PINYIN)), Ok(false));
    assert_eq!(ctx.set_active_engine(None), Ok(false));
    assert!(!ctx.set_active_mode(InputMode::English));
    assert!(!ctx.set_active_mode(InputMode::Vietnamese));
    assert!(ctx.set_active_engine(Some("nonexistent")).is_err());
    assert_eq!(ctx.active_engine(), None);
    ctx.apply_event(NiriEvent::OverviewOpenedOrClosed(false));
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));

    assert_eq!(ctx.cycle_active_engine(), Some(ENGINE_ZH_PINYIN));
    ctx.apply_event(NiriEvent::OverviewOpenedOrClosed(true));
    assert_eq!(ctx.cycle_active_engine(), None);
    assert_eq!(ctx.set_active_engine(Some(ENGINE_VI_TELEX)), Ok(false));
    assert!(!ctx.set_active_mode(InputMode::English));
    ctx.apply_event(NiriEvent::OverviewOpenedOrClosed(false));
    assert_eq!(ctx.active_engine(), Some(ENGINE_ZH_PINYIN));

    let launcher_open = ctx.apply_event(NiriEvent::WindowFocusChanged(None));
    assert_eq!(
        launcher_open,
        ContextDelta {
            focus_changed: true,
            mode_changed: true,
        }
    );
    assert_eq!(ctx.active_engine(), None);
    assert_eq!(ctx.active_mode(), InputMode::English);

    assert_eq!(ctx.cycle_active_engine(), Some(ENGINE_VI_TELEX));
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));

    let launcher_reopen = ctx.apply_event(NiriEvent::WindowFocusChanged(None));
    assert_eq!(
        launcher_reopen,
        ContextDelta {
            focus_changed: false,
            mode_changed: true,
        }
    );
    assert_eq!(ctx.active_engine(), None);

    let launcher_close = ctx.apply_event(NiriEvent::WindowFocusChanged(Some(WindowId(1))));
    assert_eq!(
        launcher_close,
        ContextDelta {
            focus_changed: true,
            mode_changed: true,
        }
    );
    assert_eq!(ctx.active_engine(), Some(ENGINE_ZH_PINYIN));

    ctx.apply_event(NiriEvent::WindowFocusChanged(Some(WindowId(999))));
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));
    assert_eq!(ctx.cycle_active_engine(), Some(ENGINE_ZH_PINYIN));
    assert_eq!(ctx.active_engine(), Some(ENGINE_ZH_PINYIN));
    assert_eq!(ctx.set_active_engine(None), Ok(true));
    assert_eq!(ctx.active_engine(), None);
    assert!(ctx.set_active_mode(InputMode::Vietnamese));
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));

    ctx.apply_event(NiriEvent::WindowFocusChanged(Some(WindowId(1))));
    ctx.apply_event(NiriEvent::WindowClosed(WindowId(1)));
    assert_eq!(ctx.active_engine(), None);
    ctx.apply_event(NiriEvent::WindowClosed(WindowId(2)));
    assert_eq!(ctx.active_engine(), None);
    ctx.apply_event(NiriEvent::WindowsChanged(vec![]));
    assert_eq!(ctx.active_engine(), None);
}

#[test]
fn p23_router_numpad_capslock_shift_backspace_repeat_and_deactivate() {
    let kp_always = [
        (55u16, '*'),
        (74, '-'),
        (78, '+'),
        (96, '\n'),
        (98, '/'),
    ];
    for (code, expected) in kp_always {
        assert_eq!(evdev_to_ascii_with_num_lock(code, false, false, false), Some(expected));
        assert_eq!(evdev_to_ascii_with_num_lock(code, true, false, false), Some(expected));
        assert_eq!(evdev_to_ascii_with_num_lock(code, false, false, true), Some(expected));
    }

    let kp_numlock_dependent = [
        (71u16, '7'),
        (72, '8'),
        (73, '9'),
        (75, '4'),
        (76, '5'),
        (77, '6'),
        (79, '1'),
        (80, '2'),
        (81, '3'),
        (82, '0'),
        (83, '.'),
    ];
    for (code, expected) in kp_numlock_dependent {
        assert_eq!(evdev_to_ascii(code, false, false), Some(expected));
        assert_eq!(evdev_to_ascii_with_num_lock(code, false, false, true), Some(expected));
        assert_eq!(evdev_to_ascii_with_num_lock(code, false, false, false), None);
        assert_eq!(evdev_to_ascii_with_num_lock(code, true, false, true), None);
    }

    let cfg = DaemonConfig {
        enabled_engines: vec![ENGINE_VI_TELEX.to_string(), ENGINE_ZH_PINYIN.to_string()],
        ..DaemonConfig::default()
    };
    let mut router = InputRouter::from_config(&cfg);
    assert!(!router.caps_lock());
    assert!(!router.num_lock());
    router.set_caps_lock(true);
    router.set_num_lock(true);
    assert!(router.caps_lock());
    assert!(router.num_lock());

    let mut mod_lock_ops = Vec::new();
    for lock_code in [EVDEV_CAPSLOCK, EVDEV_NUMLOCK] {
        for mods in [ModifierMask::SUPER, ModifierMask::CTRL, ModifierMask::ALT] {
            router.handle_key_for_engine(
                lock_code,
                1,
                mods,
                Some(ENGINE_VI_TELEX),
                AppProfile::StandardVi,
                &mut mod_lock_ops,
            );
            router.handle_key_for_engine(
                lock_code,
                0,
                mods,
                Some(ENGINE_VI_TELEX),
                AppProfile::StandardVi,
                &mut mod_lock_ops,
            );
        }
    }
    assert!(router.caps_lock());
    assert!(router.num_lock());

    let mut plain_lock_ops = Vec::new();
    router.handle_key_for_engine(
        EVDEV_CAPSLOCK,
        1,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut plain_lock_ops,
    );
    router.handle_key_for_engine(
        EVDEV_CAPSLOCK,
        0,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut plain_lock_ops,
    );
    router.handle_key_for_engine(
        EVDEV_NUMLOCK,
        1,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut plain_lock_ops,
    );
    router.handle_key_for_engine(
        EVDEV_NUMLOCK,
        0,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut plain_lock_ops,
    );
    assert!(!router.caps_lock());
    assert!(!router.num_lock());

    let (_, mut kp_screen) = type_ascii_with_router(
        &mut router,
        "use",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(kp_screen, "ué");
    let mut kp_enter_ops = Vec::new();
    router.handle_key_for_engine(
        96,
        1,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut kp_enter_ops,
    );
    router.handle_key_for_engine(
        96,
        2,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut kp_enter_ops,
    );
    router.handle_key_for_engine(
        96,
        0,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut kp_enter_ops,
    );
    assert_eq!(
        kp_enter_ops,
        vec![
            OutputOp::VkDiff {
                backspaces: 1,
                text: "se\n".to_string(),
                browser_safe: false,
            },
            OutputOp::VkKeyTap {
                evdev_code: EVDEV_ENTER,
                shift: false,
            },
        ]
    );
    apply_vk_ops(&kp_enter_ops, &mut kp_screen);
    assert_eq!(kp_screen, "use\n\n");

    let _ = type_ascii_with_router(
        &mut router,
        "soos",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    let mut numlock_off_ops = Vec::new();
    router.handle_key_for_engine(
        75,
        1,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut numlock_off_ops,
    );
    router.handle_key_for_engine(
        75,
        0,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut numlock_off_ops,
    );
    assert!(!router.is_composing());
    assert_eq!(
        numlock_off_ops,
        vec![
            OutputOp::UinputKey { code: 75, value: 1 },
            OutputOp::UinputKey { code: 75, value: 0 },
        ]
    );

    router.set_num_lock(true);
    let mut shift_kpdot_ops = Vec::new();
    router.handle_key_for_engine(
        83,
        1,
        ModifierMask::SHIFT,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut shift_kpdot_ops,
    );
    router.handle_key_for_engine(
        83,
        0,
        ModifierMask::SHIFT,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut shift_kpdot_ops,
    );
    assert_eq!(
        shift_kpdot_ops,
        vec![
            OutputOp::UinputKey { code: 83, value: 1 },
            OutputOp::UinputKey { code: 83, value: 0 },
        ]
    );

    let (_, mut num_screen) = type_ascii_with_router(
        &mut router,
        "soos",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(num_screen, "số");
    let mut kp1_ops = Vec::new();
    router.handle_key_for_engine(
        79,
        1,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut kp1_ops,
    );
    router.handle_key_for_engine(
        79,
        0,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut kp1_ops,
    );
    apply_vk_ops(&kp1_ops, &mut num_screen);
    assert_eq!(num_screen, "soos1");

    let mut zh_kpdot_idle_ops = Vec::new();
    for code in [81u16, 83, 79, 75] {
        router.handle_key_for_engine(
            code,
            1,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_kpdot_idle_ops,
        );
        router.handle_key_for_engine(
            code,
            0,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_kpdot_idle_ops,
        );
    }
    assert_eq!(
        zh_kpdot_idle_ops,
        vec![
            OutputOp::UinputKey { code: 81, value: 1 },
            OutputOp::UinputKey { code: 81, value: 0 },
            OutputOp::UinputKey { code: 83, value: 1 },
            OutputOp::UinputKey { code: 83, value: 0 },
            OutputOp::UinputKey { code: 79, value: 1 },
            OutputOp::UinputKey { code: 79, value: 0 },
            OutputOp::UinputKey { code: 75, value: 1 },
            OutputOp::UinputKey { code: 75, value: 0 },
        ]
    );

    let mut zh_kpdot_comp_ops = Vec::new();
    for ch in "nihao".chars() {
        let (code, _) = char_to_key(ch);
        router.handle_key_for_engine(
            code,
            1,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_kpdot_comp_ops,
        );
        router.handle_key_for_engine(
            code,
            0,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_kpdot_comp_ops,
        );
    }
    router.handle_key_for_engine(
        83,
        1,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_kpdot_comp_ops,
    );
    router.handle_key_for_engine(
        83,
        2,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_kpdot_comp_ops,
    );
    router.handle_key_for_engine(
        83,
        0,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_kpdot_comp_ops,
    );
    assert_eq!(
        zh_kpdot_comp_ops,
        vec![OutputOp::UnicodeCommit("你好.".to_string())]
    );

    let _ = type_ascii_with_router(
        &mut router,
        "xin ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert!(!router.is_composing());
    let mut shift_bs_ops = Vec::new();
    router.handle_key_for_engine(
        EVDEV_BACKSPACE,
        1,
        ModifierMask::SHIFT,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut shift_bs_ops,
    );
    router.handle_key_for_engine(
        EVDEV_BACKSPACE,
        2,
        ModifierMask::SHIFT,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut shift_bs_ops,
    );
    router.handle_key_for_engine(
        EVDEV_BACKSPACE,
        0,
        ModifierMask::SHIFT,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut shift_bs_ops,
    );
    assert_eq!(
        shift_bs_ops,
        vec![
            OutputOp::UinputKey {
                code: EVDEV_BACKSPACE,
                value: 1,
            },
            OutputOp::UinputKey {
                code: EVDEV_BACKSPACE,
                value: 2,
            },
            OutputOp::UinputKey {
                code: EVDEV_BACKSPACE,
                value: 0,
            },
        ]
    );

    let mut zh_ops = Vec::new();
    for ch in "nihao".chars() {
        let (code, _) = char_to_key(ch);
        router.handle_key_for_engine(
            code,
            1,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_ops,
        );
        router.handle_key_for_engine(
            code,
            0,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_ops,
        );
    }
    assert!(zh_ops.is_empty());

    let (key_1, _) = char_to_key('1');
    router.handle_key_for_engine(
        key_1,
        1,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_ops,
    );
    router.handle_key_for_engine(
        key_1,
        2,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_ops,
    );
    router.handle_key_for_engine(
        key_1,
        0,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_ops,
    );
    assert_eq!(zh_ops, vec![OutputOp::UnicodeCommit("你好".to_string())]);

    zh_ops.clear();
    for ch in "nihao".chars() {
        let (code, _) = char_to_key(ch);
        router.handle_key_for_engine(
            code,
            1,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_ops,
        );
        router.handle_key_for_engine(
            code,
            0,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_ops,
        );
    }
    router.handle_key_for_engine(
        EVDEV_SPACE,
        1,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_ops,
    );
    router.handle_key_for_engine(
        EVDEV_SPACE,
        2,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_ops,
    );
    router.handle_key_for_engine(
        EVDEV_SPACE,
        0,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_ops,
    );
    assert_eq!(zh_ops, vec![OutputOp::UnicodeCommit("你好".to_string())]);

    zh_ops.clear();
    for ch in "nihao".chars() {
        let (code, _) = char_to_key(ch);
        router.handle_key_for_engine(
            code,
            1,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_ops,
        );
        router.handle_key_for_engine(
            code,
            0,
            ModifierMask::NONE,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut zh_ops,
        );
    }
    router.handle_key_for_engine(
        79,
        1,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_ops,
    );
    router.handle_key_for_engine(
        79,
        0,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut zh_ops,
    );
    assert_eq!(zh_ops, vec![OutputOp::UnicodeCommit("你好".to_string())]);

    let (key_a, _) = char_to_key('a');
    let mut switch_ops = Vec::new();
    router.handle_key_for_engine(
        key_a,
        1,
        ModifierMask::NONE,
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut switch_ops,
    );
    router.deactivate_engine(
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
        &mut switch_ops,
    );
    router.handle_key_for_engine(
        key_a,
        2,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut switch_ops,
    );
    router.handle_key_for_engine(
        key_a,
        0,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut switch_ops,
    );
    assert!(
        switch_ops.is_empty(),
        "mid-hold engine switch must swallow repeats and keyup: {switch_ops:?}"
    );

    let (_, mut deact_screen) = type_ascii_with_router(
        &mut router,
        "use",
        InputMode::Vietnamese,
        AppProfile::BrowserSafe,
    );
    assert_eq!(deact_screen, "ué");
    let mut deact_ops = Vec::new();
    router.deactivate_engine(
        Some(ENGINE_VI_TELEX),
        AppProfile::BrowserSafe,
        &mut deact_ops,
    );
    assert_eq!(
        deact_ops,
        vec![OutputOp::VkDiff {
            backspaces: 1,
            text: "se".to_string(),
            browser_safe: true,
        }]
    );
    apply_vk_ops(&deact_ops, &mut deact_screen);
    assert_eq!(deact_screen, "use");
    assert!(!router.is_composing());

    let mut overlap_ops = Vec::new();
    router.handle_key_for_engine(
        key_a,
        1,
        ModifierMask::NONE,
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
        &mut overlap_ops,
    );
    overlap_ops.clear();
    router.handle_key_for_engine(
        key_a,
        1,
        ModifierMask::NONE,
        None,
        AppProfile::AutoEn,
        &mut overlap_ops,
    );
    router.handle_key_for_engine(
        key_a,
        0,
        ModifierMask::NONE,
        None,
        AppProfile::AutoEn,
        &mut overlap_ops,
    );
    assert_eq!(
        overlap_ops,
        vec![
            OutputOp::UinputKey {
                code: key_a,
                value: 1,
            },
            OutputOp::UinputKey {
                code: key_a,
                value: 0,
            },
        ]
    );
    assert!(!router.is_uinput_held(key_a));
}

#[test]
fn p23_vk_modifier_restore_and_delivery_core_keymap_sync() {
    let mut events = Vec::new();
    let mut mods = VkModifierState::new();

    let caps_only = PhysicalModState::from_shift_caps(false, true);
    mods.set_after_keymap(caps_only, |op| events.push(op));
    assert_eq!(
        events,
        vec![VkModOp::Modifiers {
            depressed: 0,
            locked: XKB_MOD_LOCK,
        }]
    );

    events.clear();
    mods.set_synthetic(true, LevelShift::Level3, |op| events.push(op));
    mods.restore_physical(caps_only, |op| events.push(op));
    assert_eq!(
        events,
        vec![
            VkModOp::Key {
                evdev_code: EVDEV_LEFTSHIFT,
                state: 1,
            },
            VkModOp::Key {
                evdev_code: EVDEV_RIGHTALT,
                state: 1,
            },
            VkModOp::Modifiers {
                depressed: (1 << 0) | LevelShift::Level3.xkb_mod_mask(),
                locked: 0,
            },
            VkModOp::Key {
                evdev_code: EVDEV_RIGHTALT,
                state: 0,
            },
            VkModOp::Key {
                evdev_code: EVDEV_LEFTSHIFT,
                state: 0,
            },
            VkModOp::Modifiers {
                depressed: 0,
                locked: XKB_MOD_LOCK,
            },
        ]
    );

    events.clear();
    let caps_and_shift = PhysicalModState::from_shift_caps(true, true);
    mods.set_synthetic(false, LevelShift::Base, |op| events.push(op));
    mods.restore_physical(caps_and_shift, |op| events.push(op));
    assert_eq!(
        events,
        vec![
            VkModOp::Modifiers {
                depressed: 0,
                locked: 0,
            },
            VkModOp::Modifiers {
                depressed: ModifierMask::SHIFT.xkb_mods_depressed(),
                locked: XKB_MOD_LOCK,
            },
        ]
    );

    events.clear();
    let shift_only = PhysicalModState::from_shift_caps(true, false);
    mods.set_synthetic(true, LevelShift::Base, |op| events.push(op));
    mods.restore_physical(shift_only, |op| events.push(op));
    assert_eq!(
        events,
        vec![
            VkModOp::Key {
                evdev_code: EVDEV_LEFTSHIFT,
                state: 1,
            },
            VkModOp::Modifiers {
                depressed: ModifierMask::SHIFT.xkb_mods_depressed(),
                locked: 0,
            },
            VkModOp::Key {
                evdev_code: EVDEV_LEFTSHIFT,
                state: 0,
            },
            VkModOp::Modifiers {
                depressed: ModifierMask::SHIFT.xkb_mods_depressed(),
                locked: 0,
            },
        ]
    );

    events.clear();
    mods.restore_physical(caps_and_shift, |op| events.push(op));
    events.clear();
    mods.on_drop(|op| events.push(op));
    assert_eq!(
        events,
        vec![VkModOp::Modifiers {
            depressed: 0,
            locked: XKB_MOD_LOCK,
        }]
    );

    #[derive(Default)]
    struct MockStaticVk {
        log: Vec<String>,
    }

    impl StaticVkBackend for MockStaticVk {
        fn sync_keymap(&mut self, phys: PhysicalModState) -> Result<(), InjectorError> {
            self.log
                .push(format!("sync:{}:{}", phys.depressed_mask(), phys.locked_mask()));
            Ok(())
        }

        fn emit_diff(
            &mut self,
            backspaces: usize,
            text: &str,
            phys: PhysicalModState,
        ) -> Result<(), InjectorError> {
            self.log.push(format!(
                "diff:{backspaces}:{text}:{}:{}",
                phys.depressed_mask(),
                phys.locked_mask()
            ));
            Ok(())
        }

        fn emit_browser_safe_diff(
            &mut self,
            backspaces: usize,
            text: &str,
            _strategy: BrowserSafeStrategy,
            phys: PhysicalModState,
        ) -> Result<(), InjectorError> {
            self.log.push(format!(
                "bsdiff:{backspaces}:{text}:{}:{}",
                phys.depressed_mask(),
                phys.locked_mask()
            ));
            Ok(())
        }

        fn emit_key_tap(
            &mut self,
            evdev_code: u16,
            shift: bool,
            phys: PhysicalModState,
        ) -> Result<(), InjectorError> {
            self.log.push(format!(
                "tap:{evdev_code}:{shift}:{}:{}",
                phys.depressed_mask(),
                phys.locked_mask()
            ));
            Ok(())
        }

        fn roundtrip(&mut self) -> Result<(), InjectorError> {
            self.log.push("vi_rt".to_string());
            Ok(())
        }
    }

    struct MockUnicodeVk {
        log: Vec<String>,
    }

    impl UnicodeVkBackend for MockUnicodeVk {
        fn connect() -> Result<Self, InjectorError> {
            Ok(Self {
                log: vec!["u_connect".to_string()],
            })
        }

        fn emit_text(&mut self, text: &str) -> Result<(), InjectorError> {
            self.log.push(format!("u_emit:{text}"));
            Ok(())
        }

        fn roundtrip(&mut self) -> Result<(), InjectorError> {
            self.log.push("u_rt".to_string());
            Ok(())
        }
    }

    let mut core: DeliveryCore<MockStaticVk, MockUnicodeVk> =
        DeliveryCore::new(MockStaticVk::default());
    assert!(!core.is_vi_keymap_synced());

    core.emit_vk_diff(0, "a", false, BrowserSafeStrategy::SpaceBackspace, caps_only)
        .expect("first diff");
    core.emit_vk_diff(1, "á", false, BrowserSafeStrategy::SpaceBackspace, caps_only)
        .expect("second diff");
    assert!(core.is_vi_keymap_synced());
    assert_eq!(
        core.vi_vk().log,
        vec!["sync:0:2", "diff:0:a:0:2", "diff:1:á:0:2"]
    );

    core.on_uinput_key();
    assert!(!core.is_vi_keymap_synced());
    core.emit_vk_key_tap(EVDEV_ENTER, true, shift_only)
        .expect("key tap after uinput");
    assert!(core.is_vi_keymap_synced());
    assert_eq!(
        core.vi_vk().log[3..],
        vec!["sync:1:0", "tap:28:true:1:0"]
    );

    core.emit_unicode_commit("你好", caps_and_shift)
        .expect("unicode commit");
    assert!(!core.is_vi_keymap_synced());
    assert_eq!(
        core.unicode_vk().expect("lazy unicode vk").log,
        vec!["u_connect", "u_emit:你好", "u_rt"]
    );
    assert_eq!(core.vi_vk().log[5..], vec!["vi_rt"]);

    core.emit_vk_diff(
        0,
        "c",
        false,
        BrowserSafeStrategy::Direct,
        PhysicalModState::default(),
    )
    .expect("lazy re-sync after unicode commit");
    assert!(core.is_vi_keymap_synced());

    core.on_focus_changed();
    assert!(!core.is_vi_keymap_synced());
    core.emit_vk_diff(0, "b", false, BrowserSafeStrategy::SpaceBackspace, PhysicalModState::default())
        .expect("diff after focus/overview close");
    assert!(core.is_vi_keymap_synced());

    core.on_engine_changed();
    assert!(!core.is_vi_keymap_synced());

    let mut barrier_core: DeliveryCore<MockStaticVk, MockUnicodeVk> =
        DeliveryCore::new(MockStaticVk::default());
    let mut batch1 = vec![OutputOp::VkDiff {
        backspaces: 1,
        text: "se".to_string(),
        browser_safe: false,
    }];
    let mut batch2 = vec![OutputOp::UinputKey {
        code: EVDEV_LEFTCTRL,
        value: 0,
    }];
    let mut uinput_log = Vec::new();
    let s1 = barrier_core
        .dispatch_ops(
            &mut batch1,
            BrowserSafeStrategy::SpaceBackspace,
            caps_only,
            |code, value| {
                uinput_log.push((code, value));
                Ok(())
            },
        )
        .expect("dispatch batch1");
    let s2 = barrier_core
        .dispatch_ops(
            &mut batch2,
            BrowserSafeStrategy::SpaceBackspace,
            caps_only,
            |code, value| {
                uinput_log.push((code, value));
                Ok(())
            },
        )
        .expect("dispatch batch2");
    assert_eq!(s1.vk_diffs, 1);
    assert_eq!(s2.uinput_events, 1);
    assert_eq!(uinput_log, vec![(EVDEV_LEFTCTRL, 0)]);
    assert!(!barrier_core.is_vi_keymap_synced());
    assert_eq!(
        barrier_core.vi_vk().log,
        vec!["sync:0:2", "diff:1:se:0:2", "vi_rt"]
    );
}

#[test]
fn p26_multi_compositor_parsers_and_window_list() {
    use wayland_vinput::compositor::{
        encode_sway_ipc_message, parse_hex_window_id, parse_hyprland_clients_json,
        parse_hyprland_event_line, parse_sway_tree_json, parse_sway_window_event_json,
    };
    use wayland_vinput::types::WindowId;

    assert_eq!(parse_hex_window_id("0x55a1bc"), Some(WindowId(0x55a1bc)));
    assert_eq!(parse_hex_window_id("55a1bc"), Some(WindowId(0x55a1bc)));
    assert_eq!(parse_hex_window_id(""), None);

    let hypr_clients = r#"[
        {"address": "0x10", "class": "kitty"},
        {"address": "0x20", "class": "", "initialClass": "firefox"}
    ]"#;
    let hypr_active = r#"{"address": "0x20"}"#;
    let hypr_wins = parse_hyprland_clients_json(hypr_clients, Some(hypr_active))
        .expect("parse hyprland clients");
    assert_eq!(hypr_wins.len(), 2);
    assert_eq!(hypr_wins[0].app_id, "kitty");
    assert!(!hypr_wins[0].is_focused);
    assert_eq!(hypr_wins[1].app_id, "firefox");
    assert!(hypr_wins[1].is_focused);

    assert_eq!(
        parse_hyprland_event_line("openwindow>>30,1,org.telegram.desktop,Telegram"),
        Some(NiriEvent::WindowOpenedOrChanged(NiriWindow {
            id: WindowId(0x30),
            app_id: "org.telegram.desktop".to_string(),
            title: "Telegram".to_string(),
            is_focused: false,
        }))
    );
    assert_eq!(
        parse_hyprland_event_line("activewindowv2>>30"),
        Some(NiriEvent::WindowFocusChanged(Some(WindowId(0x30))))
    );
    assert_eq!(
        parse_hyprland_event_line("activewindowv2>>"),
        Some(NiriEvent::WindowFocusChanged(None))
    );
    assert_eq!(
        parse_hyprland_event_line("closewindow>>30"),
        Some(NiriEvent::WindowClosed(WindowId(0x30)))
    );

    let sway_tree = r#"{
        "id": 1,
        "type": "root",
        "nodes": [{
            "id": 2,
            "type": "output",
            "nodes": [{
                "id": 3,
                "type": "workspace",
                "nodes": [
                    {"id": 10, "type": "con", "app_id": "foot", "focused": false, "pid": 100},
                    {"id": 11, "type": "con", "app_id": null, "window_properties": {"class": "Code"}, "focused": true, "pid": 101}
                ],
                "floating_nodes": [
                    {"id": 12, "type": "floating_con", "app_id": "firefox", "focused": false, "pid": 102}
                ]
            }]
        }]
    }"#;
    let sway_wins = parse_sway_tree_json(sway_tree).expect("parse sway tree");
    assert_eq!(sway_wins.len(), 3);
    assert_eq!(sway_wins[0].app_id, "foot");
    assert_eq!(sway_wins[1].app_id, "Code");
    assert!(sway_wins[1].is_focused);
    assert_eq!(sway_wins[2].app_id, "firefox");

    let sway_focus = r#"{"change":"focus","container":{"id":12,"type":"floating_con","app_id":"firefox","focused":true,"pid":102}}"#;
    assert_eq!(
        parse_sway_window_event_json(sway_focus),
        Some(NiriEvent::WindowOpenedOrChanged(NiriWindow {
            id: WindowId(12),
            app_id: "firefox".to_string(),
            title: String::new(),
            is_focused: true,
        }))
    );
    let sway_close = r#"{"change":"close","container":{"id":12,"type":"floating_con"}}"#;
    assert_eq!(
        parse_sway_window_event_json(sway_close),
        Some(NiriEvent::WindowClosed(WindowId(12)))
    );

    let framed = encode_sway_ipc_message(4, b"hi");
    assert_eq!(&framed[..6], b"i3-ipc");
    assert_eq!(u32::from_le_bytes([framed[6], framed[7], framed[8], framed[9]]), 2);
    assert_eq!(u32::from_le_bytes([framed[10], framed[11], framed[12], framed[13]]), 4);
    assert_eq!(&framed[14..], b"hi");

    let mut ctx = WindowContext::new(DaemonConfig::default());
    ctx.apply_event(NiriEvent::WindowsChanged(sway_wins));
    let listed = ctx.list_windows();
    assert_eq!(listed.len(), 3);
    assert!(listed[0].is_focused);
    assert_eq!(listed[0].app_id, "Code");
}

#[test]
fn p29_router_escape_nav_restores_invalid_vi_and_shift_backspace_preserves_shift() {
    let mut router = InputRouter::new(MacroTable::new());
    let mut out = Vec::new();
    let mut screen = String::new();

    for ch in ['u', 's', 'e'] {
        let (code, _) = char_to_key(ch);
        router.handle_key(
            code,
            1,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );
        router.handle_key(
            code,
            0,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );
    }
    apply_vk_ops(&out, &mut screen);
    assert_eq!(screen, "ué");
    out.clear();

    router.handle_key(
        EVDEV_ESC,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    assert!(
        out.iter().any(|op| matches!(op, OutputOp::VkDiff { backspaces: 1, text, .. } if text == "se")),
        "Escape should restore invalid intermediate 'ué' -> 'use': {out:?}"
    );
    assert!(
        out.iter().any(|op| matches!(op, OutputOp::UinputKey { code, value: 1 } if *code == EVDEV_ESC)),
        "Escape must still be forwarded to uinput: {out:?}"
    );

    out.clear();
    screen.clear();
    for ch in ['t', 'i', 'e', 'e', 'n', 'g', 's'] {
        let (code, _) = char_to_key(ch);
        router.handle_key(
            code,
            1,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );
        router.handle_key(
            code,
            0,
            ModifierMask::NONE,
            InputMode::Vietnamese,
            AppProfile::StandardVi,
            &mut out,
        );
    }
    apply_vk_ops(&out, &mut screen);
    assert_eq!(screen, "tiếng");
    out.clear();

    router.handle_key(
        EVDEV_LEFT,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    assert!(
        !out.iter().any(|op| matches!(op, OutputOp::VkDiff { .. })),
        "Left on valid Vietnamese syllable 'tiếng' must not alter it: {out:?}"
    );
    assert!(
        out.iter().any(|op| matches!(op, OutputOp::UinputKey { code, value: 1 } if *code == EVDEV_LEFT)),
        "Left must still be forwarded to uinput: {out:?}"
    );

    out.clear();
    let (code_a, _) = char_to_key('a');
    router.handle_key(
        code_a,
        1,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    router.handle_key(
        code_a,
        0,
        ModifierMask::NONE,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    out.clear();

    router.handle_key(
        EVDEV_BACKSPACE,
        1,
        ModifierMask::SHIFT,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    assert!(
        out.iter().any(|op| matches!(op, OutputOp::VkKeyTap { evdev_code, shift: true } if *evdev_code == EVDEV_BACKSPACE)),
        "Shift+Backspace while composing must preserve shift=true: {out:?}"
    );

    out.clear();
    let mut punct_router = InputRouter::new(MacroTable::new());
    let (ops_punct, punct_screen) = type_ascii_with_router(
        &mut punct_router,
        "chaof, banj. ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(punct_screen, "chào, bạn. ");
    assert!(
        !ops_punct.iter().any(|op| matches!(op, OutputOp::UinputKey { .. })),
        "comma+space and period+space must stay on VK without uinput keymap churn: {ops_punct:?}"
    );

    out.clear();
    for ch in ['u', 's', 'e'] {
        let (code, _) = char_to_key(ch);
        router.handle_key(code, 1, ModifierMask::NONE, InputMode::Vietnamese, AppProfile::StandardVi, &mut out);
        router.handle_key(code, 0, ModifierMask::NONE, InputMode::Vietnamese, AppProfile::StandardVi, &mut out);
    }
    out.clear();
    router.handle_key(
        EVDEV_ENTER,
        1,
        ModifierMask::CTRL,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    assert!(
        out.iter().any(|op| matches!(op, OutputOp::VkDiff { backspaces: 1, text, .. } if text == "se")),
        "Ctrl+Enter must deactivate and restore invalid intermediate 'ué' -> 'use': {out:?}"
    );

    let mut raw_router = InputRouter::new(MacroTable::new());
    let (_, mut raw_screen) = type_ascii_with_router(
        &mut raw_router,
        "docs ",
        InputMode::Vietnamese,
        AppProfile::StandardVi,
    );
    assert_eq!(raw_screen, "dóc ");

    out.clear();
    raw_router.handle_key(
        EVDEV_BACKSPACE,
        1,
        ModifierMask::ALT,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    raw_router.handle_key(
        EVDEV_BACKSPACE,
        0,
        ModifierMask::ALT,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    apply_vk_ops(&out, &mut raw_screen);
    assert_eq!(raw_screen, "docs ");
    assert!(
        !out.iter().any(|op| matches!(op, OutputOp::UinputKey { .. })),
        "Alt+Backspace restoring a transformed word must be swallowed: {out:?}"
    );

    out.clear();
    raw_router.handle_key(
        EVDEV_BACKSPACE,
        1,
        ModifierMask::ALT,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    assert_eq!(
        out,
        vec![OutputOp::UinputKey {
            code: EVDEV_BACKSPACE,
            value: 1
        }],
        "second Alt+Backspace on already-raw word must pass through to uinput"
    );

    out.clear();
    raw_router.handle_key(
        EVDEV_SPACE,
        1,
        ModifierMask::SHIFT,
        InputMode::Vietnamese,
        AppProfile::StandardVi,
        &mut out,
    );
    assert_eq!(
        out,
        vec![OutputOp::UinputKey {
            code: EVDEV_SPACE,
            value: 1
        }],
        "idle Shift+Space must preserve Shift via uinput"
    );
}
