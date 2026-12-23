use std::env;
use std::io::{self, ErrorKind};
use std::mem::{size_of, zeroed};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use crate::config::{
    BrowserSafeStrategy, DaemonConfig, default_config_path, load_config, save_config_atomic,
};
use crate::context::{NiriEvent, NiriIpc, WindowContext};
use crate::engines::EngineRegistry;
use crate::hotkey::{HotkeyOutcome, HotkeyTracker, ToggleHotkey};
use crate::injector::DeliveryDispatcher;
use crate::injector::virtual_kb::InjectorError;
use crate::input::{DeviceManager, RawKeyEvent, UinputPassthrough, install_panic_ungrab_hook};
use crate::ipc::{
    IpcCommand, IpcErrorReply, IpcServer, IpcStateEvent, default_socket_path, ignore_sigpipe,
};
use crate::router::{InputRouter, OutputOp};
use crate::types::InputMode;

const NIRI_RECONNECT_INTERVAL: Duration = Duration::from_secs(1);
const HOTKEY_CAPTURE_TIMEOUT: Duration = Duration::from_secs(30);
pub const CANDIDATE_POINTER_FLUSH_DELAY: Duration = Duration::from_millis(200);

pub struct SignalFd {
    fd: OwnedFd,
    prev_mask: libc::sigset_t,
}

impl SignalFd {
    pub fn new() -> io::Result<Self> {
        unsafe {
            let mut mask: libc::sigset_t = zeroed();
            if libc::sigemptyset(&mut mask) != 0 {
                return Err(io::Error::last_os_error());
            }
            for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                if libc::sigaddset(&mut mask, sig) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }

            let mut prev_mask: libc::sigset_t = zeroed();
            if libc::sigprocmask(libc::SIG_BLOCK, &mask, &mut prev_mask) != 0 {
                return Err(io::Error::last_os_error());
            }

            let raw_fd = libc::signalfd(-1, &mask, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC);
            if raw_fd < 0 {
                let err = io::Error::last_os_error();
                libc::sigprocmask(libc::SIG_SETMASK, &prev_mask, ptr::null_mut());
                return Err(err);
            }

            Ok(Self {
                fd: OwnedFd::from_raw_fd(raw_fd),
                prev_mask,
            })
        }
    }

    pub fn drain_signal(&self) -> io::Result<Option<i32>> {
        let mut received = None;
        loop {
            let mut info: libc::signalfd_siginfo = unsafe { zeroed() };
            let ret = unsafe {
                libc::read(
                    self.fd.as_raw_fd(),
                    (&mut info as *mut libc::signalfd_siginfo).cast(),
                    size_of::<libc::signalfd_siginfo>(),
                )
            };
            if ret < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == ErrorKind::WouldBlock {
                    return Ok(received);
                }
                return Err(err);
            }
            if ret as usize == size_of::<libc::signalfd_siginfo>() {
                let sig = info.ssi_signo as i32;
                if !matches!(received, Some(libc::SIGINT | libc::SIGTERM)) {
                    received = Some(sig);
                }
            } else {
                return Ok(received);
            }
        }
    }
}

