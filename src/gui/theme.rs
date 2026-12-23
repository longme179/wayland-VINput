use iced::widget::{button, container, pick_list, scrollable, text_editor, text_input, toggler};
use iced::{Background, Border, Color, Shadow, Theme};

pub const RADIUS_SM: f32 = 6.0;
pub const RADIUS_MD: f32 = 8.0;
pub const RADIUS_LG: f32 = 12.0;
pub const RADIUS_PILL: f32 = 999.0;

#[derive(Debug, Clone, Copy)]
pub struct VinputPalette {
    pub is_dark: bool,
    pub canvas: Color,
    pub sidebar: Color,
    pub card: Color,
    pub elevated: Color,
    pub hover: Color,
    pub subtle: Color,
    pub inset_track: Color,
    pub active_neutral: Color,
    pub hairline: Color,
    pub primary_ink: Color,
    pub secondary_ink: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub solid_blue: Color,
    pub solid_blue_hover: Color,
    pub link_accent: Color,
    pub zh_solid: Color,
    pub zh_solid_hover: Color,
    pub zh_ink: Color,
    pub zh_tint: Color,
    pub green_dot: Color,
    pub offline_dot: Color,
    pub amber_ink: Color,
    pub danger_ink: Color,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::from_rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a)
}

pub const LIGHT_PALETTE: VinputPalette = VinputPalette {
    is_dark: false,
    canvas: rgb(0xF5, 0xF5, 0xF7),
    sidebar: rgb(0xED, 0xED, 0xF0),
    card: rgb(0xFF, 0xFF, 0xFF),
    elevated: rgb(0xFF, 0xFF, 0xFF),
    hover: rgb(0xF0, 0xF0, 0xF3),
    subtle: rgba(0, 0, 0, 0.05),
    inset_track: rgba(0, 0, 0, 0.05),
    active_neutral: rgb(0xFF, 0xFF, 0xFF),
    hairline: rgba(0, 0, 0, 0.08),
    primary_ink: rgb(0x1D, 0x1D, 0x1F),
    secondary_ink: rgb(0x6E, 0x6E, 0x73),
    accent: rgb(0x00, 0x71, 0xE3),
    accent_hover: rgb(0x00, 0x77, 0xED),
    solid_blue: rgb(0x00, 0x71, 0xE3),
    solid_blue_hover: rgb(0x00, 0x77, 0xED),
    link_accent: rgb(0x00, 0x66, 0xCC),
    zh_solid: rgb(0xC9, 0x34, 0x2B),
    zh_solid_hover: rgb(0xDC, 0x3E, 0x35),
    zh_ink: rgb(0xB5, 0x2A, 0x22),
    zh_tint: rgba(0xC9, 0x34, 0x2B, 0.12),
    green_dot: rgb(0x24, 0x8A, 0x3D),
    offline_dot: rgb(0x8E, 0x8E, 0x93),
    amber_ink: rgb(0xB2, 0x50, 0x00),
    danger_ink: rgb(0xC9, 0x34, 0x2B),
};

pub const DARK_PALETTE: VinputPalette = VinputPalette {
    is_dark: true,
    canvas: rgb(0x1C, 0x1C, 0x1E),
    sidebar: rgb(0x22, 0x22, 0x24),
    card: rgb(0x27, 0x27, 0x29),
    elevated: rgb(0x2C, 0x2C, 0x2E),
    hover: rgb(0x32, 0x32, 0x36),
    subtle: rgba(255, 255, 255, 0.06),
    inset_track: rgb(0x1C, 0x1C, 0x1E),
    active_neutral: rgb(0x3A, 0x3A, 0x3C),
    hairline: rgba(255, 255, 255, 0.09),
    primary_ink: rgb(0xF5, 0xF5, 0xF7),
    secondary_ink: rgb(0x98, 0x98, 0x9D),
    accent: rgb(0x29, 0x97, 0xFF),
    accent_hover: rgb(0x40, 0xA3, 0xFF),
    solid_blue: rgb(0x00, 0x71, 0xE3),
    solid_blue_hover: rgb(0x00, 0x77, 0xED),
    link_accent: rgb(0x29, 0x97, 0xFF),
    zh_solid: rgb(0xC9, 0x34, 0x2B),
    zh_solid_hover: rgb(0xDC, 0x3E, 0x35),
    zh_ink: rgb(0xFF, 0x69, 0x61),
    zh_tint: rgba(0xFF, 0x69, 0x61, 0.14),
    green_dot: rgb(0x30, 0xD1, 0x58),
    offline_dot: rgb(0x8E, 0x8E, 0x93),
    amber_ink: rgb(0xFF, 0xD6, 0x0A),
    danger_ink: rgb(0xFF, 0x69, 0x61),
};

