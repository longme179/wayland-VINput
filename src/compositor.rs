use std::collections::HashMap;
use std::env;
use std::fmt;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

use crate::context::{NiriEvent, NiriIpc, NiriWindow};
use crate::types::WindowId;

const MAX_STREAM_BUFFER_BYTES: usize = 1024 * 1024;
const SWAY_IPC_MAGIC: &[u8; 6] = b"i3-ipc";
const SWAY_IPC_HEADER_LEN: usize = 14;
const SWAY_MSG_SUBSCRIBE: u32 = 2;
const SWAY_MSG_GET_TREE: u32 = 4;
const SWAY_EVENT_WINDOW: u32 = 0x8000_0003;
const SNAPSHOT_IO_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositorKind {
    Niri,
    Hyprland,
    Sway,
    WlrForeignToplevel,
}

impl fmt::Display for CompositorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Niri => f.write_str("niri"),
            Self::Hyprland => f.write_str("hyprland"),
            Self::Sway => f.write_str("sway"),
            Self::WlrForeignToplevel => f.write_str("wlr-foreign-toplevel"),
        }
    }
}

pub enum CompositorBackend {
    Niri(NiriIpc),
    Hyprland(HyprlandIpc),
    Sway(SwayIpc),
    WlrForeignToplevel(Box<WlrToplevelIpc>),
}

impl CompositorBackend {
    pub fn has_configured_env() -> bool {
        has_non_empty_env("NIRI_SOCKET")
            || has_non_empty_env("HYPRLAND_INSTANCE_SIGNATURE")
            || has_non_empty_env("SWAYSOCK")
            || has_non_empty_env("WAYLAND_DISPLAY")
    }

    pub fn connect_from_env() -> io::Result<Option<Self>> {
        if has_non_empty_env("NIRI_SOCKET") {
            return NiriIpc::connect_from_env().map(|opt| opt.map(Self::Niri));
        }
        if has_non_empty_env("HYPRLAND_INSTANCE_SIGNATURE") {
            return HyprlandIpc::connect_from_env().map(|opt| opt.map(Self::Hyprland));
        }
        if has_non_empty_env("SWAYSOCK") {
            return SwayIpc::connect_from_env().map(|opt| opt.map(Self::Sway));
        }
        if has_non_empty_env("WAYLAND_DISPLAY") {
            return WlrToplevelIpc::connect_from_env()
                .map(|opt| opt.map(|ipc| Self::WlrForeignToplevel(Box::new(ipc))));
        }
        Ok(None)
    }

    pub fn kind(&self) -> CompositorKind {
        match self {
            Self::Niri(_) => CompositorKind::Niri,
            Self::Hyprland(_) => CompositorKind::Hyprland,
            Self::Sway(_) => CompositorKind::Sway,
            Self::WlrForeignToplevel(_) => CompositorKind::WlrForeignToplevel,
        }
    }

    pub fn has_pending_events(&self) -> bool {
        match self {
            Self::Niri(_) => false,
            Self::Hyprland(ipc) => !ipc.pending_initial.is_empty(),
            Self::Sway(ipc) => !ipc.pending_initial.is_empty(),
            Self::WlrForeignToplevel(ipc) => !ipc.state.pending_events.is_empty(),
        }
    }

    pub fn drain_events(&mut self, out: &mut Vec<NiriEvent>) -> io::Result<bool> {
        match self {
            Self::Niri(ipc) => ipc.drain_events(out),
            Self::Hyprland(ipc) => ipc.drain_events(out),
            Self::Sway(ipc) => ipc.drain_events(out),
            Self::WlrForeignToplevel(ipc) => ipc.drain_events(out),
        }
    }
}

impl AsFd for CompositorBackend {
    fn as_fd(&self) -> BorrowedFd<'_> {
        match self {
            Self::Niri(ipc) => ipc.as_fd(),
            Self::Hyprland(ipc) => ipc.as_fd(),
            Self::Sway(ipc) => ipc.as_fd(),
            Self::WlrForeignToplevel(ipc) => ipc.as_fd(),
        }
    }
}

fn has_non_empty_env(name: &str) -> bool {
    env::var_os(name).is_some_and(|v| !v.is_empty())
}

