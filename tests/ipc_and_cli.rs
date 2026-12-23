use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, ErrorKind, Write};
use std::os::fd::{AsRawFd, BorrowedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_vinput::cli::{Command, parse_args};
use wayland_vinput::config::{BrowserSafeStrategy, DaemonConfig, load_config, parse_config_str};
use wayland_vinput::context::{NiriEvent, NiriWindow, WindowContext};
use wayland_vinput::engines::{CandidateState, ENGINE_VI_TELEX, ENGINE_ZH_PINYIN};
use wayland_vinput::hotkey::{HotkeyTracker, MODIFIER_CANCEL_KEY, ToggleHotkey};
use wayland_vinput::injector::keymap::{
    EVDEV_CAPSLOCK, EVDEV_ESC, EVDEV_LEFTALT, EVDEV_LEFTCTRL, EVDEV_LEFTMETA, EVDEV_LEFTSHIFT,
    EVDEV_SPACE, lookup_char,
};
use wayland_vinput::input::RawKeyEvent;
use wayland_vinput::ipc::{
    ClientCommand, IpcCommand, IpcErrorReply, IpcServer, IpcStateEvent, fetch_status, send_command,
    watch_events,
};
use wayland_vinput::loop_runner::{
    CANDIDATE_POINTER_FLUSH_DELAY, DaemonStats, HotkeyCaptureLease, IpcCommandCtx,
    handle_ipc_command, handle_pointer_flush, process_daemon_key_event,
    reconcile_candidate_pointer_flush, reconcile_hotkey_capture, release_disconnected_keys,
};
use wayland_vinput::router::{InputRouter, OutputOp};
use wayland_vinput::types::{AppProfile, ModifierMask, WindowId};

static UNIQUE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_path(label: &str, ext: &str) -> PathBuf {
    let seq = UNIQUE_COUNTER.fetch_add(1, Ordering::Relaxed);
    env::temp_dir().join(format!(
        "wayland-vinput-ipc-{label}-{}-{seq}.{ext}",
        std::process::id()
    ))
}

fn parse_slice(args: &[&str]) -> Result<Command, String> {
    parse_args(args.iter().map(|s| (*s).to_string()))
}

fn read_json_line<T: serde::de::DeserializeOwned>(reader: &mut BufReader<UnixStream>) -> T {
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read JSONL line");
    assert!(n > 0, "unexpected EOF while reading JSONL line");
    serde_json::from_str(line.trim()).expect("parse JSONL line")
}

fn wait_for_client_fds(server: &mut IpcServer, initial: &IpcStateEvent, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        server.accept_ready(initial);
        if server.client_fds().count() >= expected {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "expected {expected} accepted client(s), got {}",
        server.client_fds().count()
    );
}

fn type_router_ascii(router: &mut InputRouter, text: &str) -> String {
    let mut ops = Vec::new();
    let mut screen = String::new();
    for ch in text.chars() {
        let code = lookup_char(ch)
            .unwrap_or_else(|| panic!("no evdev mapping for {ch:?}"))
            .evdev_code;
        let start = ops.len();
        router.handle_key_for_engine(
            code,
            1,
            ModifierMask::NONE,
            Some(ENGINE_VI_TELEX),
            AppProfile::StandardVi,
            &mut ops,
        );
        router.handle_key_for_engine(
            code,
            0,
            ModifierMask::NONE,
            Some(ENGINE_VI_TELEX),
            AppProfile::StandardVi,
            &mut ops,
        );
        for op in &ops[start..] {
            if let OutputOp::VkDiff {
                backspaces, text, ..
            } = op
            {
                for _ in 0..*backspaces {
                    screen.pop();
                }
                screen.push_str(text);
            }
        }
    }
    screen
}

#[test]
fn stale_socket_is_removed_and_rebound_cleanly() {
    let sock_path = unique_temp_path("stale", "sock");
    let _ = fs::remove_file(&sock_path);

    let stale_listener = UnixListener::bind(&sock_path).expect("bind stale listener");
    drop(stale_listener);
    let deadline = Instant::now() + Duration::from_secs(1);
    while UnixStream::connect(&sock_path).is_ok() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(fs::symlink_metadata(&sock_path).is_ok());

    let server = IpcServer::bind(sock_path.clone()).expect("recover stale socket");
    let mode = fs::metadata(&sock_path)
        .expect("stat bound socket")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);

    drop(server);
    assert!(fs::symlink_metadata(&sock_path).is_err());
}

#[test]
fn active_socket_rejects_second_server_with_addr_in_use() {
    let sock_path = unique_temp_path("active", "sock");
    let _ = fs::remove_file(&sock_path);

    let mut server1 = IpcServer::bind(sock_path.clone()).expect("bind primary server");
    let err = match IpcServer::bind(sock_path.clone()) {
        Ok(_) => panic!("second bind must fail with AddrInUse"),
        Err(err) => err,
    };
    assert_eq!(err.kind(), ErrorKind::AddrInUse);

    let ctx = WindowContext::new(DaemonConfig::default());
    let state = IpcStateEvent::from_context(&ctx);

    let client = UnixStream::connect(&sock_path).expect("connect to primary server");
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set read timeout");
    wait_for_client_fds(&mut server1, &state, 1);

    let mut reader = BufReader::new(client);
    let received: IpcStateEvent = read_json_line(&mut reader);
    assert_eq!(received, state);
}

#[test]
fn snapshot_on_connect_broadcast_and_broken_pipe_isolation() {
    let sock_path = unique_temp_path("broadcast", "sock");
    let _ = fs::remove_file(&sock_path);

    let mut ctx = WindowContext::new(DaemonConfig::default());
    ctx.apply_event(NiriEvent::WindowOpenedOrChanged(NiriWindow {
        id: WindowId(12),
        app_id: "helium".to_string(),
        is_focused: true,
    }));
    let state1 = IpcStateEvent::from_context(&ctx);
    assert_eq!(
        state1,
        IpcStateEvent {
            enabled: true,
            mode: "telex".to_string(),
            profile: AppProfile::BrowserSafe,
            app_id: "helium".to_string(),
            window_id: Some(12),
            restore_double_tone_undo: false,
            browser_safe_strategy: BrowserSafeStrategy::SpaceBackspace,
            toggle_hotkey: "ctrl+shift".to_string(),
            active_engine: Some(ENGINE_VI_TELEX.to_string()),
            enabled_engines: vec![ENGINE_VI_TELEX.to_string()],
            candidate: None,
            overview_open: false,
        }
    );

    let mut server = IpcServer::bind(sock_path.clone()).expect("bind server");
    let c1 = UnixStream::connect(&sock_path).expect("connect client 1");
    let c2 = UnixStream::connect(&sock_path).expect("connect client 2");
    c1.set_read_timeout(Some(Duration::from_secs(2)))
        .expect("c1 timeout");
    c2.set_read_timeout(Some(Duration::from_secs(2)))
        .expect("c2 timeout");

    wait_for_client_fds(&mut server, &state1, 2);

    let mut r1 = BufReader::new(c1);
    let mut r2 = BufReader::new(c2);
    assert_eq!(read_json_line::<IpcStateEvent>(&mut r1), state1);
    assert_eq!(read_json_line::<IpcStateEvent>(&mut r2), state1);

    drop(r1);
    thread::sleep(Duration::from_millis(15));

    assert_eq!(ctx.cycle_active_engine(), None);
    let state2 = IpcStateEvent::from_context(&ctx);
    assert!(!state2.enabled);
    server.broadcast(&state2);

    ctx.apply_event(NiriEvent::WindowOpenedOrChanged(NiriWindow {
        id: WindowId(99),
        app_id: "kitty".to_string(),
        is_focused: true,
    }));
    let state3 = IpcStateEvent::from_context(&ctx);
    assert_eq!(state3.profile, AppProfile::AutoEn);
    assert_eq!(state3.app_id, "kitty");
    assert_eq!(state3.window_id, Some(99));
    server.broadcast(&state3);

    assert_eq!(read_json_line::<IpcStateEvent>(&mut r2), state2);
    assert_eq!(read_json_line::<IpcStateEvent>(&mut r2), state3);
    assert_eq!(server.client_fds().count(), 1);
}

