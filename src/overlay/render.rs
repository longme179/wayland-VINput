use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Deserialize;

static PREFS_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

use crate::engines::{CandidateState, ENGINE_ZH_PINYIN, EngineRegistry};
use crate::ipc::IpcStateEvent;
use crate::overlay::pangocairo::{CairoSurface, EllipsizeMode, PangoRect, Rect, Rgba, TextDraw};
use crate::tray::{
    BadgeKind, badge_kind_for_state, badge_palette, glyph_distance, lerp_rgb, sd_rounded_box,
    to_u8_channel,
};

pub const MODE_POPUP_DURATION: Duration = Duration::from_millis(1100);
pub const FOCUS_MODE_POPUP_DURATION: Duration = Duration::from_millis(700);
pub const PILL_LOGICAL_WIDTH: i32 = 50;
pub const PILL_LOGICAL_HEIGHT: i32 = 30;
pub const PILL_BUFFER_SCALE: i32 = 2;
pub const PILL_BUFFER_WIDTH: i32 = PILL_LOGICAL_WIDTH * PILL_BUFFER_SCALE;
pub const PILL_BUFFER_HEIGHT: i32 = PILL_LOGICAL_HEIGHT * PILL_BUFFER_SCALE;
pub const MAX_CANDIDATE_CARD_WIDTH: i32 = 780;

const PILL_INNER_LOGICAL_WIDTH: f32 = 46.0;
const PILL_INNER_LOGICAL_HEIGHT: f32 = 26.0;
const PILL_CORNER_RADIUS_LOGICAL: f32 = 8.0;
const PILL_OUTER_BORDER_ALPHA: f32 = 0.22;

const MAX_CARET_RECT_HEIGHT: i32 = 160;
const SCREEN_EDGE_PAD: i32 = 12;
const CURSOR_OFFSET_X: i32 = 12;
const CURSOR_OFFSET_BELOW_Y: i32 = 22;
const CURSOR_OFFSET_ABOVE_Y: i32 = 14;

const MAX_VISIBLE_CANDIDATES: usize = 9;
const MAX_PREEDIT_CHARS: usize = 36;
const CARD_CORNER_RADIUS: f64 = 12.0;
const PILL_ITEM_RADIUS: f64 = 6.0;
const CARD_PAD_X: f64 = 12.0;
const CARD_PAD_Y: f64 = 10.0;
const BADGE_PAD_X: f64 = 6.0;
const BADGE_PAD_Y: f64 = 2.0;
const HEADER_GAP: f64 = 8.0;
const HEADER_MIN_SPACER: f64 = 16.0;
const SECTION_GAP: f64 = 6.0;
const CAND_STRIP_GAP: i32 = 4;
const CAND_PAD_X: f64 = 9.0;
const CAND_PAD_Y: f64 = 4.0;
const CAND_INNER_GAP: f64 = 4.0;
const MAX_SINGLE_CAND_TEXT_WIDTH: f64 = 220.0;
const EMPTY_CANDIDATES_HINT: &str = "Enter / Space to commit raw";

const FONT_BADGE: &str = "JetBrainsMono Nerd Font, Adwaita Mono, monospace Bold 11px";
const FONT_PREEDIT: &str = "JetBrainsMono Nerd Font, Adwaita Mono, monospace Semi-Bold 13px";
const FONT_PAGE: &str = "Inter, sans-serif Semi-Bold 11px";
const FONT_CAND_INDEX: &str = "JetBrainsMono Nerd Font, Adwaita Mono, monospace Bold 11px";
const FONT_CAND_TEXT: &str = "Inter, Noto Sans CJK SC, sans-serif 15px";
const FONT_CAND_TEXT_SELECTED: &str = "Inter, Noto Sans CJK SC, sans-serif Semi-Bold 15px";
const FONT_EMPTY_HINT: &str = "Inter, sans-serif 12px";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayTheme {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub index: usize,
}

