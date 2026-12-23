# Adding a New Input Engine to wayland-vinput

This guide explains how human contributors and AI coding agents can add a new language or input method (such as Japanese Romaji, Korean Hangul, Vietnamese VNI, or Chinese Wubi) to `wayland-vinput` without degrading Vietnamese Telex accuracy, latency, or memory footprint.

## Architecture and Zero-Interference Invariants

`wayland-vinput` isolates each input method behind the `InputEngine` trait (`src/engines/mod.rs`) and splits Wayland text injection inside `DeliveryDispatcher` (`src/injector/mod.rs`).

Every new engine must preserve five invariants.

1. **Frozen Vietnamese core.** Do not edit `src/engines/vi_telex/*`, `src/injector/keymap.rs`, or `src/injector/virtual_kb.rs`.
2. **Dual Wayland delivery.** Vietnamese Telex exclusively uses the static 8-level XKB `VirtualKeyboard`. Engines emitting arbitrary Unicode scripts (Hanzi, Kana, Hangul, Cyrillic, symbols) return `EngineAction::CommitUnicode(String)`. `DeliveryDispatcher` connects a separate `UnicodeVirtualKeyboard` lazily on the first Unicode commit and marks `vi_keymap_synced = false` so returning to Vietnamese re-syncs the static keymap once.
3. **Lazy dictionaries (`OnceLock`).** Load dictionaries or frequency tables inside `std::sync::OnceLock` on first keystroke of that engine. Default `enabled_engines = ["vi-telex"]` must allocate zero bytes for disabled languages.
4. **Zero candidate IPC for non-candidate engines.** Set `uses_candidates: false` for direct-rewrite engines. `wayland-vinput daemon` stays single-threaded pure Rust with no GUI libraries, and `wayland-vinput tray` (`wayland-vinput-tray.service`) renders candidate popups natively through `src/overlay/` over Unix socket JSONL with no separate candidate service required (`wayland-vinput candidate-ui` remains an optional standalone GTK4 fallback).
5. **Opt-in default.** Keep `DaemonConfig::default().enabled_engines` equal to `vec!["vi-telex".to_string()]`. Single-engine users keep binary `VI <-> EN` toggling, while multi-engine users cycle `EN -> engine[0] -> engine[1] -> ... -> EN`.

## File Boundary Map

### Do Not Modify (Frozen Paths)

| Path | Why it is frozen |
| :--- | :--- |
| `src/engines/vi_telex/*` | Covers 14,443 Vietnamese syllables across 6 Telex typing orders (`86,658 / 86,658` pass, `p50 ~ 130 ns`). |
| `src/injector/keymap.rs` | Static 8-level XKB keymap for Vietnamese and printable ASCII. |
| `src/injector/virtual_kb.rs` | Static Wayland virtual keyboard channel for `StaticXkb` engines. |

### Extension Points

| Step | File | Change |
| :--- | :--- | :--- |
| 1 | `src/engines/<lang_id>/mod.rs` | Implement `DESCRIPTOR: EngineDescriptor` and `impl InputEngine for <YourEngine>`. |
| 2 | `src/engines/mod.rs` | Export `pub mod <lang_id>;`, add a factory fn, and add one entry to `REGISTERED_ENGINES` (`KNOWN_DESCRIPTORS` and `KNOWN_IDS` derive automatically at compile time). |
| 3 | `data/<lang_id>.txt` (optional) | Embed compact dictionary via `include_str!` and parse lazily inside `OnceLock`. |
| 4 | `src/tray.rs` and `src/overlay/render.rs` (optional) | Add a vector glyph arm in `BadgeKind` (and an optional semantic badge color in `src/overlay/render.rs`) if you want a dedicated 2-letter tray and overlay badge (tray menus and tooltips already read `EngineRegistry::descriptor_for(id)` automatically). |
| 5 | `gui/config_store.py` (optional) | Add one `(id, badge, display_name, subtitle)` tuple to `ENGINE_SPECS` so the Settings GUI shows the toggle row and HeaderBar segment. |
| 6 | `tests/engine_<lang_id>.rs` | Add unit and `InputRouter` interleaved tests (`tests/engine_contract.rs` automatically runs generic lifecycle and ASCII fuzz tests against every entry in `REGISTERED_ENGINES`). |

## Choosing a Delivery Family