#[test]
fn drain_client_commands_parses_all_variants_and_handles_malformed_and_oversized() {
    let sock_path = unique_temp_path("commands", "sock");
    let _ = fs::remove_file(&sock_path);

    let ctx = WindowContext::new(DaemonConfig::default());
    let initial = IpcStateEvent::from_context(&ctx);
    let mut server = IpcServer::bind(sock_path.clone()).expect("bind server");

    let mut client = UnixStream::connect(&sock_path).expect("connect client");
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("read timeout");
    wait_for_client_fds(&mut server, &initial, 1);

    let mut reader = BufReader::new(client.try_clone().expect("clone stream"));
    assert_eq!(read_json_line::<IpcStateEvent>(&mut reader), initial);

    let fd = server
        .client_fds()
        .next()
        .expect("accepted client fd")
        .as_raw_fd();
    let client_id = server.client_ids().next().expect("accepted client id");

    client.write_all(b"{\"cmd\":\"tog").expect("write partial 1");
    client.flush().expect("flush partial 1");
    thread::sleep(Duration::from_millis(10));

    let mut cmds = Vec::new();
    server.drain_client_commands(fd, false, &mut cmds);
    assert!(cmds.is_empty());

    client
        .write_all(
            b"gle\"}\n{\"cmd\":\"set_enabled\",\"enabled\":false}\n{\"cmd\":\"set_enabled\",\"enabled\":true}\n{\"cmd\":\"get_state\"}\n{\"cmd\":\"reload_config\"}\n{\"cmd\":\"set_app_profile\",\"app_id\":\"helium\",\"profile\":\"standard-vi\",\"persist\":true}\n{\"cmd\":\"set_app_profile\",\"app_id\":\"kitty\",\"profile\":\"browser-safe\"}\n{\"cmd\":\"set_restore_double_tone_undo\",\"enabled\":true,\"persist\":true}\n{\"cmd\":\"set_restore_double_tone_undo\",\"enabled\":false}\n{\"cmd\":\"set_toggle_hotkey\",\"hotkey\":\"alt+z\",\"persist\":true}\n{\"cmd\":\"set_toggle_hotkey\",\"hotkey\":\"ctrl+space\"}\n{\"cmd\":\"set_hotkey_capture\",\"active\":true}\n{\"cmd\":\"set_hotkey_capture\",\"active\":false}\n{\"cmd\":\"set_active_engine\",\"engine\":\"vi-telex\"}\n{\"cmd\":\"set_active_engine\",\"engine\":null}\n{\"cmd\":\"set_enabled_engines\",\"engines\":[\"vi-telex\"],\"persist\":true}\n{\"cmd\":\"set_enabled_engines\",\"engines\":[\"vi-telex\"]}\n{\"cmd\":\"select_candidate\",\"index\":2}\n{\"cmd\":\"bogus\"}\nnot-json\n\n",
        )
        .expect("write command batch");
    client.flush().expect("flush command batch");

    let deadline = Instant::now() + Duration::from_secs(2);
    while cmds.len() < 20 && Instant::now() < deadline {
        server.drain_client_commands(fd, false, &mut cmds);
        thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(cmds.len(), 20);
    assert_eq!(
        cmds[0],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::Toggle),
        }
    );
    assert_eq!(
        cmds[1],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetEnabled { enabled: false }),
        }
    );
    assert_eq!(
        cmds[2],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetEnabled { enabled: true }),
        }
    );
    assert_eq!(
        cmds[3],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::GetState),
        }
    );
    assert_eq!(
        cmds[4],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::ReloadConfig),
        }
    );
    assert_eq!(
        cmds[5],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetAppProfile {
                app_id: "helium".to_string(),
                profile: AppProfile::StandardVi,
                persist: true,
            }),
        }
    );
    assert_eq!(
        cmds[6],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetAppProfile {
                app_id: "kitty".to_string(),
                profile: AppProfile::BrowserSafe,
                persist: false,
            }),
        }
    );
    assert_eq!(
        cmds[7],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetRestoreDoubleToneUndo {
                enabled: true,
                persist: true,
            }),
        }
    );
    assert_eq!(
        cmds[8],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetRestoreDoubleToneUndo {
                enabled: false,
                persist: false,
            }),
        }
    );
    assert_eq!(
        cmds[9],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetToggleHotkey {
                hotkey: "alt+z".to_string(),
                persist: true,
            }),
        }
    );
    assert_eq!(
        cmds[10],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetToggleHotkey {
                hotkey: "ctrl+space".to_string(),
                persist: false,
            }),
        }
    );
    assert_eq!(
        cmds[11],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetHotkeyCapture { active: true }),
        }
    );
    assert_eq!(
        cmds[12],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetHotkeyCapture { active: false }),
        }
    );
    assert_eq!(
        cmds[13],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetActiveEngine {
                engine: Some(ENGINE_VI_TELEX.to_string()),
            }),
        }
    );
    assert_eq!(
        cmds[14],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetActiveEngine { engine: None }),
        }
    );
    assert_eq!(
        cmds[15],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetEnabledEngines {
                engines: vec![ENGINE_VI_TELEX.to_string()],
                persist: true,
            }),
        }
    );
    assert_eq!(
        cmds[16],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SetEnabledEngines {
                engines: vec![ENGINE_VI_TELEX.to_string()],
                persist: false,
            }),
        }
    );
    assert_eq!(
        cmds[17],
        ClientCommand {
            client_id,
            command: Ok(IpcCommand::SelectCandidate { index: 2 }),
        }
    );
    assert!(cmds[18].command.is_err());
    assert!(cmds[19].command.is_err());

    let err_reply = IpcErrorReply::new("invalid command");
    let err_json = serde_json::to_string(&err_reply).expect("serialize error reply");
    server.send_to(client_id, &err_json);
    assert_eq!(read_json_line::<IpcErrorReply>(&mut reader), err_reply);
    assert_eq!(server.client_fds().count(), 1);

    drop(reader);
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(2);
    while server.client_fds().count() > 0 && Instant::now() < deadline {
        server.drain_client_commands(fd, false, &mut cmds);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(server.client_fds().count(), 0);

    let mut oversized_client = UnixStream::connect(&sock_path).expect("connect oversized client");
    wait_for_client_fds(&mut server, &initial, 1);
    let bad_fd = server
        .client_fds()
        .next()
        .expect("oversized client fd")
        .as_raw_fd();
    let payload = vec![b'a'; 9000];
    let _ = oversized_client.write_all(&payload);
    let _ = oversized_client.flush();

    let deadline = Instant::now() + Duration::from_secs(2);
    while server.client_fds().count() > 0 && Instant::now() < deadline {
        server.drain_client_commands(bad_fd, false, &mut cmds);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(server.client_fds().count(), 0);
}

#[test]
fn client_helpers_and_cli_binary_end_to_end() {
    let sock_path = unique_temp_path("e2e", "sock");
    let cfg_path = unique_temp_path("e2e-cfg", "toml");
    let _ = fs::remove_file(&sock_path);
    fs::write(
        &cfg_path,
        "default_profile = \"standard-vi\"\n[profiles]\nauto_en = [\"kitty\"]\nbrowser_safe = [\"helium\"]\n",
    )
    .expect("write temp config");

    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let sock_srv = sock_path.clone();
    let cfg_srv = cfg_path.clone();

    let (ready_tx, ready_rx) = mpsc::channel();
    let server_thread = thread::spawn(move || {
        let cfg = load_config(Some(&cfg_srv)).expect("load temp config");
        let macros = cfg.macro_table();
        let restore_double_tone_undo = cfg.restore_double_tone_undo;
        let mut hotkeys = HotkeyTracker::with_toggle(cfg.toggle_hotkey);
        let mut hotkey_capture: Option<HotkeyCaptureLease> = None;
        let mut pending_candidate_flush: Option<Instant> = None;
        let mut ctx = WindowContext::new(cfg);
        let mut router = InputRouter::with_options(macros, restore_double_tone_undo);
        let mut stats = DaemonStats::default();
        ctx.apply_event(NiriEvent::WindowOpenedOrChanged(NiriWindow {
            id: WindowId(7),
            app_id: "helium".to_string(),
            is_focused: true,
        }));
        let mut last_state = IpcStateEvent::from_context(&ctx);
        let mut server = IpcServer::bind(sock_srv).expect("bind e2e server");
        ready_tx.send(()).expect("signal server ready");

        let mut ready_clients: Vec<(RawFd, bool)> = Vec::new();
        let mut cmds: Vec<ClientCommand> = Vec::new();
        let dead_flags = PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
        let active_flags = PollFlags::IN | dead_flags;
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: 20_000_000,
        };

        while !stop_srv.load(Ordering::Relaxed) {
            ready_clients.clear();
            let accept_ready;
            {
                let client_fds: Vec<BorrowedFd<'_>> = server.client_fds().collect();
                let mut poll_fds = Vec::with_capacity(1 + client_fds.len());
                poll_fds.push(PollFd::from_borrowed_fd(
                    server.listener_fd(),
                    PollFlags::IN,
                ));
                for &fd in &client_fds {
                    poll_fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
                }
                match poll(&mut poll_fds, Some(&timeout)) {
                    Ok(0) => continue,
                    Ok(_) => {}
                    Err(_) => continue,
                }
                accept_ready = poll_fds[0].revents().contains(PollFlags::IN);
                for (offset, pfd) in poll_fds[1..].iter().enumerate() {
                    let revents = pfd.revents();
                    if revents.intersects(active_flags) {
                        ready_clients
                            .push((client_fds[offset].as_raw_fd(), revents.intersects(dead_flags)));
                    }
                }
            }

            if accept_ready {
                server.accept_ready(&last_state);
            }

            for &(fd, dead_hint) in &ready_clients {
                cmds.clear();
                server.drain_client_commands(fd, dead_hint, &mut cmds);
                let mut pending_ops = Vec::new();
                let mut cmd_ctx = IpcCommandCtx {
                    config_path: Some(cfg_srv.as_path()),
                    context: &mut ctx,
                    router: &mut router,
                    hotkeys: &mut hotkeys,
                    hotkey_capture: &mut hotkey_capture,
                    pending_candidate_flush: &mut pending_candidate_flush,
                    ipc_server: &mut server,
                    last_ipc_state: &mut last_state,
                    stats: &mut stats,
                    pending_ops: &mut pending_ops,
                };
                for item in cmds.drain(..) {
                    handle_ipc_command(item.client_id, item.command, &mut cmd_ctx);
                }
            }
        }
    });

    ready_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("server started");

    let status_json = fetch_status(&sock_path).expect("fetch_status");
    let status: IpcStateEvent = serde_json::from_str(&status_json).expect("parse status");
    assert_eq!(
        status,
        IpcStateEvent {
            enabled: true,
            mode: "telex".to_string(),
            profile: AppProfile::BrowserSafe,
            app_id: "helium".to_string(),
            window_id: Some(7),
            restore_double_tone_undo: false,
            browser_safe_strategy: BrowserSafeStrategy::SpaceBackspace,
            toggle_hotkey: "ctrl+shift".to_string(),
            active_engine: Some(ENGINE_VI_TELEX.to_string()),
            enabled_engines: vec![ENGINE_VI_TELEX.to_string()],
            candidate: None,
            overview_open: false,
        }
    );

    let (watch_tx, watch_rx) = mpsc::channel();
    let sock_watch = sock_path.clone();
    let watcher = thread::spawn(move || {
        let mut count = 0usize;
        let _ = watch_events(&sock_watch, |line| {
            let ev: IpcStateEvent = serde_json::from_str(line).expect("parse watched event");
            watch_tx.send(ev).expect("send watched event");
            count += 1;
            if count >= 4 {
                return Err(io::Error::new(ErrorKind::BrokenPipe, "done"));
            }
            Ok(())
        });
    });

    let first_watch = watch_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("initial watch snapshot");
    assert_eq!(first_watch, status);

    let toggled: IpcStateEvent =
        serde_json::from_str(&send_command(&sock_path, &IpcCommand::Toggle).expect("toggle"))
            .expect("parse toggle");
    assert!(!toggled.enabled);
    assert_eq!(
        watch_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("watch toggle broadcast"),
        toggled
    );

    let noop_off: IpcStateEvent = serde_json::from_str(
        &send_command(&sock_path, &IpcCommand::SetEnabled { enabled: false }).expect("set off"),
    )
    .expect("parse noop off");
    assert!(!noop_off.enabled);
    assert!(watch_rx.recv_timeout(Duration::from_millis(80)).is_err());

    let turned_on: IpcStateEvent = serde_json::from_str(
        &send_command(&sock_path, &IpcCommand::SetEnabled { enabled: true }).expect("set on"),
    )
    .expect("parse set on");
    assert!(turned_on.enabled);
    assert_eq!(
        watch_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("watch on broadcast"),
        turned_on
    );

    let got_state: IpcStateEvent =
        serde_json::from_str(&send_command(&sock_path, &IpcCommand::GetState).expect("get_state"))
            .expect("parse get_state");
    assert_eq!(got_state, turned_on);

    fs::write(
        &cfg_path,
        "[profiles]\nbrowser_safe = []\nauto_en = [\"helium\"]\n",
    )
    .expect("rewrite config");
    let reloaded: IpcStateEvent = serde_json::from_str(
        &send_command(&sock_path, &IpcCommand::ReloadConfig).expect("reload_config"),
    )
    .expect("parse reload");
    assert_eq!(reloaded.profile, AppProfile::AutoEn);
    assert!(!reloaded.enabled);
    assert_eq!(
        watch_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("watch reload broadcast"),
        reloaded
    );

    watcher.join().expect("watcher thread");

    let bin = env!("CARGO_BIN_EXE_wayland-vinput");

    let out_status = ProcessCommand::new(bin)
        .arg("status")
        .env("WAYLAND_VINPUT_SOCKET", &sock_path)
        .output()
        .expect("run status with env socket");
    assert!(out_status.status.success());
    let env_state: IpcStateEvent =
        serde_json::from_str(String::from_utf8(out_status.stdout).unwrap().trim())
            .expect("parse bin status");
    assert_eq!(env_state, reloaded);

    let out_on = ProcessCommand::new(bin)
        .args(["on", "--socket"])
        .arg(&sock_path)
        .output()
        .expect("run on");
    assert!(out_on.status.success());
    let on_state: IpcStateEvent =
        serde_json::from_str(String::from_utf8(out_on.stdout).unwrap().trim())
            .expect("parse bin on");
    assert!(on_state.enabled);

    let out_off = ProcessCommand::new(bin)
        .args(["off", "--socket"])
        .arg(&sock_path)
        .output()
        .expect("run off");
    assert!(out_off.status.success());
    let off_state: IpcStateEvent =
        serde_json::from_str(String::from_utf8(out_off.stdout).unwrap().trim())
            .expect("parse bin off");
    assert!(!off_state.enabled);

    let out_toggle = ProcessCommand::new(bin)
        .args(["toggle", "--socket"])
        .arg(&sock_path)
        .output()
        .expect("run toggle");
    assert!(out_toggle.status.success());
    let toggle_state: IpcStateEvent =
        serde_json::from_str(String::from_utf8(out_toggle.stdout).unwrap().trim())
            .expect("parse bin toggle");
    assert!(toggle_state.enabled);

    let mut watch_child = ProcessCommand::new(bin)
        .args(["watch", "--socket"])
        .arg(&sock_path)
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn watch");
    let mut watch_stdout = BufReader::new(watch_child.stdout.take().expect("watch stdout"));
    let mut first_line = String::new();
    watch_stdout
        .read_line(&mut first_line)
        .expect("read watch stdout line");
    let watched_bin_state: IpcStateEvent =
        serde_json::from_str(first_line.trim()).expect("parse watch stdout JSON");
    assert_eq!(watched_bin_state, toggle_state);
    drop(watch_stdout);
    let _ = watch_child.kill();
    let _ = watch_child.wait();

    fs::write(&cfg_path, "default_profile = [\n").expect("write broken config");
    let out_bad_reload = ProcessCommand::new(bin)
        .args(["reload", "--socket"])
        .arg(&sock_path)
        .output()
        .expect("run bad reload");
    assert!(!out_bad_reload.status.success());
    let bad_reply: IpcErrorReply =
        serde_json::from_str(String::from_utf8(out_bad_reload.stdout).unwrap().trim())
            .expect("parse reload error reply");
    assert!(!bad_reply.ok);
    assert!(!bad_reply.error.is_empty());

    stop.store(true, Ordering::Relaxed);
    server_thread.join().expect("server thread");
    let _ = fs::remove_file(&cfg_path);
}

