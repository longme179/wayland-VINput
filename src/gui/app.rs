use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::keyboard::{Key, Location, Modifiers};
use iced::widget::{
    Column, Row, Space, button, column, container, row, scrollable, stack, text, text_editor,
};
use iced::{Alignment, Element, Event, Length, Padding, Size, Subscription, Task, Theme, window};

use crate::cli::GuiPage;
use crate::config::{
    BrowserSafeStrategy, DaemonConfig, default_config_path, load_config, update_config_atomic,
};
use crate::engines::{ENGINE_VI_TELEX, ENGINE_ZH_PINYIN};
use crate::gui::diagnostics::{
    DAEMON_UNIT, DiagnosticsSnapshot, OpenWindow, TRAY_UNIT, collect_diagnostics,
    engine_short_badge, format_diagnostics_text, list_open_windows, simulate_in_process,
};
use crate::gui::ipc_bridge::{
    BridgeEvent, ConfigWatchTarget, HotkeyCaptureLease, IpcWatchTarget, SharedCaptureLease,
    config_watch_stream, ipc_watch_stream,
};
use crate::gui::niri_conflict::find_niri_hotkey_conflict;
use crate::gui::pages;
use crate::gui::prefs::{
    GuiPrefs, ThemePreference, gui_prefs_path_for_config, load_gui_prefs, save_gui_prefs_atomic,
};
use crate::gui::recorder::{RecorderOutcome, ShortcutRecorder};
use crate::gui::theme::{
    ButtonTone, VinputPalette, button_style, canvas_style, iced_theme, scrollable_style,
    segmented_track_style, sidebar_style, toast_style,
};
use crate::gui::validation::{
    export_macros_text, merge_office_starter_macros, parse_import_macros, remove_app_pattern,
    remove_macro, restore_double_tone_for_strict_undo, set_macro, toggle_enabled_engine,
    validate_app_pattern,
};
use crate::gui::widgets::{
    FONT_BOLD, FONT_SEMIBOLD, brand_logo, flat_button, hairline_h, hairline_v, status_dot,
};
use crate::hotkey::ToggleHotkey;
use crate::ipc::{IpcCommand, IpcErrorReply, IpcStateEvent, default_socket_path, send_command};
use crate::types::AppProfile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Profiles,
    Macros,
    Sandbox,
}

