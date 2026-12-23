use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::config::{DaemonConfig, default_config_path};
use crate::engine::{BackspaceOutcome, TelexEngine, TextDiff};
use crate::engines::zh_pinyin::ZhPinyinEngine;
use crate::engines::{
    CandidateState, ENGINE_VI_TELEX, ENGINE_ZH_PINYIN, EngineAction, EngineKey, EngineRegistry,
    InputEngine,
};
use crate::gui::validation::SETTINGS_APP_ID;
use crate::hotkey::ToggleHotkey;
use crate::ipc::{IpcCommand, IpcStateEvent, IpcWindowsReply, default_socket_path, send_command};

pub const DAEMON_UNIT: &str = "wayland-vinput.service";
pub const TRAY_UNIT: &str = "wayland-vinput-tray.service";

pub fn engine_short_badge(engine_id: &str) -> &'static str {
    match engine_id {
        ENGINE_VI_TELEX => "VI",
        ENGINE_ZH_PINYIN => "ZH",
        _ => "IM",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceInfo {
    pub unit: String,
    pub active_state: String,
    pub sub_state: String,
    pub pid: Option<u32>,
    pub rss_kb: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticsSnapshot {
    pub daemon: ServiceInfo,
    pub tray: ServiceInfo,
    pub socket_path: PathBuf,
    pub socket_exists: bool,
    pub config_path: PathBuf,
    pub config_exists: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWindow {
    pub app_id: String,
    pub title: String,
    pub is_focused: bool,
}

pub fn filter_picker_windows(windows: Vec<OpenWindow>) -> Vec<OpenWindow> {
    windows
        .into_iter()
        .filter(|win| !win.app_id.trim().eq_ignore_ascii_case(SETTINGS_APP_ID))
        .collect()
}

pub fn format_rss_kb(rss_kb: Option<u64>) -> String {
    match rss_kb {
        None => "n/a".to_string(),
        Some(kb) if kb >= 1024 => format!("{:.1} MB", kb as f64 / 1024.0),
        Some(kb) => format!("{kb} KB"),
    }
}

pub fn format_service_summary(service: &ServiceInfo) -> String {
    let mut parts = vec![format!("{} ({})", service.active_state, service.sub_state)];
    if let Some(pid) = service.pid {
        parts.push(format!("PID {pid}"));
        parts.push(format_rss_kb(service.rss_kb));
    }
    parts.join(" · ")
}

fn read_proc_rss_kb(pid: u32) -> Option<u64> {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let num = rest.split_whitespace().next()?;
            return num.parse::<u64>().ok();
        }
    }
    None
}

fn query_systemd_unit(unit: &str) -> ServiceInfo {
    let mut info = ServiceInfo {
        unit: unit.to_string(),
        active_state: "unknown".to_string(),
        sub_state: "unavailable".to_string(),
        pid: None,
        rss_kb: None,
    };

    let Ok(output) = Command::new("systemctl")
        .args([
            "--user",
            "show",
            unit,
            "--property=ActiveState,SubState,MainPID",
        ])
        .output()
    else {
        return info;
    };

    if !output.status.success() {
        return info;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "ActiveState" if !value.trim().is_empty() => {
                info.active_state = value.trim().to_string();
            }
            "SubState" if !value.trim().is_empty() => {
                info.sub_state = value.trim().to_string();
            }
            "MainPID" => {
                if let Ok(pid) = value.trim().parse::<u32>()
                    && pid > 0
                {
                    info.pid = Some(pid);
                    info.rss_kb = read_proc_rss_kb(pid);
                }
            }
            _ => {}
        }
    }

    info
}

pub fn collect_diagnostics(
    socket_path: Option<&Path>,
    config_path: Option<&Path>,
) -> DiagnosticsSnapshot {
    let sock = socket_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_socket_path);
    let cfg = config_path
        .map(Path::to_path_buf)
        .or_else(default_config_path)
        .unwrap_or_else(|| PathBuf::from("config.toml"));
    DiagnosticsSnapshot {
        daemon: query_systemd_unit(DAEMON_UNIT),
        tray: query_systemd_unit(TRAY_UNIT),
        socket_exists: sock.exists(),
        socket_path: sock,
        config_exists: cfg.exists(),
        config_path: cfg,
    }
}