impl HitRect {
    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x as f64
            && py >= self.y as f64
            && px < (self.x + self.width) as f64
            && py < (self.y + self.height) as f64
    }
}

#[derive(Debug, Clone)]
pub struct RenderedCandidateCard {
    pub width: i32,
    pub height: i32,
    pub scale: i32,
    pub pixels: Vec<u8>,
    pub hit_rects: Vec<HitRect>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayPrefs {
    pub theme: OverlayTheme,
    pub show_mode_popup: bool,
    pub show_mode_popup_on_focus_change: bool,
}

#[derive(Deserialize)]
struct GuiPrefsFile {
    theme: Option<String>,
    #[serde(default = "default_true")]
    show_mode_popup: bool,
    #[serde(default)]
    show_mode_popup_on_focus_change: bool,
}

pub fn default_config_dir() -> Option<PathBuf> {
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("wayland-vinput"));
    }
    let home = env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(".config/wayland-vinput"))
}

fn parse_gtk_settings_theme(path: &Path) -> Option<OverlayTheme> {
    let raw = fs::read_to_string(path).ok()?;
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() == "gtk-application-prefer-dark-theme" {
            let v = value.trim().to_ascii_lowercase();
            return match v.as_str() {
                "1" | "true" => Some(OverlayTheme::Dark),
                "0" | "false" => Some(OverlayTheme::Light),
                _ => None,
            };
        }
    }
    None
}

fn detect_system_theme() -> OverlayTheme {
    if let Ok(output) = ProcessCommand::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        && output.status.success()
        && let Ok(text) = std::str::from_utf8(&output.stdout)
    {
        let lowered = text.trim().to_ascii_lowercase();
        if lowered.contains("prefer-light") {
            return OverlayTheme::Light;
        }
        if lowered.contains("prefer-dark") {
            return OverlayTheme::Dark;
        }
    }

    let config_root = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        });

    if let Some(root) = config_root {
        for sub in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
            if let Some(theme) = parse_gtk_settings_theme(&root.join(sub)) {
                return theme;
            }
        }
    }

    OverlayTheme::Dark
}

pub fn load_overlay_prefs(config_dir: Option<&Path>) -> OverlayPrefs {
    let resolved_dir = config_dir.map(Path::to_path_buf).or_else(default_config_dir);
    if let Some(dir) = resolved_dir
        && let Ok(raw) = fs::read_to_string(dir.join("gui.json"))
        && let Ok(parsed) = serde_json::from_str::<GuiPrefsFile>(&raw)
    {
        let theme = match parsed
            .theme
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("light") => OverlayTheme::Light,
            Some("dark") => OverlayTheme::Dark,
            _ => detect_system_theme(),
        };
        return OverlayPrefs {
            theme,
            show_mode_popup: parsed.show_mode_popup,
            show_mode_popup_on_focus_change: parsed.show_mode_popup_on_focus_change,
        };
    }
    OverlayPrefs {
        theme: detect_system_theme(),
        show_mode_popup: true,
        show_mode_popup_on_focus_change: false,
    }
}

pub fn load_overlay_theme(config_dir: Option<&Path>) -> OverlayTheme {
    load_overlay_prefs(config_dir).theme
}

pub fn save_show_mode_popup_pref(enabled: bool, config_dir: Option<&Path>) -> io::Result<()> {
    let dir = config_dir
        .map(Path::to_path_buf)
        .or_else(default_config_dir)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing config directory"))?;
    fs::create_dir_all(&dir)?;
    let target = dir.join("gui.json");
    let mut obj = fs::read_to_string(&target)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw).ok())
        .unwrap_or_default();
    obj.entry("theme".to_string())
        .or_insert_with(|| serde_json::Value::String("system".to_string()));
    obj.insert("show_mode_popup".to_string(), serde_json::Value::Bool(enabled));
    obj.entry("show_mode_popup_on_focus_change".to_string())
        .or_insert(serde_json::Value::Bool(false));

    let mut text = serde_json::to_string_pretty(&serde_json::Value::Object(obj))
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    text.push('\n');

    let seq = PREFS_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!(".gui.json.{}.{}.tmp", std::process::id(), seq));
    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, &target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

