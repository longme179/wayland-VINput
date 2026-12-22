use std::env;
use std::io::{self, ErrorKind};
use std::mem::{size_of, zeroed};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::ptr;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use crate::config::load_config;
use crate::context::{NiriEvent, NiriIpc, WindowContext};
use crate::hotkey::{HotkeyOutcome, HotkeyTracker};
use crate::injector::virtual_kb::{InjectorError, VirtualKeyboard};
use crate::input::{DeviceManager, RawKeyEvent, UinputPassthrough, install_panic_ungrab_hook};
use crate::router::{InputRouter, OutputOp};

const NIRI_RECONNECT_INTERVAL: Duration = Duration::from_secs(1);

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
                    HotkeyOutcome::ToggleLanguage => {
                        stats.toggles += 1;
                        eprintln!("hotkey: Ctrl+Shift language toggle (#{})", stats.toggles);
                        if let Err(err) = uinput.emit_key(ev.code, ev.value) {
                            loop_err = Some(err);
                            break 'event_loop;
                        }
                    }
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
    pub uinput_events: u64,
    pub pointer_flushes: u64,
    pub toggles: u64,
    pub focus_changes: u64,
    pub config_reloads: u64,
    pub emergency_exit: bool,
    pub latencies_ns: Vec<u128>,
}

fn compute_poll_timeout(
    now: Instant,
    deadline: Option<Instant>,
    retry_at: Option<Instant>,
) -> Option<Timespec> {
    let target = match (deadline, retry_at) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }?;
    let rem = target.saturating_duration_since(now);
    Some(Timespec::try_from(rem).unwrap_or(Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    }))
}

