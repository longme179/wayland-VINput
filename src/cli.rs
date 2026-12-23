use std::env;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::thread;

use crate::engines::{ENGINE_VI_TELEX, EngineRegistry};

pub const DEFAULT_DELAY_MS: u64 = 2000;
pub const DEFAULT_BENCH_ITERS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Daemon {
        config: Option<PathBuf>,
        socket: Option<PathBuf>,
        stats: bool,
        duration_secs: Option<u64>,
    },
    Status {
        socket: Option<PathBuf>,
    },
    Toggle {
        socket: Option<PathBuf>,
    },
    On {
        socket: Option<PathBuf>,
    },
    Off {
        socket: Option<PathBuf>,
    },
    Watch {
        socket: Option<PathBuf>,
    },
    Reload {
        socket: Option<PathBuf>,
    },
    Tray {
        socket: Option<PathBuf>,
    },
    Gui {
        socket: Option<PathBuf>,
    },
    CandidateUi {
        socket: Option<PathBuf>,
    },
    DumpXkb,
    PocType {
        text: String,
        delay_ms: u64,
        backspaces: usize,
    },
    BenchVk {
        iters: usize,
        delay_ms: u64,
    },
    PassthroughTest {
        stats: bool,
        duration_secs: Option<u64>,
    },
    Simulate {
        keystrokes: String,
        engine: String,
    },
}

pub fn usage() -> &'static str {
    "Usage:\n  wayland-vinput [daemon [--config <path>] [--socket <path>] [--stats] [--duration-secs <n>]]\n  wayland-vinput status [--socket <path>]\n  wayland-vinput toggle [--socket <path>]\n  wayland-vinput on [--socket <path>]\n  wayland-vinput off [--socket <path>]\n  wayland-vinput watch [--socket <path>]\n  wayland-vinput reload [--socket <path>]\n  wayland-vinput tray [--socket <path>]\n  wayland-vinput gui [--socket <path>]\n  wayland-vinput candidate-ui [--socket <path>]\n  wayland-vinput --dump-xkb\n  wayland-vinput --poc-type <text> [--delay-ms <ms>] [--backspaces <n>]\n  wayland-vinput --bench-vk [--iters <n>] [--delay-ms <ms>]\n  wayland-vinput --passthrough-test [--stats] [--duration-secs <n>]\n  wayland-vinput --simulate [--engine <vi-telex|zh-pinyin>] [--] <keystrokes>"
}

const GUI_SCRIPT_REL_PATH: &str = "gui/wayland_vinput_gui.py";
const CANDIDATES_SCRIPT_REL_PATH: &str = "gui/wayland_vinput_candidates.py";
const GUI_DATA_SUBDIR: &str = "wayland-vinput";

