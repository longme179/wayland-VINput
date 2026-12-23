use iced::widget::{
    Column, Row, Space, button, column, container, row, scrollable, text, text_editor, text_input,
};
use iced::{Alignment, Element, Length, Padding};

use crate::engines::{ENGINE_VI_TELEX, ENGINE_ZH_PINYIN};
use crate::gui::app::{Message, VinputApp};
use crate::gui::diagnostics::format_service_summary;
use crate::gui::theme::{
    ButtonTone, VinputPalette, button_style, recessed_frame_style, scrollable_style,
    segmented_track_style, text_editor_style, text_input_style,
};
use crate::gui::widgets::{
    FONT_MONO, FONT_SEMIBOLD, flat_button, hairline_h, inset_card, section_heading,
};

pub fn view<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let mut col = Column::new().spacing(16).width(Length::Fill);
    col = col.push(live_typing_card(app, p));
    col = col.push(engine_trace_card(app, p));
    col = col.push(system_health_section(app, p));
    col = col.push(footer_actions(p));
    col = col.push(Space::new().height(8));
    col.into()
}

fn live_typing_card<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let header = row![
        column![
            text("Live Typing Area")
                .size(13)
                .font(FONT_SEMIBOLD)
                .color(p.primary_ink),
            text("Test Vietnamese Telex or Chinese Pinyin live directly inside VINput.")
                .size(11.5)
                .color(p.secondary_ink),
        ]
        .spacing(2)
        .width(Length::Fill),
        flat_button("Clear", ButtonTone::Secondary, p, Some(Message::ClearSandbox)),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let editor = text_editor(&app.sandbox_editor)
        .placeholder("Type here to test live Vietnamese Telex or Chinese Pinyin...")
        .on_action(Message::SandboxEditorAction)
        .height(Length::Fixed(116.0))
        .padding(10)
        .size(13.5)
        .style(text_editor_style(p));

    let body = column![header, editor]
        .spacing(10)
        .padding(Padding::from([12, 14]));

    inset_card(body, p)
}

fn engine_trace_card<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let switcher_items = [
        (ENGINE_VI_TELEX, "VI Telex"),
        (ENGINE_ZH_PINYIN, "ZH Pinyin"),
    ];
    let mut seg = Row::new().spacing(2);
    for (id, label) in switcher_items {
        let active = app.trace_engine == id;
        let tone = if active {
            ButtonTone::SegmentActiveNeutral
        } else {
            ButtonTone::SegmentInactive
        };
        seg = seg.push(
            button(text(label).size(12).font(FONT_SEMIBOLD))
                .padding(Padding::from([4, 10]))
                .style(button_style(p, tone))
                .on_press(Message::SelectTraceEngine(id.to_string())),
        );
    }
    let track = container(seg)
        .padding(3)
        .style(segmented_track_style(p, true));

    let header = row![
        text("Engine Trace")
            .size(13)
            .font(FONT_SEMIBOLD)
            .color(p.primary_ink)
            .width(Length::Fill),
        track,
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let placeholder = if app.trace_engine == ENGINE_ZH_PINYIN {
        "e.g. nihao1 or zhongguo<PGDN>1"
    } else {
        "e.g. tieengs Vieetj or coanf<BS><BS><BS>nf "
    };

    let trace_in = text_input(placeholder, &app.trace_input)
        .on_input(Message::TraceInputChanged)
        .on_submit(Message::RunTraceSimulate)
        .padding(Padding::from([7, 10]))
        .size(12.5)
        .font(FONT_MONO)
        .style(text_input_style(p, false))
        .width(Length::Fill);

    let sim_btn = flat_button(
        "Simulate",
        ButtonTone::Primary,
        p,
        Some(Message::RunTraceSimulate),
    );

    let output_text = if app.trace_output.is_empty() {
        "Run Simulate to inspect step-by-step diffs and final output."
    } else {
        app.trace_output.as_str()
    };

    let output_frame = container(
        scrollable(
            container(
                text(output_text)
                    .size(12)
                    .font(FONT_MONO)
                    .color(if app.trace_output.is_empty() {
                        p.secondary_ink
                    } else {
                        p.primary_ink
                    }),
            )
            .padding(10)
            .width(Length::Fill),
        )
        .style(scrollable_style(p)),
    )
    .width(Length::Fill)
    .max_height(240.0)
    .style(recessed_frame_style(p));

    let body = column![
        header,
        row![trace_in, sim_btn].spacing(8).align_y(Alignment::Center),
        output_frame,
    ]
    .spacing(10)
    .padding(Padding::from([12, 14]));

    inset_card(body, p)
}

fn health_row<'a>(label: &'a str, value: String, p: VinputPalette) -> Element<'a, Message> {
    row![
        text(label)
            .size(12.5)
            .font(FONT_SEMIBOLD)
            .color(p.primary_ink)
            .width(Length::Fixed(140.0)),
        text(value)
            .size(12)
            .font(FONT_MONO)
            .color(p.secondary_ink)
            .width(Length::Fill),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .padding(Padding::from([9, 14]))
    .into()
}

fn system_health_section<'a>(app: &'a VinputApp, p: VinputPalette) -> Element<'a, Message> {
    let diag = &app.diagnostics;
    let hotkey_val = format!(
        "{} ({})",
        app.config.toggle_hotkey.display_label(),
        app.config.toggle_hotkey
    );
    let sock_val = format!(
        "{} ({})",
        diag.socket_path.display(),
        if diag.socket_exists { "present" } else { "missing" }
    );
    let cfg_val = format!(
        "{} ({})",
        diag.config_path.display(),
        if diag.config_exists { "present" } else { "defaults" }
    );

    let card = column![
        health_row("Active Hotkey", hotkey_val, p),
        hairline_h(p),
        health_row("Daemon Service", format_service_summary(&diag.daemon), p),
        hairline_h(p),
        health_row("Tray & Overlay", format_service_summary(&diag.tray), p),
        hairline_h(p),
        health_row("IPC Socket", sock_val, p),
        hairline_h(p),
        health_row("Config File", cfg_val, p),
    ];

    let heading = row![
        section_heading("System Health", p),
        Space::new().width(Length::Fill),
        flat_button("Refresh", ButtonTone::Ghost, p, Some(Message::RefreshDiagnostics)),
    ]
    .align_y(Alignment::Center);

    column![heading, inset_card(card, p)].spacing(8).into()
}

fn footer_actions<'a>(p: VinputPalette) -> Element<'a, Message> {
    row![
        flat_button("Open Config", ButtonTone::Secondary, p, Some(Message::OpenConfig)),
        flat_button(
            "Copy Diagnostics",
            ButtonTone::Secondary,
            p,
            Some(Message::CopyDiagnostics),
        ),
        Space::new().width(Length::Fill),
        flat_button(
            "Restart Daemon",
            ButtonTone::Secondary,
            p,
            Some(Message::RestartDaemon),
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}