#[test]
fn ipc_set_app_profile_and_restore_double_tone_undo_persist_broadcast_and_rollback_on_io_error() {
    let dir = unique_temp_path("persist-ipc", "dir");
    fs::create_dir_all(&dir).expect("create temp dir");
    let sock_path = dir.join("daemon.sock");
    let cfg_path = dir.join("config.toml");
    fs::write(
        &cfg_path,
        "default_profile = \"standard-vi\"\nbrowser_safe_strategy = \"shift-left\"\nrestore_double_tone_undo = false\n[profiles]\nauto_en = [\"kitty\"]\nbrowser_safe = [\"helium\"]\nstandard_vi = []\n[macros]\nko = \"không\"\n",
    )
    .expect("write initial config");

    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let sock_srv = sock_path.clone();
    let cfg_srv = cfg_path.clone();
    let (ready_tx, ready_rx) = mpsc::channel();

    let server_thread = thread::spawn(move || {
        let cfg = load_config(Some(&cfg_srv)).expect("load initial config");
        let macros = cfg.macro_table();
        let restore_double_tone_undo = cfg.restore_double_tone_undo;
        let mut hotkeys = HotkeyTracker::with_toggle(cfg.toggle_hotkey);
        let mut hotkey_capture: Option<HotkeyCaptureLease> = None;
        let mut pending_candidate_flush: Option<Instant> = None;
        let mut ctx = WindowContext::new(cfg);
        let mut router = InputRouter::with_options(macros, restore_double_tone_undo);
        let mut stats = DaemonStats::default();
        ctx.apply_event(NiriEvent::WindowOpenedOrChanged(NiriWindow {
            id: WindowId(42),
            app_id: "helium".to_string(),
            is_focused: true,
        }));

        let key_a = lookup_char('a').expect("key a").evdev_code;
        let mut ops = Vec::new();
        router.handle_key(
            key_a,
            1,
            ModifierMask::NONE,
            ctx.active_mode(),
            ctx.active_profile(),
            &mut ops,
        );
        router.handle_key(
            key_a,
            0,
            ModifierMask::NONE,
            ctx.active_mode(),
            ctx.active_profile(),
            &mut ops,
        );
        assert!(router.is_composing());

        let mut last_state = IpcStateEvent::from_context(&ctx);
        let mut server = IpcServer::bind(sock_srv).expect("bind persist test server");
        ready_tx.send(()).expect("signal server ready");

        let mut ready_clients: Vec<(RawFd, bool)> = Vec::new();
        let mut cmds: Vec<ClientCommand> = Vec::new();
        let dead_flags = PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
        let active_flags = PollFlags::IN | dead_flags;
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: 20_000_000,
        };

        while !stop_srv.load(Ordering::Relaxed) {
            ready_clients.clear();
            let accept_ready;
            {
                let client_fds: Vec<BorrowedFd<'_>> = server.client_fds().collect();
                let mut poll_fds = Vec::with_capacity(1 + client_fds.len());
                poll_fds.push(PollFd::from_borrowed_fd(
                    server.listener_fd(),
                    PollFlags::IN,
                ));
                for &fd in &client_fds {
                    poll_fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
                }
                match poll(&mut poll_fds, Some(&timeout)) {
                    Ok(0) => continue,
                    Ok(_) => {}
                    Err(_) => continue,
                }
                accept_ready = poll_fds[0].revents().contains(PollFlags::IN);
                for (offset, pfd) in poll_fds[1..].iter().enumerate() {
                    let revents = pfd.revents();
                    if revents.intersects(active_flags) {
                        ready_clients
                            .push((client_fds[offset].as_raw_fd(), revents.intersects(dead_flags)));
                    }
                }
            }

            if accept_ready {
                server.accept_ready(&last_state);
            }

            for &(fd, dead_hint) in &ready_clients {
                cmds.clear();
                server.drain_client_commands(fd, dead_hint, &mut cmds);
                let mut pending_ops = Vec::new();
                let mut cmd_ctx = IpcCommandCtx {
                    config_path: Some(cfg_srv.as_path()),
                    context: &mut ctx,
                    router: &mut router,
                    hotkeys: &mut hotkeys,
                    hotkey_capture: &mut hotkey_capture,
                    pending_candidate_flush: &mut pending_candidate_flush,
                    ipc_server: &mut server,
                    last_ipc_state: &mut last_state,
                    stats: &mut stats,
                    pending_ops: &mut pending_ops,
                };
                for item in cmds.drain(..) {
                    handle_ipc_command(item.client_id, item.command, &mut cmd_ctx);
                }
            }
        }

        let still_composing = router.is_composing();
        let typed_coffee = type_router_ascii(&mut router, "coffee ");
        (still_composing, typed_coffee)
    });

    ready_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("server started");

    let (watch_tx, watch_rx) = mpsc::channel();
    let sock_watch = sock_path.clone();
    let watcher = thread::spawn(move || {
        let mut count = 0usize;
        let _ = watch_events(&sock_watch, |line| {
            let ev: IpcStateEvent = serde_json::from_str(line).expect("parse watched event");
            watch_tx.send(ev).expect("send watched event");
            count += 1;
            if count >= 5 {
                return Err(io::Error::new(ErrorKind::BrokenPipe, "done"));
            }
            Ok(())
        });
    });

    let initial = watch_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("initial snapshot");
    assert_eq!(
        initial,
        IpcStateEvent {
            enabled: true,
            mode: "telex".to_string(),
            profile: AppProfile::BrowserSafe,
            app_id: "helium".to_string(),
            window_id: Some(42),
            restore_double_tone_undo: false,
            browser_safe_strategy: BrowserSafeStrategy::ShiftLeft,
            toggle_hotkey: "ctrl+shift".to_string(),
            active_engine: Some(ENGINE_VI_TELEX.to_string()),
            enabled_engines: vec![ENGINE_VI_TELEX.to_string()],
            candidate: None,
            overview_open: false,
        }
    );

    let empty_err: IpcErrorReply = serde_json::from_str(
        &send_command(
            &sock_path,
            &IpcCommand::SetAppProfile {
                app_id: "   ".to_string(),
                profile: AppProfile::AutoEn,
                persist: true,
            },
        )
        .expect("send empty app_id"),
    )
    .expect("parse empty app_id error");
    assert!(!empty_err.ok);
    assert!(!empty_err.error.is_empty());

    let non_persisted: IpcStateEvent = serde_json::from_str(
        &send_command(
            &sock_path,
            &IpcCommand::SetAppProfile {
                app_id: "helium".to_string(),
                profile: AppProfile::AutoEn,
                persist: false,
            },
        )
        .expect("set_app_profile non-persisted"),
    )
    .expect("parse non-persisted reply");
    assert_eq!(non_persisted.profile, AppProfile::AutoEn);
    assert!(!non_persisted.enabled);
    assert_eq!(
        watch_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("watch non-persisted broadcast"),
        non_persisted
    );
    assert_eq!(
        load_config(Some(&cfg_path))
            .expect("config unchanged on disk")
            .profile_for_app("helium"),
        AppProfile::BrowserSafe
    );

    let persisted: IpcStateEvent = serde_json::from_str(
        &send_command(
            &sock_path,
            &IpcCommand::SetAppProfile {
                app_id: "helium".to_string(),
                profile: AppProfile::StandardVi,
                persist: true,
            },
        )
        .expect("set_app_profile persisted"),
    )
    .expect("parse persisted reply");
    assert_eq!(persisted.profile, AppProfile::StandardVi);
    assert!(persisted.enabled);
    assert_eq!(
        watch_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("watch persisted broadcast"),
        persisted
    );
    let saved_cfg = load_config(Some(&cfg_path)).expect("load persisted config");
    assert_eq!(saved_cfg.profile_for_app("helium"), AppProfile::StandardVi);
    assert_eq!(saved_cfg.browser_safe_strategy, BrowserSafeStrategy::ShiftLeft);
    assert_eq!(saved_cfg.macros.get("ko").map(String::as_str), Some("không"));

    let undo_on: IpcStateEvent = serde_json::from_str(
        &send_command(
            &sock_path,
            &IpcCommand::SetRestoreDoubleToneUndo {
                enabled: true,
                persist: true,
            },
        )
        .expect("enable restore_double_tone_undo"),
    )
    .expect("parse restore_double_tone_undo on");
    assert!(undo_on.restore_double_tone_undo);
    assert_eq!(
        watch_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("watch undo on broadcast"),
        undo_on
    );
    assert!(
        load_config(Some(&cfg_path))
            .expect("load persisted restore_double_tone_undo")
            .restore_double_tone_undo
    );

    let undo_off: IpcStateEvent = serde_json::from_str(
        &send_command(
            &sock_path,
            &IpcCommand::SetRestoreDoubleToneUndo {
                enabled: false,
                persist: false,
            },
        )
        .expect("disable restore_double_tone_undo non-persisted"),
    )
    .expect("parse restore_double_tone_undo off");
    assert!(!undo_off.restore_double_tone_undo);
    assert_eq!(
        watch_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("watch undo off broadcast"),
        undo_off
    );
    assert!(
        load_config(Some(&cfg_path))
            .expect("disk still has restore_double_tone_undo=true")
            .restore_double_tone_undo
    );

    watcher.join().expect("watcher thread");
    stop.store(true, Ordering::Relaxed);
    let (still_composing, typed_coffee) = server_thread.join().expect("server thread");
    assert!(!still_composing, "active profile change must flush router");
    assert_eq!(typed_coffee, "cofee ");

    let fail_sock = dir.join("fail.sock");
    let fail_cfg_dir = dir.join("unwritable-dir");
    fs::create_dir_all(&fail_cfg_dir).expect("create dir at config path");
    let mut ctx = WindowContext::new(DaemonConfig::default());
    ctx.apply_event(NiriEvent::WindowOpenedOrChanged(NiriWindow {
        id: WindowId(8),
        app_id: "helium".to_string(),
        is_focused: true,
    }));
    let mut router = InputRouter::with_options(ctx.config().macro_table(), false);
    let mut hotkeys = HotkeyTracker::with_toggle(ctx.toggle_hotkey());
    let mut hotkey_capture: Option<HotkeyCaptureLease> = None;
    let mut pending_candidate_flush: Option<Instant> = None;
    let mut stats = DaemonStats::default();
    let mut last_state = IpcStateEvent::from_context(&ctx);
    let mut server = IpcServer::bind(fail_sock.clone()).expect("bind fail server");

    let client = UnixStream::connect(&fail_sock).expect("connect fail client");
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set timeout");
    wait_for_client_fds(&mut server, &last_state, 1);
    let mut reader = BufReader::new(client);
    assert_eq!(read_json_line::<IpcStateEvent>(&mut reader), last_state);

    let client_id = server.client_ids().next().expect("client id");
    {
        let mut pending_ops = Vec::new();
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(fail_cfg_dir.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_candidate_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut pending_ops,
        };
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetAppProfile {
                app_id: "helium".to_string(),
                profile: AppProfile::AutoEn,
                persist: true,
            }),
            &mut cmd_ctx,
        );
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetRestoreDoubleToneUndo {
                enabled: true,
                persist: true,
            }),
            &mut cmd_ctx,
        );
    }

    let profile_err: IpcErrorReply = read_json_line(&mut reader);
    let undo_err: IpcErrorReply = read_json_line(&mut reader);
    assert!(!profile_err.ok);
    assert!(!undo_err.ok);
    assert_eq!(ctx.active_profile(), AppProfile::BrowserSafe);
    assert!(!ctx.restore_double_tone_undo());
    assert_eq!(type_router_ascii(&mut router, "coffee "), "cofee ");

    {
        let mut pending_ops = Vec::new();
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(fail_cfg_dir.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_candidate_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut pending_ops,
        };
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetRestoreDoubleToneUndo {
                enabled: true,
                persist: false,
            }),
            &mut cmd_ctx,
        );
    }
    let synced_state: IpcStateEvent = read_json_line(&mut reader);
    assert!(synced_state.restore_double_tone_undo);
    assert_eq!(type_router_ascii(&mut router, "coffee "), "coffee ");

    drop(reader);
    drop(server);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ipc_set_toggle_hotkey_and_hotkey_capture_sync_persist_rollback_and_disconnect() {
    let dir = unique_temp_path("hotkey-ipc", "dir");
    fs::create_dir_all(&dir).expect("create temp dir");
    let sock_path = dir.join("daemon.sock");
    let cfg_path = dir.join("config.toml");
    fs::write(
        &cfg_path,
        "default_profile = \"standard-vi\"\ntoggle_hotkey = \"ctrl+shift\"\n",
    )
    .expect("write initial config");

    let cfg = load_config(Some(&cfg_path)).expect("load initial config");
    let mut ctx = WindowContext::new(cfg);
    let mut router = InputRouter::with_options(ctx.config().macro_table(), false);
    let mut hotkeys = HotkeyTracker::with_toggle(ctx.toggle_hotkey());
    let mut hotkey_capture: Option<HotkeyCaptureLease> = None;
    let mut pending_candidate_flush: Option<Instant> = None;
    let mut stats = DaemonStats::default();
    let mut last_state = IpcStateEvent::from_context(&ctx);
    let mut server = IpcServer::bind(sock_path.clone()).expect("bind hotkey ipc server");

    let client = UnixStream::connect(&sock_path).expect("connect primary client");
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set primary timeout");
    let watcher = UnixStream::connect(&sock_path).expect("connect watcher client");
    watcher
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set watcher timeout");
    wait_for_client_fds(&mut server, &last_state, 2);

    let mut client_reader = BufReader::new(client);
    let mut watcher_reader = BufReader::new(watcher);
    assert_eq!(read_json_line::<IpcStateEvent>(&mut client_reader), last_state);
    assert_eq!(
        read_json_line::<IpcStateEvent>(&mut watcher_reader),
        last_state
    );

    let fds: Vec<RawFd> = server.client_fds().map(|fd| fd.as_raw_fd()).collect();
    let ids: Vec<u64> = server.client_ids().collect();
    let client_fd = fds[0];
    let client_id = ids[0];
    let watcher_id = ids[1];
    assert!(server.has_client(client_id));
    assert!(server.has_client(watcher_id));
    assert_ne!(client_id, watcher_id);

    macro_rules! dispatch {
        ($path:expr, $cid:expr, $cmd:expr) => {{
            let mut pending_ops = Vec::new();
            let mut cmd_ctx = IpcCommandCtx {
                config_path: Some($path),
                context: &mut ctx,
                router: &mut router,
                hotkeys: &mut hotkeys,
                hotkey_capture: &mut hotkey_capture,
                pending_candidate_flush: &mut pending_candidate_flush,
                ipc_server: &mut server,
                last_ipc_state: &mut last_state,
                stats: &mut stats,
                pending_ops: &mut pending_ops,
            };
            handle_ipc_command($cid, Ok($cmd), &mut cmd_ctx);
        }};
    }

    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetToggleHotkey {
            hotkey: "Alt+Z".to_string(),
            persist: true,
        }
    );

    let expected_alt_z = ToggleHotkey::parse("alt+z").expect("alt+z");
    assert_eq!(ctx.toggle_hotkey(), expected_alt_z);
    assert_eq!(hotkeys.toggle_hotkey(), expected_alt_z);
    let reply_alt_z: IpcStateEvent = read_json_line(&mut client_reader);
    let watched_alt_z: IpcStateEvent = read_json_line(&mut watcher_reader);
    assert_eq!(reply_alt_z.toggle_hotkey, "alt+z");
    assert_eq!(watched_alt_z, reply_alt_z);
    assert_eq!(
        load_config(Some(&cfg_path))
            .expect("load persisted hotkey")
            .toggle_hotkey,
        expected_alt_z
    );

    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetToggleHotkey {
            hotkey: "alt+z".to_string(),
            persist: false,
        }
    );
    assert_eq!(
        read_json_line::<IpcStateEvent>(&mut client_reader).toggle_hotkey,
        "alt+z"
    );

    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetToggleHotkey {
            hotkey: "ctrl+space".to_string(),
            persist: false,
        }
    );
    let expected_ctrl_space = ToggleHotkey::parse("ctrl+space").expect("ctrl+space");
    assert_eq!(ctx.toggle_hotkey(), expected_ctrl_space);
    assert_eq!(hotkeys.toggle_hotkey(), expected_ctrl_space);
    assert_eq!(
        read_json_line::<IpcStateEvent>(&mut client_reader).toggle_hotkey,
        "ctrl+space"
    );
    assert_eq!(
        read_json_line::<IpcStateEvent>(&mut watcher_reader).toggle_hotkey,
        "ctrl+space"
    );
    assert_eq!(
        load_config(Some(&cfg_path))
            .expect("disk still has persisted alt+z")
            .toggle_hotkey,
        expected_alt_z
    );

    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetToggleHotkey {
            hotkey: "alt+z".to_string(),
            persist: false,
        }
    );
    let _ = read_json_line::<IpcStateEvent>(&mut client_reader);
    let _ = read_json_line::<IpcStateEvent>(&mut watcher_reader);

    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetToggleHotkey {
            hotkey: "z".to_string(),
            persist: true,
        }
    );
    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetToggleHotkey {
            hotkey: "ctrl+alt+shift+esc".to_string(),
            persist: true,
        }
    );

    let bad_single: IpcErrorReply = read_json_line(&mut client_reader);
    let bad_emergency: IpcErrorReply = read_json_line(&mut client_reader);
    assert!(!bad_single.ok);
    assert!(!bad_emergency.ok);
    assert_eq!(ctx.toggle_hotkey(), expected_alt_z);
    assert_eq!(hotkeys.toggle_hotkey(), expected_alt_z);
    assert_eq!(
        load_config(Some(&cfg_path))
            .expect("disk unchanged after invalid hotkeys")
            .toggle_hotkey,
        expected_alt_z
    );

    let unwritable_dir = dir.join("unwritable-hotkey-cfg");
    fs::create_dir_all(&unwritable_dir).expect("create dir at config path");
    dispatch!(
        unwritable_dir.as_path(),
        client_id,
        IpcCommand::SetToggleHotkey {
            hotkey: "ctrl+space".to_string(),
            persist: true,
        }
    );
    let io_err: IpcErrorReply = read_json_line(&mut client_reader);
    assert!(!io_err.ok);
    assert_eq!(ctx.toggle_hotkey(), expected_alt_z);
    assert_eq!(hotkeys.toggle_hotkey(), expected_alt_z);

    fs::write(&cfg_path, "toggle_hotkey = \"alt+shift\"\n").expect("rewrite config");
    dispatch!(cfg_path.as_path(), client_id, IpcCommand::ReloadConfig);
    let expected_alt_shift = ToggleHotkey::parse("alt+shift").expect("alt+shift");
    assert_eq!(ctx.toggle_hotkey(), expected_alt_shift);
    assert_eq!(hotkeys.toggle_hotkey(), expected_alt_shift);
    assert_eq!(
        read_json_line::<IpcStateEvent>(&mut client_reader).toggle_hotkey,
        "alt+shift"
    );
    assert_eq!(
        read_json_line::<IpcStateEvent>(&mut watcher_reader).toggle_hotkey,
        "alt+shift"
    );

    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetHotkeyCapture { active: true }
    );
    assert!(hotkeys.is_capture_suspended());
    assert!(hotkey_capture.is_some_and(|lease| lease.is_held_by(client_id)));
    assert_eq!(
        read_json_line::<IpcStateEvent>(&mut client_reader),
        last_state
    );

    dispatch!(
        cfg_path.as_path(),
        watcher_id,
        IpcCommand::SetHotkeyCapture { active: false }
    );
    assert!(
        hotkeys.is_capture_suspended(),
        "non-holder client must not release another client's capture lease"
    );
    assert!(hotkey_capture.is_some_and(|lease| lease.is_held_by(client_id)));
    assert_eq!(
        read_json_line::<IpcStateEvent>(&mut watcher_reader),
        last_state
    );

    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetHotkeyCapture { active: false }
    );
    assert!(!hotkeys.is_capture_suspended());
    assert!(hotkey_capture.is_none());
    assert_eq!(
        read_json_line::<IpcStateEvent>(&mut client_reader),
        last_state
    );

    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetHotkeyCapture { active: true }
    );
    assert!(hotkeys.is_capture_suspended());
    let lease = hotkey_capture.expect("capture lease");
    assert_eq!(lease.holder_id(), client_id);
    reconcile_hotkey_capture(
        &server,
        &mut hotkeys,
        &mut hotkey_capture,
        lease.expires_at(),
    );
    assert!(!hotkeys.is_capture_suspended());
    assert!(hotkey_capture.is_none());
    let _ = read_json_line::<IpcStateEvent>(&mut client_reader);

    dispatch!(
        cfg_path.as_path(),
        client_id,
        IpcCommand::SetHotkeyCapture { active: true }
    );
    assert!(hotkeys.is_capture_suspended());
    drop(client_reader);

    let mut cmds = Vec::new();
    let disconnect_deadline = Instant::now() + Duration::from_secs(2);
    while server.has_client(client_id) && Instant::now() < disconnect_deadline {
        server.drain_client_commands(client_fd, false, &mut cmds);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!server.has_client(client_id));

    let reconnecting = UnixStream::connect(&sock_path).expect("connect replacement client");
    wait_for_client_fds(&mut server, &last_state, 2);
    let replacement_id = server
        .client_ids()
        .find(|&id| id != watcher_id)
        .expect("replacement client id");
    assert!(replacement_id > client_id);
    assert!(!server.has_client(client_id));

    reconcile_hotkey_capture(&server, &mut hotkeys, &mut hotkey_capture, Instant::now());
    assert!(!hotkeys.is_capture_suspended());
    assert!(hotkey_capture.is_none());
    drop(reconnecting);

    drop(watcher_reader);
    drop(server);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_parses_all_ipc_subcommands_and_rejects_invalid_flags() {
    assert_eq!(
        parse_slice(&[
            "daemon",
            "--config",
            "/tmp/a.toml",
            "--socket",
            "/tmp/a.sock",
            "--stats",
            "--duration-secs",
            "10",
        ]),
        Ok(Command::Daemon {
            config: Some(PathBuf::from("/tmp/a.toml")),
            socket: Some(PathBuf::from("/tmp/a.sock")),
            stats: true,
            duration_secs: Some(10),
        })
    );
    assert!(parse_slice(&["daemon", "--socket"]).is_err());

    let cases: &[(&str, Command, Command)] = &[
        (
            "status",
            Command::Status { socket: None },
            Command::Status {
                socket: Some(PathBuf::from("/tmp/s.sock")),
            },
        ),
        (
            "toggle",
            Command::Toggle { socket: None },
            Command::Toggle {
                socket: Some(PathBuf::from("/tmp/s.sock")),
            },
        ),
        (
            "on",
            Command::On { socket: None },
            Command::On {
                socket: Some(PathBuf::from("/tmp/s.sock")),
            },
        ),
        (
            "off",
            Command::Off { socket: None },
            Command::Off {
                socket: Some(PathBuf::from("/tmp/s.sock")),
            },
        ),
        (
            "watch",
            Command::Watch { socket: None },
            Command::Watch {
                socket: Some(PathBuf::from("/tmp/s.sock")),
            },
        ),
        (
            "reload",
            Command::Reload { socket: None },
            Command::Reload {
                socket: Some(PathBuf::from("/tmp/s.sock")),
            },
        ),
        (
            "tray",
            Command::Tray { socket: None },
            Command::Tray {
                socket: Some(PathBuf::from("/tmp/s.sock")),
            },
        ),
        (
            "gui",
            Command::Gui { socket: None },
            Command::Gui {
                socket: Some(PathBuf::from("/tmp/s.sock")),
            },
        ),
        (
            "candidate-ui",
            Command::CandidateUi { socket: None },
            Command::CandidateUi {
                socket: Some(PathBuf::from("/tmp/s.sock")),
            },
        ),
    ];

    for (subcmd, without_sock, with_sock) in cases {
        assert_eq!(parse_slice(&[subcmd]), Ok(without_sock.clone()));
        assert_eq!(
            parse_slice(&[subcmd, "--socket", "/tmp/s.sock"]),
            Ok(with_sock.clone())
        );
        assert!(parse_slice(&[subcmd, "--socket"]).is_err());
        assert!(parse_slice(&[subcmd, "--bogus"]).is_err());
    }

    let bin = env!("CARGO_BIN_EXE_wayland-vinput");
    let help = ProcessCommand::new(bin)
        .arg("--help")
        .output()
        .expect("run --help");
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).expect("UTF-8 help");
    for token in [
        "--socket",
        "status",
        "toggle",
        "on",
        "off",
        "watch",
        "reload",
        "tray",
        "gui",
        "candidate-ui",
    ] {
        assert!(help_text.contains(token), "missing {token} in help text");
    }
}

