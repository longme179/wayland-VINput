use iced::widget::{Column, Row, Space, button, column, container, pick_list, row, text, toggler};
use iced::{Alignment, Element, Length, Padding};

use crate::config::BrowserSafeStrategy;
use crate::engines::{ENGINE_VI_TELEX, ENGINE_ZH_PINYIN};
use crate::gui::app::{Message, VinputApp};
use crate::gui::prefs::ThemePreference;
use crate::gui::theme::{
    ButtonTone, VinputPalette, button_style, pick_list_menu_style, pick_list_style,
    segmented_track_style, toggler_style,
};
use crate::gui::validation::{
    HOTKEY_PRESETS, is_strict_telex_undo, profile_display_name, strategy_display_name,
};
use crate::gui::widgets::{
    FONT_MONO, FONT_SEMIBOLD, flat_button, hairline_h, inset_card, keycap_row, preference_row,
    section_heading,
};
use crate::types::AppProfile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileChoice(pub AppProfile);

impl std::fmt::Display for ProfileChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(profile_display_name(self.0))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrategyChoice(pub BrowserSafeStrategy);

impl std::fmt::Display for StrategyChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(strategy_display_name(self.0))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetChoice {
    pub hotkey: String,
    pub label: String,
}

impl std::fmt::Display for PresetChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

pub fn view<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let mut content = Column::new().spacing(18).width(Length::Fill);

    content = content.push(current_focus_card(app, p));
    content = content.push(shortcuts_section(app, p));
    content = content.push(languages_section(app, p));
    content = content.push(typing_behavior_section(app, p));
    content = content.push(appearance_section(app, p));

    content.into()
}

fn current_focus_card<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let (app_label, profile_label, mode_label, mode_color) = match &app.live_state {
        Some(st) => {
            let app_id = if st.app_id.is_empty() {
                "<no focused window>".to_string()
            } else {
                st.app_id.clone()
            };
            let prof = profile_display_name(st.profile).to_string();
            let active = app.resolved_active_engine();
            let (m_label, m_color) = match active.as_deref() {
                Some(ENGINE_VI_TELEX) => ("Vietnamese (Telex)", p.link_accent),
                Some(ENGINE_ZH_PINYIN) => ("Chinese (Pinyin)", p.zh_ink),
                Some(_) => ("Active", p.link_accent),
                None => ("English", p.secondary_ink),
            };
            (app_id, prof, m_label, m_color)
        }
        None => (
            "<daemon offline>".to_string(),
            profile_display_name(app.config.default_profile).to_string(),
            "Daemon Offline",
            p.secondary_ink,
        ),
    };

    let body = row![
        column![
            text("Current Focus")
                .size(11.5)
                .font(FONT_SEMIBOLD)
                .color(p.secondary_ink),
            text(app_label).size(13.5).font(FONT_MONO).color(p.primary_ink),
        ]
        .spacing(2)
        .width(Length::Fill),
        column![
            text(mode_label).size(13).font(FONT_SEMIBOLD).color(mode_color),
            text(profile_label).size(11.5).color(p.secondary_ink),
        ]
        .spacing(2)
        .align_x(Alignment::End),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .padding(Padding::from([12, 14]));

    inset_card(body, p)
}

