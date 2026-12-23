use std::env;
use std::ffi::OsString;
use std::fs;
use std::mem::size_of;
use std::os::fd::{AsFd, AsRawFd};
use std::path::PathBuf;
use std::process::Command as ProcessCommand;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use ksni::menu::{MenuItem, RadioGroup};
use ksni::{Category, Tray};
use rustix::event::{EventfdFlags, eventfd};
use wayland_vinput::caret_popup::{
    CaretModePopup, PILL_BUFFER_HEIGHT, PILL_BUFFER_WIDTH, render_pill_argb8888,
    should_show_mode_popup,
};
use wayland_vinput::cli::{Command, launch_gui, parse_args, resolve_gui_script};
use wayland_vinput::config::BrowserSafeStrategy;
use wayland_vinput::engines::{CandidateState, ENGINE_VI_TELEX, ENGINE_ZH_PINYIN};
use wayland_vinput::ipc::{IpcCommand, IpcServer, IpcStateEvent};
use wayland_vinput::tray::{BadgeKind, TrayState, render_badge_icon, watch_ipc_until_stopped};
use wayland_vinput::types::AppProfile;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);
static ENV_MUTEX: Mutex<()> = Mutex::new(());

fn unique_temp_path(label: &str, ext: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    env::temp_dir().join(format!(
        "wayland-vinput-tray-{label}-{}-{seq}.{ext}",
        std::process::id()
    ))
}

fn sample_state(
    enabled: bool,
    profile: AppProfile,
    app_id: &str,
    restore_double_tone_undo: bool,
) -> IpcStateEvent {
    sample_state_with_hotkey(enabled, profile, app_id, restore_double_tone_undo, "ctrl+shift")
}

fn sample_state_with_hotkey(
    enabled: bool,
    profile: AppProfile,
    app_id: &str,
    restore_double_tone_undo: bool,
    toggle_hotkey: &str,
) -> IpcStateEvent {
    IpcStateEvent {
        enabled,
        mode: "telex".to_string(),
        profile,
        app_id: app_id.to_string(),
        window_id: if app_id.is_empty() { None } else { Some(42) },
        restore_double_tone_undo,
        browser_safe_strategy: BrowserSafeStrategy::SpaceBackspace,
        toggle_hotkey: toggle_hotkey.to_string(),
        active_engine: enabled.then(|| ENGINE_VI_TELEX.to_string()),
        enabled_engines: vec![ENGINE_VI_TELEX.to_string()],
        candidate: None,
    }
}

fn pixel_argb(icon: &ksni::Icon, x: usize, y: usize) -> [u8; 4] {
    let w = icon.width as usize;
    let offset = (y * w + x) * 4;
    [
        icon.data[offset],
        icon.data[offset + 1],
        icon.data[offset + 2],
        icon.data[offset + 3],
    ]
}

fn signal_eventfd(fd: i32) {
    let value: u64 = 1;
    let ret = unsafe { libc::write(fd, (&value as *const u64).cast(), size_of::<u64>()) };
    assert_eq!(ret, size_of::<u64>() as isize);
}

struct EnvRestore {
    key: &'static str,
    prev: Option<OsString>,
}

impl EnvRestore {
    fn set(key: &'static str, value: Option<&std::ffi::OsStr>) -> Self {
        let prev = env::var_os(key);
        unsafe {
            match value {
                Some(v) => env::set_var(key, v),
                None => env::remove_var(key),
            }
        }
        Self { key, prev }
    }
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        unsafe {
            match &self.prev {
                Some(v) => env::set_var(self.key, v),
                None => env::remove_var(self.key),
            }
        }
    }
}

