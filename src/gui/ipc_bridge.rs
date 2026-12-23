use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, Stream};
use inotify::{Inotify, WatchMask};

use crate::ipc::{IpcCommand, IpcStateEvent};

#[derive(Debug, Clone)]
pub enum BridgeEvent {
    State(Box<IpcStateEvent>),
    Offline,
    ConfigFileChanged,
}

#[derive(Default)]
pub struct HotkeyCaptureLease {
    stream: Mutex<Option<UnixStream>>,
}

impl HotkeyCaptureLease {
    pub fn acquire(&self, socket_path: &Path) -> bool {
        self.release();
        let Ok(mut stream) = UnixStream::connect(socket_path) else {
            return false;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
        let Ok(mut payload) =
            serde_json::to_string(&IpcCommand::SetHotkeyCapture { active: true })
        else {
            return false;
        };
        payload.push('\n');
        if stream.write_all(payload.as_bytes()).is_err() {
            return false;
        }
        let mut line = String::new();
        let mut reader = BufReader::new(&stream);
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            return false;
        }
        if let Ok(mut guard) = self.stream.lock() {
            *guard = Some(stream);
        }
        true
    }

    pub fn release(&self) {
        let taken = self.stream.lock().ok().and_then(|mut guard| guard.take());
        if let Some(mut stream) = taken
            && let Ok(mut payload) =
                serde_json::to_string(&IpcCommand::SetHotkeyCapture { active: false })
        {
            payload.push('\n');
            let _ = stream.write_all(payload.as_bytes());
        }
    }
}

impl Drop for HotkeyCaptureLease {
    fn drop(&mut self) {
        self.release();
    }
}

#[derive(Hash)]
pub struct IpcWatchTarget(pub PathBuf);

#[derive(Hash)]
pub struct ConfigWatchTarget(pub PathBuf);

pub fn ipc_watch_stream(target: &IpcWatchTarget) -> impl Stream<Item = BridgeEvent> + use<> {
    let sock_outer = target.0.clone();
    iced::stream::channel(64, move |mut output: mpsc::Sender<BridgeEvent>| async move {
        let (mut tx, mut rx) = mpsc::channel::<BridgeEvent>(64);
        let sock = sock_outer.clone();

        thread::spawn(move || {
            loop {
                match UnixStream::connect(&sock) {
                    Ok(stream) => {
                        let mut reader = BufReader::new(stream);
                        let mut line = String::new();
                        loop {
                            line.clear();
                            match reader.read_line(&mut line) {
                                Ok(0) | Err(_) => {
                                    if let Err(err) = tx.try_send(BridgeEvent::Offline)
                                        && err.is_disconnected()
                                    {
                                        return;
                                    }
                                    break;
                                }
                                Ok(_) => {
                                    let trimmed = line.trim();
                                    if trimmed.is_empty() {
                                        continue;
                                    }
                                    if let Ok(ev) = serde_json::from_str::<IpcStateEvent>(trimmed)
                                        && let Err(err) =
                                            tx.try_send(BridgeEvent::State(Box::new(ev)))
                                        && err.is_disconnected()
                                    {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    Err(_) => {
                        if let Err(err) = tx.try_send(BridgeEvent::Offline)
                            && err.is_disconnected()
                        {
                            return;
                        }
                    }
                }
                thread::sleep(Duration::from_millis(1500));
            }
        });

        use iced::futures::StreamExt;
        while let Some(ev) = rx.next().await {
            if output.send(ev).await.is_err() {
                break;
            }
        }
    })
}

pub fn config_watch_stream(target: &ConfigWatchTarget) -> impl Stream<Item = BridgeEvent> + use<> {
    let cfg_outer = target.0.clone();
    iced::stream::channel(16, move |mut output: mpsc::Sender<BridgeEvent>| async move {
        let (mut tx, mut rx) = mpsc::channel::<BridgeEvent>(16);
        let config_path = cfg_outer;

        thread::spawn(move || {
            let Some(parent) = config_path.parent().map(Path::to_path_buf) else {
                return;
            };
            let target_name = config_path
                .file_name()
                .map(|n| n.to_os_string())
                .unwrap_or_default();

            let Ok(mut inotify) = Inotify::init() else {
                return;
            };
            while inotify
                .watches()
                .add(
                    &parent,
                    WatchMask::CLOSE_WRITE | WatchMask::MOVED_TO | WatchMask::CREATE,
                )
                .is_err()
            {
                if tx.is_closed() {
                    return;
                }
                thread::sleep(Duration::from_secs(2));
            }

            let mut buf = [0u8; 4096];
            loop {
                let Ok(events) = inotify.read_events_blocking(&mut buf) else {
                    thread::sleep(Duration::from_secs(2));
                    continue;
                };
                let mut matched = false;
                for ev in events {
                    if ev.name == Some(target_name.as_os_str()) {
                        matched = true;
                    }
                }
                if matched
                    && let Err(err) = tx.try_send(BridgeEvent::ConfigFileChanged)
                    && err.is_disconnected()
                {
                    return;
                }
            }
        });

        use iced::futures::StreamExt;
        while let Some(ev) = rx.next().await {
            if output.send(ev).await.is_err() {
                break;
            }
        }
    })
}

pub type SharedCaptureLease = Arc<HotkeyCaptureLease>;