fn shortcuts_section<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let toggle_title = if app.config.enabled_engines.len() > 1 {
        "Cycle Input Language"
    } else {
        "Toggle Vietnamese / English"
    };
    let toggle_sub = if app.recorder.is_active() {
        "Press your desired shortcut now, or Esc to cancel".to_string()
    } else if app.config.toggle_hotkey.is_modifier_chord() {
        "Modifier tap-and-release".to_string()
    } else {
        "Key shortcut (swallowed)".to_string()
    };

    let keycaps = if app.recorder.is_active() {
        if app.recorder_preview.is_empty() {
            vec!["Listening...".to_string()]
        } else {
            app.recorder_preview.clone()
        }
    } else {
        app.config.toggle_hotkey.keycap_labels()
    };

    let record_btn = flat_button(
        if app.recorder.is_active() {
            "Cancel"
        } else {
            "Record..."
        },
        if app.recorder.is_active() {
            ButtonTone::Primary
        } else {
            ButtonTone::Secondary
        },
        p,
        Some(Message::ToggleHotkeyRecording),
    );

    let current_hotkey_str = app.config.toggle_hotkey.to_string();
    let presets: Vec<PresetChoice> = HOTKEY_PRESETS
        .iter()
        .map(|(hk, label)| {
            let prefix = if *hk == current_hotkey_str { "✓ " } else { "   " };
            PresetChoice {
                hotkey: (*hk).to_string(),
                label: format!("{prefix}{label}"),
            }
        })
        .collect();

    let preset_picker = pick_list(presets, None::<PresetChoice>, |choice| {
        Message::SelectHotkeyPreset(choice.hotkey)
    })
    .placeholder("Presets")
    .padding(Padding::from([6, 10]))
    .text_size(12.5)
    .style(pick_list_style(p))
    .menu_style(pick_list_menu_style(p));

    let trailing = row![keycap_row(&keycaps, p), record_btn, preset_picker]
        .spacing(8)
        .align_y(Alignment::Center);

    let mut card_rows = Column::new().push(preference_row(
        toggle_title,
        Some(toggle_sub),
        trailing,
        p,
    ));

    let advisory = app
        .hotkey_advisory
        .as_deref()
        .or(app.niri_conflict.as_deref());
    if let Some(msg) = advisory {
        card_rows = card_rows.push(
            container(text(msg).size(11.5).color(p.amber_ink)).padding(Padding {
                top: 0.0,
                right: 14.0,
                bottom: 10.0,
                left: 14.0,
            }),
        );
    }

    let raw_restore_caps = vec!["Alt".to_string(), "Backspace".to_string()];
    let emergency_caps = vec![
        "Ctrl".to_string(),
        "Alt".to_string(),
        "Shift".to_string(),
        "Esc".to_string(),
    ];
    card_rows = card_rows
        .push(hairline_h(p))
        .push(preference_row(
            "Restore Raw ASCII Word",
            Some("Revert the current or just-typed word to raw ASCII (e.g. dóc → docs)".to_string()),
            keycap_row(&raw_restore_caps, p),
            p,
        ))
        .push(hairline_h(p))
        .push(preference_row(
            "Emergency Ungrab",
            Some("Release physical keyboard immediately if input freezes".to_string()),
            keycap_row(&emergency_caps, p),
            p,
        ));

    column![
        section_heading("Shortcuts", p),
        inset_card(card_rows, p),
    ]
    .spacing(8)
    .into()
}

fn languages_section<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let engines: &[(&str, &str, &str)] = &[
        (
            ENGINE_VI_TELEX,
            "Vietnamese (Telex)",
            "14,956-syllable dictionary, modern tone placement, free-order đ",
        ),
        (
            ENGINE_ZH_PINYIN,
            "Chinese (Pinyin)",
            "Simplified Chinese candidate popup with lazy dictionary loading",
        ),
    ];

    let mut card_rows = Column::new();
    for (idx, (id, title, subtitle)) in engines.iter().enumerate() {
        if idx > 0 {
            card_rows = card_rows.push(hairline_h(p));
        }
        let is_enabled = app.config.enabled_engines.iter().any(|e| e == id);
        let can_toggle = !is_enabled || app.config.enabled_engines.len() > 1;
        let engine_id = (*id).to_string();
        let sw = toggler(is_enabled)
            .size(20)
            .style(toggler_style(p))
            .on_toggle_maybe(can_toggle.then_some(move |next| Message::ToggleEngine {
                engine_id: engine_id.clone(),
                enabled: next,
            }));
        card_rows = card_rows.push(preference_row(
            *title,
            Some((*subtitle).to_string()),
            sw,
            p,
        ));
    }

    column![
        section_heading("Input Languages", p),
        inset_card(card_rows, p),
    ]
    .spacing(8)
    .into()
}