#[test]
fn candidate_ui_cli_resolves_script_via_env_xdg_and_home() {
    let bin = env!("CARGO_BIN_EXE_wayland-vinput");
    let fake_script = unique_temp_path("cand-override", "py");
    fs::write(
        &fake_script,
        "import os\nprint(f\"{os.getpid()}|{os.environ.get('WAYLAND_VINPUT_SOCKET', '')}\")\n",
    )
    .expect("write temp candidate script");

    let sock = PathBuf::from("/tmp/candidate-cli-test.sock");
    let child = ProcessCommand::new(bin)
        .args(["candidate-ui", "--socket"])
        .arg(&sock)
        .env("WAYLAND_VINPUT_CANDIDATES", &fake_script)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn candidate-ui via env override");
    let expected_pid = child.id();
    let out_env = child
        .wait_with_output()
        .expect("wait for candidate-ui via env override");
    assert!(out_env.status.success());
    assert_eq!(
        String::from_utf8(out_env.stdout).expect("UTF-8 stdout").trim(),
        format!("{expected_pid}|{}", sock.display())
    );

    let xdg_root = unique_temp_path("cand-xdg", "dir");
    let xdg_script = xdg_root.join("wayland-vinput/gui/wayland_vinput_candidates.py");
    fs::create_dir_all(xdg_script.parent().expect("parent")).expect("create xdg dir");
    fs::write(&xdg_script, "print('cand-xdg-ok')\n").expect("write xdg script");

    let out_xdg = ProcessCommand::new(bin)
        .arg("candidate-ui")
        .env("WAYLAND_VINPUT_CANDIDATES", "")
        .env("XDG_DATA_HOME", &xdg_root)
        .output()
        .expect("run candidate-ui via XDG_DATA_HOME");
    assert!(out_xdg.status.success());
    assert_eq!(
        String::from_utf8(out_xdg.stdout).expect("UTF-8 stdout").trim(),
        "cand-xdg-ok"
    );

    let home_root = unique_temp_path("cand-home", "dir");
    let home_script =
        home_root.join(".local/share/wayland-vinput/gui/wayland_vinput_candidates.py");
    fs::create_dir_all(home_script.parent().expect("parent")).expect("create home dir");
    fs::write(&home_script, "print('cand-home-ok')\n").expect("write home script");

    let out_home = ProcessCommand::new(bin)
        .arg("candidate-ui")
        .env("WAYLAND_VINPUT_CANDIDATES", "")
        .env("XDG_DATA_HOME", "")
        .env("HOME", &home_root)
        .output()
        .expect("run candidate-ui via HOME");
    assert!(out_home.status.success());
    assert_eq!(
        String::from_utf8(out_home.stdout).expect("UTF-8 stdout").trim(),
        "cand-home-ok"
    );

    let out_missing = ProcessCommand::new(bin)
        .arg("candidate-ui")
        .env(
            "WAYLAND_VINPUT_CANDIDATES",
            "/nonexistent/wayland_vinput_candidates.py",
        )
        .output()
        .expect("run candidate-ui with missing script");
    assert!(!out_missing.status.success());

    let _ = fs::remove_file(&fake_script);
    let _ = fs::remove_dir_all(&xdg_root);
    let _ = fs::remove_dir_all(&home_root);
}

