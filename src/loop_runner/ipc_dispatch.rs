use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::config::{DaemonConfig, default_config_path, load_config, update_config_atomic};
use crate::context::WindowContext;
use crate::engines::EngineRegistry;
use crate::hotkey::{HotkeyTracker, ToggleHotkey};
use crate::ipc::{
    IpcCommand, IpcErrorReply, IpcServer, IpcStateEvent, IpcWindowInfo, IpcWindowsReply,
};
use crate::router::{InputRouter, OutputOp};
use crate::types::InputMode;

use super::DaemonStats;

const HOTKEY_CAPTURE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyCaptureLease {
    holder_id: u64,
    expires_at: Instant,
}

impl HotkeyCaptureLease {
    pub fn acquire(holder_id: u64, now: Instant) -> Self {
        Self {
            holder_id,
            expires_at: now + HOTKEY_CAPTURE_TIMEOUT,
        }
    }

    pub const fn holder_id(self) -> u64 {
        self.holder_id
    }

    pub const fn expires_at(self) -> Instant {
        self.expires_at
    }

    pub const fn is_held_by(self, client_id: u64) -> bool {
        self.holder_id == client_id
    }

    pub fn is_expired_or_disconnected(self, now: Instant, ipc_server: &IpcServer) -> bool {
        now >= self.expires_at || !ipc_server.has_client(self.holder_id)
    }
}

pub fn reconcile_hotkey_capture(
    ipc_server: &IpcServer,
    hotkeys: &mut HotkeyTracker,
    hotkey_capture: &mut Option<HotkeyCaptureLease>,
    now: Instant,
) {
    if let Some(lease) = *hotkey_capture
        && lease.is_expired_or_disconnected(now, ipc_server)
    {
        *hotkey_capture = None;
        hotkeys.set_capture_suspended(false);
    }
}

pub(super) fn sync_ipc_state(
    ipc_server: &mut IpcServer,
    context: &WindowContext,
    router: &InputRouter,
    last_state: &mut IpcStateEvent,
) -> bool {
    let candidate = router.candidate_state(context.active_engine());
    let current = IpcStateEvent::from_context_with_candidate(context, candidate);
    if current != *last_state {
        *last_state = current;
        ipc_server.broadcast(last_state);
        true
    } else {
        false
    }
}

fn send_ipc_state(ipc_server: &mut IpcServer, client_id: u64, state: &IpcStateEvent) {
    if let Ok(line) = serde_json::to_string(state) {
        ipc_server.send_to(client_id, &line);
    }
}

fn send_ipc_error(ipc_server: &mut IpcServer, client_id: u64, error: String) {
    let reply = IpcErrorReply::new(error);
    if let Ok(line) = serde_json::to_string(&reply) {
        ipc_server.send_to(client_id, &line);
    }
}

fn resolve_persist_config_path(config_path: Option<&Path>) -> Result<PathBuf, String> {
    config_path
        .map(Path::to_path_buf)
        .or_else(default_config_path)
        .ok_or_else(|| {
            "cannot resolve config file path (XDG_CONFIG_HOME and HOME unset)".to_string()
        })
}

pub struct IpcCommandCtx<'a> {
    pub config_path: Option<&'a Path>,
    pub context: &'a mut WindowContext,
    pub router: &'a mut InputRouter,
    pub hotkeys: &'a mut HotkeyTracker,
    pub hotkey_capture: &'a mut Option<HotkeyCaptureLease>,
    pub pending_candidate_flush: &'a mut Option<Instant>,
    pub ipc_server: &'a mut IpcServer,
    pub last_ipc_state: &'a mut IpcStateEvent,
    pub stats: &'a mut DaemonStats,
    pub pending_ops: &'a mut Vec<OutputOp>,
}

fn persist_config_update(
    client_id: u64,
    ctx: &mut IpcCommandCtx<'_>,
    label: &str,
    mutate: impl FnOnce(&mut DaemonConfig),
) -> bool {
    let target_path = match resolve_persist_config_path(ctx.config_path) {
        Ok(path) => path,
        Err(msg) => {
            eprintln!("warning: ipc failed to persist {label}: {msg}");
            send_ipc_error(ctx.ipc_server, client_id, msg);
            return false;
        }
    };
    if let Err(err) = update_config_atomic(&target_path, ctx.context.config(), mutate) {
        let msg = err.to_string();
        eprintln!("warning: ipc failed to persist {label}: {msg}");
        send_ipc_error(ctx.ipc_server, client_id, msg);
        return false;
    }
    true
}