fn typing_behavior_section<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let strict_switch = toggler(is_strict_telex_undo(app.config.restore_double_tone_undo))
        .size(20)
        .style(toggler_style(p))
        .on_toggle(Message::SetStrictUndo);

    let profile_options = vec![
        ProfileChoice(AppProfile::AutoEn),
        ProfileChoice(AppProfile::BrowserSafe),
        ProfileChoice(AppProfile::StandardVi),
    ];
    let profile_picker = pick_list(
        profile_options,
        Some(ProfileChoice(app.config.default_profile)),
        |choice| Message::SetDefaultProfile(choice.0),
    )
    .padding(Padding::from([6, 10]))
    .text_size(12.5)
    .style(pick_list_style(p))
    .menu_style(pick_list_menu_style(p));

    let strategy_options = vec![
        StrategyChoice(BrowserSafeStrategy::SpaceBackspace),
        StrategyChoice(BrowserSafeStrategy::ShiftLeft),
        StrategyChoice(BrowserSafeStrategy::Direct),
    ];
    let strategy_picker = pick_list(
        strategy_options,
        Some(StrategyChoice(app.config.browser_safe_strategy)),
        |choice| Message::SetBrowserSafeStrategy(choice.0),
    )
    .padding(Padding::from([6, 10]))
    .text_size(12.5)
    .style(pick_list_style(p))
    .menu_style(pick_list_menu_style(p));

    let card_rows = column![
        preference_row(
            "Strict Telex Undo",
            Some("Never re-double letters after mid-word undo (turrn → turn, usser → user). Turn off to auto-restore raw English doubles (coffee, buffer, pass).".to_string()),
            strict_switch,
            p,
        ),
        hairline_h(p),
        preference_row(
            "Default Profile",
            Some("Applied to windows that do not match an explicit App Profile rule".to_string()),
            profile_picker,
            p,
        ),
        hairline_h(p),
        preference_row(
            "Browser-Safe Strategy",
            Some("How diacritic replacements clear browser address bars and rich editors".to_string()),
            strategy_picker,
            p,
        ),
    ];

    column![
        section_heading("Typing Behavior", p),
        inset_card(card_rows, p),
    ]
    .spacing(8)
    .into()
}

fn appearance_section<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let options = [
        ThemePreference::System,
        ThemePreference::Light,
        ThemePreference::Dark,
    ];
    let mut seg = Row::new().spacing(2).align_y(Alignment::Center);
    for pref in options {
        let active = app.gui_prefs.theme == pref;
        let tone = if active {
            ButtonTone::SegmentActiveNeutral
        } else {
            ButtonTone::SegmentInactive
        };
        seg = seg.push(
            button(text(pref.label()).size(12).font(FONT_SEMIBOLD))
                .padding(Padding::from([5, 12]))
                .style(button_style(p, tone))
                .on_press(Message::SetThemePreference(pref)),
        );
    }
    let track = container(seg)
        .padding(3)
        .style(segmented_track_style(p, true));

    let popup_switch = toggler(app.gui_prefs.show_mode_popup)
        .size(20)
        .style(toggler_style(p))
        .on_toggle(Message::SetShowModePopup);

    let focus_popup_switch = toggler(
        app.gui_prefs.show_mode_popup && app.gui_prefs.show_mode_popup_on_focus_change,
    )
    .size(20)
    .style(toggler_style(p))
    .on_toggle_maybe(
        app.gui_prefs
            .show_mode_popup
            .then_some(Message::SetShowModePopupOnFocusChange),
    );

    let card_rows = column![
        preference_row(
            "Theme",
            Some("Synced automatically with the native Wayland overlay via gui.json".to_string()),
            track,
            p,
        ),
        hairline_h(p),
        preference_row(
            "Show Mode Popup",
            Some("Show floating VI / ZH / EN badge near cursor (turn off while screen sharing)".to_string()),
            popup_switch,
            p,
        ),
        hairline_h(p),
        preference_row(
            "Show Badge on Window Switch",
            Some("Optional 0.7s badge when switching between windows with different languages (skipped on lockscreen)".to_string()),
            focus_popup_switch,
            p,
        ),
    ];

    column![
        section_heading("Appearance & Overlay", p),
        inset_card(card_rows, p),
        Space::new().height(8),
    ]
    .spacing(8)
    .into()
}
