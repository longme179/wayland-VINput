use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, RawFd};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use crate::hotkey::{HotkeyOutcome, HotkeyTracker, MODIFIER_CANCEL_KEY};
use crate::input::{DeviceManager, RawKeyEvent, UinputPassthrough, install_panic_ungrab_hook};

use super::signal::SignalFd;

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
    let mut disconnected_keys: Vec<u16> = Vec::new();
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
            disconnected_keys.clear();
            devices.drain_keyboard_events(fd, dead_hint, &mut key_buf, &mut disconnected_keys);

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
                        if !swallow {
                            if let Err(err) = uinput.emit_key(ev.code, ev.value) {
                                loop_err = Some(err);
                                break 'event_loop;
                            }
                        } else if !hotkeys.modifiers().is_empty() {
                            if let Err(err) = uinput
                                .emit_key(MODIFIER_CANCEL_KEY, 1)
                                .and_then(|()| uinput.emit_key(MODIFIER_CANCEL_KEY, 0))
                            {
                                loop_err = Some(err);
                                break 'event_loop;
                            }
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

            for code in disconnected_keys.drain(..) {
                hotkeys.release_disconnected_key(code);
                if let Err(err) = uinput.release_key_if_pressed(code) {
                    loop_err = Some(err);
                    break 'event_loop;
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

        if hotplug_ready {
            disconnected_keys.clear();
            match devices.drain_hotplug(&mut disconnected_keys) {
                Ok(_) => {
                    for code in disconnected_keys.drain(..) {
                        hotkeys.release_disconnected_key(code);
                        if let Err(err) = uinput.release_key_if_pressed(code) {
                            loop_err = Some(err);
                            break 'event_loop;
                        }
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

    match loop_err {
        Some(err) => Err(err),
        None => Ok(stats),
    }
}
