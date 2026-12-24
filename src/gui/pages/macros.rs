use iced::widget::{Column, Space, column, container, row, text, text_editor, text_input};
use iced::{Alignment, Element, Length, Padding};

use crate::gui::app::{Message, VinputApp};
use crate::gui::theme::{ButtonTone, VinputPalette, text_editor_style, text_input_style};
use crate::gui::validation::{format_macro_preview, macro_trigger_error};
use crate::gui::widgets::{
    FONT_MONO, flat_button, hairline_h, inset_card, mono_tag,
};

pub fn view<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let mut col = Column::new().spacing(14).width(Length::Fill);
    col = col.push(composer_card(app, p));
    col = col.push(toolbar(app, p));
    col = col.push(macro_list_card(app, p));
    col = col.push(Space::new().height(8));
    col.into()
}

fn composer_card<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let raw_trigger = app.macro_trigger_input.trim();
    let repl_text = app.macro_replacement_editor.text();
    let raw_replacement = repl_text.trim();
    let trigger_err = if raw_trigger.is_empty() {
        None
    } else {
        macro_trigger_error(raw_trigger)
    };
    let can_save = !raw_trigger.is_empty() && !raw_replacement.is_empty() && trigger_err.is_none();
    let has_draft = !raw_trigger.is_empty() || !raw_replacement.is_empty();
    let already_exists = !raw_trigger.is_empty()
        && app
            .config
            .macros
            .keys()
            .any(|k| k.eq_ignore_ascii_case(raw_trigger));

    let trigger_in = text_input("Trigger (ko, ;sig, /date)", &app.macro_trigger_input)
        .on_input(Message::MacroTriggerChanged)
        .on_submit(Message::SaveMacro)
        .padding(Padding::from([7, 10]))
        .size(12.5)
        .font(FONT_MONO)
        .style(text_input_style(p, false))
        .width(Length::Fixed(210.0));

    let save_btn = flat_button(
        if already_exists { "Save" } else { "Add" },
        ButtonTone::Primary,
        p,
        can_save.then_some(Message::SaveMacro),
    );

    let clear_btn = flat_button(
        "Clear",
        ButtonTone::Ghost,
        p,
        has_draft.then_some(Message::ClearMacroEditor),
    );

    let repl_editor = text_editor(&app.macro_replacement_editor)
        .placeholder("Replacement text (supports multi-line and {date}, {date_iso}, {date_vn}, {time})")
        .on_action(Message::MacroReplacementAction)
        .height(Length::Fixed(72.0))
        .padding(Padding::from([8, 10]))
        .size(12.5)
        .style(text_editor_style(p));

    let preview = format_macro_preview(&app.macro_trigger_input, &repl_text);

    let mut body = Column::new()
        .spacing(8)
        .padding(Padding::from([12, 14]))
        .push(
            row![
                trigger_in,
                text("→").size(13).color(p.secondary_ink),
                Space::new().width(Length::Fill),
                clear_btn,
                save_btn,
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .push(repl_editor);

    if let Some(err) = trigger_err {
        body = body.push(text(err).size(11.5).color(p.amber_ink));
    }
    body = body.push(text(preview).size(11.5).color(p.secondary_ink));

    inset_card(body, p)
}

fn toolbar<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let search = text_input("Filter macros by trigger or replacement...", &app.macro_search)
        .on_input(Message::MacroSearchChanged)
        .padding(Padding::from([7, 14]))
        .size(13)
        .style(text_input_style(p, true))
        .width(Length::Fill);

    let starter_btn = flat_button(
        "Office Starter Pack",
        ButtonTone::Secondary,
        p,
        Some(Message::ApplyOfficeStarterMacros),
    );
    let import_btn = flat_button(
        "Import",
        ButtonTone::Secondary,
        p,
        Some(Message::ImportMacrosClipboard),
    );
    let export_btn = flat_button(
        "Export",
        ButtonTone::Secondary,
        p,
        (!app.config.macros.is_empty()).then_some(Message::ExportMacrosClipboard),
    );

    row![search, starter_btn, import_btn, export_btn]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
}

fn macro_list_card<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let query = app.macro_search.trim().to_ascii_lowercase();
    let mut entries: Vec<(&String, &String)> = app
        .config
        .macros
        .iter()
        .filter(|(k, v)| {
            query.is_empty()
                || k.to_ascii_lowercase().contains(&query)
                || v.to_lowercase().contains(&query)
        })
        .collect();
    entries.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));

    let mut card = Column::new();
    if entries.is_empty() {
        let msg = if query.is_empty() {
            "No text expansion macros configured yet.".to_string()
        } else {
            format!("No macros matching \"{query}\".")
        };
        card = card.push(
            container(text(msg).size(12).color(p.secondary_ink)).padding(Padding::from([14, 14])),
        );
    } else {
        for (idx, (trigger, replacement)) in entries.into_iter().enumerate() {
            if idx > 0 {
                card = card.push(hairline_h(p));
            }
            let edit_trig = trigger.clone();
            let remove_trig = trigger.clone();
            let display_repl = replacement.replace('\n', " ↵ ");
            card = card.push(
                row![
                    mono_tag(trigger.to_ascii_lowercase(), 88.0, p),
                    text(display_repl)
                        .size(13)
                        .color(p.primary_ink)
                        .width(Length::Fill),
                    flat_button(
                        "Edit",
                        ButtonTone::Secondary,
                        p,
                        Some(Message::EditMacro(edit_trig)),
                    ),
                    flat_button(
                        "Remove",
                        ButtonTone::DangerGhost,
                        p,
                        Some(Message::RemoveMacro(remove_trig)),
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .padding(Padding::from([7, 14])),
            );
        }
    }

    column![inset_card(card, p)].into()
}
