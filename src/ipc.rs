use std::env;
use std::fs::{self, Permissions};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::BrowserSafeStrategy;
use crate::context::WindowContext;
use crate::engines::{CandidateState, ENGINE_VI_TELEX};
use crate::hotkey::ToggleHotkey;
use crate::types::AppProfile;

const MAX_CLIENTS: usize = 32;
const MAX_LINE_BYTES: usize = 8192;
const CLIENT_IO_TIMEOUT: Duration = Duration::from_secs(2);
const SOCKET_MODE: u32 = 0o600;

pub fn default_socket_path() -> PathBuf {
    if let Some(raw) = env::var_os("WAYLAND_VINPUT_SOCKET")
        && !raw.is_empty()
    {
        return PathBuf::from(raw);
    }
    if let Some(runtime_dir) = env::var_os("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        return PathBuf::from(runtime_dir).join("wayland-vinput.sock");
    }
    let uid = unsafe { libc::geteuid() };
    PathBuf::from(format!("/tmp/wayland-vinput-{uid}.sock"))
}

pub fn ignore_sigpipe() {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

fn default_toggle_hotkey() -> String {
    ToggleHotkey::DEFAULT.to_string()
}

fn default_enabled_engines() -> Vec<String> {
    vec![ENGINE_VI_TELEX.to_string()]
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcStateEvent {
    pub enabled: bool,
    pub mode: String,
    pub profile: AppProfile,
    pub app_id: String,
    pub window_id: Option<u64>,
    pub restore_double_tone_undo: bool,
    pub browser_safe_strategy: BrowserSafeStrategy,
    #[serde(default = "default_toggle_hotkey")]
    pub toggle_hotkey: String,
    #[serde(default)]
    pub active_engine: Option<String>,
    #[serde(default = "default_enabled_engines")]
    pub enabled_engines: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<CandidateState>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub overview_open: bool,
}

impl IpcStateEvent {
    pub fn from_context(ctx: &WindowContext) -> Self {
        Self::from_context_with_candidate(ctx, None)
    }

    pub fn from_context_with_candidate(
        ctx: &WindowContext,
        candidate: Option<CandidateState>,
    ) -> Self {
        let active_engine = ctx.active_engine().map(str::to_string);
        let mode = match active_engine.as_deref() {
            None | Some(ENGINE_VI_TELEX) => "telex".to_string(),
            Some(other) => other.to_string(),
        };
        Self {
            enabled: active_engine.is_some(),
            mode,
            profile: ctx.active_profile(),
            app_id: ctx.active_app_id().to_string(),
            window_id: ctx.active_window_id().map(|w| w.0),
            restore_double_tone_undo: ctx.restore_double_tone_undo(),
            browser_safe_strategy: ctx.browser_safe_strategy(),
            toggle_hotkey: ctx.toggle_hotkey().to_string(),
            active_engine,
            enabled_engines: ctx.enabled_engines().to_vec(),
            candidate,
            overview_open: ctx.is_overview_open(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcCommand {
    Toggle,
    SetEnabled {
        enabled: bool,
    },
    SetActiveEngine {
        engine: Option<String>,
    },
    SetEnabledEngines {
        engines: Vec<String>,
        #[serde(default)]
        persist: bool,
    },
    SelectCandidate {
        index: usize,
    },
    GetState,
    ReloadConfig,
    SetAppProfile {
        app_id: String,
        profile: AppProfile,
        #[serde(default)]
        persist: bool,
    },
    SetRestoreDoubleToneUndo {
        enabled: bool,
        #[serde(default)]
        persist: bool,
    },
    SetToggleHotkey {
        hotkey: String,
        #[serde(default)]
        persist: bool,
    },
    SetHotkeyCapture {
        active: bool,
    },
    ListWindows,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcWindowInfo {
    pub id: u64,
    pub app_id: String,
    #[serde(default)]
    pub title: String,
    pub is_focused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcWindowsReply {
    pub windows: Vec<IpcWindowInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcErrorReply {
    pub ok: bool,
    pub error: String,
}

impl IpcErrorReply {
    pub fn new(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: error.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientCommand {
    pub client_id: u64,
    pub command: Result<IpcCommand, String>,
}

struct IpcClient {
    id: u64,
    stream: UnixStream,
    read_buf: Vec<u8>,
}

pub struct IpcServer {
    path: PathBuf,
    listener: UnixListener,
    clients: Vec<IpcClient>,
    next_client_id: u64,
}

impl IpcServer {
    pub fn bind(path: PathBuf) -> io::Result<Self> {
        ignore_sigpipe();

        if fs::symlink_metadata(&path).is_ok() {
            match UnixStream::connect(&path) {
                Ok(_) => {
                    return Err(io::Error::new(
                        ErrorKind::AddrInUse,
                        format!("IPC socket is already active: {}", path.display()),
                    ));
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::ConnectionRefused | ErrorKind::NotFound
                    ) =>
                {
                    let _ = fs::remove_file(&path);
                }
                Err(err) => return Err(err),
            }
        }

        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let listener = UnixListener::bind(&path)?;
        if let Err(err) = fs::set_permissions(&path, Permissions::from_mode(SOCKET_MODE))
            .and_then(|()| listener.set_nonblocking(true))
        {
            let _ = fs::remove_file(&path);
            return Err(err);
        }

        Ok(Self {
            path,
            listener,
            clients: Vec::new(),
            next_client_id: 1,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn listener_fd(&self) -> BorrowedFd<'_> {
        self.listener.as_fd()
    }

    pub fn client_fds(&self) -> impl Iterator<Item = BorrowedFd<'_>> {
        self.clients.iter().map(|client| client.stream.as_fd())
    }

    pub fn client_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.clients.iter().map(|client| client.id)
    }

    pub fn has_client(&self, client_id: u64) -> bool {
        self.clients.iter().any(|client| client.id == client_id)
    }

    pub fn accept_ready(&mut self, initial_state: &IpcStateEvent) {
        let Ok(mut payload) = serde_json::to_string(initial_state) else {
            return;
        };
        payload.push('\n');
        let bytes = payload.as_bytes();

        loop {
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    if self.clients.len() >= MAX_CLIENTS {
                        continue;
                    }
                    if stream.set_nonblocking(true).is_ok() && stream.write_all(bytes).is_ok() {
                        let id = self.next_client_id;
                        self.next_client_id = self.next_client_id.wrapping_add(1).max(1);
                        self.clients.push(IpcClient {
                            id,
                            stream,
                            read_buf: Vec::with_capacity(256),
                        });
                    }
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }

    pub fn broadcast(&mut self, state: &IpcStateEvent) {
        let Ok(mut payload) = serde_json::to_string(state) else {
            return;
        };
        payload.push('\n');
        let bytes = payload.as_bytes();
        self.clients
            .retain_mut(|client| client.stream.write_all(bytes).is_ok());
    }

    pub fn send_to(&mut self, client_id: u64, json_line: &str) {
        let Some(idx) = self
            .clients
            .iter()
            .position(|client| client.id == client_id)
        else {
            return;
        };

        let sent = if json_line.ends_with('\n') {
            self.clients[idx]
                .stream
                .write_all(json_line.as_bytes())
                .is_ok()
        } else {
            let mut framed = String::with_capacity(json_line.len() + 1);
            framed.push_str(json_line);
            framed.push('\n');
            self.clients[idx]
                .stream
                .write_all(framed.as_bytes())
                .is_ok()
        };

        if !sent {
            self.clients.swap_remove(idx);
        }
    }

    pub fn drain_client_commands(
        &mut self,
        fd: RawFd,
        dead_hint: bool,
        out: &mut Vec<ClientCommand>,
    ) {
        let Some(idx) = self
            .clients
            .iter()
            .position(|client| client.stream.as_raw_fd() == fd)
        else {
            return;
        };
        let client_id = self.clients[idx].id;

        let mut remove = false;
        let mut oversized = false;
        let mut chunk = [0u8; 1024];

        {
            let client = &mut self.clients[idx];
            loop {
                match client.stream.read(&mut chunk) {
                    Ok(0) => {
                        remove = true;
                        break;
                    }
                    Ok(n) => {
                        client.read_buf.extend_from_slice(&chunk[..n]);
                        if client.read_buf.len() > MAX_LINE_BYTES
                            && !client.read_buf.contains(&b'\n')
                        {
                            oversized = true;
                            remove = true;
                            break;
                        }
                        if client.read_buf.len() > MAX_LINE_BYTES * 2 {
                            oversized = true;
                            remove = true;
                            break;
                        }
                    }
                    Err(err) if err.kind() == ErrorKind::WouldBlock => {
                        if dead_hint {
                            remove = true;
                        }
                        break;
                    }
                    Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => {
                        remove = true;
                        break;
                    }
                }
            }

            if !oversized {
                let mut consumed = 0usize;
                while let Some(rel_pos) =
                    client.read_buf[consumed..].iter().position(|&b| b == b'\n')
                {
                    if rel_pos > MAX_LINE_BYTES {
                        remove = true;
                        break;
                    }
                    let line_end = consumed + rel_pos;
                    let raw_line = &client.read_buf[consumed..line_end];
                    match std::str::from_utf8(raw_line) {
                        Ok(text) => {
                            let trimmed = text.trim();
                            if !trimmed.is_empty() {
                                let parsed = serde_json::from_str::<IpcCommand>(trimmed)
                                    .map_err(|err| err.to_string());
                                out.push(ClientCommand {
                                    client_id,
                                    command: parsed,
                                });
                            }
                        }
                        Err(err) => out.push(ClientCommand {
                            client_id,
                            command: Err(err.to_string()),
                        }),
                    }
                    consumed = line_end + 1;
                }
                if consumed > 0 {
                    client.read_buf.drain(..consumed);
                }
                if client.read_buf.len() > MAX_LINE_BYTES {
                    remove = true;
                }
            }
        }

        if remove {
            self.clients.swap_remove(idx);
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn connect_with_timeout(socket_path: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(CLIENT_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(CLIENT_IO_TIMEOUT))?;
    Ok(stream)
}

pub fn fetch_status(socket_path: &Path) -> io::Result<String> {
    let stream = connect_with_timeout(socket_path)?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        return Err(io::Error::new(
            ErrorKind::UnexpectedEof,
            "IPC socket closed before sending status",
        ));
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

pub fn send_command(socket_path: &Path, cmd: &IpcCommand) -> io::Result<String> {
    let stream = connect_with_timeout(socket_path)?;
    let mut reader = BufReader::new(stream);

    let mut snapshot = String::new();
    let n = reader.read_line(&mut snapshot)?;
    if n == 0 {
        return Err(io::Error::new(
            ErrorKind::UnexpectedEof,
            "IPC socket closed before initial snapshot",
        ));
    }

    let mut payload =
        serde_json::to_string(cmd).map_err(|err| io::Error::new(ErrorKind::InvalidInput, err))?;
    payload.push('\n');
    reader.get_mut().write_all(payload.as_bytes())?;
    reader.get_mut().flush()?;

    let mut reply = String::new();
    let n = reader.read_line(&mut reply)?;
    if n == 0 {
        return Err(io::Error::new(
            ErrorKind::UnexpectedEof,
            "IPC socket closed before command reply",
        ));
    }
    Ok(reply.trim_end_matches(['\r', '\n']).to_string())
}

pub fn watch_events(
    socket_path: &Path,
    mut on_line: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<()> {
    let stream = UnixStream::connect(socket_path)?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => {
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if !trimmed.is_empty() {
                    on_line(trimmed)?;
                }
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => return Ok(()),
            Err(err) => return Err(err),
        }
    }
}
