use iced::widget::{Column, Row, Space, button, column, container, row, text, text_input};
use iced::{Alignment, Element, Length, Padding};

use crate::gui::app::{Message, VinputApp};
use crate::gui::theme::{
    ButtonTone, VinputPalette, button_style, segmented_track_style, text_input_style,
};
use crate::gui::validation::{app_pattern_error, patterns_for_profile, profile_display_name};
use crate::gui::widgets::{
    FONT_MONO, FONT_SEMIBOLD, flat_button, hairline_h, inset_card,
};
use crate::types::AppProfile;

pub fn view<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let mut col = Column::new().spacing(14).width(Length::Fill);

    col = col.push(profile_tabs(app, p));
    col = col.push(toolbar(app, p));

    if app.window_picker_open {
        col = col.push(window_picker_card(app, p));
    }

    col = col.push(active_profile_card(app, p));
    col.into()
}

fn profile_tabs<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let tabs = [
        (AppProfile::AutoEn, "Auto-English", app.config.auto_en_apps.len()),
        (AppProfile::BrowserSafe, "Browser-Safe", app.config.browser_safe_apps.len()),
        (AppProfile::StandardVi, "Standard VI", app.config.standard_vi_apps.len()),
    ];

    let mut seg = Row::new().spacing(2).width(Length::Fill);
    for (profile, label, count) in tabs {
        let active = app.selected_profile_tab == profile;
        let tone = if active {
            ButtonTone::SegmentActiveNeutral
        } else {
            ButtonTone::SegmentInactive
        };
        seg = seg.push(
            button(
                text(format!("{label} ({count})"))
                    .size(12.5)
                    .font(FONT_SEMIBOLD)
                    .align_x(Alignment::Center)
                    .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding(Padding::from([6, 10]))
            .style(button_style(p, tone))
            .on_press(Message::SelectProfileTab(profile)),
        );
    }

    container(seg)
        .padding(3)
        .width(Length::Fill)
        .style(segmented_track_style(p, false))
        .into()
}

fn toolbar<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let search = text_input("Filter app_id patterns...", &app.profile_search)
        .on_input(Message::ProfileSearchChanged)
        .padding(Padding::from([7, 14]))
        .size(13)
        .style(text_input_style(p, true))
        .width(Length::Fill);

    let merge_btn = flat_button(
        "Merge Office Defaults",
        ButtonTone::Secondary,
        p,
        Some(Message::MergeOfficeProfiles),
    );

    let picker_btn = flat_button(
        if app.window_picker_open {
            "Close Picker"
        } else {
            "Pick Window"
        },
        if app.window_picker_open {
            ButtonTone::Primary
        } else {
            ButtonTone::Secondary
        },
        p,
        Some(Message::ToggleWindowPicker),
    );

    row![search, merge_btn, picker_btn]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
}

fn window_picker_card<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let mut rows = Column::new().push(
        row![
            text("Open Windows")
                .size(12.5)
                .font(FONT_SEMIBOLD)
                .color(p.secondary_ink)
                .width(Length::Fill),
            flat_button("Refresh", ButtonTone::Ghost, p, Some(Message::RefreshWindowPicker)),
        ]
        .align_y(Alignment::Center)
        .padding(Padding::from([8, 14])),
    );

    if app.open_windows.is_empty() {
        rows = rows
            .push(hairline_h(p))
            .push(
                container(
                    text("No open windows detected from compositor or daemon IPC.")
                        .size(12)
                        .color(p.secondary_ink),
                )
                .padding(Padding::from([12, 14])),
            );
    } else {
        for win in &app.open_windows {
            let matched = app.config.profile_for_app(&win.app_id);
            let mut btns = Row::new().spacing(6).align_y(Alignment::Center);
            for (prof, short) in [
                (AppProfile::AutoEn, "Auto-EN"),
                (AppProfile::BrowserSafe, "Browser"),
                (AppProfile::StandardVi, "Std VI"),
            ] {
                let is_match = matched == prof;
                let tone = if is_match {
                    ButtonTone::Primary
                } else {
                    ButtonTone::Secondary
                };
                btns = btns.push(flat_button(
                    short,
                    tone,
                    p,
                    Some(Message::AssignWindowProfile {
                        app_id: win.app_id.clone(),
                        profile: prof,
                    }),
                ));
            }

            let mut label_col = Column::new()
                .spacing(1)
                .width(Length::Fill)
                .push(text(win.app_id.clone()).size(12.5).font(FONT_MONO).color(p.primary_ink));
            if !win.title.is_empty() {
                label_col = label_col.push(text(win.title.clone()).size(11).color(p.secondary_ink));
            }

            rows = rows.push(hairline_h(p)).push(
                row![label_col, btns]
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .padding(Padding::from([8, 14])),
            );
        }
    }

    inset_card(rows, p)
}