pub fn handle_ipc_command(
    client_id: u64,
    cmd_res: Result<IpcCommand, String>,
    ctx: &mut IpcCommandCtx<'_>,
) {
    match cmd_res {
        Ok(IpcCommand::GetState) => {
            send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
        }
        Ok(IpcCommand::Toggle) => {
            let prev_engine = ctx.context.active_engine().map(str::to_string);
            let profile = ctx.context.active_profile();
            let new_engine = ctx.context.cycle_active_engine().map(str::to_string);
            *ctx.pending_candidate_flush = None;
            if prev_engine != new_engine {
                ctx.router
                    .deactivate_engine(prev_engine.as_deref(), profile, ctx.pending_ops);
                ctx.stats.toggles += 1;
            }
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
            }
            if prev_engine != new_engine {
                eprintln!(
                    "ipc toggle (#{}): {:?} (app={:?})",
                    ctx.stats.toggles,
                    new_engine.as_deref().unwrap_or("en"),
                    ctx.context.active_app_id()
                );
            }
        }
        Ok(IpcCommand::SetEnabled { enabled }) => {
            let mode = if enabled {
                InputMode::Vietnamese
            } else {
                InputMode::English
            };
            let prev_engine = ctx.context.active_engine().map(str::to_string);
            let profile = ctx.context.active_profile();
            *ctx.pending_candidate_flush = None;
            if ctx.context.set_active_mode(mode) {
                ctx.router
                    .deactivate_engine(prev_engine.as_deref(), profile, ctx.pending_ops);
            }
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SetActiveEngine { engine }) => {
            let prev_engine = ctx.context.active_engine().map(str::to_string);
            let profile = ctx.context.active_profile();
            match ctx.context.set_active_engine(engine.as_deref()) {
                Ok(changed) => {
                    *ctx.pending_candidate_flush = None;
                    if changed {
                        ctx.router.deactivate_engine(
                            prev_engine.as_deref(),
                            profile,
                            ctx.pending_ops,
                        );
                    }
                    if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state)
                    {
                        send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
                    }
                }
                Err(msg) => {
                    send_ipc_error(ctx.ipc_server, client_id, msg);
                }
            }
        }
        Ok(IpcCommand::SetEnabledEngines { engines, persist }) => {
            let normalized = match EngineRegistry::normalize_enabled_engines(&engines) {
                Ok(list) => list,
                Err(msg) => {
                    send_ipc_error(ctx.ipc_server, client_id, msg);
                    return;
                }
            };
            if persist
                && !persist_config_update(client_id, ctx, "enabled_engines", |cfg| {
                    cfg.enabled_engines = normalized.clone();
                })
            {
                return;
            }
            let prev_engine = ctx.context.active_engine().map(str::to_string);
            let profile = ctx.context.active_profile();
            *ctx.pending_candidate_flush = None;
            if ctx.context.set_normalized_enabled_engines(normalized) {
                if prev_engine.as_deref() != ctx.context.active_engine() {
                    ctx.router.deactivate_engine(
                        prev_engine.as_deref(),
                        profile,
                        ctx.pending_ops,
                    );
                }
                ctx.router.reload_from_config(ctx.context.config());
            }
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SelectCandidate { index }) => {
            if !ctx.router.select_candidate(
                ctx.context.active_engine(),
                index,
                ctx.context.active_profile(),
                ctx.pending_ops,
            ) {
                send_ipc_error(
                    ctx.ipc_server,
                    client_id,
                    format!("no candidate available at index {index}"),
                );
                return;
            }
            *ctx.pending_candidate_flush = None;
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::ReloadConfig) => match load_config(ctx.config_path) {
            Ok(new_cfg) => {
                let toggle_hotkey = new_cfg.toggle_hotkey;
                let prev_engine = ctx.context.active_engine().map(str::to_string);
                let prev_profile = ctx.context.active_profile();
                *ctx.pending_candidate_flush = None;
                ctx.context.reload_config(new_cfg);
                if prev_engine.as_deref() != ctx.context.active_engine() {
                    ctx.router.deactivate_engine(
                        prev_engine.as_deref(),
                        prev_profile,
                        ctx.pending_ops,
                    );
                }
                ctx.router.reload_from_config(ctx.context.config());
                ctx.hotkeys.set_toggle_hotkey(toggle_hotkey);
                ctx.stats.config_reloads += 1;
                if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                    send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
                }
                eprintln!("ipc reloaded config (#{})", ctx.stats.config_reloads);
            }
            Err(err) => {
                let msg = err.to_string();
                eprintln!("warning: ipc failed to reload config: {msg}");
                send_ipc_error(ctx.ipc_server, client_id, msg);
            }
        },
        Ok(IpcCommand::SetAppProfile {
            app_id,
            profile,
            persist,
        }) => {
            let trimmed = app_id.trim();
            if trimmed.is_empty() {
                send_ipc_error(
                    ctx.ipc_server,
                    client_id,
                    "app_id must not be empty".to_string(),
                );
                return;
            }
            if persist
                && !persist_config_update(client_id, ctx, "app profile", |cfg| {
                    cfg.set_app_profile(trimmed, profile);
                })
            {
                return;
            }
            let prev_engine = ctx.context.active_engine().map(str::to_string);
            let prev_profile = ctx.context.active_profile();
            if ctx.context.set_app_profile(trimmed, profile) {
                *ctx.pending_candidate_flush = None;
                if prev_engine.as_deref() != ctx.context.active_engine() {
                    ctx.router.deactivate_engine(
                        prev_engine.as_deref(),
                        prev_profile,
                        ctx.pending_ops,
                    );
                } else {
                    ctx.router.flush();
                }
            }
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SetRestoreDoubleToneUndo { enabled, persist }) => {
            if persist
                && !persist_config_update(client_id, ctx, "restore_double_tone_undo", |cfg| {
                    cfg.restore_double_tone_undo = enabled;
                })
            {
                return;
            }
            ctx.context.set_restore_double_tone_undo(enabled);
            ctx.router.sync_settings(ctx.context.config());
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SetToggleHotkey { hotkey, persist }) => {
            let parsed = match ToggleHotkey::parse(&hotkey) {
                Ok(parsed) => parsed,
                Err(msg) => {
                    send_ipc_error(ctx.ipc_server, client_id, msg);
                    return;
                }
            };
            if persist
                && !persist_config_update(client_id, ctx, "toggle_hotkey", |cfg| {
                    cfg.toggle_hotkey = parsed;
                })
            {
                return;
            }
            ctx.context.set_toggle_hotkey(parsed);
            ctx.hotkeys.set_toggle_hotkey(parsed);
            if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::SetHotkeyCapture { active }) => {
            if active {
                *ctx.hotkey_capture = Some(HotkeyCaptureLease::acquire(client_id, Instant::now()));
                ctx.hotkeys.set_capture_suspended(true);
                *ctx.pending_candidate_flush = None;
                ctx.router.flush();
                if !sync_ipc_state(ctx.ipc_server, ctx.context, ctx.router, ctx.last_ipc_state) {
                    send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
                }
            } else {
                if ctx
                    .hotkey_capture
                    .is_some_and(|lease| lease.is_held_by(client_id))
                {
                    *ctx.hotkey_capture = None;
                    ctx.hotkeys.set_capture_suspended(false);
                }
                send_ipc_state(ctx.ipc_server, client_id, ctx.last_ipc_state);
            }
        }
        Ok(IpcCommand::ListWindows) => {
            let reply = IpcWindowsReply {
                windows: ctx
                    .context
                    .list_windows()
                    .into_iter()
                    .map(|win| IpcWindowInfo {
                        id: win.id.0,
                        app_id: win.app_id,
                        title: win.title,
                        is_focused: win.is_focused,
                    })
                    .collect(),
            };
            if let Ok(json) = serde_json::to_string(&reply) {
                ctx.ipc_server.send_to(client_id, &json);
            }
        }
        Err(msg) => {
            send_ipc_error(ctx.ipc_server, client_id, msg);
        }
    }
}