pub fn parse_hex_window_id(raw: &str) -> Option<WindowId> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.is_empty() {
        return None;
    }
    u64::from_str_radix(hex, 16).ok().map(WindowId)
}

#[derive(Debug, Deserialize)]
struct RawHyprClient {
    address: String,
    #[serde(default)]
    class: String,
    #[serde(default, rename = "initialClass", alias = "initial_class")]
    initial_class: String,
    #[serde(default)]
    title: String,
}

#[derive(Debug, Deserialize)]
struct RawHyprActive {
    #[serde(default)]
    address: String,
}

pub fn parse_hyprland_clients_json(
    clients_json: &str,
    active_json: Option<&str>,
) -> Option<Vec<NiriWindow>> {
    let focused_id = active_json
        .and_then(|raw| serde_json::from_str::<RawHyprActive>(raw).ok())
        .and_then(|active| parse_hex_window_id(&active.address));
    let clients: Vec<RawHyprClient> = serde_json::from_str(clients_json).ok()?;
    let mut windows = Vec::with_capacity(clients.len());
    for client in clients {
        let Some(id) = parse_hex_window_id(&client.address) else {
            continue;
        };
        let app_id = if !client.class.is_empty() {
            client.class
        } else {
            client.initial_class
        };
        windows.push(NiriWindow {
            id,
            app_id,
            title: client.title,
            is_focused: focused_id == Some(id),
        });
    }
    Some(windows)
}

pub fn parse_hyprland_event_line(line: &str) -> Option<NiriEvent> {
    let trimmed = line.trim();
    let (event, data) = trimmed.split_once(">>")?;
    match event {
        "activewindowv2" => {
            if data.trim().is_empty() {
                Some(NiriEvent::WindowFocusChanged(None))
            } else {
                Some(NiriEvent::WindowFocusChanged(parse_hex_window_id(data)))
            }
        }
        "openwindow" => {
            let mut parts = data.splitn(4, ',');
            let addr = parts.next()?;
            let _workspace = parts.next()?;
            let class = parts.next()?;
            let title = parts.next().unwrap_or("");
            let id = parse_hex_window_id(addr)?;
            Some(NiriEvent::WindowOpenedOrChanged(NiriWindow {
                id,
                app_id: class.to_string(),
                title: title.to_string(),
                is_focused: false,
            }))
        }
        "closewindow" => {
            let id = parse_hex_window_id(data)?;
            Some(NiriEvent::WindowClosed(id))
        }
        _ => Some(NiriEvent::Other),
    }
}

pub struct HyprlandIpc {
    stream: UnixStream,
    buf: Vec<u8>,
    pending_initial: Vec<NiriEvent>,
}

impl HyprlandIpc {
    pub fn connect_from_env() -> io::Result<Option<Self>> {
        let Some(sig) = env::var_os("HYPRLAND_INSTANCE_SIGNATURE") else {
            return Ok(None);
        };
        if sig.is_empty() {
            return Ok(None);
        }
        let dir = hyprland_socket_dir(Path::new(&sig));
        Self::connect(&dir.join(".socket.sock"), &dir.join(".socket2.sock")).map(Some)
    }

    pub fn connect(cmd_socket: &Path, event_socket: &Path) -> io::Result<Self> {
        let mut pending_initial = Vec::new();
        if let Ok(clients_json) = hyprland_query(cmd_socket, "j/clients") {
            let active_json = hyprland_query(cmd_socket, "j/activewindow").ok();
            if let Some(windows) =
                parse_hyprland_clients_json(&clients_json, active_json.as_deref())
            {
                pending_initial.push(NiriEvent::WindowsChanged(windows));
            }
        }

        let stream = UnixStream::connect(event_socket)?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            buf: Vec::with_capacity(4096),
            pending_initial,
        })
    }

    pub fn drain_events(&mut self, out: &mut Vec<NiriEvent>) -> io::Result<bool> {
        if !self.pending_initial.is_empty() {
            out.append(&mut self.pending_initial);
        }
        let mut chunk = [0u8; 4096];
        let mut eof = false;

        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }

        let mut consumed = 0usize;
        while let Some(rel_pos) = self.buf[consumed..].iter().position(|&b| b == b'\n') {
            let line_end = consumed + rel_pos;
            if let Ok(line) = std::str::from_utf8(&self.buf[consumed..line_end])
                && let Some(event) = parse_hyprland_event_line(line)
            {
                out.push(event);
            }
            consumed = line_end + 1;
        }
        if consumed > 0 {
            self.buf.drain(..consumed);
        }
        if self.buf.len() > MAX_STREAM_BUFFER_BYTES {
            self.buf.clear();
        }

        Ok(!eof)
    }
}