pub fn format_diagnostics_text(
    diag: &DiagnosticsSnapshot,
    live_state: Option<&IpcStateEvent>,
    toggle_hotkey: &ToggleHotkey,
) -> String {
    let mut lines = vec![
        "VINput Diagnostics".to_string(),
        format!(
            "Active hotkey: {} ({})",
            toggle_hotkey.display_label(),
            toggle_hotkey
        ),
        format!("Daemon service: {}", format_service_summary(&diag.daemon)),
        format!(
            "Tray & overlay service: {}",
            format_service_summary(&diag.tray)
        ),
        format!(
            "Socket: {} ({})",
            diag.socket_path.display(),
            if diag.socket_exists {
                "present"
            } else {
                "missing"
            }
        ),
        format!(
            "Config: {} ({})",
            diag.config_path.display(),
            if diag.config_exists {
                "present"
            } else {
                "defaults"
            }
        ),
    ];

    if let Some(state) = live_state {
        let mode = match state.active_engine.as_deref() {
            Some(engine_id) if !engine_id.is_empty() => engine_short_badge(engine_id),
            _ if state.enabled => "VI",
            _ => "EN",
        };
        let engines_str = if state.enabled_engines.is_empty() {
            ENGINE_VI_TELEX.to_string()
        } else {
            state.enabled_engines.join(",")
        };
        let app_label = if state.app_id.is_empty() {
            "<none>"
        } else {
            state.app_id.as_str()
        };
        let profile_slug = match state.profile {
            crate::types::AppProfile::AutoEn => "auto-en",
            crate::types::AppProfile::BrowserSafe => "browser-safe",
            crate::types::AppProfile::StandardVi => "standard-vi",
        };
        lines.push(format!(
            "Live state: mode={mode} engines={engines_str} app={app_label} profile={profile_slug} restore_double_tone_undo={}",
            state.restore_double_tone_undo
        ));
    } else {
        lines.push("Live state: offline".to_string());
    }

    lines.join("\n")
}

fn dedupe_and_sort_windows(raw: Vec<OpenWindow>) -> Vec<OpenWindow> {
    let mut by_key: BTreeMap<String, OpenWindow> = BTreeMap::new();
    for win in raw {
        let app_id = win.app_id.trim().to_string();
        if app_id.is_empty() {
            continue;
        }
        let key = app_id.to_ascii_lowercase();
        let entry = OpenWindow {
            app_id,
            title: win.title,
            is_focused: win.is_focused,
        };
        match by_key.get_mut(&key) {
            None => {
                by_key.insert(key, entry);
            }
            Some(existing) => {
                if entry.is_focused && !existing.is_focused {
                    *existing = entry;
                } else if entry.is_focused == existing.is_focused
                    && existing.title.is_empty()
                    && !entry.title.is_empty()
                {
                    existing.title = entry.title;
                }
            }
        }
    }
    let mut result: Vec<OpenWindow> = by_key.into_values().collect();
    result.sort_by(|a, b| {
        b.is_focused
            .cmp(&a.is_focused)
            .then_with(|| a.app_id.to_ascii_lowercase().cmp(&b.app_id.to_ascii_lowercase()))
    });
    result
}

#[derive(Deserialize)]
struct RawNiriWindow {
    #[serde(default)]
    app_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    is_focused: bool,
}

#[derive(Deserialize)]
struct RawHyprClient {
    #[serde(default)]
    class: Option<String>,
    #[serde(rename = "initialClass", alias = "initial_class", default)]
    initial_class: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

fn list_hyprland_windows() -> Vec<OpenWindow> {
    let Ok(output) = Command::new("hyprctl").args(["-j", "clients"]).output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let Ok(clients) = serde_json::from_slice::<Vec<RawHyprClient>>(&output.stdout) else {
        return Vec::new();
    };
    let mapped = clients
        .into_iter()
        .filter_map(|c| {
            let app_id = c
                .class
                .filter(|s| !s.trim().is_empty())
                .or(c.initial_class)?;
            Some(OpenWindow {
                app_id,
                title: c.title.unwrap_or_default(),
                is_focused: false,
            })
        })
        .collect();
    dedupe_and_sort_windows(mapped)
}

fn collect_sway_nodes(node: &serde_json::Value, out: &mut Vec<OpenWindow>) {
    let Some(obj) = node.as_object() else {
        return;
    };
    let node_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if node_type == "con" || node_type == "floating_con" {
        let app_id = obj
            .get("app_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                obj.get("window_properties")
                    .and_then(|wp| wp.get("class"))
                    .and_then(|v| v.as_str())
            });
        if let Some(id) = app_id {
            let title = obj
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let is_focused = obj
                .get("focused")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            out.push(OpenWindow {
                app_id: id.to_string(),
                title,
                is_focused,
            });
        }
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = obj.get(key).and_then(|v| v.as_array()) {
            for child in children {
                collect_sway_nodes(child, out);
            }
        }
    }
}

