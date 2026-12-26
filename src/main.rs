use std::env;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use wayland_vinput::cli::{Command, GuiPage, parse_args, usage};
use wayland_vinput::config::load_config;
use wayland_vinput::engine::{BackspaceOutcome, TelexEngine, TextDiff};
use wayland_vinput::engines::zh_pinyin::ZhPinyinEngine;
use wayland_vinput::engines::{
    CandidateState, ENGINE_VI_TELEX, ENGINE_ZH_PINYIN, EngineAction, EngineKey, EngineRegistry,
    InputEngine,
};
use wayland_vinput::injector::keymap::build_xkb_keymap;
use wayland_vinput::injector::virtual_kb::VirtualKeyboard;
use wayland_vinput::installer::{InstallOptions, UninstallOptions, install_user, uninstall_user};
use wayland_vinput::ipc::{
    IpcCommand, IpcErrorReply, default_socket_path, fetch_status, ignore_sigpipe, send_command,
    watch_events,
};
use wayland_vinput::loop_runner::{run_daemon, run_passthrough};
use wayland_vinput::tray::run_tray;

const BENCH_WORD: &str = "tưởng";

fn percentile(sorted: &[u128], pct: usize) -> u128 {
    let rank = (sorted.len() * pct).div_ceil(100).saturating_sub(1);
    sorted[rank.min(sorted.len() - 1)]
}

fn format_ipc_error(sock: &Path, err: &io::Error) -> String {
    format!("IPC error ({}): {err}", sock.display())
}

fn run_ipc_command(socket: Option<PathBuf>, cmd: &IpcCommand) -> Result<(), String> {
    let sock = socket.unwrap_or_else(default_socket_path);
    let line = send_command(&sock, cmd).map_err(|err| format_ipc_error(&sock, &err))?;
    println!("{line}");
    if let Ok(reply) = serde_json::from_str::<IpcErrorReply>(&line)
        && !reply.ok
    {
        return Err(reply.error);
    }
    Ok(())
}

