use iced::font::{Family, Weight};
use iced::widget::{Row, Space, button, column, container, row, svg, text};
use iced::{Alignment, Element, Font, Length, Padding};

use crate::gui::theme::{
    ButtonTone, VinputPalette, button_style, card_style, dot_style, hairline_style, keycap_style,
    tag_style,
};

const BRAND_LOGO_SVG: &[u8] = include_bytes!("../../packaging/wayland-vinput.svg");

pub const FONT_SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..Font::DEFAULT
};

pub const FONT_BOLD: Font = Font {
    weight: Weight::Bold,
    ..Font::DEFAULT
};

pub const FONT_MONO: Font = Font {
    family: Family::Monospace,
    ..Font::DEFAULT
};

pub const FONT_MONO_BOLD: Font = Font {
    family: Family::Monospace,
    weight: Weight::Bold,
    ..Font::DEFAULT
};

pub fn brand_logo<'a, M: 'a>() -> Element<'a, M> {
    svg(svg::Handle::from_memory(BRAND_LOGO_SVG))
        .width(28)
        .height(28)
        .into()
}

pub fn section_heading<'a, M: 'a>(title: &'a str, p: VinputPalette) -> Element<'a, M> {
    text(title)
        .size(13)
        .font(FONT_SEMIBOLD)
        .color(p.secondary_ink)
        .into()
}

pub fn inset_card<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    p: VinputPalette,
) -> Element<'a, M> {
    container(content)
        .width(Length::Fill)
        .style(card_style(p))
        .into()
}

pub fn hairline_h<'a, M: 'a>(p: VinputPalette) -> Element<'a, M> {
    container(Space::new().width(Length::Fill).height(1))
        .width(Length::Fill)
        .height(1)
        .style(hairline_style(p))
        .into()
}

pub fn hairline_v<'a, M: 'a>(p: VinputPalette) -> Element<'a, M> {
    container(Space::new().width(1).height(Length::Fill))
        .width(1)
        .height(Length::Fill)
        .style(hairline_style(p))
        .into()
}

pub fn status_dot<'a, M: 'a>(online: bool, p: VinputPalette) -> Element<'a, M> {
    let color = if online { p.green_dot } else { p.offline_dot };
    container(Space::new().width(7).height(7))
        .width(7)
        .height(7)
        .style(dot_style(color))
        .into()
}

pub fn preference_row<'a, M: 'a>(
    title: impl Into<String>,
    subtitle: Option<String>,
    trailing: impl Into<Element<'a, M>>,
    p: VinputPalette,
) -> Element<'a, M> {
    let mut left = column![text(title.into()).size(13).font(FONT_SEMIBOLD).color(p.primary_ink)]
        .spacing(2);
    if let Some(sub) = subtitle
        && !sub.is_empty()
    {
        left = left.push(text(sub).size(11.5).color(p.secondary_ink));
    }

    row![
        left.width(Length::Fill),
        trailing.into(),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .padding(Padding::from([10, 14]))
    .into()
}

pub fn keycap_row<'a, M: 'a>(labels: &[String], p: VinputPalette) -> Element<'a, M> {
    let mut r = Row::new().spacing(4).align_y(Alignment::Center);
    for (idx, label) in labels.iter().enumerate() {
        if idx > 0 {
            r = r.push(text("+").size(11).color(p.secondary_ink));
        }
        let pill = container(text(label.clone()).size(11.5).font(FONT_MONO_BOLD).color(p.primary_ink))
            .padding(Padding::from([3, 7]))
            .style(keycap_style(p));
        r = r.push(pill);
    }
    r.into()
}

pub fn mono_tag<'a, M: 'a>(label: String, min_width: f32, p: VinputPalette) -> Element<'a, M> {
    container(text(label).size(12).font(FONT_MONO_BOLD).color(p.primary_ink))
        .width(Length::Fixed(min_width))
        .padding(Padding::from([3, 8]))
        .style(tag_style(p))
        .into()
}

pub fn flat_button<'a, M: Clone + 'a>(
    label: impl Into<String>,
    tone: ButtonTone,
    p: VinputPalette,
    on_press: Option<M>,
) -> Element<'a, M> {
    let btn = button(text(label.into()).size(12.5).font(FONT_SEMIBOLD))
        .padding(Padding::from([6, 12]))
        .style(button_style(p, tone));
    match on_press {
        Some(msg) => btn.on_press(msg).into(),
        None => btn.into(),
    }
}
