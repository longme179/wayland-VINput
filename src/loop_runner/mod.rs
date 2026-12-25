mod ipc_dispatch;
mod passthrough;
mod signal;

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, RawFd};
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use crate::compositor::CompositorBackend;
use crate::config::{BrowserSafeStrategy, load_config};
use crate::context::{NiriEvent, WindowContext};
use crate::hotkey::{HotkeyOutcome, HotkeyTracker, MODIFIER_CANCEL_KEY};
use crate::injector::{DeliveryDispatcher, PhysicalModState};
use crate::input::{DeviceManager, RawKeyEvent, UinputPassthrough, install_panic_ungrab_hook};
use crate::ipc::{ClientCommand, IpcServer, IpcStateEvent, default_socket_path, ignore_sigpipe};
use crate::router::{InputRouter, OutputOp};

pub use ipc_dispatch::{
    HotkeyCaptureLease, IpcCommandCtx, handle_ipc_command, reconcile_hotkey_capture,
};
pub use passthrough::{LoopStats, run_passthrough};
pub use signal::SignalFd;

use ipc_dispatch::sync_ipc_state;

const NIRI_RECONNECT_INTERVAL: Duration = Duration::from_secs(1);
pub const CANDIDATE_POINTER_FLUSH_DELAY: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Default)]
pub struct DaemonStats {
    pub key_events: u64,
    pub vk_diffs: u64,
    pub vk_taps: u64,
    pub unicode_commits: u64,
    pub uinput_events: u64,
    pub pointer_flushes: u64,
    pub toggles: u64,
    pub focus_changes: u64,
    pub config_reloads: u64,
    pub emergency_exit: bool,
    pub latencies_ns: Vec<u128>,
}

fn compute_poll_timeout(now: Instant, deadlines: &[Option<Instant>]) -> Option<Timespec> {
    let target = deadlines.iter().copied().flatten().min()?;
    let rem = target.saturating_duration_since(now);
    Some(Timespec::try_from(rem).unwrap_or(Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    }))
}

pub fn handle_pointer_flush(
    context: &WindowContext,
    router: &mut InputRouter,
    pending_candidate_flush: &mut Option<Instant>,
    now: Instant,
) -> bool {
    let active_engine = context.active_engine();
    if router.uses_candidates(active_engine) && router.is_composing_engine(active_engine) {
        *pending_candidate_flush = Some(now + CANDIDATE_POINTER_FLUSH_DELAY);
        false
    } else {
        *pending_candidate_flush = None;
        router.flush();
        true
    }
}

