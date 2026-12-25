use std::io::ErrorKind;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;

use inotify::{EventMask, Inotify, WatchMask};

use super::render;

pub(super) struct ThemeWatcher {
    inotify: Inotify,
    pub(super) config_dir: PathBuf,
}

impl ThemeWatcher {
    fn watch_mask() -> WatchMask {
        WatchMask::CREATE
            | WatchMask::MODIFY
            | WatchMask::MOVED_TO
            | WatchMask::MOVED_FROM
            | WatchMask::DELETE
            | WatchMask::CLOSE_WRITE
    }

    fn arm_watch(&mut self) -> bool {
        if !self.config_dir.is_dir() {
            let _ = std::fs::create_dir_all(&self.config_dir);
        }
        self.inotify
            .watches()
            .add(&self.config_dir, Self::watch_mask())
            .is_ok()
    }

    pub(super) fn try_new() -> Option<Self> {
        let config_dir = render::default_config_dir()?;
        let inotify = Inotify::init().ok()?;
        let mut watcher = Self {
            inotify,
            config_dir,
        };
        if !watcher.arm_watch() {
            return None;
        }
        Some(watcher)
    }

    pub(super) fn as_fd(&self) -> BorrowedFd<'_> {
        self.inotify.as_fd()
    }

    pub(super) fn drain_gui_prefs_changed(&mut self) -> bool {
        let mut buf = [0u8; 2048];
        let mut changed = false;
        let mut needs_rearm = false;
        loop {
            match self.inotify.read_events(&mut buf) {
                Ok(events) => {
                    for event in events {
                        if event.mask.contains(EventMask::Q_OVERFLOW) {
                            changed = true;
                        }
                        if event.mask.contains(EventMask::IGNORED) {
                            changed = true;
                            needs_rearm = true;
                        }
                        if event.name.is_some_and(|n| n == "gui.json") {
                            changed = true;
                        }
                    }
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        if needs_rearm {
            let _ = self.arm_watch();
        }
        changed
    }
}
