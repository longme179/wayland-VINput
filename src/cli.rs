use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::thread;

use crate::engines::{ENGINE_VI_TELEX, EngineRegistry};

pub const DEFAULT_DELAY_MS: u64 = 2000;
pub const DEFAULT_BENCH_ITERS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GuiPage {
    #[default]
    General,
    Profiles,
    Macros,
    Sandbox,
}

impl GuiPage {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "general" => Ok(Self::General),
            "profiles" => Ok(Self::Profiles),
            "macros" => Ok(Self::Macros),
            "sandbox" => Ok(Self::Sandbox),
            other => Err(format!(
                "unknown --page value '{other}' (expected: general, profiles, macros, sandbox)"
            )),
        }
    }
}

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
        page: GuiPage,
    },
    Install {
        skip_systemd: bool,
    },
    Uninstall {
        purge_config: bool,
        skip_systemd: bool,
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
    "Usage:\n  wayland-vinput [daemon [--config <path>] [--socket <path>] [--stats] [--duration-secs <n>]]\n  wayland-vinput status [--socket <path>]\n  wayland-vinput toggle [--socket <path>]\n  wayland-vinput on [--socket <path>]\n  wayland-vinput off [--socket <path>]\n  wayland-vinput watch [--socket <path>]\n  wayland-vinput reload [--socket <path>]\n  wayland-vinput tray [--socket <path>]\n  wayland-vinput gui [--socket <path>] [--page <general|profiles|macros|sandbox>]\n  wayland-vinput install [--skip-systemd]\n  wayland-vinput uninstall [--purge-config] [--skip-systemd]\n  wayland-vinput --dump-xkb\n  wayland-vinput --poc-type <text> [--delay-ms <ms>] [--backspaces <n>]\n  wayland-vinput --bench-vk [--iters <n>] [--delay-ms <ms>]\n  wayland-vinput --passthrough-test [--stats] [--duration-secs <n>]\n  wayland-vinput --simulate [--engine <vi-telex|zh-pinyin>] [--] <keystrokes>"
}

pub fn launch_gui(socket: Option<&Path>, detach: bool) -> Result<(), String> {
    let exe = env::current_exe()
        .map_err(|err| format!("could not locate current executable: {err}"))?;
    let mut cmd = ProcessCommand::new(&exe);
    cmd.arg("gui");
    if let Some(sock) = socket {
        cmd.arg("--socket").arg(sock);
    }

    if detach {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = cmd
            .spawn()
            .map_err(|err| format!("failed to launch GUI ({}): {err}", exe.display()))?;
        thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    } else {
        let status = cmd
            .status()
            .map_err(|err| format!("failed to launch GUI ({}): {err}", exe.display()))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("GUI exited with status {status}"))
        }
    }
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
        "gui" => {
            let mut socket = None;
            let mut page = GuiPage::General;
            while let Some(flag) = args.next() {
                match flag.as_str() {
                    "--socket" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing path after --socket".to_string())?;
                        socket = Some(PathBuf::from(raw));
                    }
                    "--page" => {
                        let raw = args
                            .next()
                            .ok_or_else(|| "missing page after --page".to_string())?;
                        page = GuiPage::parse(&raw)?;
                    }
                    other => return Err(format!("unknown flag: {other}\n{}", usage())),
                }
            }
            Ok(Command::Gui { socket, page })
        }
        "install" => {
            let mut skip_systemd = false;
            for flag in args {
                match flag.as_str() {
                    "--skip-systemd" => skip_systemd = true,
                    other => return Err(format!("unknown flag: {other}\n{}", usage())),
                }
            }
            Ok(Command::Install { skip_systemd })
        }
        "uninstall" => {
            let mut purge_config = false;
            let mut skip_systemd = false;
            for flag in args {
                match flag.as_str() {
                    "--purge-config" => purge_config = true,
                    "--skip-systemd" => skip_systemd = true,
                    other => return Err(format!("unknown flag: {other}\n{}", usage())),
                }
            }
            Ok(Command::Uninstall {
                purge_config,
                skip_systemd,
            })
        }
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