#[test]
fn render_badge_icon_produces_valid_distinct_argb32_badges() {
    let empty = render_badge_icon(BadgeKind::Vietnamese, 0);
    assert_eq!(empty.width, 0);
    assert_eq!(empty.height, 0);
    assert!(empty.data.is_empty());

    for size in [32, 64] {
        let vi = render_badge_icon(BadgeKind::Vietnamese, size);
        let zh = render_badge_icon(BadgeKind::Chinese, size);
        let en = render_badge_icon(BadgeKind::English, size);
        let off = render_badge_icon(BadgeKind::Offline, size);

        let expected_len = (size as usize) * (size as usize) * 4;
        let last = (size - 1) as usize;
        let mid = (size / 2) as usize;

        for icon in [&vi, &zh, &en, &off] {
            assert_eq!(icon.width, size);
            assert_eq!(icon.height, size);
            assert_eq!(icon.data.len(), expected_len);

            for (cx, cy) in [(0, 0), (last, 0), (0, last), (last, last)] {
                assert_eq!(
                    pixel_argb(icon, cx, cy)[0],
                    0,
                    "corner ({cx},{cy}) must be transparent at {size}px"
                );
            }

            assert_eq!(
                pixel_argb(icon, mid, mid)[0],
                255,
                "center must be opaque at {size}px"
            );
        }

        assert_ne!(vi.data, zh.data);
        assert_ne!(vi.data, en.data);
        assert_ne!(vi.data, off.data);
        assert_ne!(zh.data, en.data);
        assert_ne!(zh.data, off.data);
        assert_ne!(en.data, off.data);

        let vi_fill = pixel_argb(&vi, mid, size as usize / 6);
        assert_eq!(vi_fill, [255, 0, 113, 227]);
        assert!(vi_fill[3] > vi_fill[1]);

        let zh_fill = pixel_argb(&zh, mid, size as usize / 6);
        assert_eq!(zh_fill, [255, 0, 113, 227]);

        let en_fill = pixel_argb(&en, mid, size as usize / 6);
        assert_eq!(en_fill, [255, 72, 72, 74]);

        let off_fill = pixel_argb(&off, mid, size as usize / 6);
        assert_eq!(off_fill, [255, 44, 44, 46]);

        let has_bright_vi_glyph = vi
            .data
            .chunks_exact(4)
            .any(|px| px[0] == 255 && px[1] >= 250 && px[2] >= 250 && px[3] >= 250);
        let has_bright_zh_glyph = zh
            .data
            .chunks_exact(4)
            .any(|px| px[0] == 255 && px[1] >= 250 && px[2] >= 250 && px[3] >= 250);
        let has_bright_en_glyph = en
            .data
            .chunks_exact(4)
            .any(|px| px[0] == 255 && px[1] >= 250 && px[2] >= 250 && px[3] >= 250);
        let has_off_glyph = off
            .data
            .chunks_exact(4)
            .any(|px| px[0] == 255 && px[1] >= 170 && px[2] >= 170 && px[3] >= 174);
        assert!(has_bright_vi_glyph);
        assert!(has_bright_zh_glyph);
        assert!(has_bright_en_glyph);
        assert!(has_off_glyph);
    }
}