impl AsFd for SignalFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl Drop for SignalFd {
    fn drop(&mut self) {
        unsafe {
            libc::sigprocmask(libc::SIG_SETMASK, &self.prev_mask, ptr::null_mut());
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoopStats {
    pub key_events: u64,
    pub pointer_flushes: u64,
    pub toggles: u64,
    pub emergency_exit: bool,
    pub latencies_ns: Vec<u128>,
}

pub fn run_passthrough(collect_stats: bool, duration: Option<Duration>) -> io::Result<LoopStats> {
    install_panic_ungrab_hook();

    let mut uinput = UinputPassthrough::create()?;
    let mut devices = DeviceManager::new()?;
    let signal_fd = SignalFd::new()?;

    eprintln!(
        "passthrough active: {} keyboard(s) {:?}, {} pointer(s) {:?} (emergency ungrab: Ctrl+Alt+Shift+Escape)",
        devices.keyboard_count(),
        devices.keyboard_names(),
        devices.pointer_count(),
        devices.pointer_names(),
    );

    let mut hotkeys = HotkeyTracker::new();
    let mut stats = LoopStats::default();
    let deadline = duration.map(|d| Instant::now() + d);

    let mut ready_kbs: Vec<(RawFd, bool)> = Vec::new();
    let mut ready_ptrs: Vec<(RawFd, bool)> = Vec::new();
    let mut key_buf: Vec<RawKeyEvent> = Vec::new();
    let mut loop_err: Option<io::Error> = None;

    let dead_flags = PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
    let active_flags = PollFlags::IN | dead_flags;

    'event_loop: loop {
        let timeout = match deadline {
            Some(end) => {
                let Some(rem) = end.checked_duration_since(Instant::now()) else {
                    break;
                };
                Some(Timespec::try_from(rem).unwrap_or(Timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                }))
            }
            None => None,
        };

        ready_kbs.clear();
        ready_ptrs.clear();
        let signal_ready;
        let hotplug_ready;

        {
            let kb_fds: Vec<BorrowedFd<'_>> = devices.keyboard_fds().collect();
            let ptr_fds: Vec<BorrowedFd<'_>> = devices.pointer_fds().collect();
            let kb_start = 2;
            let ptr_start = kb_start + kb_fds.len();

            let mut poll_fds = Vec::with_capacity(ptr_start + ptr_fds.len());
            poll_fds.push(PollFd::new(&signal_fd, PollFlags::IN));
            poll_fds.push(PollFd::from_borrowed_fd(devices.inotify_fd(), PollFlags::IN));
            for &fd in &kb_fds {
                poll_fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
            }
            for &fd in &ptr_fds {
                poll_fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
            }

            match poll(&mut poll_fds, timeout.as_ref()) {
                Ok(0) => {
                    if deadline.is_some_and(|end| Instant::now() >= end) {
                        break;
                    }
                    continue;
                }
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(err) => {
                    loop_err = Some(io::Error::from(err));
                    break;
                }
            }

            signal_ready = poll_fds[0].revents().contains(PollFlags::IN);
            hotplug_ready = poll_fds[1].revents().contains(PollFlags::IN);

            for (offset, pfd) in poll_fds[kb_start..ptr_start].iter().enumerate() {
                let revents = pfd.revents();
                if revents.intersects(active_flags) {
                    ready_kbs.push((kb_fds[offset].as_raw_fd(), revents.intersects(dead_flags)));
                }
            }
            for (offset, pfd) in poll_fds[ptr_start..].iter().enumerate() {
                let revents = pfd.revents();
                if revents.intersects(active_flags) {
                    ready_ptrs.push((ptr_fds[offset].as_raw_fd(), revents.intersects(dead_flags)));
                }
            }
        }

        if signal_ready {
            match signal_fd.drain_signal() {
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

        for &(fd, dead_hint) in &ready_kbs {
            let fetch_start = collect_stats.then(Instant::now);
            key_buf.clear();
            devices.drain_keyboard_events(fd, dead_hint, &mut key_buf);

            for ev in key_buf.drain(..) {
                stats.key_events += 1;
                match hotkeys.on_key(ev.code, ev.value) {
                    HotkeyOutcome::EmergencyRelease => {
                        stats.emergency_exit = true;
                        eprintln!("emergency ungrab triggered (Ctrl+Alt+Shift+Escape)");
                        break 'event_loop;
                    }
                    HotkeyOutcome::ToggleLanguage { swallow } => {
                        stats.toggles += 1;
                        eprintln!(
                            "hotkey: {} language toggle (#{})",
                            hotkeys.toggle_hotkey().display_label(),
                            stats.toggles
                        );
                        if !swallow
                            && let Err(err) = uinput.emit_key(ev.code, ev.value)
                        {
                            loop_err = Some(err);
                            break 'event_loop;
                        }
                    }
                    HotkeyOutcome::SwallowKey => {}
                    HotkeyOutcome::None => {
                        if let Err(err) = uinput.emit_key(ev.code, ev.value) {
                            loop_err = Some(err);
                            break 'event_loop;
                        }
                    }
                }
                if let Some(t0) = fetch_start {
                    stats.latencies_ns.push(t0.elapsed().as_nanos());
                }
            }
        }

        for &(fd, dead_hint) in &ready_ptrs {
            let flushes = devices.drain_pointer_flushes(fd, dead_hint);
            if flushes > 0 {
                hotkeys.on_pointer_activity();
                stats.pointer_flushes += flushes as u64;
                eprintln!("pointer flush (#{})", stats.pointer_flushes);
            }
        }

        if hotplug_ready && let Err(err) = devices.drain_hotplug() {
            loop_err = Some(err);
            break;
        }
    }

    let _ = uinput.release_all_keys();
    devices.ungrab_all();

    match loop_err {
        Some(err) => Err(err),
        None => Ok(stats),
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyCaptureLease {
    holder_fd: RawFd,
    expires_at: Instant,
}

impl HotkeyCaptureLease {
    pub fn acquire(holder_fd: RawFd, now: Instant) -> Self {
        Self {
            holder_fd,
            expires_at: now + HOTKEY_CAPTURE_TIMEOUT,
        }
    }

    pub const fn holder_fd(self) -> RawFd {
        self.holder_fd
    }

    pub const fn expires_at(self) -> Instant {
        self.expires_at
    }

    pub const fn is_held_by(self, fd: RawFd) -> bool {
        self.holder_fd == fd
    }

    pub fn is_expired_or_disconnected(self, now: Instant, ipc_server: &IpcServer) -> bool {
        now >= self.expires_at || !ipc_server.has_client(self.holder_fd)
    }
}

pub fn reconcile_hotkey_capture(
    ipc_server: &IpcServer,
    hotkeys: &mut HotkeyTracker,
    hotkey_capture: &mut Option<HotkeyCaptureLease>,
    now: Instant,
) {
    if let Some(lease) = *hotkey_capture
        && lease.is_expired_or_disconnected(now, ipc_server)
    {
        *hotkey_capture = None;
        hotkeys.set_capture_suspended(false);
    }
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

fn sync_ipc_state(
    ipc_server: &mut IpcServer,
    context: &WindowContext,
    router: &InputRouter,
    last_state: &mut IpcStateEvent,
) -> bool {
    let candidate = router.candidate_state(context.active_engine());
    let current = IpcStateEvent::from_context_with_candidate(context, candidate);
    if current != *last_state {
        *last_state = current;
        ipc_server.broadcast(last_state);
        true
    } else {
        false
    }
}

fn send_ipc_state(ipc_server: &mut IpcServer, fd: RawFd, state: &IpcStateEvent) {
    if let Ok(line) = serde_json::to_string(state) {
        ipc_server.send_to(fd, &line);
    }
}

fn send_ipc_error(ipc_server: &mut IpcServer, fd: RawFd, error: String) {
    let reply = IpcErrorReply::new(error);
    if let Ok(line) = serde_json::to_string(&reply) {
        ipc_server.send_to(fd, &line);
    }
}

fn resolve_persist_config_path(config_path: Option<&Path>) -> Result<PathBuf, String> {
    config_path
        .map(Path::to_path_buf)
        .or_else(default_config_path)
        .ok_or_else(|| {
            "cannot resolve config file path (XDG_CONFIG_HOME and HOME unset)".to_string()
        })
}

pub struct IpcCommandCtx<'a> {
    pub config_path: Option<&'a Path>,
    pub context: &'a mut WindowContext,
    pub router: &'a mut InputRouter,
    pub hotkeys: &'a mut HotkeyTracker,
    pub hotkey_capture: &'a mut Option<HotkeyCaptureLease>,
    pub pending_candidate_flush: &'a mut Option<Instant>,
    pub ipc_server: &'a mut IpcServer,
    pub last_ipc_state: &'a mut IpcStateEvent,
    pub stats: &'a mut DaemonStats,
    pub pending_ops: &'a mut Vec<OutputOp>,
}

fn persist_config_update(
    fd: RawFd,
    ctx: &mut IpcCommandCtx<'_>,
    label: &str,
    mutate: impl FnOnce(&mut DaemonConfig),
) -> bool {
    let target_path = match resolve_persist_config_path(ctx.config_path) {
        Ok(path) => path,
        Err(msg) => {
            eprintln!("warning: ipc failed to persist {label}: {msg}");
            send_ipc_error(ctx.ipc_server, fd, msg);
            return false;
        }
    };
    let mut updated_cfg = ctx.context.config().clone();
    mutate(&mut updated_cfg);
    if let Err(err) = save_config_atomic(&target_path, &updated_cfg) {
        let msg = err.to_string();
        eprintln!("warning: ipc failed to persist {label}: {msg}");
        send_ipc_error(ctx.ipc_server, fd, msg);
        return false;
    }
    true
}

pub fn handle_ipc_command(
    fd: RawFd,
    cmd_res: Result<IpcCommand, String>,
    ctx: &mut IpcCommandCtx<'_>,
) {
    match cmd_res {
        Ok(IpcCommand::GetState) => {
            send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
        }
        Ok(IpcCommand::Toggle) => {
            let new_engine = ctx.context.cycle_active_engine().map(str::to_string);
            *ctx.pending_candidate_flush = None;
            ctx.router.flush();
            ctx.stats.toggles += 1;
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
            }
            eprintln!(
                "ipc toggle (#{}): {:?} (app={:?})",
                ctx.stats.toggles,
                new_engine.as_deref().unwrap_or("en"),
                ctx.context.active_app_id()
            );
        }
        Ok(IpcCommand::SetEnabled { enabled }) => {
            let mode = if enabled {
                InputMode::Vietnamese
            } else {
                InputMode::English
            };
            *ctx.pending_candidate_flush = None;
            if ctx.context.set_active_mode(mode) {
                ctx.router.flush();
            }
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SetActiveEngine { engine }) => {
            match ctx.context.set_active_engine(engine.as_deref()) {
                Ok(changed) => {
                    *ctx.pending_candidate_flush = None;
                    if changed {
                        ctx.router.flush();
                    }
                    if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state)
                    {
                        send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
                    }
                }
                Err(msg) => {
                    send_ipc_error(ctx.ipc_server, fd, msg);
                }
            }
        }
        Ok(IpcCommand::SetEnabledEngines { engines, persist }) => {
            let normalized = match EngineRegistry::normalize_enabled_engines(&engines) {
                Ok(list) => list,
                Err(msg) => {
                    send_ipc_error(ctx.ipc_server, fd, msg);
                    return;
                }
            };
            if persist
                && !persist_config_update(fd, ctx, "enabled_engines", |cfg| {
                    cfg.enabled_engines = normalized.clone();
                })
            {
                return;
            }
            *ctx.pending_candidate_flush = None;
            if ctx.context.set_normalized_enabled_engines(normalized) {
                ctx.router.reload_from_config(ctx.context.config());
            }
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SelectCandidate { index }) => {
            if !ctx.router.select_candidate(
                ctx.context.active_engine(),
                index,
                ctx.context.active_profile(),
                ctx.pending_ops,
            ) {
                send_ipc_error(
                    ctx.ipc_server,
                    fd,
                    format!("no candidate available at index {index}"),
                );
                return;
            }
            *ctx.pending_candidate_flush = None;
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::ReloadConfig) => match load_config(ctx.config_path) {
            Ok(new_cfg) => {
                let toggle_hotkey = new_cfg.toggle_hotkey;
                *ctx.pending_candidate_flush = None;
                ctx.context.reload_config(new_cfg);
                ctx.router.reload_from_config(ctx.context.config());
                ctx.hotkeys.set_toggle_hotkey(toggle_hotkey);
                ctx.stats.config_reloads += 1;
                if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                    send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
                }
                eprintln!("ipc reloaded config (#{})", ctx.stats.config_reloads);
            }
            Err(err) => {
                let msg = err.to_string();
                eprintln!("warning: ipc failed to reload config: {msg}");
                send_ipc_error(ctx.ipc_server, fd, msg);
            }
        },
        Ok(IpcCommand::SetAppProfile {
            app_id,
            profile,
            persist,
        }) => {
            let trimmed = app_id.trim();
            if trimmed.is_empty() {
                send_ipc_error(ctx.ipc_server, fd, "app_id must not be empty".to_string());
                return;
            }
            if persist
                && !persist_config_update(fd, ctx, "app profile", |cfg| {
                    cfg.set_app_profile(trimmed, profile);
                })
            {
                return;
            }
            if ctx.context.set_app_profile(trimmed, profile) {
                *ctx.pending_candidate_flush = None;
                ctx.router.flush();
            }
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SetRestoreDoubleToneUndo { enabled, persist }) => {
            if persist
                && !persist_config_update(fd, ctx, "restore_double_tone_undo", |cfg| {
                    cfg.restore_double_tone_undo = enabled;
                })
            {
                return;
            }
            ctx.context.set_restore_double_tone_undo(enabled);
            ctx.router.sync_settings(ctx.context.config());
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SetToggleHotkey { hotkey, persist }) => {
            let parsed = match ToggleHotkey::parse(&hotkey) {
                Ok(parsed) => parsed,
                Err(msg) => {
                    send_ipc_error(ctx.ipc_server, fd, msg);
                    return;
                }
            };
            if persist
                && !persist_config_update(fd, ctx, "toggle_hotkey", |cfg| {
                    cfg.toggle_hotkey = parsed;
                })
            {
                return;
            }
            ctx.context.set_toggle_hotkey(parsed);
            ctx.hotkeys.set_toggle_hotkey(parsed);
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SetHotkeyCapture { active }) => {
            if active {
                *ctx.hotkey_capture = Some(HotkeyCaptureLease::acquire(fd, Instant::now()));
                ctx.hotkeys.set_capture_suspended(true);
            } else if ctx.hotkey_capture.is_some_and(|lease| lease.is_held_by(fd)) {
                *ctx.hotkey_capture = None;
                ctx.hotkeys.set_capture_suspended(false);
            }
            send_ipc_state(ctx.ipc_server, fd, ctx.last_ipc_state);
        }
        Err(msg) => {
            send_ipc_error(ctx.ipc_server, fd, msg);
        }
    }
}

fn dispatch_output_ops(
    ops: &mut Vec<OutputOp>,
    uinput: &mut UinputPassthrough,
    dispatcher: &mut DeliveryDispatcher,
    browser_safe_strategy: BrowserSafeStrategy,
    stats: &mut DaemonStats,
) -> io::Result<Option<char>> {
    let mut unsupported_char: Option<char> = None;
    for op in ops.drain(..) {
        match op {
            OutputOp::UinputKey { code, value } => {
                uinput.emit_key(code, value)?;
                stats.uinput_events += 1;
            }
            OutputOp::VkDiff {
                backspaces,
                text,
                browser_safe,
            } => {
                match dispatcher.emit_vk_diff(backspaces, &text, browser_safe, browser_safe_strategy)
                {
                    Ok(()) => stats.vk_diffs += 1,
                    Err(InjectorError::UnsupportedChar(ch)) => {
                        unsupported_char = Some(ch);
                    }
                    Err(err) => {
                        return Err(io::Error::other(err.to_string()));
                    }
                }
            }
            OutputOp::VkKeyTap { evdev_code, shift } => {
                dispatcher
                    .emit_vk_key_tap(evdev_code, shift)
                    .map_err(|err| io::Error::other(err.to_string()))?;
                stats.vk_taps += 1;
            }
            OutputOp::UnicodeCommit(text) => {
                if !text.is_empty() {
                    dispatcher
                        .emit_unicode_commit(&text)
                        .map_err(|err| io::Error::other(err.to_string()))?;
                    stats.unicode_commits += 1;
                }
            }
        }
    }
    Ok(unsupported_char)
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
    let (mut dispatcher, upload_dur) =
        DeliveryDispatcher::connect().map_err(|err| io::Error::other(err.to_string()))?;
    let mut devices = DeviceManager::new()?;
    let signal_fd = SignalFd::new()?;

    let niri_enabled = env::var_os("NIRI_SOCKET").is_some_and(|v| !v.is_empty());
    let mut niri_ipc = match NiriIpc::connect_from_env() {
        Ok(ipc) => ipc,
        Err(err) => {
            eprintln!("warning: failed to connect to NIRI_SOCKET ({err}); will retry");
            None
        }
    };
    let mut next_niri_retry = if niri_enabled && niri_ipc.is_none() {
        Some(Instant::now() + NIRI_RECONNECT_INTERVAL)
    } else {
        None
    };

    let mut last_ipc_state = IpcStateEvent::from_context_with_candidate(
        &context,
        router.candidate_state(context.active_engine()),
    );

    eprintln!(
        "daemon active: {} keyboard(s) {:?}, {} pointer(s) {:?}, niri={}, socket={}, vk_upload={}us, mode={:?}, hotkey={} (emergency ungrab: Ctrl+Alt+Shift+Escape)",
        devices.keyboard_count(),
        devices.keyboard_names(),
        devices.pointer_count(),
        devices.pointer_names(),
        if niri_ipc.is_some() {
            "connected"
        } else {
            "offline"
        },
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
    let mut key_buf: Vec<RawKeyEvent> = Vec::new();
    let mut ops_buf: Vec<OutputOp> = Vec::new();
    let mut niri_events: Vec<NiriEvent> = Vec::new();
    let mut ipc_cmds: Vec<(RawFd, Result<IpcCommand, String>)> = Vec::new();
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
        if niri_ipc.is_none() && next_niri_retry.is_some_and(|at| now >= at) {
            match NiriIpc::connect_from_env() {
                Ok(Some(ipc)) => {
                    niri_ipc = Some(ipc);
                    next_niri_retry = None;
                    eprintln!("niri IPC reconnected");
                }
                Ok(None) => {
                    next_niri_retry = None;
                }
                Err(_) => {
                    next_niri_retry = Some(now + NIRI_RECONNECT_INTERVAL);
                }
            }
        }

        let timeout = compute_poll_timeout(
            Instant::now(),
            &[
                deadline,
                next_niri_retry,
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
        let niri_ready;
        let niri_dead;

        {
            let kb_fds: Vec<BorrowedFd<'_>> = devices.keyboard_fds().collect();
            let ptr_fds: Vec<BorrowedFd<'_>> = devices.pointer_fds().collect();
            let ipc_client_fds: Vec<BorrowedFd<'_>> = ipc_server.client_fds().collect();
            let has_niri = niri_ipc.is_some();
            let kb_start = if has_niri { 4 } else { 3 };
            let ptr_start = kb_start + kb_fds.len();
            let ipc_client_start = ptr_start + ptr_fds.len();

            let mut poll_fds = Vec::with_capacity(ipc_client_start + ipc_client_fds.len());
            poll_fds.push(PollFd::new(&signal_fd, PollFlags::IN));
            poll_fds.push(PollFd::from_borrowed_fd(devices.inotify_fd(), PollFlags::IN));
            poll_fds.push(PollFd::from_borrowed_fd(
                ipc_server.listener_fd(),
                PollFlags::IN,
            ));
            if let Some(ipc) = niri_ipc.as_ref() {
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
            if has_niri {
                let revents = poll_fds[3].revents();
                niri_ready = revents.intersects(active_flags);
                niri_dead = revents.intersects(dead_flags);
            } else {
                niri_ready = false;
                niri_dead = false;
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
                        pending_candidate_flush = None;
                        context.reload_config(new_cfg);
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

        if niri_ready {
            niri_events.clear();
            let mut drop_niri = false;
            if let Some(ipc) = niri_ipc.as_mut() {
                match ipc.drain_events(&mut niri_events) {
                    Ok(true) => {
                        if niri_dead {
                            drop_niri = true;
                        }
                    }
                    Ok(false) => {
                        drop_niri = true;
                    }
                    Err(err) => {
                        eprintln!("warning: niri IPC read failed ({err}); reconnecting");
                        drop_niri = true;
                    }
                }
            }

            for ev in niri_events.drain(..) {
                let delta = context.apply_event(ev);
                if delta.focus_changed {
                    stats.focus_changes += 1;
                    dispatcher.on_focus_changed();
                }
                if delta.focus_changed || delta.mode_changed {
                    pending_candidate_flush = None;
                    router.flush();
                }
            }
            sync_ipc_state(&mut ipc_server, &context, &router, &mut last_ipc_state);

            if drop_niri {
                niri_ipc = None;
                if niri_enabled {
                    next_niri_retry = Some(Instant::now() + NIRI_RECONNECT_INTERVAL);
                }
            }
        }

        if ipc_accept_ready {
            ipc_server.accept_ready(&last_ipc_state);
        }

        for &(fd, dead_hint) in &ready_ipc_clients {
            ipc_cmds.clear();
            ipc_server.drain_client_commands(fd, dead_hint, &mut ipc_cmds);
            for (client_fd, cmd_res) in ipc_cmds.drain(..) {
                ops_buf.clear();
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
                    handle_ipc_command(client_fd, cmd_res, &mut cmd_ctx);
                }
                if !ops_buf.is_empty() {
                    match dispatch_output_ops(
                        &mut ops_buf,
                        &mut uinput,
                        &mut dispatcher,
                        context.browser_safe_strategy(),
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
            devices.drain_keyboard_events(fd, dead_hint, &mut key_buf);

            for ev in key_buf.drain(..) {
                stats.key_events += 1;
                match hotkeys.on_key(ev.code, ev.value) {
                    HotkeyOutcome::EmergencyRelease => {
                        stats.emergency_exit = true;
                        eprintln!("emergency ungrab triggered (Ctrl+Alt+Shift+Escape)");
                        break 'event_loop;
                    }
                    HotkeyOutcome::ToggleLanguage { swallow } => {
                        stats.toggles += 1;
                        let new_engine = context.cycle_active_engine().map(str::to_string);
                        pending_candidate_flush = None;
                        router.flush();
                        sync_ipc_state(&mut ipc_server, &context, &router, &mut last_ipc_state);
                        if !swallow {
                            if let Err(err) = uinput.emit_key(ev.code, ev.value) {
                                loop_err = Some(err);
                                break 'event_loop;
                            }
                            stats.uinput_events += 1;
                        }
                        eprintln!(
                            "toggle (#{}): {:?} (app={:?}, hotkey={})",
                            stats.toggles,
                            new_engine.as_deref().unwrap_or("en"),
                            context.active_app_id(),
                            hotkeys.toggle_hotkey(),
                        );
                    }
                    HotkeyOutcome::SwallowKey => {}
                    HotkeyOutcome::None => {
                        if ev.value != 0 {
                            pending_candidate_flush = None;
                        }
                        let start = collect_stats.then(Instant::now);
                        let active_engine = context.active_engine();
                        ops_buf.clear();
                        router.handle_key_for_engine(
                            ev.code,
                            ev.value,
                            hotkeys.modifiers(),
                            active_engine,
                            context.active_profile(),
                            &mut ops_buf,
                        );

                        let unsupported_char = match dispatch_output_ops(
                            &mut ops_buf,
                            &mut uinput,
                            &mut dispatcher,
                            context.browser_safe_strategy(),
                            &mut stats,
                        ) {
                            Ok(ch) => ch,
                            Err(err) => {
                                loop_err = Some(err);
                                break 'event_loop;
                            }
                        };

                        if router.uses_candidates(active_engine)
                            || last_ipc_state.candidate.is_some()
                        {
                            sync_ipc_state(
                                &mut ipc_server,
                                &context,
                                &router,
                                &mut last_ipc_state,
                            );
                        }

                        if let Some(t0) = start {
                            stats.latencies_ns.push(t0.elapsed().as_nanos());
                        }
                        if let Some(ch) = unsupported_char {
                            eprintln!(
                                "warning: character '{ch}' (U+{:04X}) has no keymap entry",
                                ch as u32
                            );
                        }
                    }
                }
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

        if hotplug_ready && let Err(err) = devices.drain_hotplug() {
            loop_err = Some(err);
            break;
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