#[test]
fn example_config_parses_cleanly() {
    let raw = include_str!("../packaging/config.example.toml");
    let cfg = parse_config_str(raw).expect("parse packaging/config.example.toml");
    assert_eq!(cfg.default_profile, AppProfile::StandardVi);
    assert!(!cfg.restore_double_tone_undo);
    assert_eq!(cfg.toggle_hotkey, ToggleHotkey::default());
    assert_eq!(cfg.enabled_engines, vec![ENGINE_VI_TELEX.to_string()]);
    assert_eq!(cfg.profile_for_app("kitty"), AppProfile::AutoEn);
    assert_eq!(cfg.profile_for_app("helium"), AppProfile::BrowserSafe);
    assert_eq!(
        cfg.profile_for_app("org.telegram.desktop"),
        AppProfile::StandardVi
    );
    let macros = cfg.macro_table();
    assert_eq!(macros.expand("ko").as_deref(), Some("không"));
    assert_eq!(macros.expand("dc").as_deref(), Some("được"));
    assert_eq!(macros.expand("vn").as_deref(), Some("Việt Nam"));
}

#[test]
fn socket_path_resolution_honors_env_xdg_and_tmp_fallback() {
    let bin = env!("CARGO_BIN_EXE_wayland-vinput");

    let xdg_dir = unique_temp_path("xdg-runtime", "dir");
    fs::create_dir_all(&xdg_dir).expect("create temp xdg dir");
    let expected_xdg_sock = xdg_dir.join("wayland-vinput.sock");

    let out_xdg = ProcessCommand::new(bin)
        .arg("status")
        .env("WAYLAND_VINPUT_SOCKET", "")
        .env("XDG_RUNTIME_DIR", &xdg_dir)
        .output()
        .expect("run status with XDG_RUNTIME_DIR");
    assert!(!out_xdg.status.success());
    let stderr_xdg = String::from_utf8(out_xdg.stderr).expect("UTF-8 stderr");
    assert!(
        stderr_xdg.contains(&expected_xdg_sock.display().to_string()),
        "expected XDG socket path in stderr, got: {stderr_xdg}"
    );
    let _ = fs::remove_dir_all(&xdg_dir);

    let uid = unsafe { libc::geteuid() };
    let expected_tmp_sock = format!("/tmp/wayland-vinput-{uid}.sock");
    if fs::symlink_metadata(&expected_tmp_sock).is_err() {
        let out_tmp = ProcessCommand::new(bin)
            .arg("status")
            .env("WAYLAND_VINPUT_SOCKET", "")
            .env("XDG_RUNTIME_DIR", "")
            .output()
            .expect("run status with tmp fallback");
        assert!(!out_tmp.status.success());
        let stderr_tmp = String::from_utf8(out_tmp.stderr).expect("UTF-8 stderr");
        assert!(
            stderr_tmp.contains(&expected_tmp_sock),
            "expected tmp fallback socket path in stderr, got: {stderr_tmp}"
        );
    }
}