impl AsFd for HyprlandIpc {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }
}

fn hyprland_socket_dir(sig: &Path) -> PathBuf {
    if let Some(runtime_dir) = env::var_os("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        let candidate = PathBuf::from(runtime_dir).join("hypr").join(sig);
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from("/tmp").join("hypr").join(sig)
}

fn hyprland_query(cmd_socket: &Path, command: &str) -> io::Result<String> {
    let mut stream = UnixStream::connect(cmd_socket)?;
    stream.set_read_timeout(Some(SNAPSHOT_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(SNAPSHOT_IO_TIMEOUT))?;
    stream.write_all(command.as_bytes())?;
    stream.flush()?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

pub fn encode_sway_ipc_message(msg_type: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(SWAY_IPC_HEADER_LEN + payload.len());
    out.extend_from_slice(SWAY_IPC_MAGIC);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&msg_type.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn read_sway_ipc_frame_blocking(stream: &mut UnixStream) -> io::Result<(u32, Vec<u8>)> {
    let mut header = [0u8; SWAY_IPC_HEADER_LEN];
    stream.read_exact(&mut header)?;
    if &header[..6] != SWAY_IPC_MAGIC {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "invalid sway i3-ipc header magic",
        ));
    }
    let len = u32::from_le_bytes([header[6], header[7], header[8], header[9]]) as usize;
    let msg_type = u32::from_le_bytes([header[10], header[11], header[12], header[13]]);
    if len > MAX_STREAM_BUFFER_BYTES * 4 {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "sway i3-ipc frame too large",
        ));
    }
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload)?;
    Ok((msg_type, payload))
}

