use std::io::{self, ErrorKind, Read};
use std::mem::{size_of, zeroed};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Category, Icon, ToolTip};
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::io::Errno;

use crate::cli::launch_gui;
use crate::engines::{ENGINE_VI_TELEX, ENGINE_ZH_PINYIN, EngineRegistry};
use crate::hotkey::ToggleHotkey;
use crate::ipc::{
    IpcCommand, IpcErrorReply, IpcStateEvent, default_socket_path, ignore_sigpipe, send_command,
};
use crate::overlay::{
    OverlayAction, UnifiedOverlay, is_lockscreen_or_unfocused_transition, load_overlay_prefs,
    save_show_mode_popup_pref, should_show_mode_popup_with_options,
};
use crate::types::AppProfile;

const RECONNECT_DELAY: Duration = Duration::from_secs(1);
const WAYLAND_RECONNECT_DELAY: Duration = Duration::from_secs(2);
const MAX_IPC_LINE_BYTES: usize = 16 * 1024;
const MAX_MENU_APP_ID_CHARS: usize = 36;
const BADGE_HALF_EXTENT: f32 = 0.88;
const BADGE_CORNER_RADIUS: f32 = 0.34;
const GLYPH_STROKE_WIDE: f32 = 0.082;
const GLYPH_STROKE_NARROW: f32 = 0.068;

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static WAKE_FD: AtomicI32 = AtomicI32::new(-1);

static VIETNAMESE_PIXMAPS: LazyLock<Vec<Icon>> = LazyLock::new(|| {
    vec![
        render_badge_icon(BadgeKind::Vietnamese, 32),
        render_badge_icon(BadgeKind::Vietnamese, 64),
    ]
});

static CHINESE_PIXMAPS: LazyLock<Vec<Icon>> = LazyLock::new(|| {
    vec![
        render_badge_icon(BadgeKind::Chinese, 32),
        render_badge_icon(BadgeKind::Chinese, 64),
    ]
});

static ENGLISH_PIXMAPS: LazyLock<Vec<Icon>> = LazyLock::new(|| {
    vec![
        render_badge_icon(BadgeKind::English, 32),
        render_badge_icon(BadgeKind::English, 64),
    ]
});

static OFFLINE_PIXMAPS: LazyLock<Vec<Icon>> = LazyLock::new(|| {
    vec![
        render_badge_icon(BadgeKind::Offline, 32),
        render_badge_icon(BadgeKind::Offline, 64),
    ]
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeKind {
    Vietnamese,
    Chinese,
    English,
    Offline,
}

#[derive(Debug, Clone)]
pub struct TrayState {
    pub online: bool,
    pub state: Option<IpcStateEvent>,
    pub socket_path: PathBuf,
    pub show_mode_popup: bool,
}

impl TrayState {
    pub fn new(socket_path: PathBuf) -> Self {
        let prefs = load_overlay_prefs(None);
        Self {
            online: false,
            state: None,
            socket_path,
            show_mode_popup: prefs.show_mode_popup,
        }
    }

    pub fn apply_state(&mut self, event: IpcStateEvent) {
        self.online = true;
        self.state = Some(event);
    }

    pub fn mark_offline(&mut self) {
        self.online = false;
        self.state = None;
    }

    pub fn active_state(&self) -> Option<&IpcStateEvent> {
        if self.online {
            self.state.as_ref()
        } else {
            None
        }
    }

    pub fn badge_kind(&self) -> BadgeKind {
        match self.active_state() {
            Some(state) => badge_kind_for_state(state),
            None => BadgeKind::Offline,
        }
    }
}

pub(crate) fn badge_kind_for_state(state: &IpcStateEvent) -> BadgeKind {
    match resolved_active_engine(state) {
        Some(ENGINE_VI_TELEX) => BadgeKind::Vietnamese,
        Some(ENGINE_ZH_PINYIN) => BadgeKind::Chinese,
        Some(_) => BadgeKind::Vietnamese,
        None => BadgeKind::English,
    }
}

fn resolved_active_engine(state: &IpcStateEvent) -> Option<&str> {
    if let Some(engine_id) = state.active_engine.as_deref() {
        return Some(engine_id);
    }
    if state.enabled {
        return state
            .enabled_engines
            .first()
            .map(String::as_str)
            .or(Some(ENGINE_VI_TELEX));
    }
    None
}

fn engine_display_name(engine_id: &str) -> String {
    EngineRegistry::descriptor_for(engine_id)
        .map(|desc| desc.display_name.to_string())
        .unwrap_or_else(|| engine_id.to_string())
}

fn engine_short_badge(engine_id: &str) -> String {
    EngineRegistry::descriptor_for(engine_id)
        .map(|desc| desc.short_badge.to_string())
        .unwrap_or_else(|| engine_id.to_ascii_uppercase())
}

fn profile_short_label(profile: AppProfile) -> &'static str {
    match profile {
        AppProfile::StandardVi => "Standard VI",
        AppProfile::BrowserSafe => "Browser-Safe",
        AppProfile::AutoEn => "Auto-EN",
    }
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_none() {
        prefix
    } else {
        let mut truncated: String = prefix
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        truncated.push('…');
        truncated
    }
}

fn format_hotkey_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    ToggleHotkey::parse(trimmed)
        .map(|hotkey| hotkey.display_label())
        .unwrap_or_else(|_| trimmed.to_string())
}