#[test]
fn ipc_engine_commands_and_backward_compatible_state_serialization() {
    let legacy_json = r#"{"enabled":true,"mode":"telex","profile":"standard-vi","app_id":"helium","window_id":1,"restore_double_tone_undo":false,"browser_safe_strategy":"space-backspace","toggle_hotkey":"ctrl+shift"}"#;
    let parsed_legacy: IpcStateEvent =
        serde_json::from_str(legacy_json).expect("deserialize legacy IpcStateEvent");
    assert!(parsed_legacy.enabled);
    assert_eq!(parsed_legacy.mode, "telex");
    assert_eq!(parsed_legacy.active_engine, None);
    assert_eq!(
        parsed_legacy.enabled_engines,
        vec![ENGINE_VI_TELEX.to_string()]
    );
    assert_eq!(parsed_legacy.candidate, None);

    let dir = unique_temp_path("engine-ipc", "dir");
    fs::create_dir_all(&dir).expect("create temp dir");
    let sock_path = dir.join("daemon.sock");
    let cfg_path = dir.join("config.toml");
    fs::write(&cfg_path, "default_profile = \"standard-vi\"\n").expect("write config");

    let cfg = load_config(Some(&cfg_path)).expect("load config");
    let mut router = InputRouter::from_config(&cfg);
    let mut ctx = WindowContext::new(cfg);
    let mut hotkeys = HotkeyTracker::with_toggle(ctx.toggle_hotkey());
    let mut hotkey_capture: Option<HotkeyCaptureLease> = None;
    let mut pending_candidate_flush: Option<Instant> = None;
    let mut stats = DaemonStats::default();
    let mut last_state = IpcStateEvent::from_context(&ctx);
    let serialized_state = serde_json::to_string(&last_state).expect("serialize state");
    assert!(
        !serialized_state.contains("\"candidate\""),
        "candidate field must be omitted when None: {serialized_state}"
    );

    let with_cand = IpcStateEvent::from_context_with_candidate(
        &ctx,
        Some(CandidateState {
            engine_id: "demo".to_string(),
            preedit: "ni".to_string(),
            candidates: vec!["你".to_string()],
            selected: 0,
            page: 0,
            total_pages: 1,
        }),
    );
    let serialized_cand = serde_json::to_string(&with_cand).expect("serialize candidate state");
    assert!(serialized_cand.contains("\"candidate\""));
    assert_eq!(
        serde_json::from_str::<IpcStateEvent>(&serialized_cand)
            .expect("round-trip candidate state"),
        with_cand
    );

    let mut server = IpcServer::bind(sock_path.clone()).expect("bind server");
    let client = UnixStream::connect(&sock_path).expect("connect client");
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("read timeout");
    wait_for_client_fds(&mut server, &last_state, 1);
    let mut reader = BufReader::new(client);
    assert_eq!(read_json_line::<IpcStateEvent>(&mut reader), last_state);

    let client_id = server.client_ids().next().expect("client id");

    let mut pending_ops = Vec::new();
    let key_a = lookup_char('a').expect("key a").evdev_code;
    router.handle_key_for_engine(
        key_a,
        1,
        ModifierMask::NONE,
        ctx.active_engine(),
        ctx.active_profile(),
        &mut pending_ops,
    );
    router.handle_key_for_engine(
        key_a,
        0,
        ModifierMask::NONE,
        ctx.active_engine(),
        ctx.active_profile(),
        &mut pending_ops,
    );
    pending_ops.clear();
    assert!(router.is_composing());

    {
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(cfg_path.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_candidate_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut pending_ops,
        };
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetActiveEngine { engine: None }),
            &mut cmd_ctx,
        );
        assert!(
            !cmd_ctx.router.is_composing(),
            "switching active engine must flush composing buffer"
        );
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetActiveEngine {
                engine: Some(ENGINE_VI_TELEX.to_string()),
            }),
            &mut cmd_ctx,
        );
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetActiveEngine {
                engine: Some("nonexistent".to_string()),
            }),
            &mut cmd_ctx,
        );
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetEnabledEngines {
                engines: vec![ENGINE_VI_TELEX.to_string()],
                persist: true,
            }),
            &mut cmd_ctx,
        );
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetEnabledEngines {
                engines: vec![],
                persist: true,
            }),
            &mut cmd_ctx,
        );
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SelectCandidate { index: 0 }),
            &mut cmd_ctx,
        );
    }

    let unwritable_dir = dir.join("unwritable-engines-cfg");
    fs::create_dir_all(&unwritable_dir).expect("create unwritable dir");
    {
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(unwritable_dir.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_candidate_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut pending_ops,
        };
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetEnabledEngines {
                engines: vec![ENGINE_VI_TELEX.to_string()],
                persist: true,
            }),
            &mut cmd_ctx,
        );
    }

    let off_reply: IpcStateEvent = read_json_line(&mut reader);
    assert!(!off_reply.enabled);
    assert_eq!(off_reply.active_engine, None);
    assert_eq!(off_reply.mode, "telex");

    let on_reply: IpcStateEvent = read_json_line(&mut reader);
    assert!(on_reply.enabled);
    assert_eq!(on_reply.active_engine.as_deref(), Some(ENGINE_VI_TELEX));
    assert_eq!(on_reply.mode, "telex");

    let unknown_err: IpcErrorReply = read_json_line(&mut reader);
    assert!(!unknown_err.ok);

    let enabled_ok: IpcStateEvent = read_json_line(&mut reader);
    assert_eq!(enabled_ok.enabled_engines, vec![ENGINE_VI_TELEX.to_string()]);
    assert_eq!(
        load_config(Some(&cfg_path))
            .expect("reload persisted config")
            .enabled_engines,
        vec![ENGINE_VI_TELEX.to_string()]
    );

    let empty_engines_err: IpcErrorReply = read_json_line(&mut reader);
    assert!(!empty_engines_err.ok);

    let no_cand_err: IpcErrorReply = read_json_line(&mut reader);
    assert!(!no_cand_err.ok);
    assert!(pending_ops.is_empty());

    let io_err: IpcErrorReply = read_json_line(&mut reader);
    assert!(!io_err.ok);

    {
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(cfg_path.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_candidate_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut pending_ops,
        };
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetEnabledEngines {
                engines: vec![ENGINE_VI_TELEX.to_string(), ENGINE_ZH_PINYIN.to_string()],
                persist: true,
            }),
            &mut cmd_ctx,
        );
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetActiveEngine {
                engine: Some(ENGINE_ZH_PINYIN.to_string()),
            }),
            &mut cmd_ctx,
        );
    }

    for ch in "nihao".chars() {
        let code = lookup_char(ch).expect("pinyin key").evdev_code;
        router.handle_key_for_engine(
            code,
            1,
            ModifierMask::NONE,
            ctx.active_engine(),
            ctx.active_profile(),
            &mut pending_ops,
        );
        router.handle_key_for_engine(
            code,
            0,
            ModifierMask::NONE,
            ctx.active_engine(),
            ctx.active_profile(),
            &mut pending_ops,
        );
    }
    assert!(pending_ops.is_empty());

    {
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(cfg_path.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_candidate_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut pending_ops,
        };
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SelectCandidate { index: 0 }),
            &mut cmd_ctx,
        );
    }

    let multi_enabled_reply: IpcStateEvent = read_json_line(&mut reader);
    assert_eq!(
        multi_enabled_reply.enabled_engines,
        vec![ENGINE_VI_TELEX.to_string(), ENGINE_ZH_PINYIN.to_string()]
    );
    let zh_active_reply: IpcStateEvent = read_json_line(&mut reader);
    assert_eq!(zh_active_reply.active_engine.as_deref(), Some(ENGINE_ZH_PINYIN));
    assert_eq!(zh_active_reply.mode, ENGINE_ZH_PINYIN);
    let after_select_reply: IpcStateEvent = read_json_line(&mut reader);
    assert_eq!(after_select_reply.candidate, None);
    assert_eq!(
        pending_ops,
        vec![OutputOp::UnicodeCommit("你好".to_string())]
    );

    drop(reader);
    drop(server);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn candidate_pointer_flush_defers_for_pinyin_cancels_on_select_and_flushes_sync_for_telex() {
    let dir = unique_temp_path("cand-ptr-flush", "dir");
    fs::create_dir_all(&dir).expect("create temp dir");
    let sock_path = dir.join("daemon.sock");
    let cfg_path = dir.join("config.toml");
    fs::write(
        &cfg_path,
        "default_profile = \"standard-vi\"\nenabled_engines = [\"vi-telex\", \"zh-pinyin\"]\n",
    )
    .expect("write config");

    let cfg = load_config(Some(&cfg_path)).expect("load config");
    let mut router = InputRouter::from_config(&cfg);
    let mut ctx = WindowContext::new(cfg);
    let mut hotkeys = HotkeyTracker::with_toggle(ctx.toggle_hotkey());
    let mut hotkey_capture: Option<HotkeyCaptureLease> = None;
    let mut pending_flush: Option<Instant> = None;
    let mut stats = DaemonStats::default();
    let mut last_state = IpcStateEvent::from_context(&ctx);
    let mut server = IpcServer::bind(sock_path.clone()).expect("bind server");

    let client = UnixStream::connect(&sock_path).expect("connect client");
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("read timeout");
    wait_for_client_fds(&mut server, &last_state, 1);
    let mut reader = BufReader::new(client);
    assert_eq!(read_json_line::<IpcStateEvent>(&mut reader), last_state);

    let client_id = server.client_ids().next().expect("client id");

    let mut ops = Vec::new();
    let key_a = lookup_char('a').expect("key a").evdev_code;
    router.handle_key_for_engine(
        key_a,
        1,
        ModifierMask::NONE,
        ctx.active_engine(),
        ctx.active_profile(),
        &mut ops,
    );
    router.handle_key_for_engine(
        key_a,
        0,
        ModifierMask::NONE,
        ctx.active_engine(),
        ctx.active_profile(),
        &mut ops,
    );
    ops.clear();
    assert!(router.is_composing());

    let t0 = Instant::now();
    assert!(handle_pointer_flush(&ctx, &mut router, &mut pending_flush, t0));
    assert_eq!(pending_flush, None);
    assert!(!router.is_composing());

    assert_eq!(
        ctx.set_active_engine(Some(ENGINE_ZH_PINYIN)),
        Ok(true)
    );
    for ch in "nihao".chars() {
        let code = lookup_char(ch).expect("pinyin key").evdev_code;
        router.handle_key_for_engine(
            code,
            1,
            ModifierMask::NONE,
            ctx.active_engine(),
            ctx.active_profile(),
            &mut ops,
        );
        router.handle_key_for_engine(
            code,
            0,
            ModifierMask::NONE,
            ctx.active_engine(),
            ctx.active_profile(),
            &mut ops,
        );
    }
    assert!(ops.is_empty());
    assert!(router.is_composing_engine(ctx.active_engine()));
    last_state = IpcStateEvent::from_context_with_candidate(
        &ctx,
        router.candidate_state(ctx.active_engine()),
    );
    assert!(last_state.candidate.is_some());

    assert!(!handle_pointer_flush(&ctx, &mut router, &mut pending_flush, t0));
    assert_eq!(pending_flush, Some(t0 + CANDIDATE_POINTER_FLUSH_DELAY));
    assert!(router.is_composing_engine(ctx.active_engine()));

    assert!(!reconcile_candidate_pointer_flush(
        &mut server,
        &ctx,
        &mut router,
        &mut last_state,
        &mut pending_flush,
        t0 + Duration::from_millis(100),
    ));
    assert!(router.is_composing_engine(ctx.active_engine()));

    {
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(cfg_path.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut ops,
        };
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SelectCandidate { index: 0 }),
            &mut cmd_ctx,
        );
    }
    assert_eq!(pending_flush, None);
    assert_eq!(ops, vec![OutputOp::UnicodeCommit("你好".to_string())]);
    let selected_reply: IpcStateEvent = read_json_line(&mut reader);
    assert_eq!(selected_reply.candidate, None);
    ops.clear();

    for ch in "nihao".chars() {
        let code = lookup_char(ch).expect("pinyin key").evdev_code;
        router.handle_key_for_engine(
            code,
            1,
            ModifierMask::NONE,
            ctx.active_engine(),
            ctx.active_profile(),
            &mut ops,
        );
        router.handle_key_for_engine(
            code,
            0,
            ModifierMask::NONE,
            ctx.active_engine(),
            ctx.active_profile(),
            &mut ops,
        );
    }
    last_state = IpcStateEvent::from_context_with_candidate(
        &ctx,
        router.candidate_state(ctx.active_engine()),
    );
    assert!(last_state.candidate.is_some());

    let t1 = t0 + Duration::from_secs(1);
    assert!(!handle_pointer_flush(&ctx, &mut router, &mut pending_flush, t1));
    assert_eq!(pending_flush, Some(t1 + CANDIDATE_POINTER_FLUSH_DELAY));
    assert!(reconcile_candidate_pointer_flush(
        &mut server,
        &ctx,
        &mut router,
        &mut last_state,
        &mut pending_flush,
        t1 + CANDIDATE_POINTER_FLUSH_DELAY,
    ));
    assert_eq!(pending_flush, None);
    assert!(!router.is_composing_engine(ctx.active_engine()));
    let expired_reply: IpcStateEvent = read_json_line(&mut reader);
    assert_eq!(expired_reply.candidate, None);

    drop(reader);
    drop(server);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ipc_state_event_overview_open_roundtrip_and_backward_compatibility() {
    let mut ctx = WindowContext::new(DaemonConfig::default());
    ctx.apply_event(NiriEvent::WindowOpenedOrChanged(NiriWindow {
        id: WindowId(7),
        app_id: "helium".to_string(),
        is_focused: true,
    }));
    assert!(!ctx.is_overview_open());

    let normal = IpcStateEvent::from_context(&ctx);
    assert!(!normal.overview_open);
    let normal_json = serde_json::to_string(&normal).expect("serialize normal state");
    assert!(!normal_json.contains("overview_open"));
    let parsed_legacy: IpcStateEvent =
        serde_json::from_str(&normal_json).expect("deserialize legacy JSON without overview_open");
    assert!(!parsed_legacy.overview_open);

    ctx.apply_event(NiriEvent::OverviewOpenedOrClosed(true));
    assert!(ctx.is_overview_open());
    let overview = IpcStateEvent::from_context(&ctx);
    assert!(overview.overview_open);
    assert!(!overview.enabled);
    let overview_json = serde_json::to_string(&overview).expect("serialize overview state");
    assert!(overview_json.contains("\"overview_open\":true"));
    let parsed_overview: IpcStateEvent =
        serde_json::from_str(&overview_json).expect("deserialize overview JSON");
    assert!(parsed_overview.overview_open);
}