fn run(cmd: Command) -> Result<(), String> {
    match cmd {
        Command::Help => {
            println!("{}", usage());
            Ok(())
        }
        Command::Daemon {
            config,
            socket,
            stats,
            duration_secs,
        } => {
            let result = run_daemon(
                config.as_deref(),
                socket.as_deref(),
                stats,
                duration_secs.map(Duration::from_secs),
            )
            .map_err(|e| e.to_string())?;
            println!(
                "daemon summary: key_events={} vk_diffs={} vk_taps={} unicode_commits={} uinput_events={} pointer_flushes={} toggles={} focus_changes={} config_reloads={} emergency_exit={}",
                result.key_events,
                result.vk_diffs,
                result.vk_taps,
                result.unicode_commits,
                result.uinput_events,
                result.pointer_flushes,
                result.toggles,
                result.focus_changes,
                result.config_reloads,
                result.emergency_exit,
            );
            if stats && !result.latencies_ns.is_empty() {
                let mut sorted_us: Vec<u128> = result
                    .latencies_ns
                    .iter()
                    .map(|&ns| ns / 1_000)
                    .collect();
                sorted_us.sort_unstable();
                println!(
                    "daemon latency ({} samples): min={} us p50={} us p95={} us p99={} us max={} us",
                    sorted_us.len(),
                    sorted_us[0],
                    percentile(&sorted_us, 50),
                    percentile(&sorted_us, 95),
                    percentile(&sorted_us, 99),
                    sorted_us[sorted_us.len() - 1]
                );
            }
            Ok(())
        }
        Command::Status { socket } => {
            let sock = socket.unwrap_or_else(default_socket_path);
            let line = fetch_status(&sock).map_err(|err| format_ipc_error(&sock, &err))?;
            println!("{line}");
            Ok(())
        }
        Command::Toggle { socket } => run_ipc_command(socket, &IpcCommand::Toggle),
        Command::On { socket } => run_ipc_command(socket, &IpcCommand::SetEnabled { enabled: true }),
        Command::Off { socket } => {
            run_ipc_command(socket, &IpcCommand::SetEnabled { enabled: false })
        }
        Command::Reload { socket } => run_ipc_command(socket, &IpcCommand::ReloadConfig),
        Command::Tray { socket } => run_tray(socket.as_deref()).map_err(|err| err.to_string()),
        Command::Gui { socket, page } => run_gui(socket.as_deref(), page),
        Command::Install { skip_systemd } => {
            let msg = install_user(&InstallOptions {
                skip_systemd,
                ..Default::default()
            })?;
            println!("{msg}");
            Ok(())
        }
        Command::Uninstall {
            purge_config,
            skip_systemd,
        } => {
            let msg = uninstall_user(&UninstallOptions {
                purge_config,
                skip_systemd,
                ..Default::default()
            })?;
            println!("{msg}");
            Ok(())
        }
        Command::Watch { socket } => {
            ignore_sigpipe();
            let sock = socket.unwrap_or_else(default_socket_path);
            let stdout = io::stdout();
            let mut out = stdout.lock();
            match watch_events(&sock, |line| {
                writeln!(out, "{line}")?;
                out.flush()
            }) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(()),
                Err(err) => Err(format_ipc_error(&sock, &err)),
            }
        }
        Command::DumpXkb => {
            print!("{}", build_xkb_keymap());
            Ok(())
        }
        Command::PocType {
            text,
            delay_ms,
            backspaces,
        } => {
            let (mut vk, upload_dur) = VirtualKeyboard::connect().map_err(|e| e.to_string())?;
            println!("keymap upload: {} us", upload_dur.as_micros());
            if delay_ms > 0 {
                thread::sleep(Duration::from_millis(delay_ms));
            }
            let start = Instant::now();
            vk.emit_diff(backspaces, &text)
                .map_err(|e| e.to_string())?;
            vk.roundtrip().map_err(|e| e.to_string())?;
            let elapsed = start.elapsed();
            println!(
                "emitted {} backspaces + {} chars in {} us",
                backspaces,
                text.chars().count(),
                elapsed.as_micros()
            );
            Ok(())
        }
        Command::BenchVk { iters, delay_ms } => {
            let (mut vk, upload_dur) = VirtualKeyboard::connect().map_err(|e| e.to_string())?;
            println!("keymap upload: {} us", upload_dur.as_micros());
            if delay_ms > 0 {
                thread::sleep(Duration::from_millis(delay_ms));
            }

            let word_len = BENCH_WORD.chars().count();
            let mut samples_us = Vec::with_capacity(iters);

            for idx in 0..iters {
                let backspaces = if idx == 0 { 0 } else { word_len };
                let start = Instant::now();
                vk.emit_diff(backspaces, BENCH_WORD)
                    .map_err(|e| e.to_string())?;
                vk.roundtrip().map_err(|e| e.to_string())?;
                samples_us.push(start.elapsed().as_micros());
            }

            vk.emit_diff(word_len, "").map_err(|e| e.to_string())?;
            vk.roundtrip().map_err(|e| e.to_string())?;

            samples_us.sort_unstable();
            println!(
                "bench_vk ({iters} iters of \"{BENCH_WORD}\"): min={} us p50={} us p95={} us max={} us",
                samples_us[0],
                percentile(&samples_us, 50),
                percentile(&samples_us, 95),
                samples_us[samples_us.len() - 1]
            );
            Ok(())
        }
        Command::PassthroughTest {
            stats,
            duration_secs,
        } => {
            let result = run_passthrough(stats, duration_secs.map(Duration::from_secs))
                .map_err(|e| e.to_string())?;
            println!(
                "passthrough summary: key_events={} pointer_flushes={} toggles={} emergency_exit={}",
                result.key_events, result.pointer_flushes, result.toggles, result.emergency_exit
            );
            if stats && !result.latencies_ns.is_empty() {
                let mut sorted_us: Vec<u128> = result
                    .latencies_ns
                    .iter()
                    .map(|&ns| ns / 1_000)
                    .collect();
                sorted_us.sort_unstable();
                println!(
                    "passthrough latency ({} samples): min={} us p50={} us p95={} us p99={} us max={} us",
                    sorted_us.len(),
                    sorted_us[0],
                    percentile(&sorted_us, 50),
                    percentile(&sorted_us, 95),
                    percentile(&sorted_us, 99),
                    sorted_us[sorted_us.len() - 1]
                );
            }
            Ok(())
        }
        Command::Simulate { keystrokes, engine } => run_simulate(&keystrokes, &engine),
    }
}