pub fn is_valid_caret_rect(_x: i32, _y: i32, width: i32, height: i32) -> bool {
    width >= 0 && (width > 0 || height > 0) && (0..=MAX_CARET_RECT_HEIGHT).contains(&height)
}

pub fn compute_near_cursor_margins(
    cursor_x: f64,
    cursor_y: f64,
    out_w: i32,
    out_h: i32,
    popup_w: i32,
    popup_h: i32,
) -> (i32, i32) {
    let cx = cursor_x.round() as i32;
    let cy = cursor_y.round() as i32;
    let raw_left = cx + CURSOR_OFFSET_X;
    let below_top = cy + CURSOR_OFFSET_BELOW_Y;
    let raw_top = if below_top + popup_h + SCREEN_EDGE_PAD > out_h {
        cy - popup_h - CURSOR_OFFSET_ABOVE_Y
    } else {
        below_top
    };
    let max_left = (out_w - popup_w - SCREEN_EDGE_PAD).max(SCREEN_EDGE_PAD);
    let max_top = (out_h - popup_h - SCREEN_EDGE_PAD).max(SCREEN_EDGE_PAD);
    let left = raw_left.clamp(SCREEN_EDGE_PAD, max_left);
    let top = raw_top.clamp(SCREEN_EDGE_PAD, max_top);
    (left, top)
}

pub fn is_lockscreen_or_unfocused_transition(
    prev: Option<&IpcStateEvent>,
    next: &IpcStateEvent,
) -> bool {
    next.overview_open
        || (next.window_id.is_none()
            && next.app_id.is_empty()
            && prev.is_some_and(|p| p.window_id.is_some()))
}

pub fn should_show_mode_popup_with_options(
    prev: Option<&IpcStateEvent>,
    next: &IpcStateEvent,
    show_mode_popup: bool,
    show_on_focus_change: bool,
) -> Option<(BadgeKind, Duration)> {
    if !show_mode_popup || next.candidate.is_some() || next.overview_open {
        return None;
    }
    let prev = prev?;
    if prev.overview_open {
        return None;
    }
    let prev_badge = badge_kind_for_state(prev);
    let next_badge = badge_kind_for_state(next);
    if prev_badge == next_badge {
        return None;
    }
    if prev.window_id == next.window_id {
        return Some((next_badge, MODE_POPUP_DURATION));
    }
    if show_on_focus_change && next.window_id.is_some() && !next.app_id.is_empty() {
        return Some((next_badge, FOCUS_MODE_POPUP_DURATION));
    }
    None
}

pub fn should_show_mode_popup(
    prev: Option<&IpcStateEvent>,
    next: &IpcStateEvent,
) -> Option<BadgeKind> {
    should_show_mode_popup_with_options(prev, next, true, false).map(|(badge, _)| badge)
}

