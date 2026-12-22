use std::io::{self, ErrorKind};
use std::mem::{size_of, zeroed};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::ptr;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use crate::hotkey::{HotkeyOutcome, HotkeyTracker};
use crate::input::{DeviceManager, RawKeyEvent, UinputPassthrough, install_panic_ungrab_hook};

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
                received = Some(info.ssi_signo as i32);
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