#[test]
fn tray_state_metadata_and_menu_structure_reflect_offline_and_online_profiles() {
    let sock = PathBuf::from("/tmp/tray-unit-test.sock");
    let mut tray = TrayState::new(sock);

    assert_eq!(tray.id(), "wayland-vinput");
    assert_eq!(tray.category(), Category::SystemServices);
    assert_eq!(tray.badge_kind(), BadgeKind::Offline);
    assert_eq!(tray.title(), "VINput · Offline");
    let offline_tip = tray.tool_tip();
    assert_eq!(offline_tip.title, "VINput · Daemon Offline");
    assert_eq!(offline_tip.description, "Waiting for wayland-vinput daemon");
    let offline_pixmaps = tray.icon_pixmap();
    assert_eq!(offline_pixmaps.len(), 2);
    assert_eq!(offline_pixmaps[0].width, 32);
    assert_eq!(offline_pixmaps[1].width, 64);

    let offline_menu = tray.menu();
    assert_eq!(offline_menu.len(), 10);
    match &offline_menu[0] {
        MenuItem::Standard(item) => {
            assert_eq!(item.label, "Daemon offline (reconnecting...)");
            assert!(!item.enabled);
        }
        other => panic!("expected disabled header, got {other:?}"),
    }
    match &offline_menu[1] {
        MenuItem::Checkmark(item) => {
            assert_eq!(item.label, "Vietnamese (Telex)");
            assert!(!item.checked);
            assert!(!item.enabled);
        }
        other => panic!("expected toggle checkmark, got {other:?}"),
    }
    assert!(matches!(offline_menu[2], MenuItem::Separator));
    match &offline_menu[3] {
        MenuItem::SubMenu(sub) => {
            assert_eq!(sub.label, "App Profile");
            assert!(!sub.enabled);
            assert_eq!(sub.submenu.len(), 1);
            match &sub.submenu[0] {
                MenuItem::RadioGroup(RadioGroup { options, .. }) => {
                    assert_eq!(options.len(), 3);
                    assert_eq!(options[0].label, "Standard Vietnamese");
                    assert_eq!(options[1].label, "Browser-Safe (Omnibox)");
                    assert_eq!(options[2].label, "Auto-English (Terminal / IDE)");
                    assert!(options.iter().all(|opt| !opt.enabled));
                }
                other => panic!("expected RadioGroup, got {other:?}"),
            }
        }
        other => panic!("expected profile submenu, got {other:?}"),
    }
    match &offline_menu[4] {
        MenuItem::Checkmark(item) => {
            assert_eq!(item.label, "Strict Telex Undo");
            assert!(!item.checked);
            assert!(!item.enabled);
        }
        other => panic!("expected strict undo checkmark, got {other:?}"),
    }
    assert!(matches!(offline_menu[5], MenuItem::Separator));
    match &offline_menu[6] {
        MenuItem::Standard(item) => {
            assert_eq!(item.label, "Open Settings...");
            assert!(item.enabled);
        }
        other => panic!("expected Open Settings item, got {other:?}"),
    }
    match &offline_menu[7] {
        MenuItem::Standard(item) => {
            assert_eq!(item.label, "Reload Config");
            assert!(!item.enabled);
        }
        other => panic!("expected Reload Config item, got {other:?}"),
    }
    assert!(matches!(offline_menu[8], MenuItem::Separator));
    match &offline_menu[9] {
        MenuItem::Standard(item) => {
            assert_eq!(item.label, "Restart Daemon");
            assert!(item.enabled);
        }
        other => panic!("expected Restart Daemon item, got {other:?}"),
    }

    let profile_cases = [
        (
            sample_state_with_hotkey(
                true,
                AppProfile::StandardVi,
                "org.telegram.desktop",
                false,
                "ctrl+shift",
            ),
            BadgeKind::Vietnamese,
            "VINput · VI",
            "VINput · Vietnamese (Telex)",
            "org.telegram.desktop · Standard VI · Ctrl+Shift",
            "Window: org.telegram.desktop (Standard VI)",
            "Vietnamese (Telex)  [Ctrl+Shift]",
            "Profile: org.telegram.desktop",
            true,
            0usize,
            true,
        ),
        (
            sample_state_with_hotkey(true, AppProfile::BrowserSafe, "helium", true, "alt+z"),
            BadgeKind::Vietnamese,
            "VINput · VI",
            "VINput · Vietnamese (Telex)",
            "helium · Browser-Safe · Alt+Z",
            "Window: helium (Browser-Safe)",
            "Vietnamese (Telex)  [Alt+Z]",
            "Profile: helium",
            true,
            1usize,
            false,
        ),
        (
            sample_state_with_hotkey(false, AppProfile::AutoEn, "kitty", false, "ctrl+space"),
            BadgeKind::English,
            "VINput · EN",
            "VINput · English",
            "kitty · Auto-EN · Ctrl+Space",
            "Window: kitty (Auto-EN)",
            "Vietnamese (Telex)  [Ctrl+Space]",
            "Profile: kitty",
            true,
            2usize,
            true,
        ),
        (
            sample_state_with_hotkey(false, AppProfile::StandardVi, "", true, "alt+grave"),
            BadgeKind::English,
            "VINput · EN",
            "VINput · English",
            "Standard VI · Alt+`",
            "VINput (Standard VI)",
            "Vietnamese (Telex)  [Alt+`]",
            "App Profile",
            false,
            0usize,
            false,
        ),
    ];

    for (
        event,
        expected_badge,
        expected_title,
        expected_tip_title,
        expected_tip_desc,
        expected_header,
        expected_toggle_label,
        expected_submenu_label,
        expected_submenu_enabled,
        expected_radio,
        expected_strict_undo,
    ) in profile_cases
    {
        let expected_vi_checked = event.enabled;
        tray.apply_state(event);

        assert_eq!(tray.badge_kind(), expected_badge);
        assert_eq!(tray.title(), expected_title);
        let tip = tray.tool_tip();
        assert_eq!(tip.title, expected_tip_title);
        assert_eq!(tip.description, expected_tip_desc);

        let menu = tray.menu();
        assert_eq!(menu.len(), 10);
        match &menu[0] {
            MenuItem::Standard(item) => {
                assert_eq!(item.label, expected_header);
                assert!(!item.enabled);
            }
            other => panic!("expected status header, got {other:?}"),
        }
        match &menu[1] {
            MenuItem::Checkmark(item) => {
                assert_eq!(item.label, expected_toggle_label);
                assert_eq!(item.checked, expected_vi_checked);
                assert!(item.enabled);
            }
            other => panic!("expected toggle checkmark, got {other:?}"),
        }
        match &menu[3] {
            MenuItem::SubMenu(sub) => {
                assert_eq!(sub.label, expected_submenu_label);
                assert_eq!(sub.enabled, expected_submenu_enabled);
                match &sub.submenu[0] {
                    MenuItem::RadioGroup(group) => {
                        assert_eq!(group.selected, expected_radio);
                        assert!(
                            group
                                .options
                                .iter()
                                .all(|opt| opt.enabled == expected_submenu_enabled)
                        );
                    }
                    other => panic!("expected RadioGroup, got {other:?}"),
                }
            }
            other => panic!("expected profile submenu, got {other:?}"),
        }
        match &menu[4] {
            MenuItem::Checkmark(item) => {
                assert_eq!(item.label, "Strict Telex Undo");
                assert_eq!(item.checked, expected_strict_undo);
                assert!(item.enabled);
            }
            other => panic!("expected strict undo checkmark, got {other:?}"),
        }
        match &menu[7] {
            MenuItem::Standard(item) => {
                assert_eq!(item.label, "Reload Config");
                assert!(item.enabled);
            }
            other => panic!("expected Reload Config item, got {other:?}"),
        }
    }

    tray.mark_offline();
    assert_eq!(tray.badge_kind(), BadgeKind::Offline);
    assert!(tray.active_state().is_none());

    tray.apply_state(sample_state_with_hotkey(
        true,
        AppProfile::StandardVi,
        "helium",
        false,
        "",
    ));
    assert_eq!(tray.tool_tip().description, "helium · Standard VI");
    match &tray.menu()[1] {
        MenuItem::Checkmark(item) => assert_eq!(item.label, "Vietnamese (Telex)"),
        other => panic!("expected toggle checkmark, got {other:?}"),
    }
}