pub fn render_pill_argb8888(kind: BadgeKind, width: i32, height: i32) -> Vec<u8> {
    if width <= 0 || height <= 0 {
        return Vec::new();
    }

    let w_usize = width as usize;
    let h_usize = height as usize;
    let mut data = vec![0u8; w_usize * h_usize * 4];
    let w = width as f32;
    let h = height as f32;
    let inset_x = (w * ((PILL_LOGICAL_WIDTH as f32 - PILL_INNER_LOGICAL_WIDTH) * 0.5
        / PILL_LOGICAL_WIDTH as f32))
        .max(2.0)
        .min(w * 0.25);
    let inset_y = (h * ((PILL_LOGICAL_HEIGHT as f32 - PILL_INNER_LOGICAL_HEIGHT) * 0.5
        / PILL_LOGICAL_HEIGHT as f32))
        .max(2.0)
        .min(h * 0.25);
    let half_w = (w * 0.5 - inset_x).max(0.5);
    let half_h = (h * 0.5 - inset_y).max(0.5);
    let inner_w = half_w * 2.0;
    let inner_h = half_h * 2.0;
    let px_scale = (inner_h / PILL_INNER_LOGICAL_HEIGHT).max(1.0);
    let corner_radius = (PILL_CORNER_RADIUS_LOGICAL * px_scale)
        .min(half_w)
        .min(half_h);
    let outer_border_px = (0.75 * px_scale).max(1.0);
    let inner_rim_px = (1.0 * px_scale).max(1.0);
    let rim_total_px = outer_border_px + inner_rim_px;
    let glyph_scale = (inner_h * 0.62).min(inner_w * 0.42);
    let palette = badge_palette(kind);

    for py in 0..h_usize {
        let cy = (py as f32 + 0.5) - h * 0.5;
        for px in 0..w_usize {
            let cx = (px as f32 + 0.5) - w * 0.5;
            let pill_sd = sd_rounded_box(cx, cy, half_w, half_h, corner_radius);
            let pill_alpha = (0.5 - pill_sd).clamp(0.0, 1.0);
            if pill_alpha <= 0.0 {
                continue;
            }

            let mut rgb = palette.fill_rgb;
            let outer_factor = ((pill_sd + outer_border_px) / outer_border_px).clamp(0.0, 1.0);
            let inner_factor =
                ((pill_sd + rim_total_px) / inner_rim_px).clamp(0.0, 1.0) * (1.0 - outer_factor);
            let y_norm = (cy / half_h).clamp(-1.0, 1.0);
            let top_bias = 0.775 - 0.225 * y_norm;
            let rim_band = inner_factor * palette.rim_strength * top_bias;
            if rim_band > 0.0 {
                rgb = lerp_rgb(rgb, palette.rim_rgb, rim_band);
            }
            if outer_factor > 0.0 {
                rgb = lerp_rgb(rgb, [0.0, 0.0, 0.0], outer_factor * PILL_OUTER_BORDER_ALPHA);
            }

            let gx = cx / glyph_scale;
            let gy = cy / glyph_scale;
            let glyph_sd_px = glyph_distance(kind, gx, gy) * glyph_scale;
            let glyph_alpha = (0.5 - glyph_sd_px).clamp(0.0, 1.0);
            if glyph_alpha > 0.0 {
                rgb = lerp_rgb(rgb, palette.glyph_rgb, glyph_alpha);
            }

            let a = to_u8_channel(pill_alpha * 255.0);
            let r = to_u8_channel(rgb[0] * pill_alpha).min(a);
            let g = to_u8_channel(rgb[1] * pill_alpha).min(a);
            let b = to_u8_channel(rgb[2] * pill_alpha).min(a);
            let pixel = ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);

            let offset = (py * w_usize + px) * 4;
            data[offset..offset + 4].copy_from_slice(&pixel.to_ne_bytes());
        }
    }

    data
}

#[derive(Clone, Copy)]
struct CardPalette {
    card_bg: Rgba,
    card_border: Rgba,
    ink_primary: Rgba,
    ink_secondary: Rgba,
    hover_bg: Rgba,
    selected_bg: Rgba,
    selected_ink: Rgba,
    selected_index_ink: Rgba,
    badge_bg: Rgba,
    badge_border: Rgba,
    badge_ink: Rgba,
}