fn apply_diff(screen: &mut String, diff: &TextDiff) {
    for _ in 0..diff.backspaces {
        screen.pop();
    }
    screen.push_str(&diff.text);
}

fn run_simulate(keystrokes: &str, engine_id: &str) -> Result<(), String> {
    let cfg = load_config(None).unwrap_or_default();
    match engine_id {
        ENGINE_VI_TELEX => {
            run_simulate_telex(
                keystrokes,
                TelexEngine::with_options(cfg.macro_table(), cfg.restore_double_tone_undo),
            );
            Ok(())
        }
        ENGINE_ZH_PINYIN => {
            run_simulate_zh_pinyin(keystrokes);
            Ok(())
        }
        other => Err(format!(
            "unknown input engine '{other}' (available: {})",
            EngineRegistry::known_ids().join(", ")
        )),
    }
}

fn run_simulate_telex(keystrokes: &str, mut engine: TelexEngine) {
    let mut screen = String::new();
    let mut rest = keystrokes;

    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<BS>") {
            rest = after;
            handle_sim_backspace(&mut engine, &mut screen);
            continue;
        }
        let mut chars = rest.chars();
        let ch = chars.next().expect("non-empty slice");
        rest = chars.as_str();

        if ch == '\x08' {
            handle_sim_backspace(&mut engine, &mut screen);
            continue;
        }

        let diff = engine.feed_char(ch);
        apply_diff(&mut screen, &diff);
        println!(
            "key={:?} bs={} text={:?} -> {:?}",
            ch, diff.backspaces, diff.text, screen
        );
    }

    println!("final: {screen}");
}

fn next_sim_token(rest: &str) -> (EngineKey, String, Option<char>, &str) {
    const NAMED_TOKENS: [(&str, EngineKey, Option<char>); 10] = [
        ("<BS>", EngineKey::Backspace, None),
        ("<ESC>", EngineKey::Escape, None),
        ("<ENTER>", EngineKey::Enter { shift: false }, Some('\n')),
        ("<TAB>", EngineKey::Tab { shift: false }, Some('\t')),
        ("<PGUP>", EngineKey::PageUp, None),
        ("<PGDN>", EngineKey::PageDown, None),
        ("<UP>", EngineKey::Up, None),
        ("<DOWN>", EngineKey::Down, None),
        ("<LEFT>", EngineKey::Left, None),
        ("<RIGHT>", EngineKey::Right, None),
    ];
    for (prefix, key, passthrough) in NAMED_TOKENS {
        if let Some(after) = rest.strip_prefix(prefix) {
            return (key, prefix.to_string(), passthrough, after);
        }
    }

    let mut chars = rest.chars();
    let ch = chars.next().expect("non-empty slice");
    let after = chars.as_str();
    match ch {
        '\x08' => (EngineKey::Backspace, "<BS>".to_string(), None, after),
        '\x1b' => (EngineKey::Escape, "<ESC>".to_string(), None, after),
        '\n' | '\r' => (
            EngineKey::Enter { shift: false },
            "<ENTER>".to_string(),
            Some('\n'),
            after,
        ),
        '\t' => (
            EngineKey::Tab { shift: false },
            "<TAB>".to_string(),
            Some('\t'),
            after,
        ),
        ' ' => (EngineKey::Space, format!("{ch:?}"), Some(' '), after),
        other => (EngineKey::Char(other), format!("{other:?}"), Some(other), after),
    }
}