#[test]
fn tray_actions_send_expected_ipc_commands_over_socket() {
    let sock_path = unique_temp_path("actions", "sock");
    let _ = fs::remove_file(&sock_path);

    let initial = sample_state(true, AppProfile::BrowserSafe, "helium", false);
    let initial_srv = initial.clone();
    let sock_srv = sock_path.clone();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);

    let server_thread = thread::spawn(move || {
        let mut server = IpcServer::bind(sock_srv).expect("bind mock daemon socket");
        let reply_json = serde_json::to_string(&initial_srv).expect("serialize state");
        ready_tx.send(()).expect("signal ready");

        let mut cmds = Vec::new();
        while !stop_srv.load(Ordering::Relaxed) {
            server.accept_ready(&initial_srv);
            let fds: Vec<i32> = server.client_fds().map(|fd| fd.as_raw_fd()).collect();
            for fd in fds {
                cmds.clear();
                server.drain_client_commands(fd, false, &mut cmds);
                for (client_fd, res) in cmds.drain(..) {
                    if let Ok(cmd) = res {
                        let _ = cmd_tx.send(cmd);
                        server.send_to(client_fd, &reply_json);
                    }
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
    });

    ready_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("server ready");

    let mut tray = TrayState::new(sock_path.clone());
    tray.apply_state(initial);

    tray.activate(0, 0);
    assert_eq!(
        cmd_rx.recv_timeout(Duration::from_secs(2)).expect("activate toggle"),
        IpcCommand::Toggle
    );

    let menu = tray.menu();
    if let MenuItem::Checkmark(item) = &menu[1] {
        (item.activate)(&mut tray);
    }
    assert_eq!(
        cmd_rx.recv_timeout(Duration::from_secs(2)).expect("menu toggle"),
        IpcCommand::Toggle
    );

    if let MenuItem::SubMenu(sub) = &menu[3]
        && let MenuItem::RadioGroup(group) = &sub.submenu[0]
    {
        (group.select)(&mut tray, 2);
    }
    assert_eq!(
        cmd_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("set app profile"),
        IpcCommand::SetAppProfile {
            app_id: "helium".to_string(),
            profile: AppProfile::AutoEn,
            persist: true,
        }
    );

    if let MenuItem::Checkmark(item) = &menu[4] {
        (item.activate)(&mut tray);
    }
    assert_eq!(
        cmd_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("toggle strict undo"),
        IpcCommand::SetRestoreDoubleToneUndo {
            enabled: true,
            persist: true,
        }
    );

    if let MenuItem::Standard(item) = &menu[7] {
        (item.activate)(&mut tray);
    }
    assert_eq!(
        cmd_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("reload config"),
        IpcCommand::ReloadConfig
    );

    stop.store(true, Ordering::Relaxed);
    server_thread.join().expect("server thread");
    let _ = fs::remove_file(&sock_path);
}

#[test]
fn ipc_watcher_tracks_live_updates_reconnects_and_exits_promptly_on_wake() {
    let sock_path = unique_temp_path("watcher", "sock");
    let _ = fs::remove_file(&sock_path);

    let wake_fd = eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC).expect("eventfd");
    let wake_raw = wake_fd.as_raw_fd();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_watcher = Arc::clone(&stop);
    let sock_watcher = sock_path.clone();
    let (ev_tx, ev_rx) = mpsc::channel();

    let watcher = thread::spawn(move || {
        let should_stop = || stop_watcher.load(Ordering::SeqCst);
        watch_ipc_until_stopped(
            &sock_watcher,
            wake_fd.as_fd(),
            Duration::from_millis(40),
            &should_stop,
            |ev| {
                let _ = ev_tx.send(ev);
            },
        );
    });

    let state1 = sample_state(true, AppProfile::BrowserSafe, "helium", false);
    let mut server1 = IpcServer::bind(sock_path.clone()).expect("bind server 1");
    let deadline = Instant::now() + Duration::from_secs(2);
    while server1.client_fds().count() == 0 && Instant::now() < deadline {
        server1.accept_ready(&state1);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        ev_rx.recv_timeout(Duration::from_secs(2)).expect("initial state"),
        Some(state1)
    );

    let state2 = sample_state(false, AppProfile::AutoEn, "kitty", true);
    server1.broadcast(&state2);
    assert_eq!(
        ev_rx.recv_timeout(Duration::from_secs(2)).expect("broadcast state"),
        Some(state2)
    );

    drop(server1);
    assert_eq!(
        ev_rx.recv_timeout(Duration::from_secs(2)).expect("offline transition"),
        None
    );

    let state3 = sample_state(true, AppProfile::StandardVi, "firefox", false);
    let mut server2 = IpcServer::bind(sock_path.clone()).expect("bind server 2");
    let deadline = Instant::now() + Duration::from_secs(2);
    while server2.client_fds().count() == 0 && Instant::now() < deadline {
        server2.accept_ready(&state3);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        ev_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("reconnected state"),
        Some(state3)
    );

    let stop_start = Instant::now();
    stop.store(true, Ordering::SeqCst);
    signal_eventfd(wake_raw);
    watcher.join().expect("watcher exited cleanly");
    assert!(
        stop_start.elapsed() < Duration::from_millis(500),
        "watcher shutdown took {:?}",
        stop_start.elapsed()
    );

    drop(server2);
    let _ = fs::remove_file(&sock_path);

    let missing_sock = unique_temp_path("missing-backoff", "sock");
    let _ = fs::remove_file(&missing_sock);
    let wake_fd2 = eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC).expect("eventfd 2");
    let wake_raw2 = wake_fd2.as_raw_fd();
    let stop2 = Arc::new(AtomicBool::new(false));
    let stop2_watcher = Arc::clone(&stop2);
    let backoff_watcher = thread::spawn(move || {
        let should_stop = || stop2_watcher.load(Ordering::SeqCst);
        watch_ipc_until_stopped(
            &missing_sock,
            wake_fd2.as_fd(),
            Duration::from_secs(5),
            &should_stop,
            |_| {},
        );
    });
    thread::sleep(Duration::from_millis(30));
    let backoff_stop_start = Instant::now();
    stop2.store(true, Ordering::SeqCst);
    signal_eventfd(wake_raw2);
    backoff_watcher.join().expect("backoff watcher exited cleanly");
    assert!(
        backoff_stop_start.elapsed() < Duration::from_millis(500),
        "backoff shutdown took {:?}",
        backoff_stop_start.elapsed()
    );
}

