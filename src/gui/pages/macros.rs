use iced::widget::{Column, Space, column, container, row, text, text_input};
use iced::{Alignment, Element, Length, Padding};

use crate::gui::app::{Message, VinputApp};
use crate::gui::theme::{ButtonTone, VinputPalette, text_input_style};
use crate::gui::validation::{format_macro_preview, macro_trigger_error};
use crate::gui::widgets::{
    FONT_MONO, flat_button, hairline_h, inset_card, mono_tag,
};

pub fn view<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let mut col = Column::new().spacing(14).width(Length::Fill);
    col = col.push(composer_card(app, p));
    col = col.push(search_bar(app, p));
    col = col.push(macro_list_card(app, p));
    col = col.push(Space::new().height(8));
    col.into()
}

fn composer_card<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let raw_trigger = app.macro_trigger_input.trim();
    let raw_replacement = app.macro_replacement_input.trim();
    let trigger_err = if raw_trigger.is_empty() {
        None
    } else {
        macro_trigger_error(raw_trigger)
    };
    let can_save = !raw_trigger.is_empty() && !raw_replacement.is_empty() && trigger_err.is_none();
    let already_exists = !raw_trigger.is_empty()
        && app
            .config
            .macros
            .keys()
            .any(|k| k.eq_ignore_ascii_case(raw_trigger));

    let trigger_in = text_input("Trigger (a-z)", &app.macro_trigger_input)
        .on_input(Message::MacroTriggerChanged)
        .on_submit(Message::SaveMacro)
        .padding(Padding::from([7, 10]))
        .size(12.5)
        .font(FONT_MONO)
        .style(text_input_style(p, false))
        .width(Length::Fixed(150.0));

    let repl_in = text_input("Replacement text", &app.macro_replacement_input)
        .on_input(Message::MacroReplacementChanged)
        .on_submit(Message::SaveMacro)
        .padding(Padding::from([7, 10]))
        .size(12.5)
        .style(text_input_style(p, false))
        .width(Length::Fill);

    let save_btn = flat_button(
        if already_exists { "Save" } else { "Add" },
        ButtonTone::Primary,
        p,
        can_save.then_some(Message::SaveMacro),
    );

    let preview = format_macro_preview(&app.macro_trigger_input, &app.macro_replacement_input);

    let mut body = Column::new()
        .spacing(8)
        .padding(Padding::from([12, 14]))
        .push(
            row![
                trigger_in,
                text("→").size(13).color(p.secondary_ink),
                repl_in,
                save_btn,
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );

    if let Some(err) = trigger_err {
        body = body.push(text(err).size(11.5).color(p.amber_ink));
    }
    body = body.push(text(preview).size(11.5).color(p.secondary_ink));

    inset_card(body, p)
}

fn search_bar<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    text_input("Filter macros by trigger or replacement...", &app.macro_search)
        .on_input(Message::MacroSearchChanged)
        .padding(Padding::from([7, 14]))
        .size(13)
        .style(text_input_style(p, true))
        .width(Length::Fill)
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
            let trig_clone = trigger.clone();
            card = card.push(
                row![
                    mono_tag(trigger.to_ascii_lowercase(), 88.0, p),
                    text(replacement.clone())
                        .size(13)
                        .color(p.primary_ink)
                        .width(Length::Fill),
                    flat_button(
                        "Remove",
                        ButtonTone::DangerGhost,
                        p,
                        Some(Message::RemoveMacro(trig_clone)),
                    ),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .padding(Padding::from([7, 14])),
            );
        }
    }

    column![inset_card(card, p)].into()
}
