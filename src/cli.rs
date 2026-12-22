use std::path::PathBuf;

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
    },
}

pub fn usage() -> &'static str {
    "Usage:\n  wayland-im-vtech [daemon [--config <path>] [--socket <path>] [--stats] [--duration-secs <n>]]\n  wayland-im-vtech status [--socket <path>]\n  wayland-im-vtech toggle [--socket <path>]\n  wayland-im-vtech on [--socket <path>]\n  wayland-im-vtech off [--socket <path>]\n  wayland-im-vtech watch [--socket <path>]\n  wayland-im-vtech reload [--socket <path>]\n  wayland-im-vtech --dump-xkb\n  wayland-im-vtech --poc-type <text> [--delay-ms <ms>] [--backspaces <n>]\n  wayland-im-vtech --bench-vk [--iters <n>] [--delay-ms <ms>]\n  wayland-im-vtech --passthrough-test [--stats] [--duration-secs <n>]\n  wayland-im-vtech --simulate <keystrokes>"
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
            let keystrokes = args
                .next()
                .ok_or_else(|| format!("missing <keystrokes> after --simulate\n{}", usage()))?;
            if let Some(extra) = args.next() {
                return Err(format!("unexpected argument: {extra}\n{}", usage()));
            }
            Ok(Command::Simulate { keystrokes })
        }
        "-h" | "--help" => Ok(Command::Help),
        other => Err(format!("unknown command: {other}\n{}", usage())),
    }
}