fn resolve_script_from(
    rel_path: &str,
    env_override: Option<OsString>,
    xdg_data_home: Option<OsString>,
    home: Option<OsString>,
    current_exe: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(raw) = env_override
        && !raw.is_empty()
    {
        return Some(PathBuf::from(raw));
    }

    if let Some(xdg) = xdg_data_home
        && !xdg.is_empty()
    {
        let candidate = PathBuf::from(xdg).join(GUI_DATA_SUBDIR).join(rel_path);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Some(home_dir) = home
        && !home_dir.is_empty()
    {
        let candidate = PathBuf::from(home_dir)
            .join(".local/share")
            .join(GUI_DATA_SUBDIR)
            .join(rel_path);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Some(exe_path) = current_exe
        && let Some(exe_dir) = exe_path.parent()
    {
        if let Some(root) = exe_dir.parent().and_then(Path::parent) {
            let candidate = root.join(rel_path);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if let Some(parent) = exe_dir.parent() {
            let candidate = parent.join(rel_path);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

pub fn resolve_gui_script() -> Option<PathBuf> {
    resolve_script_from(
        GUI_SCRIPT_REL_PATH,
        env::var_os("WAYLAND_VINPUT_GUI"),
        env::var_os("XDG_DATA_HOME"),
        env::var_os("HOME"),
        env::current_exe().ok(),
    )
}

pub fn resolve_candidates_script() -> Option<PathBuf> {
    resolve_script_from(
        CANDIDATES_SCRIPT_REL_PATH,
        env::var_os("WAYLAND_VINPUT_CANDIDATES"),
        env::var_os("XDG_DATA_HOME"),
        env::var_os("HOME"),
        env::current_exe().ok(),
    )
}

fn build_python_command(
    script: Option<PathBuf>,
    script_name: &str,
    env_var: &str,
    label: &str,
    socket: Option<&Path>,
) -> Result<(ProcessCommand, PathBuf), String> {
    let script = script.ok_or_else(|| {
        format!(
            "could not locate {script_name} (set {env_var} or install under ~/.local/share/wayland-vinput/gui/)"
        )
    })?;

    if !script.is_file() {
        return Err(format!("{label} script not found: {}", script.display()));
    }

    let mut cmd = ProcessCommand::new("python3");
    cmd.arg(&script);
    if let Some(sock) = socket {
        cmd.env("WAYLAND_VINPUT_SOCKET", sock);
    }
    Ok((cmd, script))
}

fn launch_python_script(
    script: Option<PathBuf>,
    script_name: &str,
    env_var: &str,
    label: &str,
    socket: Option<&Path>,
    detach: bool,
) -> Result<(), String> {
    let (mut cmd, script) =
        build_python_command(script, script_name, env_var, label, socket)?;

    if detach {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = cmd
            .spawn()
            .map_err(|err| format!("failed to launch {}: {err}", script.display()))?;
        thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    } else {
        let status = cmd
            .status()
            .map_err(|err| format!("failed to launch {}: {err}", script.display()))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{label} exited with status {status}"))
        }
    }
}

pub fn launch_gui(socket: Option<&Path>, detach: bool) -> Result<(), String> {
    launch_python_script(
        resolve_gui_script(),
        "wayland_vinput_gui.py",
        "WAYLAND_VINPUT_GUI",
        "GUI",
        socket,
        detach,
    )
}

pub fn launch_candidate_ui(socket: Option<&Path>, detach: bool) -> Result<(), String> {
    launch_python_script(
        resolve_candidates_script(),
        "wayland_vinput_candidates.py",
        "WAYLAND_VINPUT_CANDIDATES",
        "Candidate UI",
        socket,
        detach,
    )
}

pub fn exec_candidate_ui(socket: Option<&Path>) -> Result<(), String> {
    let (mut cmd, script) = build_python_command(
        resolve_candidates_script(),
        "wayland_vinput_candidates.py",
        "WAYLAND_VINPUT_CANDIDATES",
        "Candidate UI",
        socket,
    )?;
    let err = cmd.exec();
    Err(format!("failed to exec {}: {err}", script.display()))
}

fn parse_socket_flag<I>(args: &mut I) -> Result<Option<PathBuf>, String>
where
    I: Iterator<Item = String>,
{
    let mut socket = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--socket" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "missing path after --socket".to_string())?;
                socket = Some(PathBuf::from(raw));
            }
            other => return Err(format!("unknown flag: {other}\n{}", usage())),
        }
    }
    Ok(socket)
}

pub fn parse_args<I>(mut args: I) -> Result<Command, String>
where
    I: Iterator<Item = String>,
{
    let Some(mode) = args.next() else {
        return Ok(Command::Daemon {
            config: None,
            socket: None,
            stats: false,
            duration_secs: None,
        });
    };

    match mode.as_str() {
        "daemon" => {
            let mut config = None;
            let mut socket = None;
            let mut stats = false;
            let mut duration_secs = None;

            while let Some(flag) = args.next() {
                match flag.as_str() {
                    "--config" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing path after --config".to_string())?;
                        config = Some(PathBuf::from(raw));
                    }
                    "--socket" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing path after --socket".to_string())?;
                        socket = Some(PathBuf::from(raw));
                    }
                    "--stats" => stats = true,
                    "--duration-secs" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing value after --duration-secs".to_string())?;
                        let secs: u64 = raw
                            .parse()
                            .map_err(|_| format!("invalid --duration-secs value: {raw}"))?;
                        if secs == 0 {
                            return Err("--duration-secs must be at least 1".to_string());
                        }
                        duration_secs = Some(secs);
                    }
                    other => return Err(format!("unknown flag: {other}\n{}", usage())),
                }
            }

            Ok(Command::Daemon {
                config,
                socket,
                stats,
                duration_secs,
            })
        }
        "status" => Ok(Command::Status {
            socket: parse_socket_flag(&mut args)?,
        }),
        "toggle" => Ok(Command::Toggle {
            socket: parse_socket_flag(&mut args)?,
        }),
        "on" => Ok(Command::On {
            socket: parse_socket_flag(&mut args)?,
        }),
        "off" => Ok(Command::Off {
            socket: parse_socket_flag(&mut args)?,
        }),
        "watch" => Ok(Command::Watch {
            socket: parse_socket_flag(&mut args)?,
        }),
        "reload" => Ok(Command::Reload {
            socket: parse_socket_flag(&mut args)?,
        }),
        "tray" => Ok(Command::Tray {
            socket: parse_socket_flag(&mut args)?,
        }),
        "gui" => Ok(Command::Gui {
            socket: parse_socket_flag(&mut args)?,
        }),
        "candidate-ui" => Ok(Command::CandidateUi {
            socket: parse_socket_flag(&mut args)?,
        }),
        "--dump-xkb" => {
            if let Some(extra) = args.next() {
                return Err(format!("unexpected argument: {extra}\n{}", usage()));
            }
            Ok(Command::DumpXkb)
        }
        "--poc-type" => {
            let text = args
                .next()
                .ok_or_else(|| format!("missing <text> after --poc-type\n{}", usage()))?;
            let mut delay_ms = DEFAULT_DELAY_MS;
            let mut backspaces = 0usize;

            while let Some(flag) = args.next() {
                match flag.as_str() {
                    "--delay-ms" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing value after --delay-ms".to_string())?;
                        delay_ms = raw
                            .parse()
                            .map_err(|_| format!("invalid --delay-ms value: {raw}"))?;
                    }
                    "--backspaces" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing value after --backspaces".to_string())?;
                        backspaces = raw
                            .parse()
                            .map_err(|_| format!("invalid --backspaces value: {raw}"))?;
                    }
                    other => return Err(format!("unknown flag: {other}\n{}", usage())),
                }
            }

            Ok(Command::PocType {
                text,
                delay_ms,
                backspaces,
            })
        }
        "--bench-vk" => {
            let mut iters = DEFAULT_BENCH_ITERS;
            let mut delay_ms = DEFAULT_DELAY_MS;

            while let Some(flag) = args.next() {
                match flag.as_str() {
                    "--iters" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing value after --iters".to_string())?;
                        iters = raw
                            .parse()
                            .map_err(|_| format!("invalid --iters value: {raw}"))?;
                    }
                    "--delay-ms" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing value after --delay-ms".to_string())?;
                        delay_ms = raw
                            .parse()
                            .map_err(|_| format!("invalid --delay-ms value: {raw}"))?;
                    }
                    other => return Err(format!("unknown flag: {other}\n{}", usage())),
                }
            }

            if iters == 0 {
                return Err("--iters must be at least 1".to_string());
            }

            Ok(Command::BenchVk { iters, delay_ms })
        }
        "--passthrough-test" => {
            let mut stats = false;
            let mut duration_secs = None;

            while let Some(flag) = args.next() {
                match flag.as_str() {
                    "--stats" => stats = true,
                    "--duration-secs" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing value after --duration-secs".to_string())?;
                        let secs: u64 = raw
                            .parse()
                            .map_err(|_| format!("invalid --duration-secs value: {raw}"))?;
                        if secs == 0 {
                            return Err("--duration-secs must be at least 1".to_string());
                        }
                        duration_secs = Some(secs);
                    }
                    other => return Err(format!("unknown flag: {other}\n{}", usage())),
                }
            }

            Ok(Command::PassthroughTest {
                stats,
                duration_secs,
            })
        }
        "--simulate" => {
            let mut keystrokes: Option<String> = None;
            let mut engine: Option<String> = None;
            let mut end_of_opts = false;

            while let Some(arg) = args.next() {
                if !end_of_opts && arg == "--" {
                    end_of_opts = true;
                    continue;
                }
                if !end_of_opts && arg == "--engine" {
                    if engine.is_some() {
                        return Err(format!("duplicate --engine flag\n{}", usage()));
                    }
                    let raw = args
                        .next()
                        .ok_or_else(|| format!("missing engine id after --engine\n{}", usage()))?;
                    let trimmed = raw.trim();
                    if !EngineRegistry::is_known_engine(trimmed) {
                        return Err(format!(
                            "unknown input engine '{trimmed}' (available: {})",
                            EngineRegistry::known_ids().join(", ")
                        ));
                    }
                    engine = Some(trimmed.to_string());
                } else if keystrokes.is_none() {
                    if !end_of_opts && arg.starts_with("--") {
                        return Err(format!("unknown flag: {arg}\n{}", usage()));
                    }
                    keystrokes = Some(arg);
                } else {
                    return Err(format!("unexpected argument: {arg}\n{}", usage()));
                }
            }

            let keystrokes = keystrokes
                .ok_or_else(|| format!("missing <keystrokes> after --simulate\n{}", usage()))?;
            Ok(Command::Simulate {
                keystrokes,
                engine: engine.unwrap_or_else(|| ENGINE_VI_TELEX.to_string()),
            })
        }
        "--engine" => Err(format!("--engine requires --simulate\n{}", usage())),
        "-h" | "--help" => Ok(Command::Help),
        other => Err(format!("unknown command: {other}\n{}", usage())),
    }
}