fn profile_to_radio_index(profile: AppProfile) -> usize {
    match profile {
        AppProfile::StandardVi => 0,
        AppProfile::BrowserSafe => 1,
        AppProfile::AutoEn => 2,
    }
}

fn radio_index_to_profile(index: usize) -> Option<AppProfile> {
    match index {
        0 => Some(AppProfile::StandardVi),
        1 => Some(AppProfile::BrowserSafe),
        2 => Some(AppProfile::AutoEn),
        _ => None,
    }
}

fn dispatch_ipc_command(socket_path: PathBuf, cmd: IpcCommand) {
    thread::spawn(move || match send_command(&socket_path, &cmd) {
        Ok(line) => {
            if let Ok(reply) = serde_json::from_str::<IpcErrorReply>(&line)
                && !reply.ok
            {
                eprintln!(
                    "wayland-vinput tray: daemon rejected command ({}): {}",
                    socket_path.display(),
                    reply.error
                );
            }
        }
        Err(err) => {
            eprintln!(
                "wayland-vinput tray: IPC command failed ({}): {err}",
                socket_path.display()
            );
        }
    });
}

fn spawn_detached_command(program: &str, args: &[&str]) -> io::Result<()> {
    let mut child = ProcessCommand::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

impl ksni::Tray for TrayState {
    fn id(&self) -> String {
        "wayland-vinput".into()
    }

    fn category(&self) -> Category {
        Category::SystemServices
    }

    fn title(&self) -> String {
        match self.active_state() {
            Some(state) => match resolved_active_engine(state) {
                Some(engine_id) => format!("VINput · {}", engine_short_badge(engine_id)),
                None => "VINput · EN".into(),
            },
            None => "VINput · Offline".into(),
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        match self.badge_kind() {
            BadgeKind::Vietnamese => VIETNAMESE_PIXMAPS.clone(),
            BadgeKind::Chinese => CHINESE_PIXMAPS.clone(),
            BadgeKind::English => ENGLISH_PIXMAPS.clone(),
            BadgeKind::Offline => OFFLINE_PIXMAPS.clone(),
        }
    }

    fn tool_tip(&self) -> ToolTip {
        let title = match self.active_state() {
            Some(state) => match resolved_active_engine(state) {
                Some(engine_id) => format!("VINput · {}", engine_display_name(engine_id)),
                None => "VINput · English".into(),
            },
            None => "VINput · Daemon Offline".into(),
        };
        let description = match self.active_state() {
            Some(state) => {
                let profile = profile_short_label(state.profile);
                let hotkey = format_hotkey_label(&state.toggle_hotkey);
                match (!state.app_id.is_empty(), !hotkey.is_empty()) {
                    (true, true) => format!("{} · {} · {}", state.app_id, profile, hotkey),
                    (true, false) => format!("{} · {}", state.app_id, profile),
                    (false, true) => format!("{profile} · {hotkey}"),
                    (false, false) => profile.to_string(),
                }
            }
            None => "Waiting for wayland-vinput daemon".to_string(),
        };
        ToolTip {
            title,
            description,
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        if self.active_state().is_some() {
            dispatch_ipc_command(self.socket_path.clone(), IpcCommand::Toggle);
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let active = self.active_state();
        let online = active.is_some();
        let active_engine = active.and_then(resolved_active_engine);
        let enabled_engines: &[String] = active.map_or(&[], |s| s.enabled_engines.as_slice());
        let multi_engine = enabled_engines.len() >= 2;
        let app_id = active.map(|s| s.app_id.as_str()).unwrap_or("");
        let display_app_id = truncate_label(app_id, MAX_MENU_APP_ID_CHARS);
        let has_app = online && !app_id.is_empty();
        let hotkey = active
            .map(|s| format_hotkey_label(&s.toggle_hotkey))
            .unwrap_or_default();

        let status_label = match active {
            Some(state) if !state.app_id.is_empty() => {
                if multi_engine && !hotkey.is_empty() {
                    format!(
                        "Window: {} ({})  [{hotkey}]",
                        display_app_id,
                        profile_short_label(state.profile)
                    )
                } else {
                    format!(
                        "Window: {} ({})",
                        display_app_id,
                        profile_short_label(state.profile)
                    )
                }
            }
            Some(state) => {
                if multi_engine && !hotkey.is_empty() {
                    format!("VINput ({})  [{hotkey}]", profile_short_label(state.profile))
                } else {
                    format!("VINput ({})", profile_short_label(state.profile))
                }
            }
            None => "Daemon offline (reconnecting...)".to_string(),
        };

        let profile_submenu_label = if has_app {
            format!("Profile: {display_app_id}")
        } else {
            "App Profile".to_string()
        };

        let selected_profile = active.map_or(0, |s| profile_to_radio_index(s.profile));
        let strict_undo_checked = active.is_some_and(|s| !s.restore_double_tone_undo);
        let mode_item: MenuItem<Self> = if multi_engine {
            let selected = match active_engine {
                Some(engine_id) => enabled_engines
                    .iter()
                    .position(|id| id == engine_id)
                    .map_or(0, |idx| idx + 1),
                None => 0,
            };
            let mut options = Vec::with_capacity(enabled_engines.len() + 1);
            options.push(RadioItem {
                label: "English".into(),
                enabled: online,
                ..Default::default()
            });
            for engine_id in enabled_engines {
                options.push(RadioItem {
                    label: engine_display_name(engine_id),
                    enabled: online,
                    ..Default::default()
                });
            }
            let engines_for_select = enabled_engines.to_vec();
            RadioGroup {
                selected,
                select: Box::new(move |this: &mut Self, index| {
                    if this.active_state().is_none() {
                        return;
                    }
                    let engine = if index == 0 {
                        None
                    } else {
                        let Some(engine_id) = engines_for_select.get(index - 1) else {
                            return;
                        };
                        Some(engine_id.clone())
                    };
                    dispatch_ipc_command(
                        this.socket_path.clone(),
                        IpcCommand::SetActiveEngine { engine },
                    );
                }),
                options,
            }
            .into()
        } else {
            let single_name = enabled_engines
                .first()
                .map(|id| engine_display_name(id))
                .unwrap_or_else(|| "Vietnamese (Telex)".to_string());
            let toggle_label = if hotkey.is_empty() {
                single_name
            } else {
                format!("{single_name}  [{hotkey}]")
            };
            CheckmarkItem {
                label: toggle_label,
                checked: active_engine.is_some(),
                enabled: online,
                activate: Box::new(|this: &mut Self| {
                    if this.active_state().is_some() {
                        dispatch_ipc_command(this.socket_path.clone(), IpcCommand::Toggle);
                    }
                }),
                ..Default::default()
            }
            .into()
        };

        vec![
            StandardItem {
                label: status_label,
                enabled: false,
                ..Default::default()
            }
            .into(),
            mode_item,
            MenuItem::Separator,
            SubMenu {
                label: profile_submenu_label,
                enabled: has_app,
                submenu: vec![
                    RadioGroup {
                        selected: selected_profile,
                        select: Box::new(|this: &mut Self, index| {
                            let Some(profile) = radio_index_to_profile(index) else {
                                return;
                            };
                            let Some(app_id) = this
                                .active_state()
                                .map(|s| s.app_id.clone())
                                .filter(|id| !id.is_empty())
                            else {
                                return;
                            };
                            dispatch_ipc_command(
                                this.socket_path.clone(),
                                IpcCommand::SetAppProfile {
                                    app_id,
                                    profile,
                                    persist: true,
                                },
                            );
                        }),
                        options: vec![
                            RadioItem {
                                label: "Standard Vietnamese".into(),
                                enabled: has_app,
                                ..Default::default()
                            },
                            RadioItem {
                                label: "Browser-Safe (Web / Office / Chat)".into(),
                                enabled: has_app,
                                ..Default::default()
                            },
                            RadioItem {
                                label: "Auto-English (Terminal / IDE)".into(),
                                enabled: has_app,
                                ..Default::default()
                            },
                        ],
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Strict Telex Undo".into(),
                checked: strict_undo_checked,
                enabled: online,
                activate: Box::new(|this: &mut Self| {
                    let Some(current_restore) =
                        this.active_state().map(|s| s.restore_double_tone_undo)
                    else {
                        return;
                    };
                    dispatch_ipc_command(
                        this.socket_path.clone(),
                        IpcCommand::SetRestoreDoubleToneUndo {
                            enabled: !current_restore,
                            persist: true,
                        },
                    );
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Show Mode Popup".into(),
                checked: self.show_mode_popup,
                enabled: true,
                activate: Box::new(|this: &mut Self| {
                    let next = !this.show_mode_popup;
                    if let Err(err) = save_show_mode_popup_pref(next, None) {
                        eprintln!("wayland-vinput tray: failed to save overlay preference: {err}");
                    } else {
                        this.show_mode_popup = next;
                    }
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Open Settings...".into(),
                enabled: true,
                activate: Box::new(|this: &mut Self| {
                    if let Err(err) = launch_gui(Some(&this.socket_path), true) {
                        eprintln!("wayland-vinput tray: {err}");
                    }
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Reload Config".into(),
                enabled: online,
                activate: Box::new(|this: &mut Self| {
                    if this.active_state().is_some() {
                        dispatch_ipc_command(this.socket_path.clone(), IpcCommand::ReloadConfig);
                    }
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Restart Daemon".into(),
                enabled: true,
                activate: Box::new(|_this: &mut Self| {
                    if let Err(err) = spawn_detached_command(
                        "systemctl",
                        &["--user", "restart", "wayland-vinput.service"],
                    ) {
                        eprintln!("wayland-vinput tray: failed to restart daemon: {err}");
                    }
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BadgePalette {
    pub fill_rgb: [f32; 3],
    pub rim_rgb: [f32; 3],
    pub glyph_rgb: [f32; 3],
    pub rim_width_px: f32,
    pub rim_strength: f32,
}

pub(crate) fn badge_palette(kind: BadgeKind) -> BadgePalette {
    match kind {
        BadgeKind::Vietnamese => BadgePalette {
            fill_rgb: [0.0, 113.0, 227.0],
            rim_rgb: [255.0, 255.0, 255.0],
            glyph_rgb: [255.0, 255.0, 255.0],
            rim_width_px: 1.6,
            rim_strength: 0.22,
        },
        BadgeKind::Chinese => BadgePalette {
            fill_rgb: [201.0, 52.0, 43.0],
            rim_rgb: [255.0, 255.0, 255.0],
            glyph_rgb: [255.0, 255.0, 255.0],
            rim_width_px: 1.6,
            rim_strength: 0.22,
        },
        BadgeKind::English => BadgePalette {
            fill_rgb: [72.0, 72.0, 74.0],
            rim_rgb: [255.0, 255.0, 255.0],
            glyph_rgb: [255.0, 255.0, 255.0],
            rim_width_px: 1.6,
            rim_strength: 0.16,
        },
        BadgeKind::Offline => BadgePalette {
            fill_rgb: [44.0, 44.0, 46.0],
            rim_rgb: [99.0, 99.0, 102.0],
            glyph_rgb: [174.0, 174.0, 178.0],
            rim_width_px: 2.2,
            rim_strength: 1.0,
        },
    }
}

pub(crate) fn sd_rounded_box(x: f32, y: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let qx = x.abs() - (half_w - radius);
    let qy = y.abs() - (half_h - radius);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 0.0 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (pax - bax * h).hypot(pay - bay * h)
}

pub(crate) fn glyph_distance(kind: BadgeKind, x: f32, y: f32) -> f32 {
    let (segments, half_width): (&[(f32, f32, f32, f32)], f32) = match kind {
        BadgeKind::Vietnamese => (
            &[
                (-0.40, -0.34, -0.15, 0.34),
                (0.10, -0.34, -0.15, 0.34),
                (0.40, -0.34, 0.40, 0.34),
            ],
            GLYPH_STROKE_WIDE,
        ),
        BadgeKind::Chinese => (
            &[
                (-0.50, -0.34, -0.14, -0.34),
                (-0.14, -0.34, -0.50, 0.34),
                (-0.50, 0.34, -0.14, 0.34),
                (0.14, -0.34, 0.14, 0.34),
                (0.14, 0.00, 0.50, 0.00),
                (0.50, -0.34, 0.50, 0.34),
            ],
            GLYPH_STROKE_NARROW,
        ),
        BadgeKind::English => (
            &[
                (-0.48, -0.34, -0.48, 0.34),
                (-0.48, -0.34, -0.14, -0.34),
                (-0.48, 0.00, -0.19, 0.00),
                (-0.48, 0.34, -0.14, 0.34),
                (0.12, -0.34, 0.12, 0.34),
                (0.12, -0.34, 0.48, 0.34),
                (0.48, -0.34, 0.48, 0.34),
            ],
            GLYPH_STROKE_NARROW,
        ),
        BadgeKind::Offline => (
            &[(-0.42, 0.00, -0.14, 0.00), (0.14, 0.00, 0.42, 0.00)],
            GLYPH_STROKE_WIDE,
        ),
    };

    let mut min_dist = f32::INFINITY;
    for &(ax, ay, bx, by) in segments {
        min_dist = min_dist.min(sd_segment(x, y, ax, ay, bx, by));
    }
    min_dist - half_width
}

pub(crate) fn lerp_rgb(base: [f32; 3], overlay: [f32; 3], alpha: f32) -> [f32; 3] {
    let t = alpha.clamp(0.0, 1.0);
    [
        base[0] + (overlay[0] - base[0]) * t,
        base[1] + (overlay[1] - base[1]) * t,
        base[2] + (overlay[2] - base[2]) * t,
    ]
}

pub(crate) fn to_u8_channel(v: f32) -> u8 {
    v.clamp(0.0, 255.0).round() as u8
}

pub fn render_badge_icon(kind: BadgeKind, size: i32) -> Icon {
    if size <= 0 {
        return Icon {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
    }

    let dim = size as usize;
    let mut data = vec![0u8; dim * dim * 4];
    let inv_size = 2.0 / (size as f32);
    let px_unit = inv_size;
    let palette = badge_palette(kind);

    for py in 0..dim {
        let y = (py as f32 + 0.5) * inv_size - 1.0;
        for px in 0..dim {
            let x = (px as f32 + 0.5) * inv_size - 1.0;
            let badge_sd =
                sd_rounded_box(x, y, BADGE_HALF_EXTENT, BADGE_HALF_EXTENT, BADGE_CORNER_RADIUS);
            let badge_alpha = (0.5 - badge_sd / px_unit).clamp(0.0, 1.0);
            if badge_alpha <= 0.0 {
                continue;
            }

            let mut rgb = palette.fill_rgb;
            let rim_band = match kind {
                BadgeKind::Offline => {
                    let inner_border_sd = badge_sd + palette.rim_width_px * px_unit;
                    (0.5 + inner_border_sd / px_unit).clamp(0.0, 1.0)
                }
                BadgeKind::Vietnamese | BadgeKind::Chinese | BadgeKind::English => {
                    let edge_factor = ((badge_sd + palette.rim_width_px * px_unit)
                        / (palette.rim_width_px * px_unit))
                        .clamp(0.0, 1.0);
                    let top_bias = 0.775 - 0.225 * y.clamp(-1.0, 1.0);
                    edge_factor * palette.rim_strength * top_bias
                }
            };
            if rim_band > 0.0 {
                rgb = lerp_rgb(rgb, palette.rim_rgb, rim_band);
            }

            let glyph_sd = glyph_distance(kind, x, y);
            let glyph_alpha = (0.5 - glyph_sd / px_unit).clamp(0.0, 1.0);
            if glyph_alpha > 0.0 {
                rgb = lerp_rgb(rgb, palette.glyph_rgb, glyph_alpha);
            }

            let offset = (py * dim + px) * 4;
            data[offset] = to_u8_channel(badge_alpha * 255.0);
            data[offset + 1] = to_u8_channel(rgb[0]);
            data[offset + 2] = to_u8_channel(rgb[1]);
            data[offset + 3] = to_u8_channel(rgb[2]);
        }
    }

    Icon {
        width: size,
        height: size,
        data,
    }
}

extern "C" fn handle_termination_signal(_sig: libc::c_int) {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
    let fd = WAKE_FD.load(Ordering::SeqCst);
    if fd >= 0 {
        let value: u64 = 1;
        let _ = unsafe { libc::write(fd, (&value as *const u64).cast(), size_of::<u64>()) };
    }
}

struct ShutdownSignal {
    wake_fd: OwnedFd,
    prev_int: libc::sigaction,
    prev_term: libc::sigaction,
}

impl ShutdownSignal {
    fn install() -> io::Result<Self> {
        let wake_fd = eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC)
            .map_err(|err| io::Error::from_raw_os_error(err.raw_os_error()))?;

        STOP_REQUESTED.store(false, Ordering::SeqCst);
        WAKE_FD.store(wake_fd.as_raw_fd(), Ordering::SeqCst);

        unsafe {
            let mut action: libc::sigaction = zeroed();
            action.sa_sigaction = handle_termination_signal as *const () as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);

            let mut prev_int: libc::sigaction = zeroed();
            if libc::sigaction(libc::SIGINT, &action, &mut prev_int) != 0 {
                let err = io::Error::last_os_error();
                WAKE_FD.store(-1, Ordering::SeqCst);
                return Err(err);
            }

            let mut prev_term: libc::sigaction = zeroed();
            if libc::sigaction(libc::SIGTERM, &action, &mut prev_term) != 0 {
                let err = io::Error::last_os_error();
                libc::sigaction(libc::SIGINT, &prev_int, std::ptr::null_mut());
                WAKE_FD.store(-1, Ordering::SeqCst);
                return Err(err);
            }

            Ok(Self {
                wake_fd,
                prev_int,
                prev_term,
            })
        }
    }

    fn as_fd(&self) -> BorrowedFd<'_> {
        self.wake_fd.as_fd()
    }

    fn is_stopped(&self) -> bool {
        STOP_REQUESTED.load(Ordering::SeqCst)
    }
}

impl Drop for ShutdownSignal {
    fn drop(&mut self) {
        unsafe {
            libc::sigaction(libc::SIGINT, &self.prev_int, std::ptr::null_mut());
            libc::sigaction(libc::SIGTERM, &self.prev_term, std::ptr::null_mut());
        }
        WAKE_FD.store(-1, Ordering::SeqCst);
    }
}

struct TrayPollResult {
    wake: bool,
    stream_ready: bool,
    popup_prefs_changed: bool,
    poll_err: bool,
}

fn compute_poll_timeout(deadline: Option<Instant>, now: Instant) -> Option<Timespec> {
    deadline.map(|target| {
        let remaining = target.saturating_duration_since(now);
        Timespec::try_from(remaining).unwrap_or(Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        })
    })
}

struct OverlayHost {
    enabled: bool,
    overlay: Option<UnifiedOverlay>,
    next_retry: Option<Instant>,
    socket_path: PathBuf,
}

impl OverlayHost {
    fn disabled() -> Self {
        Self {
            enabled: false,
            overlay: None,
            next_retry: None,
            socket_path: PathBuf::new(),
        }
    }

    fn connect(socket_path: PathBuf) -> Self {
        let mut host = Self {
            enabled: true,
            overlay: None,
            next_retry: None,
            socket_path,
        };
        host.try_connect(Instant::now(), true);
        host
    }

    fn try_connect(&mut self, now: Instant, log_error: bool) {
        if !self.enabled || self.overlay.is_some() {
            return;
        }
        if self.next_retry.is_some_and(|at| now < at) {
            return;
        }
        match UnifiedOverlay::connect() {
            Ok(Some(overlay)) => {
                self.overlay = Some(overlay);
                self.next_retry = None;
            }
            Ok(None) => {
                self.next_retry = Some(now + WAYLAND_RECONNECT_DELAY);
            }
            Err(err) => {
                if log_error {
                    eprintln!("wayland-vinput tray: Wayland overlay unavailable: {err}");
                }
                self.next_retry = Some(now + WAYLAND_RECONNECT_DELAY);
            }
        }
    }

    fn disable_for_retry(&mut self, reason: &str) {
        eprintln!("wayland-vinput tray: {reason}; will reconnect");
        self.overlay = None;
        self.next_retry = Some(Instant::now() + WAYLAND_RECONNECT_DELAY);
    }

    fn flush_actions(&mut self) {
        let Some(ov) = self.overlay.as_mut() else {
            return;
        };
        for action in ov.take_actions() {
            match action {
                OverlayAction::SelectCandidate(index) => {
                    dispatch_ipc_command(
                        self.socket_path.clone(),
                        IpcCommand::SelectCandidate { index },
                    );
                }
            }
        }
    }

    fn dispatch_before_ipc(&mut self) {
        let failed = match self.overlay.as_mut() {
            Some(ov) => !ov.dispatch(),
            None => false,
        };
        if failed {
            self.disable_for_retry("Wayland dispatch failed");
        } else {
            self.flush_actions();
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        if let Some(ov) = self.overlay.as_ref() {
            ov.next_deadline()
        } else if self.enabled {
            self.next_retry
        } else {
            None
        }
    }
}

fn poll_with_overlay(
    wake_fd: BorrowedFd<'_>,
    stream_fd: Option<BorrowedFd<'_>>,
    deadline: Option<Instant>,
    host: &mut OverlayHost,
) -> TrayPollResult {
    let now = Instant::now();
    host.try_connect(now, false);

    let mut wayland_guard = None;
    let mut prepare_failed = false;
    if let Some(ov) = host.overlay.as_mut() {
        ov.reconcile_timers(now);
        match ov.prepare_read() {
            Some(guard) => wayland_guard = Some(guard),
            None => prepare_failed = true,
        }
    }
    host.flush_actions();
    if prepare_failed {
        host.disable_for_retry("Wayland prepare_read failed");
    }

    let effective_deadline = match (deadline, host.next_deadline()) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let timeout = compute_poll_timeout(effective_deadline, Instant::now());

    let socket_flags = PollFlags::IN | PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
    let wl_dead_flags = PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;

    let (wake, stream_ready, wl_revents, theme_ready, poll_err) = {
        let mut fds = Vec::with_capacity(4);
        fds.push(PollFd::from_borrowed_fd(wake_fd, PollFlags::IN));
        let stream_idx = stream_fd.map(|fd| {
            let idx = fds.len();
            fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
            idx
        });
        let wl_idx = wayland_guard.as_ref().map(|guard| {
            let idx = fds.len();
            fds.push(PollFd::from_borrowed_fd(
                guard.connection_fd(),
                PollFlags::IN,
            ));
            idx
        });
        let theme_idx = host
            .overlay
            .as_ref()
            .and_then(UnifiedOverlay::theme_fd)
            .map(|fd| {
                let idx = fds.len();
                fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
                idx
            });

        match poll(&mut fds, timeout.as_ref()) {
            Ok(_) => {
                let wake = fds[0].revents().contains(PollFlags::IN);
                let stream_ready =
                    stream_idx.is_some_and(|i| fds[i].revents().intersects(socket_flags));
                let wl_revents = wl_idx.map_or(PollFlags::empty(), |i| fds[i].revents());
                let theme_ready =
                    theme_idx.is_some_and(|i| fds[i].revents().contains(PollFlags::IN));
                (wake, stream_ready, wl_revents, theme_ready, false)
            }
            Err(Errno::INTR) => (false, false, PollFlags::empty(), false, false),
            Err(_) => (false, false, PollFlags::empty(), false, true),
        }
    };

    if let Some(guard) = wayland_guard {
        let has_in = wl_revents.contains(PollFlags::IN);
        let has_dead = wl_revents.intersects(wl_dead_flags);
        if !has_in && has_dead {
            drop(guard);
            host.disable_for_retry("Wayland socket hangup");
        } else {
            let read_ok = match host.overlay.as_mut() {
                Some(ov) => ov.finish_read(guard, has_in),
                None => {
                    drop(guard);
                    true
                }
            };
            host.flush_actions();
            if !read_ok {
                host.disable_for_retry("Wayland read failed");
            } else if has_dead {
                host.disable_for_retry("Wayland socket hangup");
            }
        }
    }

    let mut popup_prefs_changed = false;
    if let Some(ov) = host.overlay.as_mut() {
        if theme_ready {
            popup_prefs_changed = ov.handle_theme_events();
        }
        ov.reconcile_timers(Instant::now());
    }
    host.flush_actions();

    TrayPollResult {
        wake,
        stream_ready,
        popup_prefs_changed,
        poll_err,
    }
}

fn wait_for_reconnect_or_wake(
    wake_fd: BorrowedFd<'_>,
    delay: Duration,
    should_stop: &dyn Fn() -> bool,
    host: &mut OverlayHost,
    on_prefs_changed: &mut impl FnMut(&mut OverlayHost),
) {
    let deadline = Instant::now() + delay;
    while !should_stop() && Instant::now() < deadline {
        let outcome = poll_with_overlay(wake_fd, None, Some(deadline), host);
        if outcome.popup_prefs_changed {
            on_prefs_changed(host);
        }
        if outcome.wake || outcome.poll_err {
            break;
        }
    }
}

fn stream_ipc_events(
    stream: &mut UnixStream,
    wake_fd: BorrowedFd<'_>,
    should_stop: &dyn Fn() -> bool,
    was_online: &mut bool,
    host: &mut OverlayHost,
    on_update: &mut impl FnMut(Option<IpcStateEvent>, &mut OverlayHost),
    on_prefs_changed: &mut impl FnMut(&mut OverlayHost),
) {
    let mut read_buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 2048];

    loop {
        if should_stop() {
            return;
        }

        loop {
            match stream.read(&mut chunk) {
                Ok(0) => return,
                Ok(n) => {
                    read_buf.extend_from_slice(&chunk[..n]);
                    let mut consumed = 0usize;
                    while let Some(rel_pos) =
                        read_buf[consumed..].iter().position(|&b| b == b'\n')
                    {
                        let line_end = consumed + rel_pos;
                        let raw_line = &read_buf[consumed..line_end];
                        if let Ok(text) = std::str::from_utf8(raw_line) {
                            let trimmed = text.trim();
                            if !trimmed.is_empty() {
                                match serde_json::from_str::<IpcStateEvent>(trimmed) {
                                    Ok(event) => {
                                        *was_online = true;
                                        host.dispatch_before_ipc();
                                        on_update(Some(event), host);
                                        host.flush_actions();
                                    }
                                    Err(err) => {
                                        eprintln!(
                                            "wayland-vinput tray: ignoring malformed IPC event: {err}"
                                        );
                                    }
                                }
                            }
                        }
                        consumed = line_end + 1;
                    }
                    if consumed > 0 {
                        read_buf.drain(..consumed);
                    }
                    if read_buf.len() > MAX_IPC_LINE_BYTES {
                        return;
                    }
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return,
            }
        }

        if should_stop() {
            return;
        }

        loop {
            let outcome = poll_with_overlay(wake_fd, Some(stream.as_fd()), None, host);
            if outcome.popup_prefs_changed {
                on_prefs_changed(host);
            }
            if outcome.wake || should_stop() || outcome.poll_err {
                return;
            }
            if outcome.stream_ready {
                break;
            }
        }
    }
}

fn watch_ipc_with_overlay(
    socket_path: &Path,
    wake_fd: BorrowedFd<'_>,
    reconnect_delay: Duration,
    should_stop: &dyn Fn() -> bool,
    host: &mut OverlayHost,
    mut on_update: impl FnMut(Option<IpcStateEvent>, &mut OverlayHost),
    mut on_prefs_changed: impl FnMut(&mut OverlayHost),
) {
    let mut was_online = false;
    while !should_stop() {
        match UnixStream::connect(socket_path) {
            Ok(mut stream) => {
                if let Err(err) = stream.set_nonblocking(true) {
                    eprintln!("wayland-vinput tray: failed to set IPC socket non-blocking: {err}");
                } else {
                    stream_ipc_events(
                        &mut stream,
                        wake_fd,
                        should_stop,
                        &mut was_online,
                        host,
                        &mut on_update,
                        &mut on_prefs_changed,
                    );
                }
                if was_online && !should_stop() {
                    was_online = false;
                    on_update(None, host);
                }
            }
            Err(_) => {
                if was_online && !should_stop() {
                    was_online = false;
                    on_update(None, host);
                }
            }
        }

        if should_stop() {
            break;
        }
        wait_for_reconnect_or_wake(
            wake_fd,
            reconnect_delay,
            should_stop,
            host,
            &mut on_prefs_changed,
        );
    }
}

pub fn watch_ipc_until_stopped(
    socket_path: &Path,
    wake_fd: BorrowedFd<'_>,
    reconnect_delay: Duration,
    should_stop: &dyn Fn() -> bool,
    mut on_update: impl FnMut(Option<IpcStateEvent>),
) {
    let mut host = OverlayHost::disabled();
    watch_ipc_with_overlay(
        socket_path,
        wake_fd,
        reconnect_delay,
        should_stop,
        &mut host,
        |event, _| on_update(event),
        |_| {},
    );
}

pub fn run_tray(socket_path: Option<&Path>) -> io::Result<()> {
    ignore_sigpipe();

    let resolved_socket = socket_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_socket_path);
    let signal = ShutdownSignal::install()?;

    let handle = TrayState::new(resolved_socket.clone())
        .assume_sni_available(true)
        .spawn()
        .map_err(|err| io::Error::other(format!("failed to start StatusNotifierItem tray: {err}")))?;

    let mut host = OverlayHost::connect(resolved_socket.clone());
    let mut prev_raw: Option<IpcStateEvent> = None;
    let mut last_state: Option<IpcStateEvent> = None;
    let last_popup_pref = std::cell::Cell::new(
        host.overlay
            .as_ref()
            .map(|ov| ov.overlay_popup_prefs().0)
            .unwrap_or_else(|| load_overlay_prefs(None).show_mode_popup),
    );
    let should_stop = || signal.is_stopped() || handle.is_closed();

    watch_ipc_with_overlay(
        &resolved_socket,
        signal.as_fd(),
        RECONNECT_DELAY,
        &should_stop,
        &mut host,
        |next_raw, host| {
            if let Some(ov) = host.overlay.as_mut() {
                match next_raw.as_ref() {
                    Some(event) => {
                        if is_lockscreen_or_unfocused_transition(prev_raw.as_ref(), event) {
                            ov.hide_all();
                        } else if let Some(candidate) = event.candidate.as_ref() {
                            ov.show_candidates(candidate);
                        } else {
                            ov.hide_candidates();
                            let (show_popup, show_on_focus) = ov.overlay_popup_prefs();
                            if let Some((badge, duration)) = should_show_mode_popup_with_options(
                                prev_raw.as_ref(),
                                event,
                                show_popup,
                                show_on_focus,
                            ) {
                                ov.show_mode_pill_for(badge, duration, Instant::now());
                            } else if prev_raw
                                .as_ref()
                                .is_some_and(|prev| prev.window_id != event.window_id)
                            {
                                ov.hide_mode_pill();
                            }
                        }
                    }
                    None => ov.hide_all(),
                }
            }
            prev_raw = next_raw.clone();

            let popup_pref = host
                .overlay
                .as_ref()
                .map(|ov| ov.overlay_popup_prefs().0)
                .unwrap_or_else(|| load_overlay_prefs(None).show_mode_popup);
            let mut next_state = next_raw;
            if let Some(ev) = next_state.as_mut() {
                ev.candidate = None;
            }
            if next_state == last_state && popup_pref == last_popup_pref.get() {
                return;
            }
            last_state = next_state.clone();
            last_popup_pref.set(popup_pref);
            handle.update(|tray| {
                tray.show_mode_popup = popup_pref;
                match next_state {
                    Some(event) => tray.apply_state(event),
                    None => tray.mark_offline(),
                }
            });
        },
        |host| {
            let popup_pref = host
                .overlay
                .as_ref()
                .map(|ov| ov.overlay_popup_prefs().0)
                .unwrap_or_else(|| load_overlay_prefs(None).show_mode_popup);
            if popup_pref != last_popup_pref.get() {
                last_popup_pref.set(popup_pref);
                handle.update(|tray| tray.show_mode_popup = popup_pref);
            }
        },
    );

    handle.shutdown().wait();
    Ok(())
}