fn list_sway_windows() -> Vec<OpenWindow> {
    let Ok(output) = Command::new("swaymsg").args(["-t", "get_tree"]).output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let Ok(root) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
        return Vec::new();
    };
    let mut collected = Vec::new();
    collect_sway_nodes(&root, &mut collected);
    dedupe_and_sort_windows(collected)
}

pub fn list_open_windows(socket_path: Option<&Path>) -> Vec<OpenWindow> {
    let sock = socket_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_socket_path);
    if let Ok(line) = send_command(&sock, &IpcCommand::ListWindows)
        && let Ok(reply) = serde_json::from_str::<IpcWindowsReply>(&line)
        && !reply.windows.is_empty()
    {
        let mapped = reply
            .windows
            .into_iter()
            .map(|w| OpenWindow {
                app_id: w.app_id,
                title: String::new(),
                is_focused: w.is_focused,
            })
            .collect();
        return filter_picker_windows(dedupe_and_sort_windows(mapped));
    }

    if env::var_os("NIRI_SOCKET").is_some()
        && let Ok(output) = Command::new("niri").args(["msg", "-j", "windows"]).output()
        && output.status.success()
        && let Ok(raw) = serde_json::from_slice::<Vec<RawNiriWindow>>(&output.stdout)
    {
        let mapped = raw
            .into_iter()
            .filter_map(|w| {
                Some(OpenWindow {
                    app_id: w.app_id?,
                    title: w.title.unwrap_or_default(),
                    is_focused: w.is_focused,
                })
            })
            .collect();
        return filter_picker_windows(dedupe_and_sort_windows(mapped));
    }

    if env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let windows = list_hyprland_windows();
        if !windows.is_empty() {
            return filter_picker_windows(windows);
        }
    }

    if env::var_os("SWAYSOCK").is_some() {
        let windows = list_sway_windows();
        if !windows.is_empty() {
            return filter_picker_windows(windows);
        }
    }

    Vec::new()
}

fn apply_diff(screen: &mut String, diff: &TextDiff) {
    for _ in 0..diff.backspaces {
        screen.pop();
    }
    screen.push_str(&diff.text);
}

fn next_sim_token(rest: &str) -> (EngineKey, String, Option<char>, &str) {
    const NAMED_TOKENS: [(&str, EngineKey, Option<char>); 10] = [
        ("<BS>", EngineKey::Backspace, None),
        ("<ESC>", EngineKey::Escape, None),
        ("<ENTER>", EngineKey::Enter { shift: false }, Some('\n')),
        ("<TAB>", EngineKey::Tab { shift: false }, Some('\t')),
        ("<PGUP>", EngineKey::PageUp, None),
        ("<PGDN>", EngineKey::PageDown, None),
        ("<UP>", EngineKey::Up, None),
        ("<DOWN>", EngineKey::Down, None),
        ("<LEFT>", EngineKey::Left, None),
        ("<RIGHT>", EngineKey::Right, None),
    ];
    for (prefix, key, passthrough) in NAMED_TOKENS {
        if let Some(after) = rest.strip_prefix(prefix) {
            return (key, prefix.to_string(), passthrough, after);
        }
    }
    let mut chars = rest.chars();
    let ch = chars.next().expect("non-empty slice");
    let after = chars.as_str();
    match ch {
        '\x08' => (EngineKey::Backspace, "<BS>".to_string(), None, after),
        '\x1b' => (EngineKey::Escape, "<ESC>".to_string(), None, after),
        '\n' | '\r' => (
            EngineKey::Enter { shift: false },
            "<ENTER>".to_string(),
            Some('\n'),
            after,
        ),
        '\t' => (
            EngineKey::Tab { shift: false },
            "<TAB>".to_string(),
            Some('\t'),
            after,
        ),
        ' ' => (EngineKey::Space, format!("{ch:?}"), Some(' '), after),
        other => (EngineKey::Char(other), format!("{other:?}"), Some(other), after),
    }
}

fn format_candidates_summary(state: &CandidateState) -> String {
    let items: Vec<String> = state
        .candidates
        .iter()
        .enumerate()
        .map(|(idx, cand)| {
            if idx == state.selected {
                format!("[{}:{}]", idx + 1, cand)
            } else {
                format!("{}:{}", idx + 1, cand)
            }
        })
        .collect();
    if state.total_pages > 0 {
        format!(
            "preedit={:?} page={}/{} ({})",
            state.preedit,
            state.page + 1,
            state.total_pages,
            items.join(" ")
        )
    } else {
        format!("preedit={:?} (no candidates)", state.preedit)
    }
}

