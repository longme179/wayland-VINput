#![cfg(feature = "gui")]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Location, Modifiers};
use wayland_vinput::config::DaemonConfig;
use wayland_vinput::engines::{ENGINE_VI_TELEX, ENGINE_ZH_PINYIN};
use wayland_vinput::gui::diagnostics::{
    DiagnosticsSnapshot, OpenWindow, ServiceInfo, filter_picker_windows, format_diagnostics_text,
    format_rss_kb, format_service_summary, simulate_in_process,
};
use wayland_vinput::gui::niri_conflict::find_niri_hotkey_conflict;
use wayland_vinput::gui::prefs::{
    GuiPrefs, ThemePreference, load_gui_prefs, load_gui_theme, save_gui_prefs_atomic,
    save_gui_theme_atomic,
};
use wayland_vinput::gui::recorder::{RecorderOutcome, ShortcutRecorder};
use wayland_vinput::gui::validation::{
    SETTINGS_APP_ID, app_pattern_error, export_macros_text, format_macro_preview,
    is_strict_telex_undo, macro_trigger_error, merge_office_starter_macros, parse_import_macros,
    remove_app_pattern, remove_macro, restore_double_tone_for_strict_undo, set_macro,
    toggle_enabled_engine,
};
use wayland_vinput::hotkey::ToggleHotkey;
use wayland_vinput::installer::{InstallOptions, UninstallOptions, install_user, uninstall_user};
use wayland_vinput::types::AppProfile;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(prefix: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "vinput_gui_test_{prefix}_{}_{}",
        std::process::id(),
        seq
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn gui_prefs_round_trip_and_fallback() {
    let dir = temp_dir("prefs");
    let path = dir.join("gui.json");
    assert_eq!(load_gui_theme(Some(&path)), ThemePreference::System);

    save_gui_theme_atomic(ThemePreference::Dark, Some(&path)).expect("save dark");
    assert_eq!(load_gui_theme(Some(&path)), ThemePreference::Dark);

    save_gui_theme_atomic(ThemePreference::Light, Some(&path)).expect("save light");
    assert_eq!(load_gui_theme(Some(&path)), ThemePreference::Light);

    let custom = GuiPrefs {
        theme: ThemePreference::Dark,
        show_mode_popup: false,
        show_mode_popup_on_focus_change: true,
    };
    save_gui_prefs_atomic(custom, Some(&path)).expect("save full prefs");
    assert_eq!(load_gui_prefs(Some(&path)), custom);
    save_gui_theme_atomic(ThemePreference::Light, Some(&path)).expect("theme preserves popup flags");
    assert_eq!(
        load_gui_prefs(Some(&path)),
        GuiPrefs {
            theme: ThemePreference::Light,
            show_mode_popup: false,
            show_mode_popup_on_focus_change: true,
        }
    );

    fs::write(&path, "{not valid json").expect("corrupt file");
    assert_eq!(load_gui_theme(Some(&path)), ThemePreference::System);
    assert_eq!(load_gui_prefs(Some(&path)), GuiPrefs::default());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn validation_macros_patterns_and_engines() {
    assert!(macro_trigger_error("").is_some());
    assert!(macro_trigger_error(";").is_some());
    assert!(macro_trigger_error("việt").is_some());
    assert!(macro_trigger_error("ko space").is_some());
    assert!(macro_trigger_error("ko").is_none());
    assert!(macro_trigger_error("q1").is_none());
    assert!(macro_trigger_error(";sig").is_none());
    assert!(macro_trigger_error("/date").is_none());
    assert!(macro_trigger_error(":mail").is_none());

    assert_eq!(
        format_macro_preview("ko", "không"),
        "ko → không · Ko → Không · KO → KHÔNG"
    );
    assert_eq!(format_macro_preview("k", "không"), "k → không · K → Không");
    assert_eq!(format_macro_preview(";sig", "Line 1\nLine 2"), ";sig → Line 1 ↵ Line 2");

    let mut cfg = DaemonConfig::default();
    let (k, v) = set_macro(&mut cfg, " VN ", " Việt Nam ").expect("set macro");
    assert_eq!(k, "vn");
    assert_eq!(v, "Việt Nam");
    assert!(remove_macro(&mut cfg, "VN"));
    assert!(!remove_macro(&mut cfg, "vn"));

    let added_starter = merge_office_starter_macros(&mut cfg);
    assert!(added_starter >= 9);
    assert_eq!(merge_office_starter_macros(&mut cfg), 0);

    let exported = export_macros_text(&cfg);
    let reparsed = parse_import_macros(&exported);
    assert_eq!(reparsed.len(), cfg.macros.len());

    let mixed_import = parse_import_macros(
        "# UniKey + TOML\n[macros]\nđã: bỏ qua dòng UTF-8 không hợp lệ\n—\nko:không\n;sig:Trân trọng,\\nLong\n:mail:user@company.com\n\"/date\" = \"{date}\"\n",
    );
    assert_eq!(
        mixed_import,
        vec![
            ("ko".to_string(), "không".to_string()),
            (";sig".to_string(), "Trân trọng,\nLong".to_string()),
            (":mail".to_string(), "user@company.com".to_string()),
            ("/date".to_string(), "{date}".to_string()),
        ]
    );

    let mut minimal_cfg = DaemonConfig {
        browser_safe_apps: vec!["firefox".to_string()],
        ..DaemonConfig::default()
    };
    assert!(minimal_cfg.merge_office_browser_safe_defaults() > 10);
    assert_eq!(minimal_cfg.merge_office_browser_safe_defaults(), 0);
    assert_eq!(minimal_cfg.profile_for_app("chrome-abc123-Default"), AppProfile::BrowserSafe);
    assert_eq!(minimal_cfg.profile_for_app("Slack"), AppProfile::BrowserSafe);
    assert_eq!(minimal_cfg.profile_for_app("org.mozilla.firefox"), AppProfile::BrowserSafe);

    assert!(app_pattern_error("").is_some());
    assert!(app_pattern_error("*").is_some());
    assert!(app_pattern_error("org.*.firefox").is_some());
    assert!(app_pattern_error("org.mozilla.*").is_none());

    assert!(cfg.set_app_profile("firefox", AppProfile::BrowserSafe));
    assert!(remove_app_pattern(&mut cfg, "FIREFOX", AppProfile::BrowserSafe));

    let both = toggle_enabled_engine(&[ENGINE_VI_TELEX.to_string()], ENGINE_ZH_PINYIN, true)
        .expect("enable zh");
    assert_eq!(both, vec![ENGINE_VI_TELEX, ENGINE_ZH_PINYIN]);
    assert!(toggle_enabled_engine(&[ENGINE_VI_TELEX.to_string()], ENGINE_VI_TELEX, false).is_err());

    assert!(is_strict_telex_undo(false));
    assert!(!is_strict_telex_undo(true));
    assert!(!restore_double_tone_for_strict_undo(true));
    assert!(restore_double_tone_for_strict_undo(false));
    assert_eq!(
        is_strict_telex_undo(DaemonConfig::default().restore_double_tone_undo),
        true
    );
}

#[test]
fn niri_kdl_conflict_detection_respects_comments_and_includes() {
    let dir = temp_dir("niri");
    let inc = dir.join("binds.kdl");
    let root = dir.join("config.kdl");

    fs::write(
        &inc,
        r#"
binds {
    // Mod+Space { spawn "ignored"; }
    /- Ctrl+Space { spawn "slashdash"; }
    /* Alt+Z { spawn "block-comment"; } */
    Ctrl+Shift+Space { spawn "other"; }
    Mod+Space { toggle-overview; }
}
"#,
    )
    .expect("write inc");
    fs::write(&root, "include \"binds.kdl\"\n").expect("write root");

    let super_space = ToggleHotkey::parse("super+space").expect("parse");
    let conflict = find_niri_hotkey_conflict(&super_space, Some(&root));
    assert!(
        conflict
            .as_deref()
            .is_some_and(|msg| msg.contains("Mod+Space") && msg.contains("binds.kdl")),
        "unexpected conflict: {conflict:?}"
    );

    let ctrl_space = ToggleHotkey::parse("ctrl+space").expect("parse");
    assert!(find_niri_hotkey_conflict(&ctrl_space, Some(&root)).is_none());

    let alt_z = ToggleHotkey::parse("alt+z").expect("parse");
    assert!(find_niri_hotkey_conflict(&alt_z, Some(&root)).is_none());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn shortcut_recorder_handles_modifier_chord_key_chord_and_cancel() {
    let mut rec = ShortcutRecorder::default();
    rec.start();
    assert!(rec.is_active());

    let out = rec.on_key_press(&Key::Named(Named::Alt), Location::Left, Modifiers::ALT);
    assert_eq!(out, RecorderOutcome::Preview(vec!["Alt".to_string()]));

    let out = rec.on_key_press(
        &Key::Named(Named::Shift),
        Location::Left,
        Modifiers::ALT | Modifiers::SHIFT,
    );
    assert_eq!(
        out,
        RecorderOutcome::Preview(vec!["Alt".to_string(), "Shift".to_string()])
    );

    let _ = rec.on_key_release(&Key::Named(Named::Shift), Location::Left);
    let out = rec.on_key_release(&Key::Named(Named::Alt), Location::Left);
    assert!(matches!(
        out,
        RecorderOutcome::Commit { ref hotkey, .. } if hotkey.to_string() == "alt+shift"
    ));
    assert!(!rec.is_active());

    rec.start();
    let out = rec.on_key_press(
        &Key::Named(Named::Space),
        Location::Standard,
        Modifiers::CTRL,
    );
    assert!(matches!(
        out,
        RecorderOutcome::Commit { ref hotkey, .. } if hotkey.to_string() == "ctrl+space"
    ));

    rec.start();
    let out = rec.on_key_press(&Key::Named(Named::Escape), Location::Standard, Modifiers::empty());
    assert_eq!(out, RecorderOutcome::Cancel);
    assert!(!rec.is_active());
}

#[test]
fn diagnostics_formatting_filter_and_in_process_simulate() {
    let filtered = filter_picker_windows(vec![
        OpenWindow {
            app_id: SETTINGS_APP_ID.to_string(),
            title: "VINput Settings".to_string(),
            is_focused: true,
        },
        OpenWindow {
            app_id: "firefox".to_string(),
            title: "Browser".to_string(),
            is_focused: false,
        },
    ]);
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].app_id, "firefox");

    assert_eq!(format_rss_kb(None), "n/a");
    assert_eq!(format_rss_kb(Some(512)), "512 KB");
    assert_eq!(format_rss_kb(Some(2048)), "2.0 MB");

    let diag = DiagnosticsSnapshot {
        daemon: ServiceInfo {
            unit: "wayland-vinput.service".to_string(),
            active_state: "active".to_string(),
            sub_state: "running".to_string(),
            pid: Some(1234),
            rss_kb: Some(4096),
        },
        tray: ServiceInfo {
            unit: "wayland-vinput-tray.service".to_string(),
            active_state: "active".to_string(),
            sub_state: "running".to_string(),
            pid: None,
            rss_kb: None,
        },
        socket_path: PathBuf::from("/tmp/vinput.sock"),
        socket_exists: true,
        config_path: PathBuf::from("/tmp/config.toml"),
        config_exists: false,
    };
    assert_eq!(
        format_service_summary(&diag.daemon),
        "active (running) · PID 1234 · 4.0 MB"
    );
    let text = format_diagnostics_text(&diag, None, &ToggleHotkey::default());
    assert!(text.contains("VINput Diagnostics"));
    assert!(text.contains("Live state: offline"));

    let cfg = DaemonConfig::default();
    let vi_out = simulate_in_process(ENGINE_VI_TELEX, "tieengs Vieetj ", &cfg).expect("vi sim");
    assert!(vi_out.contains("final: tiếng Việt "));

    let zh_out = simulate_in_process(ENGINE_ZH_PINYIN, "nihao1", &cfg).expect("zh sim");
    assert!(zh_out.contains("final: 你好"));
}

#[test]
fn self_contained_installer_and_uninstaller_round_trip() {
    let home = temp_dir("install_home");
    let fake_bin = home.join("source-wayland-vinput");
    fs::write(&fake_bin, b"#!/bin/sh\necho ok\n").expect("write fake bin");

    let legacy_gui = home.join(".local/share/wayland-vinput/gui/wayland_vinput_gui.py");
    fs::create_dir_all(legacy_gui.parent().expect("parent")).expect("mkdir legacy");
    fs::write(&legacy_gui, "legacy").expect("write legacy");

    let cfg_file = home.join(".config/wayland-vinput/config.toml");
    fs::create_dir_all(cfg_file.parent().expect("parent")).expect("mkdir cfg");
    fs::write(&cfg_file, "default_profile = \"auto-en\"\n").expect("write cfg");

    let install_msg = install_user(&InstallOptions {
        skip_systemd: true,
        home_override: Some(home.clone()),
        xdg_data_override: Some(home.join(".local/share")),
        xdg_config_override: Some(home.join(".config")),
        source_exe_override: Some(fake_bin.clone()),
    })
    .expect("install_user");
    assert!(install_msg.contains("Installed wayland-vinput"));

    assert!(home.join(".local/bin/wayland-vinput").is_file());
    assert!(home.join(".local/share/applications/wayland-vinput.desktop").is_file());
    assert!(home.join(".local/share/icons/hicolor/scalable/apps/wayland-vinput.svg").is_file());
    assert!(home.join(".local/share/wayland-vinput/99-wayland-vinput.rules").is_file());
    assert!(home.join(".config/systemd/user/wayland-vinput.service").is_file());
    assert!(home.join(".config/systemd/user/wayland-vinput-tray.service").is_file());
    assert!(!legacy_gui.exists());

    let uninstall_msg = uninstall_user(&UninstallOptions {
        purge_config: false,
        skip_systemd: true,
        home_override: Some(home.clone()),
        xdg_data_override: Some(home.join(".local/share")),
        xdg_config_override: Some(home.join(".config")),
    })
    .expect("uninstall_user");
    assert!(uninstall_msg.contains("Removed wayland-vinput"));
    assert!(!home.join(".local/bin/wayland-vinput").exists());
    assert!(!home.join(".local/share/applications/wayland-vinput.desktop").exists());
    assert!(!home.join(".config/systemd/user/wayland-vinput.service").exists());
    assert!(cfg_file.is_file());

    uninstall_user(&UninstallOptions {
        purge_config: true,
        skip_systemd: true,
        home_override: Some(home.clone()),
        xdg_data_override: Some(home.join(".local/share")),
        xdg_config_override: Some(home.join(".config")),
    })
    .expect("uninstall_user purge");
    assert!(!cfg_file.exists());

    let _ = fs::remove_dir_all(&home);
}