#[test]
fn p23_hotkey_capture_bypass_solo_mod_cancel_uinput_sync_and_disconnect_release() {
    let dir = unique_temp_path("p23-loop", "dir");
    fs::create_dir_all(&dir).expect("create temp dir");
    let sock_path = dir.join("daemon.sock");
    let cfg_path = dir.join("config.toml");
    fs::write(
        &cfg_path,
        "default_profile = \"standard-vi\"\nenabled_engines = [\"vi-telex\", \"zh-pinyin\"]\n",
    )
    .expect("write config");

    let cfg = load_config(Some(&cfg_path)).expect("load config");
    let mut router = InputRouter::from_config(&cfg);
    let mut ctx = WindowContext::new(cfg);
    ctx.apply_event(NiriEvent::WindowOpenedOrChanged(NiriWindow {
        id: WindowId(1),
        app_id: "helium".to_string(),
        is_focused: true,
    }));
    let mut hotkeys = HotkeyTracker::with_toggle(ctx.toggle_hotkey());
    let mut hotkey_capture: Option<HotkeyCaptureLease> = None;
    let mut pending_flush: Option<Instant> = None;
    let mut stats = DaemonStats::default();
    let mut last_state = IpcStateEvent::from_context(&ctx);
    let mut server = IpcServer::bind(sock_path.clone()).expect("bind server");

    let client = UnixStream::connect(&sock_path).expect("connect client");
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("read timeout");
    wait_for_client_fds(&mut server, &last_state, 1);
    let mut reader = BufReader::new(client);
    assert_eq!(read_json_line::<IpcStateEvent>(&mut reader), last_state);

    let client_id = server.client_ids().next().expect("client id");

    let mut ops = Vec::new();
    for ch in "use".chars() {
        let code = lookup_char(ch).expect("vi key").evdev_code;
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 1 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 0 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
    }
    assert!(router.is_composing());
    ops.clear();

    for (code, value) in [
        (EVDEV_LEFTCTRL, 1),
        (EVDEV_LEFTSHIFT, 1),
        (EVDEV_LEFTSHIFT, 0),
    ] {
        let act = process_daemon_key_event(
            RawKeyEvent { code, value },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
        assert!(!act.toggled);
    }
    assert!(router.is_uinput_held(EVDEV_LEFTCTRL));
    ops.clear();

    let toggle_act = process_daemon_key_event(
        RawKeyEvent {
            code: EVDEV_LEFTCTRL,
            value: 0,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    assert!(toggle_act.toggled);
    assert!(toggle_act.engine_changed);
    assert_eq!(ctx.active_engine(), Some(ENGINE_ZH_PINYIN));
    assert!(
        !router.is_uinput_held(EVDEV_LEFTCTRL),
        "ModifierChord release must sync router.uinput_held"
    );
    assert_eq!(
        ops,
        vec![
            OutputOp::VkDiff {
                backspaces: 1,
                text: "se".to_string(),
                browser_safe: true,
            },
            OutputOp::UinputKey {
                code: EVDEV_LEFTCTRL,
                value: 0,
            },
        ]
    );
    assert!(!router.is_composing());

    ops.clear();
    for ch in "nihao".chars() {
        let code = lookup_char(ch).expect("zh key").evdev_code;
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 1 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 0 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
    }
    assert!(router.is_composing_engine(Some(ENGINE_ZH_PINYIN)));
    last_state = IpcStateEvent::from_context_with_candidate(
        &ctx,
        router.candidate_state(ctx.active_engine()),
    );
    assert!(last_state.candidate.is_some());

    {
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(cfg_path.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut ops,
        };
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetHotkeyCapture { active: true }),
            &mut cmd_ctx,
        );
    }
    assert!(!router.is_composing_engine(Some(ENGINE_ZH_PINYIN)));
    let capture_reply: IpcStateEvent = read_json_line(&mut reader);
    assert_eq!(capture_reply.candidate, None);

    ops.clear();
    let key_a = lookup_char('a').expect("a").evdev_code;
    let key_1 = lookup_char('1').expect("1").evdev_code;
    for code in [key_a, key_1, EVDEV_ESC, EVDEV_CAPSLOCK] {
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 1 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            hotkey_capture.is_some(),
            &mut pending_flush,
            &mut ops,
        );
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 0 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            hotkey_capture.is_some(),
            &mut pending_flush,
            &mut ops,
        );
    }
    assert!(router.caps_lock());
    assert!(!router.is_composing());
    assert_eq!(
        ops,
        vec![
            OutputOp::UinputKey { code: key_a, value: 1 },
            OutputOp::UinputKey { code: key_a, value: 0 },
            OutputOp::UinputKey { code: key_1, value: 1 },
            OutputOp::UinputKey { code: key_1, value: 0 },
            OutputOp::UinputKey { code: EVDEV_ESC, value: 1 },
            OutputOp::UinputKey { code: EVDEV_ESC, value: 0 },
            OutputOp::UinputKey { code: EVDEV_CAPSLOCK, value: 1 },
            OutputOp::UinputKey { code: EVDEV_CAPSLOCK, value: 0 },
        ]
    );

    ops.clear();
    for (code, value) in [
        (EVDEV_LEFTMETA, 1),
        (EVDEV_CAPSLOCK, 1),
        (EVDEV_CAPSLOCK, 0),
        (EVDEV_LEFTMETA, 0),
    ] {
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            hotkey_capture.is_some(),
            &mut pending_flush,
            &mut ops,
        );
    }
    assert!(router.caps_lock());

    {
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(cfg_path.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut ops,
        };
        handle_ipc_command(
            client_id,
            Ok(IpcCommand::SetHotkeyCapture { active: false }),
            &mut cmd_ctx,
        );
    }
    let _ = read_json_line::<IpcStateEvent>(&mut reader);
    assert!(hotkey_capture.is_none());

    router.set_caps_lock(false);
    assert_eq!(ctx.set_active_engine(Some(ENGINE_VI_TELEX)), Ok(true));
    let alt_z = ToggleHotkey::parse("alt+z").expect("alt+z");
    hotkeys.set_toggle_hotkey(alt_z);
    let key_z = lookup_char('z').expect("z").evdev_code;
    ops.clear();
    for ch in "use".chars() {
        let code = lookup_char(ch).expect("vi key").evdev_code;
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 1 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 0 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
    }
    ops.clear();
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: EVDEV_LEFTALT,
            value: 1,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    ops.clear();
    let alt_z_act = process_daemon_key_event(
        RawKeyEvent {
            code: key_z,
            value: 1,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    assert!(alt_z_act.toggled);
    assert_eq!(
        ops,
        vec![
            OutputOp::VkDiff {
                backspaces: 1,
                text: "se".to_string(),
                browser_safe: true,
            },
            OutputOp::UinputKey {
                code: MODIFIER_CANCEL_KEY,
                value: 1,
            },
            OutputOp::UinputKey {
                code: MODIFIER_CANCEL_KEY,
                value: 0,
            },
        ]
    );
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: key_z,
            value: 0,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: EVDEV_LEFTALT,
            value: 0,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    assert_eq!(ctx.active_engine(), Some(ENGINE_ZH_PINYIN));

    let super_space = ToggleHotkey::parse("super+space").expect("super+space");
    hotkeys.set_toggle_hotkey(super_space);
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: EVDEV_LEFTMETA,
            value: 1,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    ops.clear();
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: EVDEV_SPACE,
            value: 1,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    assert_eq!(
        ops,
        vec![
            OutputOp::UinputKey {
                code: MODIFIER_CANCEL_KEY,
                value: 1,
            },
            OutputOp::UinputKey {
                code: MODIFIER_CANCEL_KEY,
                value: 0,
            },
        ]
    );
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: EVDEV_SPACE,
            value: 0,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: EVDEV_LEFTMETA,
            value: 0,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    assert_eq!(ctx.active_engine(), None);

    let f12 = ToggleHotkey::parse("f12").expect("f12");
    let key_f12 = f12.key_code().expect("f12 keycode");
    hotkeys.set_toggle_hotkey(f12);
    ops.clear();
    let f12_act = process_daemon_key_event(
        RawKeyEvent {
            code: key_f12,
            value: 1,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    assert!(f12_act.toggled);
    assert!(ops.is_empty());
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: key_f12,
            value: 0,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));

    ops.clear();
    for ch in "use".chars() {
        let code = lookup_char(ch).expect("vi key").evdev_code;
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 1 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
        let _ = process_daemon_key_event(
            RawKeyEvent { code, value: 0 },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
    }
    ops.clear();
    {
        let mut cmd_ctx = IpcCommandCtx {
            config_path: Some(cfg_path.as_path()),
            context: &mut ctx,
            router: &mut router,
            hotkeys: &mut hotkeys,
            hotkey_capture: &mut hotkey_capture,
            pending_candidate_flush: &mut pending_flush,
            ipc_server: &mut server,
            last_ipc_state: &mut last_state,
            stats: &mut stats,
            pending_ops: &mut ops,
        };
        handle_ipc_command(client_id, Ok(IpcCommand::Toggle), &mut cmd_ctx);
    }
    let _ = read_json_line::<IpcStateEvent>(&mut reader);
    assert_eq!(
        ops,
        vec![OutputOp::VkDiff {
            backspaces: 1,
            text: "se".to_string(),
            browser_safe: true,
        }]
    );
    assert_eq!(ctx.set_active_engine(Some(ENGINE_VI_TELEX)), Ok(true));

    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));
    ctx.apply_event(NiriEvent::OverviewOpenedOrClosed(true));
    hotkeys.set_toggle_hotkey(ToggleHotkey::DEFAULT);
    ops.clear();
    for (code, value) in [
        (EVDEV_LEFTCTRL, 1),
        (EVDEV_LEFTSHIFT, 1),
        (EVDEV_LEFTSHIFT, 0),
        (EVDEV_LEFTCTRL, 0),
    ] {
        let act = process_daemon_key_event(
            RawKeyEvent { code, value },
            &mut hotkeys,
            &mut ctx,
            &mut router,
            false,
            &mut pending_flush,
            &mut ops,
        );
        assert!(!act.toggled);
        assert!(!act.engine_changed);
    }
    assert!(!router.is_uinput_held(EVDEV_LEFTCTRL));
    ctx.apply_event(NiriEvent::OverviewOpenedOrClosed(false));
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));

    ops.clear();
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: EVDEV_LEFTSHIFT,
            value: 1,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    let _ = process_daemon_key_event(
        RawKeyEvent {
            code: key_a,
            value: 1,
        },
        &mut hotkeys,
        &mut ctx,
        &mut router,
        false,
        &mut pending_flush,
        &mut ops,
    );
    assert!(hotkeys.modifiers().contains(ModifierMask::SHIFT));
    assert!(router.is_uinput_held(EVDEV_LEFTSHIFT));

    ops.clear();
    release_disconnected_keys(&[EVDEV_LEFTSHIFT, key_a], &mut hotkeys, &mut router, &mut ops);
    assert!(hotkeys.modifiers().is_empty());
    assert!(!router.is_uinput_held(EVDEV_LEFTSHIFT));
    assert_eq!(
        ops,
        vec![OutputOp::UinputKey {
            code: EVDEV_LEFTSHIFT,
            value: 0,
        }]
    );

    drop(reader);
    drop(server);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p24_cli_simulate_supports_engine_flag_config_loading_and_zh_pinyin() {
    assert_eq!(
        parse_slice(&["--simulate", "nhungw"]),
        Ok(Command::Simulate {
            keystrokes: "nhungw".to_string(),
            engine: ENGINE_VI_TELEX.to_string(),
        })
    );
    assert_eq!(
        parse_slice(&["--simulate", "nhungw", "--engine", "vi-telex"]),
        Ok(Command::Simulate {
            keystrokes: "nhungw".to_string(),
            engine: ENGINE_VI_TELEX.to_string(),
        })
    );
    assert_eq!(
        parse_slice(&["--simulate", "--engine", "zh-pinyin", "nihao1"]),
        Ok(Command::Simulate {
            keystrokes: "nihao1".to_string(),
            engine: ENGINE_ZH_PINYIN.to_string(),
        })
    );
    assert_eq!(
        parse_slice(&["--simulate", "nihao1", "--engine", "zh-pinyin"]),
        Ok(Command::Simulate {
            keystrokes: "nihao1".to_string(),
            engine: ENGINE_ZH_PINYIN.to_string(),
        })
    );
    assert_eq!(
        parse_slice(&["--simulate", "-"]),
        Ok(Command::Simulate {
            keystrokes: "-".to_string(),
            engine: ENGINE_VI_TELEX.to_string(),
        })
    );
    assert_eq!(
        parse_slice(&["--simulate", "--", "--engine"]),
        Ok(Command::Simulate {
            keystrokes: "--engine".to_string(),
            engine: ENGINE_VI_TELEX.to_string(),
        })
    );
    assert_eq!(
        parse_slice(&["--simulate", "--engine", "zh-pinyin", "--", "--foo"]),
        Ok(Command::Simulate {
            keystrokes: "--foo".to_string(),
            engine: ENGINE_ZH_PINYIN.to_string(),
        })
    );

    assert!(parse_slice(&["--simulate"]).is_err());
    assert!(parse_slice(&["--simulate", "--"]).is_err());
    assert!(parse_slice(&["--simulate", "--", "abc", "--engine", "zh-pinyin"]).is_err());
    assert!(parse_slice(&["--simulate", "--engine", "zh-pinyin"]).is_err());
    assert!(parse_slice(&["--simulate", "abc", "--engine"]).is_err());
    assert!(parse_slice(&["--simulate", "abc", "--engine", "bogus"]).is_err());
    assert!(
        parse_slice(&["--simulate", "abc", "--engine", "vi-telex", "--engine", "zh-pinyin"])
            .is_err()
    );
    assert!(parse_slice(&["--engine", "zh-pinyin"]).is_err());

    let bin = env!("CARGO_BIN_EXE_wayland-vinput");

    let xdg_dir = unique_temp_path("sim-cfg", "dir");
    let cfg_dir = xdg_dir.join("wayland-vinput");
    fs::create_dir_all(&cfg_dir).expect("create sim xdg dir");
    fs::write(
        cfg_dir.join("config.toml"),
        "restore_double_tone_undo = true\n[macros]\nko = \"không\"\n",
    )
    .expect("write sim config");

    let vi_out = ProcessCommand::new(bin)
        .args(["--simulate", "ko coffee ", "--engine", "vi-telex"])
        .env("XDG_CONFIG_HOME", &xdg_dir)
        .output()
        .expect("run vi-telex simulate with config");
    assert!(vi_out.status.success());
    let vi_stdout = String::from_utf8(vi_out.stdout).expect("UTF-8 vi stdout");
    assert!(
        vi_stdout.contains("final: không coffee "),
        "expected config macro and restore_double_tone_undo in output:\n{vi_stdout}"
    );

    fs::write(cfg_dir.join("config.toml"), "default_profile = [\n")
        .expect("write malformed config");
    let fallback_out = ProcessCommand::new(bin)
        .args(["--simulate", "nhungw "])
        .env("XDG_CONFIG_HOME", &xdg_dir)
        .output()
        .expect("run simulate with malformed config fallback");
    assert!(fallback_out.status.success());
    let fallback_stdout = String::from_utf8(fallback_out.stdout).expect("UTF-8 fallback stdout");
    assert!(fallback_stdout.contains("final: nhưng "));

    let zh_out = ProcessCommand::new(bin)
        .args([
            "--simulate",
            "--engine",
            "zh-pinyin",
            "nihao1,shi=-1nihao<ENTER>ni<BS>",
        ])
        .env("XDG_CONFIG_HOME", &xdg_dir)
        .output()
        .expect("run zh-pinyin simulate");
    assert!(zh_out.status.success());
    let zh_stdout = String::from_utf8(zh_out.stdout).expect("UTF-8 zh stdout");
    assert!(zh_stdout.contains("preedit=\"ni'hao\""), "stdout:\n{zh_stdout}");
    assert!(zh_stdout.contains("commit=\"你好\""), "stdout:\n{zh_stdout}");
    assert!(zh_stdout.contains("commit=\"，\""), "stdout:\n{zh_stdout}");
    assert!(zh_stdout.contains("page=2/"), "stdout:\n{zh_stdout}");
    assert!(zh_stdout.contains("page=1/"), "stdout:\n{zh_stdout}");
    assert!(zh_stdout.contains("commit=\"nihao\""), "stdout:\n{zh_stdout}");
    assert!(zh_stdout.contains("key=<BS>"), "stdout:\n{zh_stdout}");
    assert!(zh_stdout.contains("final: 你好，"), "stdout:\n{zh_stdout}");

    let zh_space = ProcessCommand::new(bin)
        .args(["--simulate", "nihao ", "--engine", "zh-pinyin"])
        .output()
        .expect("run zh-pinyin space commit");
    assert!(zh_space.status.success());
    let zh_space_stdout = String::from_utf8(zh_space.stdout).expect("UTF-8 zh space stdout");
    assert!(
        zh_space_stdout.contains("final: 你好"),
        "stdout:\n{zh_space_stdout}"
    );

    let bad_eng = ProcessCommand::new(bin)
        .args(["--simulate", "abc", "--engine", "unknown"])
        .output()
        .expect("run unknown engine");
    assert!(!bad_eng.status.success());
    let bad_stderr = String::from_utf8(bad_eng.stderr).expect("UTF-8 bad stderr");
    assert!(
        bad_stderr.contains("unknown input engine"),
        "stderr:\n{bad_stderr}"
    );

    let orphan_eng = ProcessCommand::new(bin)
        .args(["--engine", "zh-pinyin"])
        .output()
        .expect("run orphan --engine");
    assert!(!orphan_eng.status.success());

    let _ = fs::remove_dir_all(&xdg_dir);
}