fn card_palette(theme: OverlayTheme, is_zh: bool) -> CardPalette {
    match theme {
        OverlayTheme::Light => CardPalette {
            card_bg: Rgba::from_rgb(255, 255, 255),
            card_border: Rgba::from_rgba(0, 0, 0, 0.16),
            ink_primary: Rgba::from_rgb(29, 29, 31),
            ink_secondary: Rgba::from_rgb(110, 110, 115),
            hover_bg: Rgba::from_rgb(240, 240, 243),
            selected_bg: Rgba::from_rgb(0, 113, 227),
            selected_ink: Rgba::from_rgb(255, 255, 255),
            selected_index_ink: Rgba::from_rgba(255, 255, 255, 0.92),
            badge_bg: if is_zh {
                Rgba::from_rgba(201, 52, 43, 0.12)
            } else {
                Rgba::from_rgba(0, 113, 227, 0.12)
            },
            badge_border: if is_zh {
                Rgba::from_rgba(201, 52, 43, 0.24)
            } else {
                Rgba::from_rgba(0, 113, 227, 0.22)
            },
            badge_ink: if is_zh {
                Rgba::from_rgb(181, 42, 34)
            } else {
                Rgba::from_rgb(0, 102, 204)
            },
        },
        OverlayTheme::Dark => CardPalette {
            card_bg: Rgba::from_rgb(39, 39, 41),
            card_border: Rgba::from_rgba(255, 255, 255, 0.16),
            ink_primary: Rgba::from_rgb(245, 245, 247),
            ink_secondary: Rgba::from_rgb(152, 152, 157),
            hover_bg: Rgba::from_rgb(50, 50, 54),
            selected_bg: Rgba::from_rgb(0, 113, 227),
            selected_ink: Rgba::from_rgb(255, 255, 255),
            selected_index_ink: Rgba::from_rgba(255, 255, 255, 0.92),
            badge_bg: if is_zh {
                Rgba::from_rgba(255, 105, 97, 0.14)
            } else {
                Rgba::from_rgba(41, 151, 255, 0.16)
            },
            badge_border: if is_zh {
                Rgba::from_rgba(255, 105, 97, 0.28)
            } else {
                Rgba::from_rgba(41, 151, 255, 0.28)
            },
            badge_ink: if is_zh {
                Rgba::from_rgb(255, 125, 117)
            } else {
                Rgba::from_rgb(64, 163, 255)
            },
        },
    }
}

fn clamp_preedit_chars(preedit: &str) -> String {
    let count = preedit.chars().count();
    if count <= MAX_PREEDIT_CHARS {
        return preedit.to_string();
    }
    let skip = count.saturating_sub(MAX_PREEDIT_CHARS - 1);
    let tail: String = preedit.chars().skip(skip).collect();
    format!("…{tail}")
}

fn centered_text_y(top: f64, height: f64, ink: PangoRect, logical_h: f64) -> f64 {
    if ink.height > 0 {
        top + (height - ink.height as f64) * 0.5 - ink.y as f64
    } else {
        top + (height - logical_h) * 0.5
    }
}

struct MeasuredItem<'a> {
    index: usize,
    index_str: String,
    text: &'a str,
    selected: bool,
    idx_w: f64,
    idx_h: f64,
    idx_ink: PangoRect,
    text_h: f64,
    text_ink: PangoRect,
    text_max_w: f64,
    pill_w: i32,
}

pub fn render_candidate_card(
    candidate: &CandidateState,
    theme: OverlayTheme,
    scale: i32,
) -> Option<RenderedCandidateCard> {
    render_candidate_card_with_hover(candidate, theme, scale, None)
}

