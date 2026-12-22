use std::env;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use wayland_im_vtech::injector::virtual_kb::VirtualKeyboard;
use wayland_im_vtech::injector::xkb_builder::build_xkb_keymap;

const DEFAULT_DELAY_MS: u64 = 2000;
const DEFAULT_BENCH_ITERS: usize = 100;
const BENCH_WORD: &str = "tưởng";

enum Command {
    Help,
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
}

fn usage() -> &'static str {
    "Usage:\n  wayland-im-vtech --dump-xkb\n  wayland-im-vtech --poc-type <text> [--delay-ms <ms>] [--backspaces <n>]\n  wayland-im-vtech --bench-vk [--iters <n>] [--delay-ms <ms>]"
}

fn parse_args<I>(mut args: I) -> Result<Command, String>
where
    I: Iterator<Item = String>,
{
    let Some(mode) = args.next() else {
        return Err(usage().to_string());
    };

    match mode.as_str() {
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
        "-h" | "--help" => Ok(Command::Help),
        other => Err(format!("unknown command: {other}\n{}", usage())),
    }
}

fn percentile(sorted: &[u128], pct: usize) -> u128 {
    let rank = (sorted.len() * pct).div_ceil(100).saturating_sub(1);
    sorted[rank.min(sorted.len() - 1)]
}

fn run(cmd: Command) -> Result<(), String> {
    match cmd {
        Command::Help => {
            println!("{}", usage());
            Ok(())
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