impl VinputPalette {
    pub fn for_dark(is_dark: bool) -> &'static Self {
        if is_dark {
            &DARK_PALETTE
        } else {
            &LIGHT_PALETTE
        }
    }
}

pub fn iced_theme(is_dark: bool) -> Theme {
    let p = VinputPalette::for_dark(is_dark);
    Theme::custom(
        if is_dark { "VINput Dark" } else { "VINput Light" }.to_string(),
        iced::theme::Palette {
            background: p.canvas,
            text: p.primary_ink,
            primary: p.solid_blue,
            success: p.green_dot,
            warning: p.amber_ink,
            danger: p.zh_solid,
        },
    )
}

pub fn canvas_style(p: VinputPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.canvas)),
        text_color: Some(p.primary_ink),
        ..Default::default()
    }
}

pub fn sidebar_style(p: VinputPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.sidebar)),
        text_color: Some(p.primary_ink),
        ..Default::default()
    }
}

pub fn card_style(p: VinputPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.card)),
        text_color: Some(p.primary_ink),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: RADIUS_LG.into(),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn recessed_frame_style(p: VinputPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.inset_track)),
        text_color: Some(p.primary_ink),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: RADIUS_MD.into(),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn segmented_track_style(
    p: VinputPalette,
    inside_card: bool,
) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(if inside_card {
            p.inset_track
        } else {
            p.subtle
        })),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: RADIUS_MD.into(),
        },
        shadow: Shadow::default(),
        snap: true,
        ..Default::default()
    }
}

pub fn keycap_style(p: VinputPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(if p.is_dark {
            p.elevated
        } else {
            p.subtle
        })),
        text_color: Some(p.primary_ink),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: RADIUS_SM.into(),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn tag_style(p: VinputPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.subtle)),
        text_color: Some(p.primary_ink),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: RADIUS_SM.into(),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn hairline_style(p: VinputPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(p.hairline)),
        ..Default::default()
    }
}

pub fn dot_style(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            radius: RADIUS_PILL.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn toast_style(p: VinputPalette) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(if p.is_dark {
            p.elevated
        } else {
            p.primary_ink
        })),
        text_color: Some(if p.is_dark { p.primary_ink } else { Color::WHITE }),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: RADIUS_MD.into(),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ButtonTone {
    Primary,
    Secondary,
    Ghost,
    DangerGhost,
    SegmentInactive,
    SegmentActiveNeutral,
    SegmentActiveVi,
    SegmentActiveZh,
    SidebarInactive,
    SidebarActive,
}

pub fn button_style(p: VinputPalette, tone: ButtonTone) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = matches!(status, button::Status::Disabled);

        let (bg, fg, border_color, border_width, radius) = match tone {
            ButtonTone::Primary => (
                Some(if hovered { p.solid_blue_hover } else { p.solid_blue }),
                Color::WHITE,
                Color::TRANSPARENT,
                0.0,
                RADIUS_SM,
            ),
            ButtonTone::Secondary => (
                Some(if hovered { p.hover } else if p.is_dark { p.elevated } else { p.card }),
                p.primary_ink,
                p.hairline,
                1.0,
                RADIUS_SM,
            ),
            ButtonTone::Ghost => (
                if hovered { Some(p.hover) } else { None },
                p.secondary_ink,
                Color::TRANSPARENT,
                0.0,
                RADIUS_SM,
            ),
            ButtonTone::DangerGhost => (
                if hovered { Some(p.zh_tint) } else { None },
                if hovered { p.danger_ink } else { p.secondary_ink },
                Color::TRANSPARENT,
                0.0,
                RADIUS_SM,
            ),
            ButtonTone::SegmentInactive => (
                if hovered { Some(p.hover) } else { None },
                p.secondary_ink,
                Color::TRANSPARENT,
                0.0,
                RADIUS_SM,
            ),
            ButtonTone::SegmentActiveNeutral => (
                Some(p.active_neutral),
                p.primary_ink,
                p.hairline,
                1.0,
                RADIUS_SM,
            ),
            ButtonTone::SegmentActiveVi => (
                Some(if hovered { p.solid_blue_hover } else { p.solid_blue }),
                Color::WHITE,
                Color::TRANSPARENT,
                0.0,
                RADIUS_SM,
            ),
            ButtonTone::SegmentActiveZh => (
                Some(if hovered { p.zh_solid_hover } else { p.zh_solid }),
                Color::WHITE,
                Color::TRANSPARENT,
                0.0,
                RADIUS_SM,
            ),
            ButtonTone::SidebarInactive => (
                if hovered { Some(p.hover) } else { None },
                p.primary_ink,
                Color::TRANSPARENT,
                0.0,
                RADIUS_MD,
            ),
            ButtonTone::SidebarActive => (
                Some(if p.is_dark { p.active_neutral } else { p.card }),
                p.primary_ink,
                p.hairline,
                1.0,
                RADIUS_MD,
            ),
        };

        let text_color = if disabled {
            Color { a: 0.45, ..fg }
        } else {
            fg
        };

        button::Style {
            background: bg.map(|c| {
                Background::Color(if disabled { Color { a: 0.45, ..c } } else { c })
            }),
            text_color,
            border: Border {
                color: border_color,
                width: border_width,
                radius: radius.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn text_input_style(
    p: VinputPalette,
    pill: bool,
) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        text_input::Style {
            background: Background::Color(if p.is_dark { p.inset_track } else { p.card }),
            border: Border {
                color: if focused { p.accent } else { p.hairline },
                width: 1.0,
                radius: if pill { RADIUS_PILL } else { RADIUS_SM }.into(),
            },
            icon: p.secondary_ink,
            placeholder: p.secondary_ink,
            value: p.primary_ink,
            selection: Color { a: 0.25, ..p.accent },
        }
    }
}