pub fn render_candidate_card_with_hover(
    candidate: &CandidateState,
    theme: OverlayTheme,
    scale: i32,
    hovered: Option<usize>,
) -> Option<RenderedCandidateCard> {
    if candidate.preedit.is_empty() && candidate.candidates.is_empty() {
        return None;
    }

    let scale = scale.max(1);
    let margin = if scale >= 2 { 1 } else { 2 };
    let max_inner_w = (MAX_CANDIDATE_CARD_WIDTH - 2 * margin) as f64;
    let max_content_w = (max_inner_w - 2.0 * CARD_PAD_X).max(64.0);

    let mut measure = CairoSurface::new_argb32(1, 1, scale)?;

    let badge_text = EngineRegistry::descriptor_for(&candidate.engine_id)
        .map(|d| d.short_badge)
        .unwrap_or("IM");
    let is_zh = candidate.engine_id == ENGINE_ZH_PINYIN;
    let palette = card_palette(theme, is_zh);

    let (badge_tw, badge_th) =
        measure.measure_text(badge_text, FONT_BADGE, None, EllipsizeMode::None);
    let badge_w = (badge_tw + 2.0 * BADGE_PAD_X).ceil();
    let badge_h = (badge_th + 2.0 * BADGE_PAD_Y).ceil().max(18.0);

    let page_text = if candidate.total_pages > 0 {
        let clamped_page = candidate.page.min(candidate.total_pages - 1);
        format!("{} / {}", clamped_page + 1, candidate.total_pages)
    } else {
        String::new()
    };
    let (page_tw, page_th) = if page_text.is_empty() {
        (0.0, 0.0)
    } else {
        measure.measure_text(&page_text, FONT_PAGE, None, EllipsizeMode::None)
    };

    let reserved_right = if page_tw > 0.0 {
        HEADER_MIN_SPACER + page_tw
    } else {
        0.0
    };
    let max_preedit_w = (max_content_w - badge_w - HEADER_GAP - reserved_right).max(48.0);
    let preedit_display = clamp_preedit_chars(&candidate.preedit);
    let (preedit_tw, preedit_th) = if preedit_display.is_empty() {
        (0.0, 0.0)
    } else {
        measure.measure_text(
            &preedit_display,
            FONT_PREEDIT,
            Some(max_preedit_w),
            EllipsizeMode::Start,
        )
    };
    let header_min_w = badge_w + HEADER_GAP + preedit_tw.min(max_preedit_w) + reserved_right;
    let header_h = badge_h.max(preedit_th).max(page_th).ceil();

    let visible_candidates: Vec<(usize, &str)> = candidate
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.is_empty())
        .take(MAX_VISIBLE_CANDIDATES)
        .map(|(idx, s)| (idx, s.as_str()))
        .collect();

    let selected_idx = if visible_candidates.is_empty() {
        None
    } else if visible_candidates
        .iter()
        .any(|(real_idx, _)| *real_idx == candidate.selected)
    {
        Some(candidate.selected)
    } else {
        visible_candidates
            .iter()
            .min_by_key(|(real_idx, _)| real_idx.abs_diff(candidate.selected))
            .map(|(real_idx, _)| *real_idx)
    };

    let mut measured_items: Vec<MeasuredItem<'_>> = Vec::with_capacity(visible_candidates.len());
    let mut strip_w_int: i32 = 0;
    let mut strip_h: f64 = 0.0;
    let mut empty_hint_h: f64 = 0.0;

    if !visible_candidates.is_empty() {
        for (slot, (real_idx, text)) in visible_candidates.into_iter().enumerate() {
            let selected = selected_idx == Some(real_idx);
            let index_str = (real_idx + 1).to_string();
            let text_font = if selected {
                FONT_CAND_TEXT_SELECTED
            } else {
                FONT_CAND_TEXT
            };
            let (idx_ink, idx_log) = measure.measure_text_extents(
                &index_str,
                FONT_CAND_INDEX,
                None,
                EllipsizeMode::None,
            );
            let (text_ink, text_log) = measure.measure_text_extents(
                text,
                text_font,
                Some(MAX_SINGLE_CAND_TEXT_WIDTH),
                EllipsizeMode::End,
            );
            let idx_w = idx_log.width.max(0) as f64;
            let idx_h = idx_log.height.max(0) as f64;
            let text_w = text_log.width.max(0) as f64;
            let text_h = text_log.height.max(0) as f64;
            let mut pill_w =
                (CAND_PAD_X * 2.0 + idx_w + CAND_INNER_GAP + text_w.min(MAX_SINGLE_CAND_TEXT_WIDTH))
                    .ceil() as i32;
            let mut text_max_w = MAX_SINGLE_CAND_TEXT_WIDTH;
            let gap = if slot == 0 { 0 } else { CAND_STRIP_GAP };

            if strip_w_int + gap + pill_w > max_content_w as i32 {
                if slot == 0 {
                    pill_w = max_content_w as i32;
                    text_max_w =
                        (pill_w as f64 - CAND_PAD_X * 2.0 - idx_w - CAND_INNER_GAP).max(16.0);
                } else {
                    break;
                }
            }

            let pill_h = (CAND_PAD_Y * 2.0 + idx_h.max(text_h)).ceil().max(28.0);
            strip_h = strip_h.max(pill_h);
            strip_w_int += gap + pill_w;

            measured_items.push(MeasuredItem {
                index: real_idx,
                index_str,
                text,
                selected,
                idx_w,
                idx_h,
                idx_ink,
                text_h,
                text_ink,
                text_max_w,
                pill_w,
            });
        }
    } else {
        let (hint_w, hint_h) = measure.measure_text(
            EMPTY_CANDIDATES_HINT,
            FONT_EMPTY_HINT,
            Some(max_content_w),
            EllipsizeMode::End,
        );
        strip_w_int = hint_w.min(max_content_w).ceil() as i32;
        empty_hint_h = hint_h;
        strip_h = hint_h.ceil().max(14.0);
    }

    drop(measure);

    let content_w = header_min_w.max(strip_w_int as f64).min(max_content_w);
    let inner_w = (content_w + 2.0 * CARD_PAD_X).ceil();
    let inner_h = (CARD_PAD_Y * 2.0 + header_h + SECTION_GAP + strip_h).ceil();
    let total_w = (inner_w as i32 + 2 * margin).min(MAX_CANDIDATE_CARD_WIDTH);
    let total_h = inner_h as i32 + 2 * margin;
    let card_w = (total_w - 2 * margin) as f64;
    let card_h = (total_h - 2 * margin) as f64;
    let card_x = margin as f64;
    let card_y = margin as f64;

    let mut surface = CairoSurface::new_argb32(total_w, total_h, scale)?;

    surface.fill_rounded_rect(
        Rect {
            x: card_x,
            y: card_y,
            w: card_w,
            h: card_h,
        },
        CARD_CORNER_RADIUS,
        palette.card_bg,
    );
    surface.stroke_rounded_rect(
        Rect {
            x: card_x + 0.5,
            y: card_y + 0.5,
            w: card_w - 1.0,
            h: card_h - 1.0,
        },
        CARD_CORNER_RADIUS - 0.5,
        1.0,
        palette.card_border,
    );

    let header_y = card_y + CARD_PAD_Y;
    let badge_x = card_x + CARD_PAD_X;
    let badge_y = header_y + (header_h - badge_h) * 0.5;
    surface.fill_rounded_rect(
        Rect {
            x: badge_x,
            y: badge_y,
            w: badge_w,
            h: badge_h,
        },
        PILL_ITEM_RADIUS,
        palette.badge_bg,
    );
    surface.stroke_rounded_rect(
        Rect {
            x: badge_x + 0.5,
            y: badge_y + 0.5,
            w: badge_w - 1.0,
            h: badge_h - 1.0,
        },
        PILL_ITEM_RADIUS - 0.5,
        1.0,
        palette.badge_border,
    );
    surface.draw_text_ellipsized(TextDraw {
        text: badge_text,
        font: FONT_BADGE,
        x: badge_x + (badge_w - badge_tw) * 0.5,
        y: badge_y + (badge_h - badge_th) * 0.5,
        max_width: None,
        ellipsize: EllipsizeMode::None,
        color: palette.badge_ink,
    });

    if !preedit_display.is_empty() {
        surface.draw_text_ellipsized(TextDraw {
            text: &preedit_display,
            font: FONT_PREEDIT,
            x: badge_x + badge_w + HEADER_GAP,
            y: header_y + (header_h - preedit_th) * 0.5,
            max_width: Some(max_preedit_w),
            ellipsize: EllipsizeMode::Start,
            color: palette.ink_primary,
        });
    }

    if !page_text.is_empty() {
        surface.draw_text_ellipsized(TextDraw {
            text: &page_text,
            font: FONT_PAGE,
            x: card_x + card_w - CARD_PAD_X - page_tw,
            y: header_y + (header_h - page_th) * 0.5,
            max_width: None,
            ellipsize: EllipsizeMode::None,
            color: palette.ink_secondary,
        });
    }

    let strip_y = header_y + header_h + SECTION_GAP;
    let strip_y_int = strip_y.round() as i32;
    let strip_h_int = strip_h.ceil() as i32;
    let mut hit_rects = Vec::with_capacity(measured_items.len());

    if measured_items.is_empty() {
        surface.draw_text_ellipsized(TextDraw {
            text: EMPTY_CANDIDATES_HINT,
            font: FONT_EMPTY_HINT,
            x: card_x + CARD_PAD_X,
            y: strip_y + (strip_h - empty_hint_h) * 0.5,
            max_width: Some(max_content_w),
            ellipsize: EllipsizeMode::End,
            color: palette.ink_secondary,
        });
    } else {
        let mut cursor_x = (card_x + CARD_PAD_X).round() as i32;
        for item in measured_items {
            let item_rect = Rect {
                x: cursor_x as f64,
                y: strip_y_int as f64,
                w: item.pill_w as f64,
                h: strip_h_int as f64,
            };
            if item.selected {
                surface.fill_rounded_rect(item_rect, PILL_ITEM_RADIUS, palette.selected_bg);
            } else if hovered == Some(item.index) {
                surface.fill_rounded_rect(item_rect, PILL_ITEM_RADIUS, palette.hover_bg);
            }

            let idx_color = if item.selected {
                palette.selected_index_ink
            } else if hovered == Some(item.index) {
                palette.ink_primary
            } else {
                palette.ink_secondary
            };
            let text_color = if item.selected {
                palette.selected_ink
            } else {
                palette.ink_primary
            };
            let text_font = if item.selected {
                FONT_CAND_TEXT_SELECTED
            } else {
                FONT_CAND_TEXT
            };

            let idx_x = cursor_x as f64 + CAND_PAD_X;
            let idx_y = centered_text_y(
                strip_y_int as f64,
                strip_h_int as f64,
                item.idx_ink,
                item.idx_h,
            );
            let text_y = centered_text_y(
                strip_y_int as f64,
                strip_h_int as f64,
                item.text_ink,
                item.text_h,
            );
            surface.draw_text_ellipsized(TextDraw {
                text: &item.index_str,
                font: FONT_CAND_INDEX,
                x: idx_x,
                y: idx_y,
                max_width: None,
                ellipsize: EllipsizeMode::None,
                color: idx_color,
            });
            surface.draw_text_ellipsized(TextDraw {
                text: item.text,
                font: text_font,
                x: idx_x + item.idx_w + CAND_INNER_GAP,
                y: text_y,
                max_width: Some(item.text_max_w),
                ellipsize: EllipsizeMode::End,
                color: text_color,
            });

            hit_rects.push(HitRect {
                x: cursor_x,
                y: strip_y_int,
                width: item.pill_w,
                height: strip_h_int,
                index: item.index,
            });
            cursor_x += item.pill_w + CAND_STRIP_GAP;
        }
    }

    let pixels = surface.into_bytes()?;
    Some(RenderedCandidateCard {
        width: total_w,
        height: total_h,
        scale,
        pixels,
        hit_rects,
    })
}