#[test]
fn cli_parses_tray_and_gui_subcommands_and_resolves_gui_script() {
    assert_eq!(
        parse_args(["tray"].into_iter().map(String::from)),
        Ok(Command::Tray { socket: None })
    );
    assert_eq!(
        parse_args(["tray", "--socket", "/tmp/t.sock"].into_iter().map(String::from)),
        Ok(Command::Tray {
            socket: Some(PathBuf::from("/tmp/t.sock")),
        })
    );
    assert_eq!(
        parse_args(["gui"].into_iter().map(String::from)),
        Ok(Command::Gui { socket: None })
    );
    assert_eq!(
        parse_args(["gui", "--socket", "/tmp/g.sock"].into_iter().map(String::from)),
        Ok(Command::Gui {
            socket: Some(PathBuf::from("/tmp/g.sock")),
        })
    );

    let _guard = ENV_MUTEX.lock().expect("env mutex");
    let fake_script = unique_temp_path("gui-override", "py");
    let marker_file = unique_temp_path("gui-marker", "txt");
    fs::write(
        &fake_script,
        "import os, pathlib, sys\nval = os.environ.get('WAYLAND_VINPUT_SOCKET', '')\nmarker = os.environ.get('WAYLAND_VINPUT_TEST_MARKER')\nif marker:\n    pathlib.Path(marker).write_text(val, encoding='utf-8')\nelse:\n    print(val)\n",
    )
    .expect("write temp gui script");

    let _restore_gui = EnvRestore::set("WAYLAND_VINPUT_GUI", Some(fake_script.as_os_str()));
    let _restore_marker = EnvRestore::set("WAYLAND_VINPUT_TEST_MARKER", Some(marker_file.as_os_str()));
    assert_eq!(resolve_gui_script(), Some(fake_script.clone()));

    let sock = PathBuf::from("/tmp/gui-launch-test.sock");
    launch_gui(Some(&sock), false).expect("launch_gui foreground");
    assert_eq!(
        fs::read_to_string(&marker_file).expect("read foreground marker"),
        sock.display().to_string()
    );

    let _ = fs::remove_file(&marker_file);
    let detached_sock = PathBuf::from("/tmp/gui-launch-detached.sock");
    launch_gui(Some(&detached_sock), true).expect("launch_gui detached");
    let deadline = Instant::now() + Duration::from_secs(2);
    while !marker_file.is_file() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(&marker_file).expect("read detached marker"),
        detached_sock.display().to_string()
    );

    drop(_restore_marker);
    drop(_restore_gui);

    let bin = env!("CARGO_BIN_EXE_wayland-vinput");
    let output = ProcessCommand::new(bin)
        .args(["gui", "--socket"])
        .arg(&sock)
        .env("WAYLAND_VINPUT_GUI", &fake_script)
        .env_remove("WAYLAND_VINPUT_TEST_MARKER")
        .output()
        .expect("run wayland-vinput gui");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 stdout");
    assert_eq!(stdout.trim(), sock.display().to_string());

    let xdg_root = unique_temp_path("xdg-data", "dir");
    let xdg_script = xdg_root.join("wayland-vinput/gui/wayland_vinput_gui.py");
    fs::create_dir_all(xdg_script.parent().expect("parent dir")).expect("create xdg gui dir");
    fs::write(&xdg_script, "print('xdg-ok')\n").expect("write xdg script");

    let out_xdg = ProcessCommand::new(bin)
        .arg("gui")
        .env("WAYLAND_VINPUT_GUI", "")
        .env("XDG_DATA_HOME", &xdg_root)
        .output()
        .expect("run wayland-vinput gui via XDG_DATA_HOME");
    assert!(out_xdg.status.success());
    assert_eq!(
        String::from_utf8(out_xdg.stdout).expect("UTF-8 stdout").trim(),
        "xdg-ok"
    );

    let home_root = unique_temp_path("home-data", "dir");
    let home_script = home_root.join(".local/share/wayland-vinput/gui/wayland_vinput_gui.py");
    fs::create_dir_all(home_script.parent().expect("parent dir")).expect("create home gui dir");
    fs::write(&home_script, "print('home-ok')\n").expect("write home script");

    let out_home = ProcessCommand::new(bin)
        .arg("gui")
        .env("WAYLAND_VINPUT_GUI", "")
        .env("XDG_DATA_HOME", "")
        .env("HOME", &home_root)
        .output()
        .expect("run wayland-vinput gui via HOME");
    assert!(out_home.status.success());
    assert_eq!(
        String::from_utf8(out_home.stdout).expect("UTF-8 stdout").trim(),
        "home-ok"
    );

    let _restore_missing = EnvRestore::set(
        "WAYLAND_VINPUT_GUI",
        Some(std::ffi::OsStr::new("/nonexistent/wayland_vinput_gui.py")),
    );
    assert!(launch_gui(None, false).is_err());
    drop(_restore_missing);

    let _ = fs::remove_file(&fake_script);
    let _ = fs::remove_file(&marker_file);
    let _ = fs::remove_dir_all(&xdg_root);
    let _ = fs::remove_dir_all(&home_root);
}