impl Page {
    pub fn from_cli(page: GuiPage) -> Self {
        match page {
            GuiPage::General => Self::General,
            GuiPage::Profiles => Self::Profiles,
            GuiPage::Macros => Self::Macros,
            GuiPage::Sandbox => Self::Sandbox,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Profiles => "App Profiles",
            Self::Macros => "Macros",
            Self::Sandbox => "Sandbox",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    SelectPage(Page),
    Bridge(BridgeEvent),
    SystemThemeChanged(iced::theme::Mode),
    SetLiveEngine(Option<String>),
    ReloadConfig,
    ToggleHotkeyRecording,
    SelectHotkeyPreset(String),
    ToggleEngine {
        engine_id: String,
        enabled: bool,
    },
    SetStrictUndo(bool),
    SetDefaultProfile(AppProfile),
    SetBrowserSafeStrategy(BrowserSafeStrategy),
    SetThemePreference(ThemePreference),
    SetShowModePopup(bool),
    SetShowModePopupOnFocusChange(bool),
    SelectProfileTab(AppProfile),
    ProfileSearchChanged(String),
    ProfilePatternInputChanged(String),
    AddProfilePattern,
    RemoveProfilePattern {
        pattern: String,
        profile: AppProfile,
    },
    MergeOfficeProfiles,
    ToggleWindowPicker,
    RefreshWindowPicker,
    AssignWindowProfile {
        app_id: String,
        profile: AppProfile,
    },
    MacroTriggerChanged(String),
    MacroReplacementAction(text_editor::Action),
    MacroSearchChanged(String),
    EditMacro(String),
    ClearMacroEditor,
    SaveMacro,
    RemoveMacro(String),
    ApplyOfficeStarterMacros,
    ExportMacrosClipboard,
    ImportMacrosClipboard,
    ImportMacrosClipboardLoaded(Option<String>),
    SandboxEditorAction(text_editor::Action),
    ClearSandbox,
    SelectTraceEngine(String),
    TraceInputChanged(String),
    RunTraceSimulate,
    RefreshDiagnostics,
    OpenConfig,
    CopyDiagnostics,
    RestartDaemon,
    RestartDaemonFinished(bool),
    KeyPressed {
        key: Key,
        location: Location,
        modifiers: Modifiers,
    },
    KeyReleased {
        key: Key,
        location: Location,
    },
    Tick,
}

pub struct VinputApp {
    pub socket_path: PathBuf,
    pub config_path: PathBuf,
    pub prefs_path: PathBuf,
    pub page: Page,
    pub config: DaemonConfig,
    pub live_state: Option<IpcStateEvent>,
    pub gui_prefs: GuiPrefs,
    pub system_dark: bool,
    pub recorder: ShortcutRecorder,
    pub recorder_preview: Vec<String>,
    pub recorder_started_at: Option<Instant>,
    pub capture_lease: SharedCaptureLease,
    pub hotkey_advisory: Option<String>,
    pub niri_conflict: Option<String>,
    pub selected_profile_tab: AppProfile,
    pub profile_search: String,
    pub profile_new_pattern: String,
    pub window_picker_open: bool,
    pub open_windows: Vec<OpenWindow>,
    pub macro_trigger_input: String,
    pub macro_replacement_editor: text_editor::Content,
    pub macro_search: String,
    pub sandbox_editor: text_editor::Content,
    pub trace_engine: String,
    pub trace_input: String,
    pub trace_output: String,
    pub diagnostics: DiagnosticsSnapshot,
    pub toast: Option<(String, Instant)>,
}

impl VinputApp {
    pub fn boot(socket: Option<PathBuf>, initial_page: Page) -> (Self, Task<Message>) {
        let socket_path = socket.unwrap_or_else(default_socket_path);
        let config_path = default_config_path().unwrap_or_else(|| PathBuf::from("config.toml"));
        let prefs_path = gui_prefs_path_for_config(Some(&config_path));
        let config = load_config(Some(&config_path)).unwrap_or_default();
        let gui_prefs = load_gui_prefs(Some(&prefs_path));
        let niri_conflict = find_niri_hotkey_conflict(&config.toggle_hotkey, None);
        let diagnostics = collect_diagnostics(Some(&socket_path), Some(&config_path));

        let app = Self {
            socket_path,
            config_path,
            prefs_path,
            page: initial_page,
            config,
            live_state: None,
            gui_prefs,
            system_dark: false,
            recorder: ShortcutRecorder::default(),
            recorder_preview: Vec::new(),
            recorder_started_at: None,
            capture_lease: Arc::new(HotkeyCaptureLease::default()),
            hotkey_advisory: None,
            niri_conflict,
            selected_profile_tab: AppProfile::AutoEn,
            profile_search: String::new(),
            profile_new_pattern: String::new(),
            window_picker_open: false,
            open_windows: Vec::new(),
            macro_trigger_input: String::new(),
            macro_replacement_editor: text_editor::Content::new(),
            macro_search: String::new(),
            sandbox_editor: text_editor::Content::new(),
            trace_engine: ENGINE_VI_TELEX.to_string(),
            trace_input: String::new(),
            trace_output: String::new(),
            diagnostics,
            toast: None,
        };

        (app, Task::none())
    }

    pub fn is_dark(&self) -> bool {
        match self.gui_prefs.theme {
            ThemePreference::Dark => true,
            ThemePreference::Light => false,
            ThemePreference::System => self.system_dark,
        }
    }

    pub fn theme(&self) -> Theme {
        iced_theme(self.is_dark())
    }

    pub fn resolved_active_engine(&self) -> Option<String> {
        let st = self.live_state.as_ref()?;
        if let Some(engine) = &st.active_engine
            && !engine.is_empty()
        {
            return Some(engine.clone());
        }
        if st.enabled {
            return Some(ENGINE_VI_TELEX.to_string());
        }
        None
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn stop_recording(&mut self) {
        if self.recorder.is_active() {
            let _ = self.recorder.cancel();
        }
        self.recorder_preview.clear();
        self.recorder_started_at = None;
        self.capture_lease.release();
    }

    fn send_ipc_checked(socket_path: &Path, cmd: &IpcCommand) -> Result<(), String> {
        let line = send_command(socket_path, cmd).map_err(|err| err.to_string())?;
        if let Ok(reply) = serde_json::from_str::<IpcErrorReply>(&line)
            && !reply.ok
        {
            return Err(reply.error);
        }
        Ok(())
    }

    fn persist_and_reload<F>(&mut self, mutate: F, toast_msg: &str)
    where
        F: FnOnce(&mut DaemonConfig),
    {
        match update_config_atomic(&self.config_path, &self.config, mutate) {
            Ok(updated) => {
                self.config = updated;
                self.niri_conflict = find_niri_hotkey_conflict(&self.config.toggle_hotkey, None);
                let _ = Self::send_ipc_checked(&self.socket_path, &IpcCommand::ReloadConfig);
                self.show_toast(toast_msg);
            }
            Err(err) => {
                self.show_toast(format!("Failed to save config: {err}"));
            }
        }
    }

    fn apply_toggle_hotkey(&mut self, hotkey: ToggleHotkey) {
        let hotkey_str = hotkey.to_string();
        let label = hotkey.display_label();
        self.hotkey_advisory = None;
        self.niri_conflict = find_niri_hotkey_conflict(&hotkey, None);

        match Self::send_ipc_checked(
            &self.socket_path,
            &IpcCommand::SetToggleHotkey {
                hotkey: hotkey_str.clone(),
                persist: true,
            },
        ) {
            Ok(()) => {
                self.config.toggle_hotkey = hotkey;
                self.show_toast(format!("Shortcut updated to {label}"));
                return;
            }
            Err(_) if self.live_state.is_some() => {
                self.show_toast("Daemon rejected shortcut update");
                return;
            }
            Err(_) => {}
        }

        self.persist_and_reload(
            move |cfg| cfg.toggle_hotkey = hotkey,
            &format!("Shortcut saved as {label} (daemon offline)"),
        );
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SelectPage(page) => {
                if self.recorder.is_active() {
                    self.stop_recording();
                }
                self.page = page;
                if page == Page::Sandbox {
                    self.diagnostics =
                        collect_diagnostics(Some(&self.socket_path), Some(&self.config_path));
                }
                Task::none()
            }
            Message::Bridge(BridgeEvent::State(ev)) => {
                if let Ok(parsed) = ToggleHotkey::parse(&ev.toggle_hotkey)
                    && parsed != self.config.toggle_hotkey
                {
                    self.config.toggle_hotkey = parsed;
                    self.niri_conflict =
                        find_niri_hotkey_conflict(&self.config.toggle_hotkey, None);
                }
                if !ev.enabled_engines.is_empty() {
                    self.config.enabled_engines = ev.enabled_engines.clone();
                }
                self.config.restore_double_tone_undo = ev.restore_double_tone_undo;
                self.live_state = Some(*ev);
                Task::none()
            }
            Message::Bridge(BridgeEvent::Offline) => {
                self.live_state = None;
                Task::none()
            }
            Message::Bridge(BridgeEvent::ConfigFileChanged) => {
                if let Ok(reloaded) = load_config(Some(&self.config_path)) {
                    self.config = reloaded;
                    self.niri_conflict =
                        find_niri_hotkey_conflict(&self.config.toggle_hotkey, None);
                }
                Task::none()
            }
            Message::SystemThemeChanged(mode) => {
                self.system_dark = matches!(mode, iced::theme::Mode::Dark);
                Task::none()
            }
            Message::SetLiveEngine(engine) => {
                if let Err(err) =
                    Self::send_ipc_checked(&self.socket_path, &IpcCommand::SetActiveEngine { engine })
                {
                    if self.live_state.is_some() {
                        self.show_toast(format!("Failed to switch mode: {err}"));
                    } else {
                        self.show_toast("Daemon is offline");
                    }
                }
                Task::none()
            }
            Message::ReloadConfig => {
                if let Ok(reloaded) = load_config(Some(&self.config_path)) {
                    self.config = reloaded;
                    self.niri_conflict =
                        find_niri_hotkey_conflict(&self.config.toggle_hotkey, None);
                }
                match Self::send_ipc_checked(&self.socket_path, &IpcCommand::ReloadConfig) {
                    Ok(()) => self.show_toast("Configuration reloaded"),
                    Err(err) if self.live_state.is_some() => {
                        self.show_toast(format!("Reload failed: {err}"))
                    }
                    Err(_) => self.show_toast("Reloaded local config (daemon offline)"),
                }
                Task::none()
            }
            Message::ToggleHotkeyRecording => {
                if self.recorder.is_active() {
                    self.stop_recording();
                    self.hotkey_advisory = None;
                } else {
                    self.hotkey_advisory = None;
                    self.recorder_preview.clear();
                    self.recorder.start();
                    self.recorder_started_at = Some(Instant::now());
                    let _ = self.capture_lease.acquire(&self.socket_path);
                }
                Task::none()
            }
            Message::SelectHotkeyPreset(raw) => {
                self.stop_recording();
                match ToggleHotkey::parse(&raw) {
                    Ok(hk) => self.apply_toggle_hotkey(hk),
                    Err(err) => self.hotkey_advisory = Some(err),
                }
                Task::none()
            }
            Message::ToggleEngine { engine_id, enabled } => {
                match toggle_enabled_engine(&self.config.enabled_engines, &engine_id, enabled) {
                    Ok(next) => {
                        match Self::send_ipc_checked(
                            &self.socket_path,
                            &IpcCommand::SetEnabledEngines {
                                engines: next.clone(),
                                persist: true,
                            },
                        ) {
                            Ok(()) => {
                                self.config.enabled_engines = next;
                                self.show_toast("Input languages updated");
                            }
                            Err(err) if self.live_state.is_some() => {
                                self.show_toast(format!("Failed to update languages: {err}"));
                            }
                            Err(_) => {
                                self.persist_and_reload(
                                    move |cfg| {
                                        let _ = cfg.set_enabled_engines(next);
                                    },
                                    "Input languages saved (daemon offline)",
                                );
                            }
                        }
                    }
                    Err(err) => self.show_toast(err),
                }
                Task::none()
            }
            Message::SetStrictUndo(strict_enabled) => {
                let restore = restore_double_tone_for_strict_undo(strict_enabled);
                match Self::send_ipc_checked(
                    &self.socket_path,
                    &IpcCommand::SetRestoreDoubleToneUndo {
                        enabled: restore,
                        persist: true,
                    },
                ) {
                    Ok(()) => {
                        self.config.restore_double_tone_undo = restore;
                        self.show_toast(if strict_enabled {
                            "Strict Telex Undo enabled"
                        } else {
                            "Strict Telex Undo disabled"
                        });
                    }
                    Err(err) if self.live_state.is_some() => {
                        self.show_toast(format!("Failed to update setting: {err}"));
                    }
                    Err(_) => {
                        self.persist_and_reload(
                            move |cfg| cfg.restore_double_tone_undo = restore,
                            "Typing preference saved",
                        );
                    }
                }
                Task::none()
            }
            Message::SetDefaultProfile(profile) => {
                self.persist_and_reload(
                    move |cfg| cfg.default_profile = profile,
                    "Default profile updated",
                );
                Task::none()
            }
            Message::SetBrowserSafeStrategy(strategy) => {
                self.persist_and_reload(
                    move |cfg| cfg.browser_safe_strategy = strategy,
                    "Browser-Safe strategy updated",
                );
                Task::none()
            }
            Message::SetThemePreference(pref) => {
                self.gui_prefs.theme = pref;
                if let Err(err) = save_gui_prefs_atomic(self.gui_prefs, Some(&self.prefs_path)) {
                    self.show_toast(format!("Failed to save theme: {err}"));
                }
                Task::none()
            }
            Message::SetShowModePopup(enabled) => {
                self.gui_prefs.show_mode_popup = enabled;
                if let Err(err) = save_gui_prefs_atomic(self.gui_prefs, Some(&self.prefs_path)) {
                    self.show_toast(format!("Failed to save overlay preference: {err}"));
                } else {
                    self.show_toast(if enabled {
                        "Mode popup overlay enabled"
                    } else {
                        "Mode popup overlay muted"
                    });
                }
                Task::none()
            }
            Message::SetShowModePopupOnFocusChange(enabled) => {
                self.gui_prefs.show_mode_popup_on_focus_change = enabled;
                if let Err(err) = save_gui_prefs_atomic(self.gui_prefs, Some(&self.prefs_path)) {
                    self.show_toast(format!("Failed to save overlay preference: {err}"));
                } else {
                    self.show_toast(if enabled {
                        "Window-switch badge enabled"
                    } else {
                        "Window-switch badge disabled"
                    });
                }
                Task::none()
            }
            Message::SelectProfileTab(profile) => {
                self.selected_profile_tab = profile;
                Task::none()
            }
            Message::ProfileSearchChanged(val) => {
                self.profile_search = val;
                Task::none()
            }
            Message::ProfilePatternInputChanged(val) => {
                self.profile_new_pattern = val;
                Task::none()
            }
            Message::AddProfilePattern => {
                let raw = self.profile_new_pattern.clone();
                let target_profile = self.selected_profile_tab;
                match validate_app_pattern(&raw) {
                    Ok(clean) => {
                        self.profile_new_pattern.clear();
                        self.persist_and_reload(
                            move |cfg| {
                                cfg.set_app_profile(&clean, target_profile);
                            },
                            "App pattern added",
                        );
                    }
                    Err(err) => self.show_toast(err),
                }
                Task::none()
            }
            Message::RemoveProfilePattern { pattern, profile } => {
                self.persist_and_reload(
                    move |cfg| {
                        remove_app_pattern(cfg, &pattern, profile);
                    },
                    "App pattern removed",
                );
                Task::none()
            }
            Message::MergeOfficeProfiles => {
                let mut probe = self.config.clone();
                let added = probe.merge_office_browser_safe_defaults();
                if added == 0 {
                    self.show_toast("All office & browser defaults are already present");
                } else {
                    self.persist_and_reload(
                        |cfg| {
                            cfg.merge_office_browser_safe_defaults();
                        },
                        &format!("Added {added} office/browser defaults"),
                    );
                }
                Task::none()
            }
            Message::ToggleWindowPicker => {
                self.window_picker_open = !self.window_picker_open;
                if self.window_picker_open {
                    self.open_windows = list_open_windows(Some(&self.socket_path));
                }
                Task::none()
            }
            Message::RefreshWindowPicker => {
                self.open_windows = list_open_windows(Some(&self.socket_path));
                Task::none()
            }
            Message::AssignWindowProfile { app_id, profile } => {
                let app_clone = app_id.clone();
                match Self::send_ipc_checked(
                    &self.socket_path,
                    &IpcCommand::SetAppProfile {
                        app_id: app_clone.clone(),
                        profile,
                        persist: true,
                    },
                ) {
                    Ok(()) => {
                        self.config.set_app_profile(&app_clone, profile);
                        self.show_toast(format!("Assigned {app_clone}"));
                    }
                    Err(err) if self.live_state.is_some() => {
                        self.show_toast(format!("Failed to assign profile: {err}"));
                    }
                    Err(_) => {
                        self.persist_and_reload(
                            move |cfg| {
                                cfg.set_app_profile(&app_clone, profile);
                            },
                            &format!("Assigned {app_id}"),
                        );
                    }
                }
                Task::none()
            }
            Message::MacroTriggerChanged(val) => {
                self.macro_trigger_input = val;
                Task::none()
            }
            Message::MacroReplacementAction(action) => {
                self.macro_replacement_editor.perform(action);
                Task::none()
            }
            Message::MacroSearchChanged(val) => {
                self.macro_search = val;
                Task::none()
            }
            Message::EditMacro(trigger) => {
                if let Some((k, v)) = self
                    .config
                    .macros
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&trigger))
                {
                    self.macro_trigger_input = k.clone();
                    self.macro_replacement_editor = text_editor::Content::with_text(v);
                }
                Task::none()
            }
            Message::ClearMacroEditor => {
                self.macro_trigger_input.clear();
                self.macro_replacement_editor = text_editor::Content::new();
                Task::none()
            }
            Message::SaveMacro => {
                let trig = self.macro_trigger_input.clone();
                let repl = self.macro_replacement_editor.text();
                let mut probe = self.config.clone();
                match set_macro(&mut probe, &trig, &repl) {
                    Ok((clean_t, _)) => {
                        self.macro_trigger_input.clear();
                        self.macro_replacement_editor = text_editor::Content::new();
                        self.persist_and_reload(
                            move |cfg| {
                                let _ = set_macro(cfg, &trig, &repl);
                            },
                            &format!("Saved macro '{clean_t}'"),
                        );
                    }
                    Err(err) => self.show_toast(err),
                }
                Task::none()
            }
            Message::RemoveMacro(trigger) => {
                let t_clone = trigger.clone();
                self.persist_and_reload(
                    move |cfg| {
                        remove_macro(cfg, &t_clone);
                    },
                    &format!("Removed macro '{trigger}'"),
                );
                Task::none()
            }
            Message::ApplyOfficeStarterMacros => {
                let mut probe = self.config.clone();
                let added = merge_office_starter_macros(&mut probe);
                if added == 0 {
                    self.show_toast("All Office Starter Pack macros are already present");
                } else {
                    self.persist_and_reload(
                        |cfg| {
                            merge_office_starter_macros(cfg);
                        },
                        &format!("Added {added} Office Starter macros"),
                    );
                }
                Task::none()
            }
            Message::ExportMacrosClipboard => {
                if self.config.macros.is_empty() {
                    self.show_toast("No macros to export");
                    return Task::none();
                }
                let text = export_macros_text(&self.config);
                let count = self.config.macros.len();
                self.show_toast(format!("Copied {count} macros to clipboard"));
                iced::clipboard::write(text)
            }
            Message::ImportMacrosClipboard => {
                iced::clipboard::read().map(Message::ImportMacrosClipboardLoaded)
            }
            Message::ImportMacrosClipboardLoaded(raw_opt) => {
                let Some(raw) = raw_opt else {
                    self.show_toast("Clipboard is empty");
                    return Task::none();
                };
                let parsed = parse_import_macros(&raw);
                if parsed.is_empty() {
                    self.show_toast("No valid trigger:replacement or TOML macros found in clipboard");
                    return Task::none();
                }
                let count = parsed.len();
                self.persist_and_reload(
                    move |cfg| {
                        for (t, r) in parsed {
                            let _ = set_macro(cfg, &t, &r);
                        }
                    },
                    &format!("Imported {count} macros from clipboard"),
                );
                Task::none()
            }
            Message::SandboxEditorAction(action) => {
                self.sandbox_editor.perform(action);
                Task::none()
            }
            Message::ClearSandbox => {
                self.sandbox_editor = text_editor::Content::new();
                Task::none()
            }
            Message::SelectTraceEngine(engine) => {
                self.trace_engine = engine;
                Task::none()
            }
            Message::TraceInputChanged(val) => {
                self.trace_input = val;
                Task::none()
            }
            Message::RunTraceSimulate => {
                match simulate_in_process(&self.trace_engine, &self.trace_input, &self.config) {
                    Ok(out) => self.trace_output = out,
                    Err(err) => self.trace_output = format!("Error: {err}"),
                }
                Task::none()
            }
            Message::RefreshDiagnostics => {
                self.diagnostics =
                    collect_diagnostics(Some(&self.socket_path), Some(&self.config_path));
                self.show_toast("System health refreshed");
                Task::none()
            }
            Message::OpenConfig => {
                let target = if self.config_path.exists() {
                    self.config_path.clone()
                } else {
                    self.config_path
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| self.config_path.clone())
                };
                match Command::new("xdg-open").arg(&target).spawn() {
                    Ok(mut child) => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    Err(err) => {
                        self.show_toast(format!("Could not open config: {err}"));
                    }
                }
                Task::none()
            }
            Message::CopyDiagnostics => {
                self.diagnostics =
                    collect_diagnostics(Some(&self.socket_path), Some(&self.config_path));
                let report = format_diagnostics_text(
                    &self.diagnostics,
                    self.live_state.as_ref(),
                    &self.config.toggle_hotkey,
                );
                self.show_toast("Diagnostics copied to clipboard");
                iced::clipboard::write(report)
            }
            Message::RestartDaemon => {
                self.show_toast("Restarting daemon & tray services...");
                Task::perform(
                    async {
                        Command::new("systemctl")
                            .args(["--user", "restart", DAEMON_UNIT, TRAY_UNIT])
                            .status()
                            .map(|s| s.success())
                            .unwrap_or(false)
                    },
                    Message::RestartDaemonFinished,
                )
            }
            Message::RestartDaemonFinished(ok) => {
                self.diagnostics =
                    collect_diagnostics(Some(&self.socket_path), Some(&self.config_path));
                if ok {
                    self.show_toast("Daemon & tray services restarted");
                } else {
                    self.show_toast("Could not restart systemd user services");
                }
                Task::none()
            }
            Message::KeyPressed {
                key,
                location,
                modifiers,
            } => {
                if !self.recorder.is_active() {
                    return Task::none();
                }
                match self.recorder.on_key_press(&key, location, modifiers) {
                    RecorderOutcome::Preview(caps) => {
                        self.recorder_preview = caps;
                        self.hotkey_advisory = None;
                    }
                    RecorderOutcome::Commit { hotkey, .. } => {
                        self.stop_recording();
                        self.apply_toggle_hotkey(hotkey);
                    }
                    RecorderOutcome::Cancel => {
                        self.stop_recording();
                        self.hotkey_advisory = None;
                    }
                    RecorderOutcome::Error(msg) => {
                        self.hotkey_advisory = Some(msg);
                    }
                    RecorderOutcome::None => {}
                }
                Task::none()
            }
            Message::KeyReleased { key, location } => {
                if !self.recorder.is_active() {
                    return Task::none();
                }
                match self.recorder.on_key_release(&key, location) {
                    RecorderOutcome::Preview(caps) => {
                        self.recorder_preview = caps;
                    }
                    RecorderOutcome::Commit { hotkey, .. } => {
                        self.stop_recording();
                        self.apply_toggle_hotkey(hotkey);
                    }
                    RecorderOutcome::Error(msg) => {
                        self.hotkey_advisory = Some(msg);
                    }
                    RecorderOutcome::Cancel | RecorderOutcome::None => {}
                }
                Task::none()
            }
            Message::Tick => {
                if let Some((_, shown_at)) = &self.toast
                    && shown_at.elapsed() >= Duration::from_millis(2600)
                {
                    self.toast = None;
                }
                if let Some(started) = self.recorder_started_at
                    && started.elapsed() >= Duration::from_secs(15)
                {
                    self.stop_recording();
                    self.hotkey_advisory = Some("Shortcut recording timed out".to_string());
                }
                Task::none()
            }
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            Subscription::run_with(IpcWatchTarget(self.socket_path.clone()), ipc_watch_stream)
                .map(Message::Bridge),
            Subscription::run_with(
                ConfigWatchTarget(self.config_path.clone()),
                config_watch_stream,
            )
            .map(Message::Bridge),
            iced::system::theme_changes().map(Message::SystemThemeChanged),
        ];