fn extract_sway_window(node: &Value) -> Option<NiriWindow> {
    let id = node.get("id")?.as_u64()?;
    let node_type = node.get("type").and_then(Value::as_str).unwrap_or("");
    if node_type != "con" && node_type != "floating_con" {
        return None;
    }
    let app_id = node
        .get("app_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            node.get("window_properties")
                .and_then(|props| props.get("class"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let has_pid = node.get("pid").and_then(Value::as_i64).is_some_and(|p| p > 0);
    if app_id.is_empty() && !has_pid {
        return None;
    }
    let title = node
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let is_focused = node
        .get("focused")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(NiriWindow {
        id: WindowId(id),
        app_id: app_id.to_string(),
        title,
        is_focused,
    })
}

fn collect_sway_tree_windows(node: &Value, out: &mut Vec<NiriWindow>) {
    if let Some(window) = extract_sway_window(node) {
        out.push(window);
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = node.get(key).and_then(Value::as_array) {
            for child in children {
                collect_sway_tree_windows(child, out);
            }
        }
    }
}

pub fn parse_sway_tree_json(json: &str) -> Option<Vec<NiriWindow>> {
    let root: Value = serde_json::from_str(json).ok()?;
    let mut windows = Vec::new();
    collect_sway_tree_windows(&root, &mut windows);
    Some(windows)
}

pub fn parse_sway_window_event_json(json: &str) -> Option<NiriEvent> {
    let root: Value = serde_json::from_str(json).ok()?;
    let change = root.get("change")?.as_str()?;
    let container = root.get("container")?;
    match change {
        "close" => {
            let id = container.get("id")?.as_u64()?;
            Some(NiriEvent::WindowClosed(WindowId(id)))
        }
        "focus" => {
            let mut window = extract_sway_window(container)?;
            window.is_focused = true;
            Some(NiriEvent::WindowOpenedOrChanged(window))
        }
        "new" | "title" | "move" => {
            let window = extract_sway_window(container)?;
            Some(NiriEvent::WindowOpenedOrChanged(window))
        }
        _ => Some(NiriEvent::Other),
    }
}

pub struct SwayIpc {
    stream: UnixStream,
    buf: Vec<u8>,
    pending_initial: Vec<NiriEvent>,
}

impl SwayIpc {
    pub fn connect_from_env() -> io::Result<Option<Self>> {
        let Some(socket_path) = env::var_os("SWAYSOCK") else {
            return Ok(None);
        };
        if socket_path.is_empty() {
            return Ok(None);
        }
        Self::connect(Path::new(&socket_path)).map(Some)
    }

    pub fn connect(socket_path: &Path) -> io::Result<Self> {
        let mut pending_initial = Vec::new();
        {
            let mut snap_stream = UnixStream::connect(socket_path)?;
            snap_stream.set_read_timeout(Some(SNAPSHOT_IO_TIMEOUT))?;
            snap_stream.set_write_timeout(Some(SNAPSHOT_IO_TIMEOUT))?;
            snap_stream.write_all(&encode_sway_ipc_message(SWAY_MSG_GET_TREE, &[]))?;
            snap_stream.flush()?;
            if let Ok((_, payload)) = read_sway_ipc_frame_blocking(&mut snap_stream)
                && let Ok(text) = std::str::from_utf8(&payload)
                && let Some(windows) = parse_sway_tree_json(text)
            {
                pending_initial.push(NiriEvent::WindowsChanged(windows));
            }
        }

        let mut stream = UnixStream::connect(socket_path)?;
        stream.set_read_timeout(Some(SNAPSHOT_IO_TIMEOUT))?;
        stream.set_write_timeout(Some(SNAPSHOT_IO_TIMEOUT))?;
        stream.write_all(&encode_sway_ipc_message(
            SWAY_MSG_SUBSCRIBE,
            br#"["window"]"#,
        ))?;
        stream.flush()?;
        let _ = read_sway_ipc_frame_blocking(&mut stream)?;
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        stream.set_nonblocking(true)?;

        Ok(Self {
            stream,
            buf: Vec::with_capacity(4096),
            pending_initial,
        })
    }

    pub fn drain_events(&mut self, out: &mut Vec<NiriEvent>) -> io::Result<bool> {
        if !self.pending_initial.is_empty() {
            out.append(&mut self.pending_initial);
        }
        let mut chunk = [0u8; 4096];
        let mut eof = false;

        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }

        let mut consumed = 0usize;
        while self.buf.len() - consumed >= SWAY_IPC_HEADER_LEN {
            let header = &self.buf[consumed..consumed + SWAY_IPC_HEADER_LEN];
            if &header[..6] != SWAY_IPC_MAGIC {
                self.buf.clear();
                return Ok(false);
            }
            let payload_len =
                u32::from_le_bytes([header[6], header[7], header[8], header[9]]) as usize;
            let msg_type = u32::from_le_bytes([header[10], header[11], header[12], header[13]]);
            let frame_len = SWAY_IPC_HEADER_LEN + payload_len;
            if self.buf.len() - consumed < frame_len {
                break;
            }
            if msg_type == SWAY_EVENT_WINDOW {
                let payload = &self.buf[consumed + SWAY_IPC_HEADER_LEN..consumed + frame_len];
                if let Ok(text) = std::str::from_utf8(payload)
                    && let Some(event) = parse_sway_window_event_json(text)
                {
                    out.push(event);
                }
            }
            consumed += frame_len;
        }
        if consumed > 0 {
            self.buf.drain(..consumed);
        }
        if self.buf.len() > MAX_STREAM_BUFFER_BYTES {
            self.buf.clear();
        }

        Ok(!eof)
    }
}

impl AsFd for SwayIpc {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }
}

struct WlrToplevelEntry {
    id: WindowId,
    app_id: String,
    title: String,
    is_focused: bool,
}

struct WlrToplevelState {
    manager: Option<ZwlrForeignToplevelManagerV1>,
    next_id: u64,
    entries: HashMap<u32, WlrToplevelEntry>,
    pending_events: Vec<NiriEvent>,
}

impl WlrToplevelState {
    fn new() -> Self {
        Self {
            manager: None,
            next_id: 1,
            entries: HashMap::new(),
            pending_events: Vec::new(),
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for WlrToplevelState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
            && interface == ZwlrForeignToplevelManagerV1::interface().name
            && state.manager.is_none()
        {
            let manager = registry.bind::<ZwlrForeignToplevelManagerV1, _, _>(
                name,
                version.min(3),
                qh,
                (),
            );
            state.manager = Some(manager);
        }
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for WlrToplevelState {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            let id = WindowId(state.next_id);
            state.next_id = state.next_id.saturating_add(1);
            state.entries.insert(
                toplevel.id().protocol_id(),
                WlrToplevelEntry {
                    id,
                    app_id: String::new(),
                    title: String::new(),
                    is_focused: false,
                },
            );
        }
    }

    wayland_client::event_created_child!(WlrToplevelState, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ())
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for WlrToplevelState {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let key = handle.id().protocol_id();
        match event {
            zwlr_foreign_toplevel_handle_v1::Event::Title { title } => {
                if let Some(entry) = state.entries.get_mut(&key) {
                    entry.title = title;
                }
            }
            zwlr_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                if let Some(entry) = state.entries.get_mut(&key) {
                    entry.app_id = app_id;
                }
            }
            zwlr_foreign_toplevel_handle_v1::Event::State { state: raw_bytes } => {
                let activated = raw_bytes.chunks_exact(4).any(|chunk| {
                    u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
                        == zwlr_foreign_toplevel_handle_v1::State::Activated as u32
                });
                if let Some(entry) = state.entries.get_mut(&key) {
                    entry.is_focused = activated;
                }
            }
            zwlr_foreign_toplevel_handle_v1::Event::Done => {
                if let Some(entry) = state.entries.get(&key) {
                    state
                        .pending_events
                        .push(NiriEvent::WindowOpenedOrChanged(NiriWindow {
                            id: entry.id,
                            app_id: entry.app_id.clone(),
                            title: entry.title.clone(),
                            is_focused: entry.is_focused,
                        }));
                }
            }
            zwlr_foreign_toplevel_handle_v1::Event::Closed => {
                if let Some(entry) = state.entries.remove(&key) {
                    state.pending_events.push(NiriEvent::WindowClosed(entry.id));
                }
                handle.destroy();
            }
            _ => {}
        }
    }
}

pub struct WlrToplevelIpc {
    connection: Connection,
    event_queue: EventQueue<WlrToplevelState>,
    state: WlrToplevelState,
}

impl WlrToplevelIpc {
    pub fn connect_from_env() -> io::Result<Option<Self>> {
        let connection = Connection::connect_to_env().map_err(io::Error::other)?;
        let mut event_queue = connection.new_event_queue::<WlrToplevelState>();
        let qh = event_queue.handle();
        let display = connection.display();
        let _registry = display.get_registry(&qh, ());
        let mut state = WlrToplevelState::new();
        event_queue
            .roundtrip(&mut state)
            .map_err(io::Error::other)?;
        if state.manager.is_none() {
            return Ok(None);
        }
        event_queue
            .roundtrip(&mut state)
            .map_err(io::Error::other)?;
        let snapshot: Vec<NiriWindow> = state
            .entries
            .values()
            .map(|entry| NiriWindow {
                id: entry.id,
                app_id: entry.app_id.clone(),
                title: entry.title.clone(),
                is_focused: entry.is_focused,
            })
            .collect();
        state.pending_events.clear();
        state
            .pending_events
            .push(NiriEvent::WindowsChanged(snapshot));
        Ok(Some(Self {
            connection,
            event_queue,
            state,
        }))
    }

    pub fn drain_events(&mut self, out: &mut Vec<NiriEvent>) -> io::Result<bool> {
        let _ = self.connection.flush();
        if let Some(guard) = self.event_queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(err))
                    if err.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return Ok(false),
            }
        }
        if self.event_queue.dispatch_pending(&mut self.state).is_err() {
            return Ok(false);
        }
        if !self.state.pending_events.is_empty() {
            out.append(&mut self.state.pending_events);
        }
        Ok(true)
    }
}

impl AsFd for WlrToplevelIpc {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.connection.as_fd()
    }
}