- **Family A (`DeliveryKind::StaticXkb`, `uses_candidates: false`).** Use this only if every emitted character already exists in `src/injector/keymap.rs` (printable ASCII plus the 67 Vietnamese letter pairs), such as a Vietnamese VNI engine. Return `EngineAction::EmitDiff(TextDiff)` for live edits and `EngineAction::EmitDiffAndKeyTap` for `Shift+Enter` / `Shift+Tab`.
- **Family B (`DeliveryKind::UnicodeCommit`, `uses_candidates: true` or `false`).** Use this for any other script (Chinese Pinyin/Wubi, Japanese Romaji-Kana, Korean Hangul, Greek, Cyrillic, Math/Emoji). Swallow composing keys with `EngineAction::Swallow`, expose `candidate_state(&self)` if a popup is needed, and commit finalized UTF-8 text with `EngineAction::CommitUnicode(text)`.

## Starter Templates

### Family A: Direct-Rewrite Engine (`StaticXkb`)

```rust
use crate::config::DaemonConfig;
use crate::engines::{
    DeliveryKind, EngineAction, EngineDescriptor, EngineKey, EngineTapKey, InputEngine, TextDiff,
};

pub const ENGINE_VI_VNI: &str = "vi-vni";

pub const DESCRIPTOR: EngineDescriptor = EngineDescriptor {
    id: ENGINE_VI_VNI,
    short_badge: "VN",
    display_name: "Vietnamese (VNI)",
    delivery: DeliveryKind::StaticXkb,
    uses_candidates: false,
};

#[derive(Debug, Default)]
pub struct VniEngine {
    buffer: String,
}

impl InputEngine for VniEngine {
    fn descriptor(&self) -> EngineDescriptor {
        DESCRIPTOR
    }

    fn handle_key(&mut self, key: EngineKey) -> EngineAction {
        match key {
            EngineKey::Char(ch) if ch.is_ascii_alphabetic() => {
                self.buffer.push(ch);
                EngineAction::EmitDiff(TextDiff {
                    backspaces: 0,
                    text: ch.to_string(),
                })
            }
            EngineKey::Space if !self.buffer.is_empty() => {
                self.buffer.clear();
                EngineAction::EmitDiff(TextDiff {
                    backspaces: 0,
                    text: " ".to_string(),
                })
            }
            EngineKey::Enter { shift: true } if !self.buffer.is_empty() => {
                self.buffer.clear();
                EngineAction::EmitDiffAndKeyTap {
                    diff: TextDiff::empty(),
                    key: EngineTapKey::Enter,
                    shift: true,
                }
            }
            EngineKey::Backspace => {
                self.buffer.pop();
                EngineAction::PassThrough
            }
            _ => {
                self.flush();
                EngineAction::PassThrough
            }
        }
    }

    fn flush(&mut self) {
        self.buffer.clear();
    }

    fn is_composing(&self) -> bool {
        !self.buffer.is_empty()
    }

    fn reload_settings(&mut self, _config: &DaemonConfig) {}
}
```

### Family B: Candidate-Popup Engine (`UnicodeCommit`)

See [src/engines/zh_pinyin/mod.rs](../src/engines/zh_pinyin/mod.rs) for the complete reference implementation (including DP syllable segmentation, `OnceLock` dictionary loading in [dict.rs](../src/engines/zh_pinyin/dict.rs), 9-item pagination, and partial prefix consumption).