pub fn run_daemon(
    config_path: Option<&Path>,
    collect_stats: bool,
    duration: Option<Duration>,
) -> io::Result<DaemonStats> {
    install_panic_ungrab_hook();

    let config = load_config(config_path).map_err(|err| io::Error::other(err.to_string()))?;
    let macros = config.macro_table();
    let mut context = WindowContext::new(config);
    let mut router = InputRouter::new(macros);

    let mut uinput = UinputPassthrough::create()?;
    let (mut vk, upload_dur) =
        VirtualKeyboard::connect().map_err(|err| io::Error::other(err.to_string()))?;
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

    eprintln!(
        "daemon active: {} keyboard(s) {:?}, {} pointer(s) {:?}, niri={}, vk_upload={}us, mode={:?} (emergency ungrab: Ctrl+Alt+Shift+Escape)",
        devices.keyboard_count(),
        devices.keyboard_names(),
        devices.pointer_count(),
        devices.pointer_names(),
        if niri_ipc.is_some() {
            "connected"
        } else {
            "offline"
        },
        upload_dur.as_micros(),
        context.active_mode(),
    );

    let mut hotkeys = HotkeyTracker::new();
    let mut stats = DaemonStats::default();
    let deadline = duration.map(|d| Instant::now() + d);

    let mut ready_kbs: Vec<(RawFd, bool)> = Vec::new();
    let mut ready_ptrs: Vec<(RawFd, bool)> = Vec::new();
    let mut key_buf: Vec<RawKeyEvent> = Vec::new();
    let mut ops_buf: Vec<OutputOp> = Vec::new();
    let mut niri_events: Vec<NiriEvent> = Vec::new();
    let mut loop_err: Option<io::Error> = None;

    let dead_flags = PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
    let active_flags = PollFlags::IN | dead_flags;

    'event_loop: loop {
        let now = Instant::now();
        if deadline.is_some_and(|end| now >= end) {
            break;
        }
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

        let timeout = compute_poll_timeout(Instant::now(), deadline, next_niri_retry);

        ready_kbs.clear();
        ready_ptrs.clear();
        let signal_ready;
        let hotplug_ready;
        let niri_ready;
        let niri_dead;

        {
            let kb_fds: Vec<BorrowedFd<'_>> = devices.keyboard_fds().collect();
            let ptr_fds: Vec<BorrowedFd<'_>> = devices.pointer_fds().collect();
            let has_niri = niri_ipc.is_some();
            let kb_start = if has_niri { 3 } else { 2 };
            let ptr_start = kb_start + kb_fds.len();

            let mut poll_fds = Vec::with_capacity(ptr_start + ptr_fds.len());
            poll_fds.push(PollFd::new(&signal_fd, PollFlags::IN));
            poll_fds.push(PollFd::from_borrowed_fd(devices.inotify_fd(), PollFlags::IN));
            if let Some(ipc) = niri_ipc.as_ref() {
                poll_fds.push(PollFd::new(ipc, PollFlags::IN));
            }
            for &fd in &kb_fds {
                poll_fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
            }
            for &fd in &ptr_fds {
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
            if has_niri {
                let revents = poll_fds[2].revents();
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
            for (offset, pfd) in poll_fds[ptr_start..].iter().enumerate() {
                let revents = pfd.revents();
                if revents.intersects(active_flags) {
                    ready_ptrs.push((ptr_fds[offset].as_raw_fd(), revents.intersects(dead_flags)));
                }
            }
        }

        if signal_ready {
            match signal_fd.drain_signal() {
                Ok(Some(libc::SIGHUP)) => match load_config(config_path) {
                    Ok(new_cfg) => {
                        let new_macros = new_cfg.macro_table();
                        context.reload_config(new_cfg);
                        router.reload_macros(new_macros);
                        stats.config_reloads += 1;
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
                }
                if delta.focus_changed || delta.mode_changed {
                    router.flush();
                }
            }

            if drop_niri {
                niri_ipc = None;
                if niri_enabled {
                    next_niri_retry = Some(Instant::now() + NIRI_RECONNECT_INTERVAL);
                }
            }
        }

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
                    HotkeyOutcome::ToggleLanguage => {
                        stats.toggles += 1;
                        let new_mode = context.toggle_active_mode();
                        router.flush();
                        if let Err(err) = uinput.emit_key(ev.code, ev.value) {
                            loop_err = Some(err);
                            break 'event_loop;
                        }
                        stats.uinput_events += 1;
                        eprintln!(
                            "toggle (#{}): {:?} (app={:?})",
                            stats.toggles,
                            new_mode,
                            context.active_app_id()
                        );
                    }
                    HotkeyOutcome::None => {
                        let start = collect_stats.then(Instant::now);
                        ops_buf.clear();
                        router.handle_key(
                            ev.code,
                            ev.value,
                            hotkeys.modifiers(),
                            context.active_mode(),
                            context.active_profile(),
                            &mut ops_buf,
                        );

                        let mut unsupported_char: Option<char> = None;
                        for op in ops_buf.drain(..) {
                            match op {
                                OutputOp::UinputKey { code, value } => {
                                    if let Err(err) = uinput.emit_key(code, value) {
                                        loop_err = Some(err);
                                        break 'event_loop;
                                    }
                                    stats.uinput_events += 1;
                                }
                                OutputOp::VkDiff {
                                    backspaces,
                                    text,
                                    browser_safe,
                                } => {
                                    let res = if browser_safe && backspaces > 0 {
                                        vk.emit_browser_safe_diff(
                                            backspaces,
                                            &text,
                                            context.browser_safe_strategy(),
                                        )
                                    } else {
                                        vk.emit_diff(backspaces, &text)
                                    };
                                    match res {
                                        Ok(()) => stats.vk_diffs += 1,
                                        Err(InjectorError::UnsupportedChar(ch)) => {
                                            unsupported_char = Some(ch);
                                        }
                                        Err(err) => {
                                            loop_err = Some(io::Error::other(err.to_string()));
                                            break 'event_loop;
                                        }
                                    }
                                }
                                OutputOp::VkKeyTap { evdev_code, shift } => {
                                    if let Err(err) = vk.emit_key_tap(evdev_code, shift) {
                                        loop_err = Some(io::Error::other(err.to_string()));
                                        break 'event_loop;
                                    }
                                    stats.vk_taps += 1;
                                }
                            }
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
                router.flush();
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
    drop(vk);

    match loop_err {
        Some(err) => Err(err),
        None => Ok(stats),
    }
}