pub fn reconcile_candidate_pointer_flush(
    ipc_server: &mut IpcServer,
    context: &WindowContext,
    router: &mut InputRouter,
    last_ipc_state: &mut IpcStateEvent,
    pending_candidate_flush: &mut Option<Instant>,
    now: Instant,
) -> bool {
    if pending_candidate_flush.is_some_and(|at| now >= at) {
        *pending_candidate_flush = None;
        router.flush();
        sync_ipc_state(ipc_server, context, router, last_ipc_state);
        true
    } else {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEventAction {
    pub emergency_exit: bool,
    pub toggled: bool,
    pub engine_changed: bool,
    pub sync_candidates: bool,
}

pub fn process_daemon_key_event(
    ev: RawKeyEvent,
    hotkeys: &mut HotkeyTracker,
    context: &mut WindowContext,
    router: &mut InputRouter,
    hotkey_capture_active: bool,
    pending_candidate_flush: &mut Option<Instant>,
    ops: &mut Vec<OutputOp>,
) -> KeyEventAction {
    match hotkeys.on_key(ev.code, ev.value) {
        HotkeyOutcome::EmergencyRelease => KeyEventAction {
            emergency_exit: true,
            toggled: false,
            engine_changed: false,
            sync_candidates: false,
        },
        HotkeyOutcome::ToggleLanguage { swallow } => {
            let prev_engine = context.active_engine().map(str::to_string);
            let profile = context.active_profile();
            let overview_open = context.is_overview_open();
            let new_engine = context.cycle_active_engine().map(str::to_string);
            let engine_changed = prev_engine != new_engine;
            *pending_candidate_flush = None;

            if engine_changed {
                router.deactivate_engine(prev_engine.as_deref(), profile, ops);
            }

            if !swallow {
                router.sync_uinput_key(ev.code, ev.value);
                ops.push(OutputOp::UinputKey {
                    code: ev.code,
                    value: ev.value,
                });
            } else if !hotkeys.modifiers().is_empty() {
                ops.push(OutputOp::UinputKey {
                    code: MODIFIER_CANCEL_KEY,
                    value: 1,
                });
                ops.push(OutputOp::UinputKey {
                    code: MODIFIER_CANCEL_KEY,
                    value: 0,
                });
            }

            KeyEventAction {
                emergency_exit: false,
                toggled: !overview_open,
                engine_changed,
                sync_candidates: true,
            }
        }
        HotkeyOutcome::SwallowKey => KeyEventAction {
            emergency_exit: false,
            toggled: false,
            engine_changed: false,
            sync_candidates: false,
        },
        HotkeyOutcome::None => {
            if hotkey_capture_active {
                *pending_candidate_flush = None;
                router.passthrough_key(ev.code, ev.value, hotkeys.modifiers(), ops);
                return KeyEventAction {
                    emergency_exit: false,
                    toggled: false,
                    engine_changed: false,
                    sync_candidates: false,
                };
            }
            if ev.value != 0 {
                *pending_candidate_flush = None;
            }
            let active_engine = context.active_engine();
            router.handle_key_for_engine(
                ev.code,
                ev.value,
                hotkeys.modifiers(),
                active_engine,
                context.active_profile(),
                ops,
            );
            KeyEventAction {
                emergency_exit: false,
                toggled: false,
                engine_changed: false,
                sync_candidates: ev.value != 0 && router.uses_candidates(active_engine),
            }
        }
    }
}

pub fn release_disconnected_keys(
    codes: &[u16],
    hotkeys: &mut HotkeyTracker,
    router: &mut InputRouter,
    ops: &mut Vec<OutputOp>,
) {
    for &code in codes {
        hotkeys.release_disconnected_key(code);
        router.release_disconnected_key(code, ops);
    }
}

fn dispatch_output_ops(
    ops: &mut Vec<OutputOp>,
    uinput: &mut UinputPassthrough,
    dispatcher: &mut DeliveryDispatcher,
    browser_safe_strategy: BrowserSafeStrategy,
    phys_mods: PhysicalModState,
    stats: &mut DaemonStats,
) -> io::Result<Option<char>> {
    let summary = dispatcher.dispatch_ops(ops, browser_safe_strategy, phys_mods, |code, value| {
        uinput.emit_key(code, value)
    })?;
    stats.uinput_events += summary.uinput_events;
    stats.vk_diffs += summary.vk_diffs;
    stats.vk_taps += summary.vk_taps;
    stats.unicode_commits += summary.unicode_commits;
    Ok(summary.unsupported_char)
}

struct DisconnectFlushCtx<'a> {
    hotkeys: &'a mut HotkeyTracker,
    router: &'a mut InputRouter,
    ops_buf: &'a mut Vec<OutputOp>,
    uinput: &'a mut UinputPassthrough,
    dispatcher: &'a mut DeliveryDispatcher,
    browser_safe_strategy: BrowserSafeStrategy,
    stats: &'a mut DaemonStats,
}

fn flush_disconnected_keys(
    disconnected_keys: &mut Vec<u16>,
    ctx: &mut DisconnectFlushCtx<'_>,
) -> io::Result<()> {
    if disconnected_keys.is_empty() {
        return Ok(());
    }
    ctx.ops_buf.clear();
    release_disconnected_keys(disconnected_keys, ctx.hotkeys, ctx.router, ctx.ops_buf);
    let phys_mods = PhysicalModState::new(ctx.hotkeys.modifiers(), ctx.router.caps_lock());
    let _ = dispatch_output_ops(
        ctx.ops_buf,
        ctx.uinput,
        ctx.dispatcher,
        ctx.browser_safe_strategy,
        phys_mods,
        ctx.stats,
    )?;
    for code in disconnected_keys.drain(..) {
        if ctx.uinput.release_key_if_pressed(code)? {
            ctx.dispatcher.on_uinput_key();
            ctx.stats.uinput_events += 1;
        }
    }
    Ok(())
}

pub fn run_daemon(
    config_path: Option<&Path>,
    socket_path: Option<&Path>,
    collect_stats: bool,
    duration: Option<Duration>,
) -> io::Result<DaemonStats> {
    ignore_sigpipe();
    install_panic_ungrab_hook();

    let config = load_config(config_path).map_err(|err| io::Error::other(err.to_string()))?;
    let sock_path = socket_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_socket_path);
    let mut ipc_server = IpcServer::bind(sock_path)?;

    let mut router = InputRouter::from_config(&config);
    let mut context = WindowContext::new(config);

    let mut uinput = UinputPassthrough::create()?;
    let mut devices = DeviceManager::new()?;
    let initial_leds = devices.lock_led_state();
    let mut caps_lock_seeded = initial_leds.caps_lock.is_some();
    let mut num_lock_seeded = initial_leds.num_lock.is_some();
    let initial_caps_lock = initial_leds.caps_lock.unwrap_or(false);
    let initial_num_lock = initial_leds.num_lock.unwrap_or(false);
    router.set_caps_lock(initial_caps_lock);
    router.set_num_lock(initial_num_lock);
    let (mut dispatcher, upload_dur) = DeliveryDispatcher::connect_with_mods(
        PhysicalModState::from_shift_caps(false, initial_caps_lock),
    )
    .map_err(|err| io::Error::other(err.to_string()))?;
    let signal_fd = SignalFd::new()?;

    let compositor_enabled = CompositorBackend::has_configured_env();
    let mut compositor_ipc = match CompositorBackend::connect_from_env() {
        Ok(ipc) => ipc,
        Err(err) => {
            eprintln!("warning: failed to connect to compositor IPC ({err}); will retry");
            None
        }
    };
    if let Some(ipc) = compositor_ipc.as_mut()
        && ipc.has_pending_events()
    {
        let mut initial_events = Vec::new();
        if let Ok(true) = ipc.drain_events(&mut initial_events) {
            for ev in initial_events {
                context.apply_event(ev);
            }
        }
    }
    let mut next_compositor_retry = if compositor_enabled && compositor_ipc.is_none() {
        Some(Instant::now() + NIRI_RECONNECT_INTERVAL)
    } else {
        None
    };

    let mut last_ipc_state = IpcStateEvent::from_context_with_candidate(
        &context,
        router.candidate_state(context.active_engine()),
    );

    let compositor_label = compositor_ipc
        .as_ref()
        .map(|ipc| ipc.kind().to_string())
        .unwrap_or_else(|| "none".to_string());
    eprintln!(
        "daemon active: {} keyboard(s) {:?}, {} pointer(s) {:?}, compositor={}, socket={}, vk_upload={}us, mode={:?}, hotkey={} (emergency ungrab: Ctrl+Alt+Shift+Escape)",
        devices.keyboard_count(),
        devices.keyboard_names(),
        devices.pointer_count(),
        devices.pointer_names(),
        compositor_label,
        ipc_server.path().display(),
        upload_dur.as_micros(),
        context.active_mode(),
        context.toggle_hotkey(),
    );

    let mut hotkeys = HotkeyTracker::with_toggle(context.toggle_hotkey());
    let mut hotkey_capture: Option<HotkeyCaptureLease> = None;
    let mut pending_candidate_flush: Option<Instant> = None;
    let mut stats = DaemonStats::default();
    let deadline = duration.map(|d| Instant::now() + d);

    let mut ready_kbs: Vec<(RawFd, bool)> = Vec::new();
    let mut ready_ptrs: Vec<(RawFd, bool)> = Vec::new();
    let mut ready_ipc_clients: Vec<(RawFd, bool)> = Vec::new();
    let mut watching_pointers = false;
    let mut key_buf: Vec<RawKeyEvent> = Vec::new();
    let mut disconnected_keys: Vec<u16> = Vec::new();
    let mut ops_buf: Vec<OutputOp> = Vec::new();
    let mut niri_events: Vec<NiriEvent> = Vec::new();
    let mut ipc_cmds: Vec<ClientCommand> = Vec::new();
    let mut loop_err: Option<io::Error> = None;

    let dead_flags = PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
    let active_flags = PollFlags::IN | dead_flags;

    'event_loop: loop {
        let now = Instant::now();
        if deadline.is_some_and(|end| now >= end) {
            break;
        }
        reconcile_hotkey_capture(&ipc_server, &mut hotkeys, &mut hotkey_capture, now);
        reconcile_candidate_pointer_flush(
            &mut ipc_server,
            &context,
            &mut router,
            &mut last_ipc_state,
            &mut pending_candidate_flush,
            now,
        );
        if compositor_ipc.is_none() && next_compositor_retry.is_some_and(|at| now >= at) {
            match CompositorBackend::connect_from_env() {
                Ok(Some(mut ipc)) => {
                    let kind = ipc.kind();
                    if ipc.has_pending_events() {
                        niri_events.clear();
                        if let Ok(true) = ipc.drain_events(&mut niri_events) {
                            for ev in niri_events.drain(..) {
                                context.apply_event(ev);
                            }
                            sync_ipc_state(
                                &mut ipc_server,
                                &context,
                                &router,
                                &mut last_ipc_state,
                            );
                        }
                    }
                    compositor_ipc = Some(ipc);
                    next_compositor_retry = None;
                    eprintln!("compositor IPC ({kind}) reconnected");
                }
                Ok(None) => {
                    next_compositor_retry = None;
                }
                Err(_) => {
                    next_compositor_retry = Some(now + NIRI_RECONNECT_INTERVAL);
                }
            }
        }

        let timeout = compute_poll_timeout(
            Instant::now(),
            &[
                deadline,
                next_compositor_retry,
                hotkey_capture.map(HotkeyCaptureLease::expires_at),
                pending_candidate_flush,
            ],
        );

        ready_kbs.clear();
        ready_ptrs.clear();
        ready_ipc_clients.clear();
        let signal_ready;
        let hotplug_ready;
        let ipc_accept_ready;
        let compositor_ready;
        let compositor_dead;

        let should_watch_pointers =
            router.has_flushable_state(context.active_engine()) || hotkeys.is_arming();
        if should_watch_pointers && !watching_pointers {
            devices.discard_stale_pointer_events();
        }
        watching_pointers = should_watch_pointers;

        {
            let kb_fds: Vec<BorrowedFd<'_>> = devices.keyboard_fds().collect();
            let ptr_fds: Vec<BorrowedFd<'_>> = if watching_pointers {
                devices.pointer_fds().collect()
            } else {
                Vec::new()
            };
            let ipc_client_fds: Vec<BorrowedFd<'_>> = ipc_server.client_fds().collect();
            let has_compositor = compositor_ipc.is_some();
            let kb_start = if has_compositor { 4 } else { 3 };
            let ptr_start = kb_start + kb_fds.len();
            let ipc_client_start = ptr_start + ptr_fds.len();

            let mut poll_fds = Vec::with_capacity(ipc_client_start + ipc_client_fds.len());
            poll_fds.push(PollFd::new(&signal_fd, PollFlags::IN));
            poll_fds.push(PollFd::from_borrowed_fd(devices.inotify_fd(), PollFlags::IN));
            poll_fds.push(PollFd::from_borrowed_fd(
                ipc_server.listener_fd(),
                PollFlags::IN,
            ));
            if let Some(ipc) = compositor_ipc.as_ref() {
                poll_fds.push(PollFd::new(ipc, PollFlags::IN));
            }
            for &fd in &kb_fds {
                poll_fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
            }
            for &fd in &ptr_fds {
                poll_fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
            }
            for &fd in &ipc_client_fds {
                poll_fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
            }

            match poll(&mut poll_fds, timeout.as_ref()) {
                Ok(0) => continue,
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(err) => {
                    loop_err = Some(io::Error::from(err));
                    break;
                }
            }

            signal_ready = poll_fds[0].revents().contains(PollFlags::IN);
            hotplug_ready = poll_fds[1].revents().contains(PollFlags::IN);
            ipc_accept_ready = poll_fds[2].revents().contains(PollFlags::IN);
            if has_compositor {
                let revents = poll_fds[3].revents();
                compositor_ready = revents.intersects(active_flags);
                compositor_dead = revents.intersects(dead_flags);
            } else {
                compositor_ready = false;
                compositor_dead = false;
            }

            for (offset, pfd) in poll_fds[kb_start..ptr_start].iter().enumerate() {
                let revents = pfd.revents();
                if revents.intersects(active_flags) {
                    ready_kbs.push((kb_fds[offset].as_raw_fd(), revents.intersects(dead_flags)));
                }
            }
            for (offset, pfd) in poll_fds[ptr_start..ipc_client_start].iter().enumerate() {
                let revents = pfd.revents();
                if revents.intersects(active_flags) {
                    ready_ptrs.push((ptr_fds[offset].as_raw_fd(), revents.intersects(dead_flags)));
                }
            }
            for (offset, pfd) in poll_fds[ipc_client_start..].iter().enumerate() {
                let revents = pfd.revents();
                if revents.intersects(active_flags) {
                    ready_ipc_clients.push((
                        ipc_client_fds[offset].as_raw_fd(),
                        revents.intersects(dead_flags),
                    ));
                }
            }
        }

        if signal_ready {
            match signal_fd.drain_signal() {
                Ok(Some(libc::SIGHUP)) => match load_config(config_path) {
                    Ok(new_cfg) => {
                        let toggle_hotkey = new_cfg.toggle_hotkey;
                        let prev_engine = context.active_engine().map(str::to_string);
                        let prev_profile = context.active_profile();
                        pending_candidate_flush = None;
                        context.reload_config(new_cfg);
                        if prev_engine.as_deref() != context.active_engine() {
                            ops_buf.clear();
                            router.deactivate_engine(
                                prev_engine.as_deref(),
                                prev_profile,
                                &mut ops_buf,
                            );
                            if !ops_buf.is_empty() {
                                let phys_mods =
                                    PhysicalModState::new(hotkeys.modifiers(), router.caps_lock());
                                if let Err(err) = dispatch_output_ops(
                                    &mut ops_buf,
                                    &mut uinput,
                                    &mut dispatcher,
                                    context.browser_safe_strategy(),
                                    phys_mods,
                                    &mut stats,
                                ) {
                                    loop_err = Some(err);
                                    break 'event_loop;
                                }
                            }
                            dispatcher.on_engine_changed();
                        }
                        router.reload_from_config(context.config());
                        hotkeys.set_toggle_hotkey(toggle_hotkey);
                        stats.config_reloads += 1;
                        sync_ipc_state(&mut ipc_server, &context, &router, &mut last_ipc_state);
                        eprintln!("reloaded config (#{})", stats.config_reloads);
                    }
                    Err(err) => {
                        eprintln!("warning: failed to reload config: {err}");
                    }
                },
                Ok(Some(sig)) => {
                    eprintln!("received signal {sig}, releasing keyboards");
                    break;
                }
                Ok(None) => {}
                Err(err) => {
                    loop_err = Some(err);
                    break;
                }
            }
        }

        if compositor_ready {
            niri_events.clear();
            let mut drop_compositor = false;
            if let Some(ipc) = compositor_ipc.as_mut() {
                match ipc.drain_events(&mut niri_events) {
                    Ok(true) => {
                        if compositor_dead {
                            drop_compositor = true;
                        }
                    }
                    Ok(false) => {
                        drop_compositor = true;
                    }
                    Err(err) => {
                        eprintln!("warning: compositor IPC read failed ({err}); reconnecting");
                        drop_compositor = true;
                    }
                }
            }

            for ev in niri_events.drain(..) {
                let overview_toggled = matches!(ev, NiriEvent::OverviewOpenedOrClosed(_));
                let delta = context.apply_event(ev);
                if delta.focus_changed {
                    stats.focus_changes += 1;
                }
                if delta.focus_changed || delta.mode_changed || overview_toggled {
                    dispatcher.on_focus_changed();
                }
                if delta.focus_changed || delta.mode_changed {
                    pending_candidate_flush = None;
                    router.flush();
                }
            }
            sync_ipc_state(&mut ipc_server, &context, &router, &mut last_ipc_state);

            if drop_compositor {
                compositor_ipc = None;
                if compositor_enabled {
                    next_compositor_retry = Some(Instant::now() + NIRI_RECONNECT_INTERVAL);
                }
            }
        }

        if ipc_accept_ready {
            ipc_server.accept_ready(&last_ipc_state);
        }

        for &(fd, dead_hint) in &ready_ipc_clients {
            ipc_cmds.clear();
            ipc_server.drain_client_commands(fd, dead_hint, &mut ipc_cmds);
            for item in ipc_cmds.drain(..) {
                ops_buf.clear();
                let prev_engine = context.active_engine().map(str::to_string);
                {
                    let mut cmd_ctx = IpcCommandCtx {
                        config_path,
                        context: &mut context,
                        router: &mut router,
                        hotkeys: &mut hotkeys,
                        hotkey_capture: &mut hotkey_capture,
                        pending_candidate_flush: &mut pending_candidate_flush,
                        ipc_server: &mut ipc_server,
                        last_ipc_state: &mut last_ipc_state,
                        stats: &mut stats,
                        pending_ops: &mut ops_buf,
                    };
                    handle_ipc_command(item.client_id, item.command, &mut cmd_ctx);
                }
                let engine_changed = context.active_engine() != prev_engine.as_deref();
                if !ops_buf.is_empty() {
                    let phys_mods = PhysicalModState::new(hotkeys.modifiers(), router.caps_lock());
                    match dispatch_output_ops(
                        &mut ops_buf,
                        &mut uinput,
                        &mut dispatcher,
                        context.browser_safe_strategy(),
                        phys_mods,
                        &mut stats,
                    ) {
                        Ok(Some(ch)) => {
                            eprintln!(
                                "warning: character '{ch}' (U+{:04X}) has no keymap entry",
                                ch as u32
                            );
                        }
                        Ok(None) => {}
                        Err(err) => {
                            loop_err = Some(err);
                            break 'event_loop;
                        }
                    }
                }
                if engine_changed {
                    dispatcher.on_engine_changed();
                }
            }
        }

        reconcile_hotkey_capture(
            &ipc_server,
            &mut hotkeys,
            &mut hotkey_capture,
            Instant::now(),
        );

        for &(fd, dead_hint) in &ready_kbs {
            key_buf.clear();
            disconnected_keys.clear();
            devices.drain_keyboard_events(fd, dead_hint, &mut key_buf, &mut disconnected_keys);

            for ev in key_buf.drain(..) {
                stats.key_events += 1;
                let start = collect_stats.then(Instant::now);
                ops_buf.clear();
                let action = process_daemon_key_event(
                    ev,
                    &mut hotkeys,
                    &mut context,
                    &mut router,
                    hotkey_capture.is_some(),
                    &mut pending_candidate_flush,
                    &mut ops_buf,
                );
                if action.emergency_exit {
                    stats.emergency_exit = true;
                    eprintln!("emergency ungrab triggered (Ctrl+Alt+Shift+Escape)");
                    break 'event_loop;
                }
                if !ops_buf.is_empty() {
                    let phys_mods = PhysicalModState::new(hotkeys.modifiers(), router.caps_lock());
                    match dispatch_output_ops(
                        &mut ops_buf,
                        &mut uinput,
                        &mut dispatcher,
                        context.browser_safe_strategy(),
                        phys_mods,
                        &mut stats,
                    ) {
                        Ok(Some(ch)) => {
                            eprintln!(
                                "warning: character '{ch}' (U+{:04X}) has no keymap entry",
                                ch as u32
                            );
                        }
                        Ok(None) => {}
                        Err(err) => {
                            loop_err = Some(err);
                            break 'event_loop;
                        }
                    }
                }
                if action.engine_changed {
                    dispatcher.on_engine_changed();
                }
                if action.toggled {
                    stats.toggles += 1;
                    sync_ipc_state(&mut ipc_server, &context, &router, &mut last_ipc_state);
                    eprintln!(
                        "toggle (#{}): {:?} (app={:?}, hotkey={})",
                        stats.toggles,
                        context.active_engine().unwrap_or("en"),
                        context.active_app_id(),
                        hotkeys.toggle_hotkey(),
                    );
                } else if action.sync_candidates || last_ipc_state.candidate.is_some() {
                    sync_ipc_state(&mut ipc_server, &context, &router, &mut last_ipc_state);
                }
                if let Some(t0) = start {
                    stats.latencies_ns.push(t0.elapsed().as_nanos());
                }
            }

            if let Err(err) = flush_disconnected_keys(
                &mut disconnected_keys,
                &mut DisconnectFlushCtx {
                    hotkeys: &mut hotkeys,
                    router: &mut router,
                    ops_buf: &mut ops_buf,
                    uinput: &mut uinput,
                    dispatcher: &mut dispatcher,
                    browser_safe_strategy: context.browser_safe_strategy(),
                    stats: &mut stats,
                },
            ) {
                loop_err = Some(err);
                break 'event_loop;
            }
        }

        for &(fd, dead_hint) in &ready_ptrs {
            let flushes = devices.drain_pointer_flushes(fd, dead_hint);
            if flushes > 0 {
                hotkeys.on_pointer_activity();
                let flushed_sync = handle_pointer_flush(
                    &context,
                    &mut router,
                    &mut pending_candidate_flush,
                    Instant::now(),
                );
                if flushed_sync && last_ipc_state.candidate.is_some() {
                    sync_ipc_state(&mut ipc_server, &context, &router, &mut last_ipc_state);
                }
                stats.pointer_flushes += flushes as u64;
            }
        }

        if hotplug_ready {
            disconnected_keys.clear();
            let prev_kb_count = devices.keyboard_count();
            match devices.drain_hotplug(&mut disconnected_keys) {
                Ok(new_leds) => {
                    if !caps_lock_seeded
                        && prev_kb_count == 0
                        && let Some(caps_on) = new_leds.caps_lock
                    {
                        router.set_caps_lock(caps_on);
                        caps_lock_seeded = true;
                    }
                    if !num_lock_seeded
                        && prev_kb_count == 0
                        && let Some(num_on) = new_leds.num_lock
                    {
                        router.set_num_lock(num_on);
                        num_lock_seeded = true;
                    }
                    if let Err(err) = flush_disconnected_keys(
                        &mut disconnected_keys,
                        &mut DisconnectFlushCtx {
                            hotkeys: &mut hotkeys,
                            router: &mut router,
                            ops_buf: &mut ops_buf,
                            uinput: &mut uinput,
                            dispatcher: &mut dispatcher,
                            browser_safe_strategy: context.browser_safe_strategy(),
                            stats: &mut stats,
                        },
                    ) {
                        loop_err = Some(err);
                        break 'event_loop;
                    }
                }
                Err(err) => {
                    loop_err = Some(err);
                    break;
                }
            }
        }
    }

    let _ = uinput.release_all_keys();
    devices.ungrab_all();
    drop(dispatcher);

    match loop_err {
        Some(err) => Err(err),
        None => Ok(stats),
    }
}