fn active_profile_card<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let tab = app.selected_profile_tab;
    let explanation = match tab {
        AppProfile::AutoEn => {
            "Terminals, IDEs, and launchers that automatically default to English when focused."
        }
        AppProfile::BrowserSafe => {
            "Browsers and rich web editors that need safe preedit clearing during diacritic edits."
        }
        AppProfile::StandardVi => {
            "Native apps that use direct Vietnamese Telex input without browser workarounds."
        }
    };

    let trimmed = app.profile_new_pattern.trim();
    let validation_err = if trimmed.is_empty() {
        None
    } else {
        app_pattern_error(trimmed)
    };
    let can_add = !trimmed.is_empty() && validation_err.is_none();

    let add_input = text_input(
        "Add app_id or prefix* (e.g. org.mozilla.*)",
        &app.profile_new_pattern,
    )
    .on_input(Message::ProfilePatternInputChanged)
    .on_submit(Message::AddProfilePattern)
    .padding(Padding::from([7, 10]))
    .size(12.5)
    .font(FONT_MONO)
    .style(text_input_style(p, false))
    .width(Length::Fill);

    let add_btn = flat_button(
        "Add",
        ButtonTone::Primary,
        p,
        can_add.then_some(Message::AddProfilePattern),
    );

    let mut header = Column::new()
        .spacing(8)
        .padding(Padding::from([12, 14]))
        .push(text(explanation).size(12).color(p.secondary_ink))
        .push(row![add_input, add_btn].spacing(8).align_y(Alignment::Center));

    if let Some(err) = validation_err {
        header = header.push(text(err).size(11.5).color(p.amber_ink));
    }

    let query = app.profile_search.trim().to_ascii_lowercase();
    let patterns: Vec<&String> = patterns_for_profile(&app.config, tab)
        .iter()
        .filter(|pat| query.is_empty() || pat.to_ascii_lowercase().contains(&query))
        .collect();

    let mut card = Column::new().push(header);
    if patterns.is_empty() {
        let empty_msg = if query.is_empty() {
            format!("No patterns in {} yet.", profile_display_name(tab))
        } else {
            format!("No patterns matching \"{query}\".")
        };
        card = card
            .push(hairline_h(p))
            .push(
                container(text(empty_msg).size(12).color(p.secondary_ink))
                    .padding(Padding::from([12, 14])),
            );
    } else {
        for pat in patterns {
            let pat_clone = pat.clone();
            card = card.push(hairline_h(p)).push(
                row![
                    text(pat.clone())
                        .size(12.5)
                        .font(FONT_MONO)
                        .color(p.primary_ink)
                        .width(Length::Fill),
                    flat_button(
                        "Remove",
                        ButtonTone::DangerGhost,
                        p,
                        Some(Message::RemoveProfilePattern {
                            pattern: pat_clone,
                            profile: tab,
                        }),
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .padding(Padding::from([6, 14])),
            );
        }
    }

    column![inset_card(card, p), Space::new().height(8)]
        .spacing(0)
        .into()
}
