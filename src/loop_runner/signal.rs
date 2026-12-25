use std::io::{self, ErrorKind};
use std::mem::{size_of, zeroed};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::ptr;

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