pub fn text_editor_style(
    p: VinputPalette,
) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, status| {
        let focused = matches!(status, text_editor::Status::Focused { .. });
        text_editor::Style {
            background: Background::Color(if p.is_dark { p.inset_track } else { p.card }),
            border: Border {
                color: if focused { p.accent } else { p.hairline },
                width: 1.0,
                radius: RADIUS_MD.into(),
            },
            placeholder: p.secondary_ink,
            value: p.primary_ink,
            selection: Color { a: 0.25, ..p.accent },
        }
    }
}

pub fn toggler_style(p: VinputPalette) -> impl Fn(&Theme, toggler::Status) -> toggler::Style {
    move |_, status| {
        let (is_toggled, hovered, disabled) = match status {
            toggler::Status::Active { is_toggled } => (is_toggled, false, false),
            toggler::Status::Hovered { is_toggled } => (is_toggled, true, false),
            toggler::Status::Disabled { is_toggled } => (is_toggled, false, true),
        };
        let bg = if is_toggled {
            if hovered { p.accent_hover } else { p.accent }
        } else if p.is_dark {
            p.active_neutral
        } else {
            rgba(0, 0, 0, 0.14)
        };
        toggler::Style {
            background: Background::Color(if disabled { Color { a: 0.4, ..bg } } else { bg }),
            background_border_width: 0.0,
            background_border_color: Color::TRANSPARENT,
            foreground: Background::Color(Color::WHITE),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(p.primary_ink),
            border_radius: Some(RADIUS_PILL.into()),
            padding_ratio: 0.12,
        }
    }
}

pub fn pick_list_style(p: VinputPalette) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
    move |_, status| {
        let hovered = matches!(
            status,
            pick_list::Status::Hovered | pick_list::Status::Opened { .. }
        );
        pick_list::Style {
            text_color: p.primary_ink,
            placeholder_color: p.secondary_ink,
            handle_color: p.secondary_ink,
            background: Background::Color(if hovered {
                p.hover
            } else if p.is_dark {
                p.elevated
            } else {
                p.card
            }),
            border: Border {
                color: p.hairline,
                width: 1.0,
                radius: RADIUS_SM.into(),
            },
        }
    }
}

pub fn pick_list_menu_style(p: VinputPalette) -> impl Fn(&Theme) -> iced::overlay::menu::Style {
    move |_| iced::overlay::menu::Style {
        background: Background::Color(if p.is_dark { p.elevated } else { p.card }),
        border: Border {
            color: p.hairline,
            width: 1.0,
            radius: RADIUS_MD.into(),
        },
        text_color: p.primary_ink,
        selected_text_color: Color::WHITE,
        selected_background: Background::Color(p.solid_blue),
        shadow: Shadow::default(),
    }
}

pub fn scrollable_style(
    p: VinputPalette,
) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |theme, status| {
        let mut style = scrollable::default(theme, status);
        style.vertical_rail.background = None;
        style.vertical_rail.scroller.background = Background::Color(p.hairline);
        style.vertical_rail.scroller.border = Border {
            radius: RADIUS_PILL.into(),
            ..Default::default()
        };
        style
    }
}