fn format_candidates_summary(state: &CandidateState) -> String {
    let items: Vec<String> = state
        .candidates
        .iter()
        .enumerate()
        .map(|(idx, cand)| {
            if idx == state.selected {
                format!("[{}:{}]", idx + 1, cand)
            } else {
                format!("{}:{}", idx + 1, cand)
            }
        })
        .collect();
    if state.total_pages > 0 {
        format!(
            "preedit={:?} page={}/{} ({})",
            state.preedit,
            state.page + 1,
            state.total_pages,
            items.join(" ")
        )
    } else {
        format!("preedit={:?} (no candidates)", state.preedit)
    }
}

fn run_simulate_zh_pinyin(keystrokes: &str) {
    let mut engine = ZhPinyinEngine::new();
    let mut screen = String::new();
    let mut rest = keystrokes;

    while !rest.is_empty() {
        let (key, label, passthrough_ch, after) = next_sim_token(rest);
        rest = after;

        let action = engine.handle_key(key);
        let mut action_desc = String::new();
        match action {
            EngineAction::CommitUnicode(text) => {
                screen.push_str(&text);
                action_desc = format!("commit={text:?}");
            }
            EngineAction::EmitDiff(diff) => {
                apply_diff(&mut screen, &diff);
                action_desc = format!("bs={} text={:?}", diff.backspaces, diff.text);
            }
            EngineAction::EmitDiffAndKeyTap { diff, .. } => {
                apply_diff(&mut screen, &diff);
                action_desc = format!("bs={} text={:?}", diff.backspaces, diff.text);
            }
            EngineAction::PassThrough => {
                if key == EngineKey::Backspace {
                    screen.pop();
                } else if let Some(ch) = passthrough_ch {
                    screen.push(ch);
                }
                action_desc = "pass".to_string();
            }
            EngineAction::Swallow => {}
        }

        match engine.candidate_state() {
            Some(cand) => {
                let summary = format_candidates_summary(&cand);
                if action_desc.is_empty() {
                    println!("key={label} {summary} -> {screen:?}");
                } else {
                    println!("key={label} {action_desc} {summary} -> {screen:?}");
                }
            }
            None => {
                if action_desc.is_empty() {
                    println!("key={label} cleared -> {screen:?}");
                } else {
                    println!("key={label} {action_desc} -> {screen:?}");
                }
            }
        }
    }

    println!("final: {screen}");
}

fn handle_sim_backspace(engine: &mut TelexEngine, screen: &mut String) {
    match engine.feed_backspace() {
        BackspaceOutcome::PassThrough => {
            screen.pop();
            println!("key=<BS> bs=1 text=\"\" (pass-through) -> {:?}", screen);
        }
        BackspaceOutcome::RestoredPreviousWord => {
            screen.pop();
            println!("key=<BS> bs=1 text=\"\" (restored) -> {:?}", screen);
        }
        BackspaceOutcome::EmitDiff(diff) => {
            apply_diff(screen, &diff);
            println!(
                "key=<BS> bs={} text={:?} -> {:?}",
                diff.backspaces, diff.text, screen
            );
        }
    }
}

fn run_gui(socket: Option<&Path>, page: GuiPage) -> Result<(), String> {
    #[cfg(feature = "gui")]
    {
        wayland_vinput::gui::run(socket, page)
    }
    #[cfg(not(feature = "gui"))]
    {
        let _ = (socket, page);
        Err("this wayland-vinput binary was built without the 'gui' feature".to_string())
    }
}

fn main() -> ExitCode {
    match parse_args(env::args().skip(1)).and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}