#[test]
fn tray_multi_engine_metadata_badge_and_radio_menu_dispatch() {
    let sock_path = unique_temp_path("multi-engine", "sock");
    let _ = fs::remove_file(&sock_path);

    let mut legacy_vi = sample_state(true, AppProfile::StandardVi, "helium", false);
    legacy_vi.active_engine = None;

    let mut tray = TrayState::new(sock_path.clone());
    tray.apply_state(legacy_vi);
    assert_eq!(tray.badge_kind(), BadgeKind::Vietnamese);
    assert_eq!(tray.title(), "VINput · VI");
    assert_eq!(tray.tool_tip().title, "VINput · Vietnamese (Telex)");
    assert!(matches!(tray.menu()[1], MenuItem::Checkmark(_)));

    let multi_zh = IpcStateEvent {
        enabled: true,
        mode: ENGINE_ZH_PINYIN.to_string(),
        profile: AppProfile::BrowserSafe,
        app_id: "helium".to_string(),
        window_id: Some(55),
        restore_double_tone_undo: false,
        browser_safe_strategy: BrowserSafeStrategy::SpaceBackspace,
        toggle_hotkey: "ctrl+shift".to_string(),
        active_engine: Some(ENGINE_ZH_PINYIN.to_string()),
        enabled_engines: vec![ENGINE_VI_TELEX.to_string(), ENGINE_ZH_PINYIN.to_string()],
        candidate: None,
    };

    tray.apply_state(multi_zh.clone());
    assert_eq!(tray.badge_kind(), BadgeKind::Chinese);
    assert_eq!(tray.title(), "VINput · ZH");
    assert_eq!(tray.tool_tip().title, "VINput · Chinese (Pinyin)");
    assert_eq!(
        tray.icon_pixmap()[0].data,
        render_badge_icon(BadgeKind::Chinese, 32).data
    );
    assert_eq!(
        tray.icon_pixmap()[1].data,
        render_badge_icon(BadgeKind::Chinese, 64).data
    );

    let zh_menu = tray.menu();
    assert_eq!(zh_menu.len(), 10);
    match &zh_menu[0] {
        MenuItem::Standard(item) => {
            assert_eq!(item.label, "Window: helium (Browser-Safe)  [Ctrl+Shift]");
            assert!(!item.enabled);
        }
        other => panic!("expected status header, got {other:?}"),
    }
    match &zh_menu[1] {
        MenuItem::RadioGroup(group) => {
            assert_eq!(group.selected, 2);
            let labels: Vec<&str> = group.options.iter().map(|o| o.label.as_str()).collect();
            assert_eq!(
                labels,
                vec!["English", "Vietnamese (Telex)", "Chinese (Pinyin)"]
            );
            assert!(group.options.iter().all(|o| o.enabled));
        }
        other => panic!("expected multi-engine RadioGroup, got {other:?}"),
    }

    let mut multi_vi = multi_zh.clone();
    multi_vi.active_engine = Some(ENGINE_VI_TELEX.to_string());
    multi_vi.mode = "telex".to_string();
    tray.apply_state(multi_vi);
    assert_eq!(tray.badge_kind(), BadgeKind::Vietnamese);
    assert_eq!(tray.title(), "VINput · VI");
    assert_eq!(tray.tool_tip().title, "VINput · Vietnamese (Telex)");
    match &tray.menu()[1] {
        MenuItem::RadioGroup(group) => assert_eq!(group.selected, 1),
        other => panic!("expected RadioGroup, got {other:?}"),
    }

    let mut multi_en = multi_zh.clone();
    multi_en.enabled = false;
    multi_en.active_engine = None;
    multi_en.mode = "telex".to_string();
    tray.apply_state(multi_en);
    assert_eq!(tray.badge_kind(), BadgeKind::English);
    assert_eq!(tray.title(), "VINput · EN");
    assert_eq!(tray.tool_tip().title, "VINput · English");
    match &tray.menu()[1] {
        MenuItem::RadioGroup(group) => assert_eq!(group.selected, 0),
        other => panic!("expected RadioGroup, got {other:?}"),
    }

    let initial_srv = multi_zh.clone();
    let sock_srv = sock_path.clone();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);

    let server_thread = thread::spawn(move || {
        let mut server = IpcServer::bind(sock_srv).expect("bind multi-engine mock server");
        let reply_json = serde_json::to_string(&initial_srv).expect("serialize state");
        ready_tx.send(()).expect("signal ready");

        let mut cmds = Vec::new();
        while !stop_srv.load(Ordering::Relaxed) {
            server.accept_ready(&initial_srv);
            let fds: Vec<i32> = server.client_fds().map(|fd| fd.as_raw_fd()).collect();
            for fd in fds {
                cmds.clear();
                server.drain_client_commands(fd, false, &mut cmds);
                for (client_fd, res) in cmds.drain(..) {
                    if let Ok(cmd) = res {
                        let _ = cmd_tx.send(cmd);
                        server.send_to(client_fd, &reply_json);
                    }
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
    });

    ready_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("server ready");

    tray.apply_state(multi_zh);
    let menu = tray.menu();
    if let MenuItem::RadioGroup(group) = &menu[1] {
        (group.select)(&mut tray, 0);
        assert_eq!(
            cmd_rx.recv_timeout(Duration::from_secs(2)).expect("select EN"),
            IpcCommand::SetActiveEngine { engine: None }
        );

        (group.select)(&mut tray, 1);
        assert_eq!(
            cmd_rx.recv_timeout(Duration::from_secs(2)).expect("select VI"),
            IpcCommand::SetActiveEngine {
                engine: Some(ENGINE_VI_TELEX.to_string()),
            }
        );

        (group.select)(&mut tray, 2);
        assert_eq!(
            cmd_rx.recv_timeout(Duration::from_secs(2)).expect("select ZH"),
            IpcCommand::SetActiveEngine {
                engine: Some(ENGINE_ZH_PINYIN.to_string()),
            }
        );
    } else {
        panic!("expected RadioGroup at menu[1]");
    }

    tray.activate(0, 0);
    assert_eq!(
        cmd_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("activate toggle"),
        IpcCommand::Toggle
    );

    stop.store(true, Ordering::Relaxed);
    server_thread.join().expect("server thread");
    let _ = fs::remove_file(&sock_path);
}

#[test]
fn should_show_mode_popup_filters_startup_window_switches_and_candidates() {
    let vi_win1 = IpcStateEvent {
        enabled: true,
        mode: "telex".to_string(),
        profile: AppProfile::StandardVi,
        app_id: "helium".to_string(),
        window_id: Some(1),
        restore_double_tone_undo: false,
        browser_safe_strategy: BrowserSafeStrategy::SpaceBackspace,
        toggle_hotkey: "ctrl+shift".to_string(),
        active_engine: Some(ENGINE_VI_TELEX.to_string()),
        enabled_engines: vec![ENGINE_VI_TELEX.to_string(), ENGINE_ZH_PINYIN.to_string()],
        candidate: None,
    };

    let mut zh_win1 = vi_win1.clone();
    zh_win1.mode = ENGINE_ZH_PINYIN.to_string();
    zh_win1.active_engine = Some(ENGINE_ZH_PINYIN.to_string());

    let mut en_win1 = vi_win1.clone();
    en_win1.enabled = false;
    en_win1.active_engine = None;

    let mut en_win2 = en_win1.clone();
    en_win2.window_id = Some(2);
    en_win2.app_id = "kitty".to_string();

    let mut zh_with_candidate = zh_win1.clone();
    zh_with_candidate.candidate = Some(CandidateState {
        engine_id: ENGINE_ZH_PINYIN.to_string(),
        preedit: "ni".to_string(),
        candidates: vec!["你".to_string()],
        selected: 0,
        page: 0,
        total_pages: 1,
    });

    assert_eq!(should_show_mode_popup(None, &vi_win1), None);
    assert_eq!(should_show_mode_popup(Some(&vi_win1), &en_win2), None);
    assert_eq!(should_show_mode_popup(Some(&vi_win1), &vi_win1), None);
    assert_eq!(
        should_show_mode_popup(Some(&vi_win1), &zh_win1),
        Some(BadgeKind::Chinese)
    );
    assert_eq!(
        should_show_mode_popup(Some(&zh_win1), &en_win1),
        Some(BadgeKind::English)
    );
    assert_eq!(
        should_show_mode_popup(Some(&en_win1), &vi_win1),
        Some(BadgeKind::Vietnamese)
    );
    assert_eq!(
        should_show_mode_popup(Some(&vi_win1), &zh_with_candidate),
        None
    );

    let mut vi_global = vi_win1.clone();
    vi_global.window_id = None;
    let mut en_global = en_win1.clone();
    en_global.window_id = None;
    assert_eq!(
        should_show_mode_popup(Some(&en_global), &vi_global),
        Some(BadgeKind::Vietnamese)
    );
}

#[test]
fn render_pill_argb8888_produces_premultiplied_bgra_pills_with_distinct_glyphs() {
    assert!(render_pill_argb8888(BadgeKind::Vietnamese, 0, 52).is_empty());
    assert!(render_pill_argb8888(BadgeKind::Vietnamese, 92, 0).is_empty());
    assert!(render_pill_argb8888(BadgeKind::Vietnamese, -4, 52).is_empty());

    let w = PILL_BUFFER_WIDTH as usize;
    let h = PILL_BUFFER_HEIGHT as usize;
    let expected_len = w * h * 4;

    let vi = render_pill_argb8888(BadgeKind::Vietnamese, PILL_BUFFER_WIDTH, PILL_BUFFER_HEIGHT);
    let zh = render_pill_argb8888(BadgeKind::Chinese, PILL_BUFFER_WIDTH, PILL_BUFFER_HEIGHT);
    let en = render_pill_argb8888(BadgeKind::English, PILL_BUFFER_WIDTH, PILL_BUFFER_HEIGHT);

    let pixel_at = |buf: &[u8], x: usize, y: usize| -> u32 {
        let offset = (y * w + x) * 4;
        u32::from_ne_bytes([
            buf[offset],
            buf[offset + 1],
            buf[offset + 2],
            buf[offset + 3],
        ])
    };

    for buf in [&vi, &zh, &en] {
        assert_eq!(buf.len(), expected_len);
        for (cx, cy) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(pixel_at(buf, cx, cy), 0);
        }
        for chunk in buf.chunks_exact(4) {
            let px = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let a = (px >> 24) & 0xFF;
            let r = (px >> 16) & 0xFF;
            let g = (px >> 8) & 0xFF;
            let b = px & 0xFF;
            assert!(r <= a && g <= a && b <= a);
        }
        let has_bright_glyph = buf.chunks_exact(4).any(|chunk| {
            let px = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            let a = (px >> 24) & 0xFF;
            let r = (px >> 16) & 0xFF;
            let g = (px >> 8) & 0xFF;
            let b = px & 0xFF;
            a == 0xFF && r >= 250 && g >= 250 && b >= 250
        });
        assert!(has_bright_glyph);
    }

    assert_eq!(pixel_at(&vi, 14, h / 2), 0xFF00_71E3);
    assert_eq!(pixel_at(&zh, 14, h / 2), 0xFF00_71E3);
    assert_eq!(pixel_at(&en, 14, h / 2), 0xFF48_484A);

    assert_ne!(vi, zh);
    assert_ne!(vi, en);
    assert_ne!(zh, en);
}

#[test]
fn caret_mode_popup_connect_returns_ok_none_without_wayland_display() {
    let _guard = ENV_MUTEX.lock().expect("env mutex");
    let _restore_display = EnvRestore::set("WAYLAND_DISPLAY", None);
    let _restore_socket = EnvRestore::set("WAYLAND_SOCKET", None);

    let popup = CaretModePopup::connect().expect("headless connect must not error");
    assert!(popup.is_none());
}