        if self.recorder.is_active() {
            subs.push(iced::event::listen_with(|event, _, _| match event {
                Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key,
                    location,
                    modifiers,
                    ..
                }) => Some(Message::KeyPressed {
                    key,
                    location,
                    modifiers,
                }),
                Event::Keyboard(iced::keyboard::Event::KeyReleased { key, location, .. }) => {
                    Some(Message::KeyReleased { key, location })
                }
                _ => None,
            }));
        }

        if self.toast.is_some() || self.recorder.is_active() {
            subs.push(iced::time::every(Duration::from_millis(400)).map(|_| Message::Tick));
        }

        Subscription::batch(subs)
    }

    pub fn view(&self) -> Element<'_, Message> {
        let p = *VinputPalette::for_dark(self.is_dark());
        let sidebar = self.view_sidebar(p);
        let content = self.view_content(p);

        let main_layout = row![sidebar, hairline_v(p), content]
            .width(Length::Fill)
            .height(Length::Fill);

        if let Some((toast_msg, _)) = &self.toast {
            let banner = container(
                container(text(toast_msg.clone()).size(12.5).font(FONT_SEMIBOLD))
                    .padding(Padding::from([8, 14]))
                    .style(toast_style(p)),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .padding(Padding {
                top: 0.0,
                right: 0.0,
                bottom: 18.0,
                left: 216.0,
            });
            stack![main_layout, banner].into()
        } else {
            main_layout.into()
        }
    }

    fn view_sidebar(&self, p: VinputPalette) -> Element<'_, Message> {
        let brand = row![
            brand_logo(),
            column![
                text("VINput").size(14.5).font(FONT_BOLD).color(p.primary_ink),
                text("Wayland Input").size(11).color(p.secondary_ink),
            ]
            .spacing(1),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding(Padding::from([16, 14]));

        let nav_items = [Page::General, Page::Profiles, Page::Macros, Page::Sandbox];
        let mut nav = Column::new().spacing(4).padding(Padding::from([4, 10]));
        for item in nav_items {
            let active = self.page == item;
            let tone = if active {
                ButtonTone::SidebarActive
            } else {
                ButtonTone::SidebarInactive
            };
            let label = text(item.title())
                .size(13)
                .font(if active {
                    FONT_SEMIBOLD
                } else {
                    iced::Font::DEFAULT
                })
                .width(Length::Fill);
            nav = nav.push(
                button(label)
                    .width(Length::Fill)
                    .padding(Padding::from([8, 12]))
                    .style(button_style(p, tone))
                    .on_press(Message::SelectPage(item)),
            );
        }

        let online = self.live_state.is_some();
        let footer = row![
            status_dot(online, p),
            text(if online { "Running" } else { "Offline" })
                .size(12)
                .color(p.secondary_ink),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .padding(Padding::from([14, 16]));

        container(
            column![brand, nav, Space::new().height(Length::Fill), footer]
                .width(Length::Fixed(216.0))
                .height(Length::Fill),
        )
        .width(Length::Fixed(216.0))
        .height(Length::Fill)
        .style(sidebar_style(p))
        .into()
    }

    fn view_header(&self, p: VinputPalette) -> Element<'_, Message> {
        let active_engine = self.resolved_active_engine();
        let online = self.live_state.is_some();

        let mut seg = Row::new().spacing(2).align_y(Alignment::Center);
        let engines: Vec<String> = if self.config.enabled_engines.is_empty() {
            vec![ENGINE_VI_TELEX.to_string()]
        } else {
            self.config.enabled_engines.clone()
        };

        for engine_id in engines {
            let is_active = online && active_engine.as_deref() == Some(engine_id.as_str());
            let tone = if is_active {
                if engine_id == ENGINE_ZH_PINYIN {
                    ButtonTone::SegmentActiveZh
                } else {
                    ButtonTone::SegmentActiveVi
                }
            } else {
                ButtonTone::SegmentInactive
            };
            let badge = engine_short_badge(&engine_id);
            seg = seg.push(
                button(text(badge).size(12).font(FONT_SEMIBOLD))
                    .padding(Padding::from([4, 10]))
                    .style(button_style(p, tone))
                    .on_press(Message::SetLiveEngine(Some(engine_id))),
            );
        }

        let en_active = online && active_engine.is_none();
        seg = seg.push(
            button(text("EN").size(12).font(FONT_SEMIBOLD))
                .padding(Padding::from([4, 10]))
                .style(button_style(
                    p,
                    if en_active {
                        ButtonTone::SegmentActiveNeutral
                    } else {
                        ButtonTone::SegmentInactive
                    },
                ))
                .on_press(Message::SetLiveEngine(None)),
        );

        let switcher = container(seg)
            .padding(3)
            .style(segmented_track_style(p, false));

        let reload_btn = flat_button("Reload", ButtonTone::Secondary, p, Some(Message::ReloadConfig));

        row![
            text(self.page.title())
                .size(14.5)
                .font(FONT_SEMIBOLD)
                .color(p.primary_ink)
                .width(Length::Fill),
            switcher,
            reload_btn,
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding(Padding::from([12, 20]))
        .into()
    }

    fn view_content(&self, p: VinputPalette) -> Element<'_, Message> {
        let page_view = match self.page {
            Page::General => pages::general::view(self, p),
            Page::Profiles => pages::profiles::view(self, p),
            Page::Macros => pages::macros::view(self, p),
            Page::Sandbox => pages::sandbox::view(self, p),
        };

        let body = scrollable(
            container(page_view)
                .padding(Padding::from([16, 20]))
                .width(Length::Fill),
        )
        .style(scrollable_style(p))
        .width(Length::Fill)
        .height(Length::Fill);

        container(column![self.view_header(p), hairline_h(p), body].height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(canvas_style(p))
            .into()
    }
}

pub fn run_app(socket: Option<&Path>, initial_page: GuiPage) -> Result<(), String> {
    let sock = socket.map(Path::to_path_buf);
    let start_page = Page::from_cli(initial_page);
    iced::application(
        move || VinputApp::boot(sock.clone(), start_page),
        VinputApp::update,
        VinputApp::view,
    )
    .title("VINput Settings")
    .theme(VinputApp::theme)
    .subscription(VinputApp::subscription)
    .window(window::Settings {
        size: Size::new(820.0, 560.0),
        min_size: Some(Size::new(660.0, 460.0)),
        platform_specific: window::settings::PlatformSpecific {
            application_id: crate::gui::validation::SETTINGS_APP_ID.to_string(),
            ..Default::default()
        },
        ..Default::default()
    })
    .run()
    .map_err(|err| format!("failed to start VINput GUI: {err}"))
}
