use std::sync::LazyLock;

use ksni::Icon;

const BADGE_HALF_EXTENT: f32 = 0.88;
const BADGE_CORNER_RADIUS: f32 = 0.34;
const GLYPH_STROKE_WIDE: f32 = 0.082;
const GLYPH_STROKE_NARROW: f32 = 0.068;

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

#[derive(Clone, Copy)]
pub(crate) struct BadgePalette {
    pub fill_rgb: [f32; 3],
    pub rim_rgb: [f32; 3],
    pub glyph_rgb: [f32; 3],
    pub rim_width_px: f32,
    pub rim_strength: f32,
}

pub(super) fn pixmaps_for_badge(kind: BadgeKind) -> &'static [Icon] {
    match kind {
        BadgeKind::Vietnamese => VIETNAMESE_PIXMAPS.as_slice(),
        BadgeKind::Chinese => CHINESE_PIXMAPS.as_slice(),
        BadgeKind::English => ENGLISH_PIXMAPS.as_slice(),
        BadgeKind::Offline => OFFLINE_PIXMAPS.as_slice(),
    }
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
