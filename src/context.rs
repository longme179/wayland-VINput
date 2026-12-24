use std::collections::HashMap;
use std::env;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::config::{BrowserSafeStrategy, DaemonConfig};
use crate::engines::EngineRegistry;
use crate::hotkey::ToggleHotkey;
use crate::types::{AppProfile, InputMode, WindowId};

const MAX_LINE_BUFFER_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NiriWindow {
    pub id: WindowId,
    pub app_id: String,
    pub title: String,
    pub is_focused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NiriEvent {
    WindowsChanged(Vec<NiriWindow>),
    WindowOpenedOrChanged(NiriWindow),
    WindowFocusChanged(Option<WindowId>),
    WindowClosed(WindowId),
    OverviewOpenedOrClosed(bool),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ContextDelta {
    pub focus_changed: bool,
    pub mode_changed: bool,
}

#[derive(Debug, Deserialize)]
struct RawNiriWindow {
    id: u64,
    #[serde(default)]
    app_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    is_focused: bool,
}

impl From<RawNiriWindow> for NiriWindow {
    fn from(raw: RawNiriWindow) -> Self {
        Self {
            id: WindowId(raw.id),
            app_id: raw.app_id.unwrap_or_default(),
            title: raw.title.unwrap_or_default(),
            is_focused: raw.is_focused,
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawWindowsChanged {
    windows: Vec<RawNiriWindow>,
}

#[derive(Debug, Deserialize)]
struct RawWindowOpenedOrChanged {
    window: RawNiriWindow,
}

#[derive(Debug, Deserialize)]
struct RawWindowFocusChanged {
    id: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RawWindowClosed {
    id: u64,
}

#[derive(Debug, Deserialize)]
struct RawOverviewOpenedOrClosed {
    is_open: bool,
}

pub fn parse_niri_line(line: &str) -> Option<NiriEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    let Value::Object(mut map) = serde_json::from_str::<Value>(trimmed).ok()? else {
        return None;
    };

    if map.contains_key("Ok") || map.contains_key("Err") {
        return None;
    }

    if let Some(payload) = map.remove("WindowsChanged") {
        let parsed: RawWindowsChanged = serde_json::from_value(payload).ok()?;
        let windows = parsed.windows.into_iter().map(NiriWindow::from).collect();
        return Some(NiriEvent::WindowsChanged(windows));
    }

    if let Some(payload) = map.remove("WindowOpenedOrChanged") {
        let parsed: RawWindowOpenedOrChanged = serde_json::from_value(payload).ok()?;
        return Some(NiriEvent::WindowOpenedOrChanged(parsed.window.into()));
    }

    if let Some(payload) = map.remove("WindowFocusChanged") {
        let parsed: RawWindowFocusChanged = serde_json::from_value(payload).ok()?;
        return Some(NiriEvent::WindowFocusChanged(parsed.id.map(WindowId)));
    }

    if let Some(payload) = map.remove("WindowClosed") {
        let parsed: RawWindowClosed = serde_json::from_value(payload).ok()?;
        return Some(NiriEvent::WindowClosed(WindowId(parsed.id)));
    }

    if let Some(payload) = map.remove("OverviewOpenedOrClosed") {
        let parsed: RawOverviewOpenedOrClosed = serde_json::from_value(payload).ok()?;
        return Some(NiriEvent::OverviewOpenedOrClosed(parsed.is_open));
    }

    Some(NiriEvent::Other)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WindowState {
    app_id: String,
    title: String,
    profile: AppProfile,
    active_engine: Option<String>,
}

fn default_engine_for_profile(config: &DaemonConfig, profile: AppProfile) -> Option<String> {
    match profile {
        AppProfile::AutoEn => None,
        AppProfile::StandardVi | AppProfile::BrowserSafe => {
            config.default_enabled_engine().map(str::to_string)
        }
    }
}

fn next_cycled_engine(current: Option<&str>, enabled: &[String]) -> Option<String> {
    if enabled.is_empty() {
        return None;
    }
    match current {
        None => Some(enabled[0].clone()),
        Some(active) => match enabled.iter().position(|id| id == active) {
            Some(idx) if idx + 1 < enabled.len() => Some(enabled[idx + 1].clone()),
            Some(_) => None,
            None => Some(enabled[0].clone()),
        },
    }
}

#[derive(Debug, Clone)]
pub struct WindowContext {
    config: DaemonConfig,
    windows: HashMap<WindowId, WindowState>,
    focused: Option<WindowId>,
    fallback_engine: Option<String>,
    unfocused_engine: Option<String>,
    niri_synced: bool,
    overview_open: bool,
}

impl WindowContext {
    pub fn new(config: DaemonConfig) -> Self {
        let fallback_engine = default_engine_for_profile(&config, config.default_profile);
        Self {
            config,
            windows: HashMap::new(),
            focused: None,
            fallback_engine,
            unfocused_engine: None,
            niri_synced: false,
            overview_open: false,
        }
    }

    pub fn apply_event(&mut self, event: NiriEvent) -> ContextDelta {
        let prev_focused = self.focused;
        let prev_engine = self.active_engine().map(str::to_string);
        let mut overview_opened = false;

        match event {
            NiriEvent::WindowsChanged(windows) => {
                let mut next_windows = HashMap::with_capacity(windows.len());
                let mut next_focused = None;

                for win in windows {
                    let profile = self.config.profile_for_app(&win.app_id);
                    let active_engine = match self.windows.get(&win.id) {
                        Some(existing) if existing.app_id == win.app_id => {
                            existing.active_engine.clone()
                        }
                        _ => default_engine_for_profile(&self.config, profile),
                    };
                    if win.is_focused {
                        next_focused = Some(win.id);
                    }
                    next_windows.insert(
                        win.id,
                        WindowState {
                            app_id: win.app_id,
                            title: win.title,
                            profile,
                            active_engine,
                        },
                    );
                }

                self.niri_synced = true;
                self.windows = next_windows;
                self.focused = next_focused;
                if self.focused.is_none() {
                    self.unfocused_engine = None;
                }
            }
            NiriEvent::WindowOpenedOrChanged(win) => {
                self.niri_synced = true;
                let profile = self.config.profile_for_app(&win.app_id);
                let active_engine = match self.windows.get(&win.id) {
                    Some(existing) if existing.app_id == win.app_id => {
                        existing.active_engine.clone()
                    }
                    _ => default_engine_for_profile(&self.config, profile),
                };
                if win.is_focused {
                    self.focused = Some(win.id);
                } else if self.focused == Some(win.id) {
                    self.focused = None;
                    self.unfocused_engine = None;
                }
                let title = if win.title.is_empty() {
                    self.windows
                        .get(&win.id)
                        .filter(|existing| existing.app_id == win.app_id)
                        .map(|existing| existing.title.clone())
                        .unwrap_or_default()
                } else {
                    win.title
                };
                self.windows.insert(
                    win.id,
                    WindowState {
                        app_id: win.app_id,
                        title,
                        profile,
                        active_engine,
                    },
                );
            }
            NiriEvent::WindowFocusChanged(id) => {
                self.niri_synced = true;
                self.focused = id;
                if id.is_none() {
                    self.unfocused_engine = None;
                }
            }
            NiriEvent::WindowClosed(id) => {
                self.niri_synced = true;
                self.windows.remove(&id);
                if self.focused == Some(id) {
                    self.focused = None;
                    self.unfocused_engine = None;
                }
            }
            NiriEvent::OverviewOpenedOrClosed(is_open) => {
                self.overview_open = is_open;
                overview_opened = is_open;
            }
            NiriEvent::Other => return ContextDelta::default(),
        }

        ContextDelta {
            focus_changed: self.focused != prev_focused || overview_opened,
            mode_changed: self.active_engine() != prev_engine.as_deref(),
        }
    }

    fn active_engine_slot(&self) -> &Option<String> {
        match self.focused {
            Some(id) => self
                .windows
                .get(&id)
                .map(|state| &state.active_engine)
                .unwrap_or(&self.fallback_engine),
            None if self.niri_synced => &self.unfocused_engine,
            None => &self.fallback_engine,
        }
    }

    fn active_engine_slot_mut(&mut self) -> &mut Option<String> {
        match self.focused {
            Some(id) => {
                if self.windows.contains_key(&id) {
                    &mut self
                        .windows
                        .get_mut(&id)
                        .expect("window id verified present")
                        .active_engine
                } else {
                    &mut self.fallback_engine
                }
            }
            None if self.niri_synced => &mut self.unfocused_engine,
            None => &mut self.fallback_engine,
        }
    }

    pub fn active_engine(&self) -> Option<&str> {
        if self.overview_open {
            return None;
        }
        self.active_engine_slot().as_deref()
    }

    pub fn enabled_engines(&self) -> &[String] {
        &self.config.enabled_engines
    }

    pub fn active_mode(&self) -> InputMode {
        if self.active_engine().is_some() {
            InputMode::Vietnamese
        } else {
            InputMode::English
        }
    }

    pub fn active_profile(&self) -> AppProfile {
        self.focused
            .and_then(|id| self.windows.get(&id))
            .map(|state| state.profile)
            .unwrap_or(self.config.default_profile)
    }

    pub fn active_app_id(&self) -> &str {
        self.focused
            .and_then(|id| self.windows.get(&id))
            .map(|state| state.app_id.as_str())
            .unwrap_or("")
    }

    pub fn active_window_id(&self) -> Option<WindowId> {
        self.focused
    }

    pub fn is_overview_open(&self) -> bool {
        self.overview_open
    }

    pub fn list_windows(&self) -> Vec<NiriWindow> {
        let mut out: Vec<NiriWindow> = self
            .windows
            .iter()
            .map(|(&id, state)| NiriWindow {
                id,
                app_id: state.app_id.clone(),
                title: state.title.clone(),
                is_focused: self.focused == Some(id),
            })
            .collect();
        out.sort_by(|a, b| {
            b.is_focused
                .cmp(&a.is_focused)
                .then_with(|| a.app_id.cmp(&b.app_id))
                .then_with(|| a.id.0.cmp(&b.id.0))
        });
        out
    }

    pub fn cycle_active_engine(&mut self) -> Option<&str> {
        if self.overview_open {
            return None;
        }
        let next = next_cycled_engine(
            self.active_engine_slot().as_deref(),
            &self.config.enabled_engines,
        );
        let slot = self.active_engine_slot_mut();
        *slot = next;
        slot.as_deref()
    }

    pub fn set_active_engine(&mut self, engine: Option<&str>) -> Result<bool, String> {
        let desired = match engine {
            None => None,
            Some(raw) => {
                let trimmed = raw.trim();
                if !EngineRegistry::is_known_engine(trimmed) {
                    return Err(format!("unknown input engine '{trimmed}'"));
                }
                if !self.config.enabled_engines.iter().any(|id| id == trimmed) {
                    return Err(format!("input engine '{trimmed}' is not enabled"));
                }
                Some(trimmed.to_string())
            }
        };

        if self.overview_open {
            return Ok(false);
        }

        let target = self.active_engine_slot_mut();
        if *target == desired {
            Ok(false)
        } else {
            *target = desired;
            Ok(true)
        }
    }

    pub fn set_normalized_enabled_engines(&mut self, normalized: Vec<String>) -> bool {
        if self.config.enabled_engines == normalized {
            return false;
        }
        self.config.enabled_engines = normalized;
        self.prune_disabled_active_engines();
        true
    }

    pub fn set_enabled_engines(&mut self, engines: Vec<String>) -> Result<bool, String> {
        let normalized = EngineRegistry::normalize_enabled_engines(&engines)?;
        Ok(self.set_normalized_enabled_engines(normalized))
    }

    pub fn set_active_mode(&mut self, mode: InputMode) -> bool {
        if self.overview_open {
            return false;
        }
        let default_engine = self.config.default_enabled_engine().map(str::to_string);
        let target = self.active_engine_slot_mut();
        match mode {
            InputMode::English => {
                if target.is_none() {
                    false
                } else {
                    *target = None;
                    true
                }
            }
            InputMode::Vietnamese => {
                if target.is_some() {
                    false
                } else {
                    *target = default_engine;
                    target.is_some()
                }
            }
        }
    }

    pub fn browser_safe_strategy(&self) -> BrowserSafeStrategy {
        self.config.browser_safe_strategy
    }

    pub fn restore_double_tone_undo(&self) -> bool {
        self.config.restore_double_tone_undo
    }

    pub fn toggle_hotkey(&self) -> ToggleHotkey {
        self.config.toggle_hotkey
    }

    pub fn config(&self) -> &DaemonConfig {
        &self.config
    }

    pub fn set_app_profile(&mut self, app_id: &str, profile: AppProfile) -> bool {
        let trimmed = app_id.trim();
        if !self.config.set_app_profile(trimmed, profile) {
            return false;
        }
        let prev_profile = self.active_profile();
        let prev_engine = self.active_engine().map(str::to_string);
        for state in self.windows.values_mut() {
            let new_profile = self.config.profile_for_app(&state.app_id);
            if new_profile != state.profile {
                state.profile = new_profile;
                state.active_engine = default_engine_for_profile(&self.config, new_profile);
            }
        }
        self.active_profile() != prev_profile || self.active_engine() != prev_engine.as_deref()
    }

    pub fn set_restore_double_tone_undo(&mut self, enabled: bool) -> bool {
        if self.config.restore_double_tone_undo == enabled {
            false
        } else {
            self.config.restore_double_tone_undo = enabled;
            true
        }
    }

    pub fn set_toggle_hotkey(&mut self, hotkey: ToggleHotkey) -> bool {
        if self.config.toggle_hotkey == hotkey {
            false
        } else {
            self.config.toggle_hotkey = hotkey;
            true
        }
    }

    pub fn reload_config(&mut self, config: DaemonConfig) {
        let prev_default = self.config.default_profile;
        self.config = config;
        if self.config.default_profile != prev_default {
            self.fallback_engine =
                default_engine_for_profile(&self.config, self.config.default_profile);
        }
        for state in self.windows.values_mut() {
            let new_profile = self.config.profile_for_app(&state.app_id);
            if new_profile != state.profile {
                state.profile = new_profile;
                state.active_engine = default_engine_for_profile(&self.config, new_profile);
            }
        }
        self.prune_disabled_active_engines();
    }

    fn prune_disabled_active_engines(&mut self) {
        let is_enabled = |id: &str| self.config.enabled_engines.iter().any(|e| e == id);
        if self
            .fallback_engine
            .as_deref()
            .is_some_and(|id| !is_enabled(id))
        {
            self.fallback_engine = None;
        }
        if self
            .unfocused_engine
            .as_deref()
            .is_some_and(|id| !is_enabled(id))
        {
            self.unfocused_engine = None;
        }
        for state in self.windows.values_mut() {
            if state
                .active_engine
                .as_deref()
                .is_some_and(|id| !is_enabled(id))
            {
                state.active_engine = None;
            }
        }
    }
}

pub struct NiriIpc {
    stream: UnixStream,
    buf: Vec<u8>,
}

impl NiriIpc {
    pub fn connect_from_env() -> io::Result<Option<Self>> {
        let Some(socket_path) = env::var_os("NIRI_SOCKET") else {
            return Ok(None);
        };
        if socket_path.is_empty() {
            return Ok(None);
        }
        Self::connect(Path::new(&socket_path)).map(Some)
    }

    pub fn connect(socket_path: &Path) -> io::Result<Self> {
        let mut stream = UnixStream::connect(socket_path)?;
        stream.write_all(b"\"EventStream\"\n")?;
        stream.flush()?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            buf: Vec::with_capacity(4096),
        })
    }

    pub fn drain_events(&mut self, out: &mut Vec<NiriEvent>) -> io::Result<bool> {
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
                && let Some(event) = parse_niri_line(line)
            {
                out.push(event);
            }
            consumed = line_end + 1;
        }
        if consumed > 0 {
            self.buf.drain(..consumed);
        } else if self.buf.len() > MAX_LINE_BUFFER_BYTES {
            self.buf.clear();
        }

        Ok(!eof)
    }
}

impl AsFd for NiriIpc {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }
}