fn push_telex_backspace(engine: &mut TelexEngine, screen: &mut String, lines: &mut Vec<String>) {
    match engine.feed_backspace() {
        BackspaceOutcome::PassThrough => {
            screen.pop();
            lines.push(format!(
                "key=<BS> bs=1 text=\"\" (pass-through) -> {:?}",
                screen
            ));
        }
        BackspaceOutcome::RestoredPreviousWord => {
            screen.pop();
            lines.push(format!(
                "key=<BS> bs=1 text=\"\" (restored) -> {:?}",
                screen
            ));
        }
        BackspaceOutcome::EmitDiff(diff) => {
            apply_diff(screen, &diff);
            lines.push(format!(
                "key=<BS> bs={} text={:?} -> {:?}",
                diff.backspaces, diff.text, screen
            ));
        }
    }
}

pub fn simulate_in_process(
    engine_id: &str,
    keystrokes: &str,
    cfg: &DaemonConfig,
) -> Result<String, String> {
    match engine_id {
        ENGINE_VI_TELEX => {
            let mut engine =
                TelexEngine::with_options(cfg.macro_table(), cfg.restore_double_tone_undo);
            let mut screen = String::new();
            let mut lines = Vec::new();
            let mut rest = keystrokes;

            while !rest.is_empty() {
                if let Some(after) = rest.strip_prefix("<BS>") {
                    rest = after;
                    push_telex_backspace(&mut engine, &mut screen, &mut lines);
                    continue;
                }
                let mut chars = rest.chars();
                let ch = chars.next().expect("non-empty slice");
                rest = chars.as_str();
                if ch == '\x08' {
                    push_telex_backspace(&mut engine, &mut screen, &mut lines);
                    continue;
                }
                let diff = engine.feed_char(ch);
                apply_diff(&mut screen, &diff);
                lines.push(format!(
                    "key={:?} bs={} text={:?} -> {:?}",
                    ch, diff.backspaces, diff.text, screen
                ));
            }
            lines.push(format!("final: {screen}"));
            Ok(lines.join("\n"))
        }
        ENGINE_ZH_PINYIN => {
            let mut engine = ZhPinyinEngine::new();
            let mut screen = String::new();
            let mut lines = Vec::new();
            let mut rest = keystrokes;

            while !rest.is_empty() {
                let (key, label, passthrough_ch, after) = next_sim_token(rest);
                rest = after;
                let action = engine.handle_key(key);
                let mut action_desc = String::new();
                match action {
                    EngineAction::CommitUnicode(text) => {
                        screen.push_str(&text);
                        action_desc = format!("commit={text:?}");
                    }
                    EngineAction::EmitDiff(diff) => {
                        apply_diff(&mut screen, &diff);
                        action_desc = format!("bs={} text={:?}", diff.backspaces, diff.text);
                    }
                    EngineAction::EmitDiffAndKeyTap { diff, .. } => {
                        apply_diff(&mut screen, &diff);
                        action_desc = format!("bs={} text={:?}", diff.backspaces, diff.text);
                    }
                    EngineAction::PassThrough => {
                        if key == EngineKey::Backspace {
                            screen.pop();
                        } else if let Some(ch) = passthrough_ch {
                            screen.push(ch);
                        }
                        action_desc = "pass".to_string();
                    }
                    EngineAction::Swallow => {}
                }
                match engine.candidate_state() {
                    Some(cand) => {
                        let summary = format_candidates_summary(&cand);
                        if action_desc.is_empty() {
                            lines.push(format!("key={label} {summary} -> {screen:?}"));
                        } else {
                            lines.push(format!(
                                "key={label} {action_desc} {summary} -> {screen:?}"
                            ));
                        }
                    }
                    None => {
                        if action_desc.is_empty() {
                            lines.push(format!("key={label} cleared -> {screen:?}"));
                        } else {
                            lines.push(format!("key={label} {action_desc} -> {screen:?}"));
                        }
                    }
                }
            }
            lines.push(format!("final: {screen}"));
            Ok(lines.join("\n"))
        }
        other => Err(format!(
            "unknown input engine '{other}' (available: {})",
            EngineRegistry::known_ids().join(", ")
        )),
    }
}
