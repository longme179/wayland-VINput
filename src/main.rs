use std::env;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use wayland_vinput::cli::{Command, exec_candidate_ui, launch_gui, parse_args, usage};
use wayland_vinput::engine::{BackspaceOutcome, MacroTable, TelexEngine, TextDiff};
use wayland_vinput::injector::keymap::build_xkb_keymap;
use wayland_vinput::injector::virtual_kb::VirtualKeyboard;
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
        Command::Gui { socket } => launch_gui(socket.as_deref(), false),
        Command::CandidateUi { socket } => exec_candidate_ui(socket.as_deref()),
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
        Command::Simulate { keystrokes } => {
            run_simulate(&keystrokes);
            Ok(())
        }
    }
}

fn apply_diff(screen: &mut String, diff: &TextDiff) {
    for _ in 0..diff.backspaces {
        screen.pop();
    }
    screen.push_str(&diff.text);
}

fn run_simulate(keystrokes: &str) {
    let mut engine = TelexEngine::new(MacroTable::new());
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

        let diff = if ch.is_ascii_alphabetic() {
            engine.feed_char(ch)
        } else {
            engine.feed_boundary(ch)
        };
        apply_diff(&mut screen, &diff);
        println!(
            "key={:?} bs={} text={:?} -> {:?}",
            ch, diff.backspaces, diff.text, screen
        );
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

fn main() -> ExitCode {
    match parse_args(env::args().skip(1)).and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}