```rust
use std::sync::OnceLock;

use crate::engines::{
    CandidateState, DeliveryKind, EngineAction, EngineDescriptor, EngineKey, InputEngine,
};

pub const ENGINE_JA_ROMAJI: &str = "ja-romaji";
const PAGE_SIZE: usize = 9;

pub const DESCRIPTOR: EngineDescriptor = EngineDescriptor {
    id: ENGINE_JA_ROMAJI,
    short_badge: "JA",
    display_name: "Japanese (Romaji)",
    delivery: DeliveryKind::UnicodeCommit,
    uses_candidates: true,
};

struct RomajiDict;

static DICT: OnceLock<RomajiDict> = OnceLock::new();

fn dict() -> &'static RomajiDict {
    DICT.get_or_init(|| RomajiDict)
}

#[derive(Debug, Default)]
pub struct JaRomajiEngine {
    raw: String,
    candidates: Vec<String>,
    selected: usize,
    page: usize,
}

impl JaRomajiEngine {
    fn refresh(&mut self) {
        let _ = dict();
        self.candidates = if self.raw.is_empty() {
            Vec::new()
        } else {
            vec![self.raw.clone()]
        };
        self.selected = 0;
        self.page = 0;
    }
}

impl InputEngine for JaRomajiEngine {
    fn descriptor(&self) -> EngineDescriptor {
        DESCRIPTOR
    }

    fn handle_key(&mut self, key: EngineKey) -> EngineAction {
        let composing = !self.raw.is_empty();
        match key {
            EngineKey::Char(ch @ 'a'..='z') => {
                self.raw.push(ch);
                self.refresh();
                EngineAction::Swallow
            }
            EngineKey::Char(d @ '1'..='9') if composing => {
                let idx = usize::from(d as u8 - b'1');
                self.select_candidate(idx).unwrap_or(EngineAction::Swallow)
            }
            EngineKey::Space if composing => self
                .select_candidate(self.selected)
                .unwrap_or_else(|| {
                    let raw = std::mem::take(&mut self.raw);
                    self.flush();
                    EngineAction::CommitUnicode(raw)
                }),
            EngineKey::Enter { .. } if composing => {
                let raw = std::mem::take(&mut self.raw);
                self.flush();
                EngineAction::CommitUnicode(raw)
            }
            EngineKey::Backspace if composing => {
                self.raw.pop();
                if self.raw.is_empty() {
                    self.flush();
                } else {
                    self.refresh();
                }
                EngineAction::Swallow
            }
            EngineKey::Escape if composing => {
                self.flush();
                EngineAction::Swallow
            }
            _ if composing => EngineAction::Swallow,
            _ => EngineAction::PassThrough,
        }
    }

    fn flush(&mut self) {
        self.raw.clear();
        self.candidates.clear();
        self.selected = 0;
        self.page = 0;
    }

    fn is_composing(&self) -> bool {
        !self.raw.is_empty()
    }

    fn candidate_state(&self) -> Option<CandidateState> {
        if self.raw.is_empty() {
            return None;
        }
        let start = self.page * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(self.candidates.len());
        Some(CandidateState {
            engine_id: ENGINE_JA_ROMAJI.to_string(),
            preedit: self.raw.clone(),
            candidates: self.candidates[start..end].to_vec(),
            selected: self.selected,
            page: self.page,
            total_pages: self.candidates.len().div_ceil(PAGE_SIZE),
        })
    }

    fn select_candidate(&mut self, index: usize) -> Option<EngineAction> {
        let global = self.page.checked_mul(PAGE_SIZE)?.checked_add(index)?;
        let chosen = self.candidates.get(global)?.clone();
        self.flush();
        Some(EngineAction::CommitUnicode(chosen))
    }
}
```

### Registering the Engine in `src/engines/mod.rs`

Add your module import, factory function, and one element to `REGISTERED_ENGINES`:

```rust
pub mod ja_romaji;

fn build_ja_romaji(_config: &DaemonConfig) -> Box<dyn InputEngine> {
    Box::new(ja_romaji::JaRomajiEngine::default())
}

const REGISTERED_ENGINES: [RegisteredEngine; 3] = [
    RegisteredEngine {
        descriptor: vi_telex::DESCRIPTOR,
        build: build_vi_telex,
    },
    RegisteredEngine {
        descriptor: zh_pinyin::DESCRIPTOR,
        build: build_zh_pinyin,
    },
    RegisteredEngine {
        descriptor: ja_romaji::DESCRIPTOR,
        build: build_ja_romaji,
    },
];
```

`KNOWN_DESCRIPTORS`, `KNOWN_IDS`, TOML validation, IPC `set_enabled_engines` validation, Tray menus, and `tests/engine_contract.rs` pick up the new engine automatically.

## Mandatory Verification Before Opening a PR

Run all four checks from the repository root before committing or opening a pull request.

1. Confirm frozen Vietnamese files are untouched:

```sh
git diff src/engines/vi_telex src/injector/keymap.rs src/injector/virtual_kb.rs
```

2. Run the full Rust and Python test suite (includes 86,658 Vietnamese 6-order checks, 3,600 English corpus checks, `tests/engine_contract.rs`, and GTK4 CSS validation):

```sh
./scripts/check.sh
```

3. Verify release Vietnamese Telex latency stays well under the `20 us` budget:

```sh
cargo test --release --test engine_telex bench_feed_key -- --nocapture
```

4. Confirm zero lint suppressions (`#[allow(...)]`) and zero stray comments in Rust code:

```sh
! rg -n -t rust '(^|\s)//|/\*|#\[allow' src tests
```

## Notes for AI Coding Agents

- Read `src/engines/mod.rs`, `src/engines/zh_pinyin/mod.rs`, and `tests/engine_contract.rs` before writing code.
- Never parse or touch `src/engines/vi_telex/` to share state with a new language. Put shared primitives in `src/engines/mod.rs` only if two or more engines genuinely require them.
- Keep `DeliveryDispatcher` handling all Wayland keymap synchronization. Engines must never import `crate::injector::*` or `wayland_client`.
- Test interleaved `vi-telex -> <your_engine> -> vi-telex` sequences through `InputRouter` in `tests/engine_<your_engine>.rs` and assert `router.candidate_state(Some("vi-telex")) == None`.
