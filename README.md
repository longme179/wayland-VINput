<div align="center">
  <img src="packaging/wayland-vinput.svg" alt="VINput logo" width="96" height="96" />
  <h1>wayland-vinput (VINput)</h1>
  <p>Standalone, low-latency Vietnamese Telex and Chinese Pinyin input method for wlroots Wayland compositors (Niri, Sway, Hyprland, River, Labwc, Wayfire) — 100% Rust single binary combining the daemon, tray, native Wayland overlay, and pure-Rust Iced Settings app.</p>
  <p><strong><a href="#english">English</a></strong> &nbsp;|&nbsp; <strong><a href="#tiếng-việt">Tiếng Việt</a></strong></p>
</div>

<table width="100%">
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/general-dark.png" alt="VINput Settings General page in Dark Mode" width="100%" /><br />
      <sub><strong>Dark Mode</strong> · General, Live Hotkey &amp; Typing Behavior</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/general-light.png" alt="VINput Settings General page in Light Mode" width="100%" /><br />
      <sub><strong>Light Mode</strong> · Automatic Light &amp; Dark theme parity</sub>
    </td>
  </tr>
</table>

---

## English

### Why wayland-vinput?

Typing Vietnamese on Wayland compositors (especially inside browsers like Chromium/Helium and Electron apps) often suffers from dropped diacritics, broken address-bar autocompletion, or heavy background frameworks. `wayland-vinput` avoids the traditional IME stack altogether:

- **Direct and fast**: Reads keyboards via `evdev`, forwards English keys straight through `uinput`, and injects Vietnamese text over `zwp_virtual_keyboard_v1` using pre-allocated static `EIGHT_LEVEL` XKB keymaps (~5 MB RAM, 1 thread, `90 ns` p50 Telex engine hot path, zero mid-sentence keymap thrashing on `Space`/`Enter`/`Tab`/ASCII punctuation).
- **Accurate, predictable Telex engine**: Modern tone placement (`hoà`, `uý`, `tưởng`), free-order `đ` typing (`d-o-d-o-n-g-j` -> `động`, `d-o-o-n-g-d-j` -> `động`, `d-u-o-w-n-g-f-d` -> `đường`), live vowel shape switching (`t-o-w-o` -> `tô`, `t-o-o-w` -> `tơ`), full `uwo`/`uwow`/`bwow` `ươ` support, stop-coda tone correction (`b-a-t-f-s` -> `bát`, `v-i-e-e-t-f-s` -> `viết`), 14,956-syllable Vietnamese dictionary plus standalone letters (`â`, `ă`, `đ`), Pure WYSIWYG **Strict Telex Undo** by default (`t-u-r-r-n` -> `turn`, `u-s-s-e-r` -> `user`, `m-a-n-a-a-g-e` -> `manage`, `l-o-o-o-k` -> `look` — never re-doubles mid-word; toggle off to auto-restore raw English doubles like `coffee`, `buffer`, `pass`), 1-tap `Alt+Backspace` raw ASCII word restore (`dóc` -> `docs`, `tét` -> `test`), 12-word multi-separator Backspace undo (across `, `, `. `, `) `), and automatic protection for emails (`docs@company.com`, keeping `@Hùng`), URLs (`https://...`), `www.`, spreadsheet formulas (`=MAX(`, `=NOW(`), `camelCase` (`macOS`, `eDocs`), and Vietnamese possessive `'s` (`Hùng's`).
- **Smart per-window profiles across wlroots compositors**: Automatically remembers `VI` / `ZH` / `EN` per window and applies `Auto-English`, `Browser-Safe` (`space-backspace`, `shift-left`, or `direct`), and `Standard VI` profiles via native IPC on **Niri**, **Hyprland**, and **Sway**, plus generic `zwlr_foreign_toplevel_manager_v1` support for **River**, **Labwc**, **Wayfire**, and other wlroots compositors. Includes live window titles in **Pick Window** and 1-click **Merge Office Defaults**.
- **Customizable Vi-En hotkey**: Switch with modifier-only taps (`Ctrl+Shift`, `Alt+Shift`, `Ctrl+Alt`, `Super+Shift` with N-key rollover) or swallowed shortcuts (`Alt+Z`, `Ctrl+Space`, ``Alt+` ``, `F12`). Record any shortcut directly in Settings, with automatic Niri `config.kdl` conflict warnings.
- **Unified native Rust tray, lockscreen-safe overlay, and pure-Rust Settings app**: Lightweight Rust system tray (`wayland-vinput-tray.service`, `ksni`) with left-click toggle, right-click quick settings (including live **Show Mode Popup** toggle), and a built-in native Wayland overlay (`src/overlay/`) that renders both the brief click-through mode pill (`VI` in Apple blue `#0071E3`, `ZH` in Apple crimson `#C9342B`, `EN` in graphite) and the Pango/Cairo Chinese Pinyin `1-9` candidate popup using 3-tier positioning (`text-input-v3` caret -> near-cursor pointer probe -> bottom-center `zwlr_layer_shell_v1`). Automatically suppresses mapping on lockscreens/overview, with opt-in **Show Badge on Window Switch** (`0.7s`). The on-demand Settings GUI (`wayland-vinput gui`) is built natively in Rust with Iced 0.14 (`tiny-skia`, zero Python/GTK runtime dependencies) following [DESIGN.md](DESIGN.md) with an in-app **System / Light / Dark** appearance switcher synced live to the overlay.
- **Office-ready macros and modular multi-language architecture**: Supports shorthand triggers with optional `;`, `/`, `:` prefixes and digits (`ko`, `;sig`, `/date`, `q1`), multi-line replacements, automatic capitalization (`ko`/`Ko`/`KO`), dynamic local date/time tokens (`{date}`, `{date_iso}`, `{date_vn}`, `{time}`), a 1-click **Office Starter Pack**, and **UniKey / TOML clipboard import & export**. Vietnamese Telex (`vi-telex`) is isolated behind an `InputEngine` trait and enabled alone by default (`enabled_engines = ["vi-telex"]`), preserving binary `VI <-> EN` toggling, zero extra RAM, and zero candidate IPC traffic. Opt-in **Simplified Chinese Pinyin (`zh-pinyin`)** is included as a working reference engine. See [docs/ADDING_AN_ENGINE.md](docs/ADDING_AN_ENGINE.md).

### Interface Preview

<table width="100%">
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/profiles-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/profiles-light.png" />
        <img src="docs/screenshots/profiles-dark.png" alt="App Profiles 3-tab view in Iced 0.14" width="100%" />
      </picture><br />
      <sub><strong>App Profiles</strong> · 3-tab switcher, Merge Office Defaults &amp; live window picker</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/macros-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/macros-light.png" />
        <img src="docs/screenshots/macros-dark.png" alt="Multi-line Macros editor with Office Starter Pack and Import/Export" width="100%" />
      </picture><br />
      <sub><strong>Macros</strong> · Multi-line editor, dynamic <code>{date_vn}</code>/<code>{time}</code> tokens, Starter Pack &amp; UniKey/TOML import</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/sandbox-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/sandbox-light.png" />
        <img src="docs/screenshots/sandbox-dark.png" alt="Live Typing Sandbox, Telex trace, and System Health" width="100%" />
      </picture><br />
      <sub><strong>Sandbox &amp; Health</strong> · Live test pad, VI Telex / ZH Pinyin engine trace &amp; service diagnostics</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/candidates-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/candidates-light.png" />
        <img src="docs/screenshots/candidates-dark.png" alt="Native Wayland Chinese Pinyin candidate popup" width="100%" />
      </picture><br />
      <sub><strong>Native Candidate Popup</strong> · Opt-in Simplified Chinese (<code>zh-pinyin</code>) rendered inside <code>wayland-vinput-tray.service</code> without stealing focus</sub>
    </td>
  </tr>
</table>

---

### Compositor Compatibility & Requirements

`wayland-vinput` works on **most wlroots-based and Smithay-based Wayland compositors** that implement `zwp_virtual_keyboard_v1`:

| Compositor | Core Typing (`zwp_virtual_keyboard_v1`) | Native Overlay (`input-method-v2` + `layer-shell`) | Per-Window Memory & App Profiles |
| :--- | :---: | :---: | :--- |
| **Niri** | Yes | Yes | Native (`NIRI_SOCKET`, includes Overview pause & `config.kdl` conflict check) |
| **Hyprland** | Yes | Yes | Native (`HYPRLAND_INSTANCE_SIGNATURE` event stream) |
| **Sway** | Yes | Yes | Native (`SWAYSOCK` i3-IPC event stream) |
| **River, Labwc, Wayfire, dwl, Cage** | Yes | Yes | Generic (`zwlr_foreign_toplevel_manager_v1`) |
| **GNOME (Mutter), KDE (KWin), Weston** | No | No | Not supported (these compositors do not expose `zwp_virtual_keyboard_v1`) |

Requirements:

- **Runtime (prebuilt binary)**: Linux `x86_64` with `glibc >= 2.39` (Ubuntu 24.04+, Fedora 40+, Arch Linux, Debian 13+). **Zero Python, GTK4, or Libadwaita dependencies** (`ldd` links only `libc`, `libm`, `libgcc_s`; `libcairo`/`libpangocairo` are loaded lazily via `dlopen` only when a Chinese candidate popup renders).
- **Build from source**: **Rust 1.88+** (Rust 2024 edition) and `cargo`.
- **Kernel access**: `/dev/uinput` and membership in the `input` group (configured in Step 4 below).

---

### Step-by-Step Installation

#### Option A: Download Standalone Binary (Linux x86_64 — Fastest)

Download `wayland-vinput-v0.4.0-linux-x86_64` from [GitHub Releases](https://github.com/longme179/wayland-VINput/releases) and run its built-in installer:

```sh
chmod +x wayland-vinput-v0.4.0-linux-x86_64
./wayland-vinput-v0.4.0-linux-x86_64 install
```

The built-in `install` command copies the single binary into `~/.local/bin/wayland-vinput`, installs the desktop launcher, app icon, udev rule copy, and systemd user units, and prints the one-time `sudo` commands for `/dev/uinput` and the `input` group if your system does not have them yet. To uninstall later, run `wayland-vinput uninstall` (add `--purge-config` to also remove `~/.config/wayland-vinput`).

#### Option B: Build from Source

##### 1. Install build tools

Choose the command for your distribution:

- **Fedora (42, 43, 44)**:
  ```sh
  sudo dnf install git rust cargo
  ```
- **Arch Linux / CachyOS**:
  ```sh
  sudo pacman -S git rust
  ```
- **Ubuntu / Debian**:
  ```sh
  sudo apt install git build-essential
  ```
  If your distro ships an older Rust compiler (< 1.88), install Rust 1.88+ via [rustup.rs](https://rustup.rs):
  ```sh
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

#### 2. Download the repository

```sh
git clone https://github.com/longme179/wayland-VINput.git
cd wayland-VINput
```

#### 3. Build and install

Compile the release binary (pass `--no-default-features` if you want a headless build without the Settings GUI) and run the built-in installer:

```sh
cargo build --release
./target/release/wayland-vinput install
```

Make sure `~/.local/bin` is in your `$PATH` so you can run `wayland-vinput` from your terminal and app launcher.

#### 4. Set up keyboard and `uinput` permissions (one-time)

The daemon needs permission to read `/dev/input/event*` and create a virtual passthrough keyboard on `/dev/uinput`:

```sh
sudo install -Dm644 packaging/99-wayland-vinput.rules /etc/udev/rules.d/99-wayland-vinput.rules
sudo modprobe uinput
sudo udevadm control --reload-rules
sudo udevadm trigger --sysname-match=uinput
sudo usermod -aG input "$USER"
```

**Important: Reboot your computer once after running `usermod`.** Logging out and back in is often not enough because `systemd --user` keeps the old group list until a full reboot.

#### 5. Turn off other input methods and enable `wayland-vinput`

Install the systemd user services, disable conflicting IMEs (such as `fcitx5` or `ibus` if installed), and start both `wayland-vinput` services:

```sh
install -Dm644 packaging/wayland-vinput.service ~/.config/systemd/user/wayland-vinput.service
install -Dm644 packaging/wayland-vinput-tray.service ~/.config/systemd/user/wayland-vinput-tray.service
systemctl --user daemon-reload

# Stop conflicting IME if you used fcitx5 before (skip if not installed)
systemctl --user disable --now fcitx5.service 2>/dev/null || true

# Clean up legacy 3rd candidate service if upgrading from an older version
systemctl --user disable --now wayland-vinput-candidates.service 2>/dev/null || true
rm -f ~/.config/systemd/user/wayland-vinput-candidates.service

systemctl --user enable --now wayland-vinput.service wayland-vinput-tray.service
```

Optional cleanup if you migrated from `fcitx5`: remove `XMODIFIERS="@im=fcitx"` from your compositor config or `~/.config/environment.d/` so newly launched apps do not try to talk to Fcitx5.

#### 6. Verify it works

Check that both services are running and the daemon responds over IPC:

```sh
systemctl --user is-active wayland-vinput.service wayland-vinput-tray.service
wayland-vinput status
```

You should see `active` twice and a JSON status line like:

```json
{"enabled":true,"mode":"telex","profile":"standard-vi","app_id":"...","window_id":12,"restore_double_tone_undo":false,"browser_safe_strategy":"space-backspace","toggle_hotkey":"ctrl+shift"}
```

Open the Settings window anytime from your app launcher (**VINput Settings**), by right-clicking the tray icon (**Open Settings...**), or from a terminal:

```sh
wayland-vinput gui
```

---

### Everyday Usage

- **Toggle input language**: Tap and release **`Ctrl+Shift`** (default), or left-click the **`VI` / `ZH` / `EN`** badge in your system tray. A brief click-through mode pill (`VI` in blue, `ZH` in crimson `#C9342B`, `EN` in graphite) appears beside the live text cursor on `text-input-v3` apps, near the pointer on terminals and XWayland apps, or bottom-center as a fallback. You can hide the mode pill anytime from **General -> Appearance** or the tray menu, or opt in to **Show Badge on Window Switch** (`0.7s`).
- **One-tap raw ASCII word restore**: Press **`Alt+Backspace`** to revert the word you are typing (or just finished typing) back to raw ASCII (`dóc` -> `docs`, `tét` -> `test`, `lít` -> `list`). If the word was not transformed, `Alt+Backspace` passes straight through to the app as usual.
- **Change the toggle hotkey**: Open **VINput Settings -> General -> Shortcuts**, click **Record...** to press any new shortcut (e.g. `Alt+Z`, `Ctrl+Space`, `Alt+Shift`, ``Alt+` ``, `F12`), or choose from **Presets**. Changes apply immediately and warn you if the shortcut conflicts with your Niri `config.kdl`.
- **Emergency keyboard release**: Press **`Ctrl+Alt+Shift+Esc`** at any time to immediately ungrab all keyboards and stop the daemon. This safety shortcut cannot be overridden or suspended.
- **Quick tray controls**: Right-click the tray icon to toggle VI/EN, switch the profile of the currently focused app, toggle Strict Telex Undo or Show Mode Popup, open Settings, reload config, or restart the daemon.
- **App profiles**:
  - `Auto-English`: Starts in English for terminals, editors, games, and VINput Settings (`kitty`, `foot`, `alacritty`, `code`, `steam_app_*`, `io.github.longme179.WaylandVinput`, etc.). You can still toggle to VI manually for that window.
  - `Browser-Safe`: Prevents browser address bars and web/Electron editors (browsers, Flatpak browsers, PWAs, Slack, Discord, Obsidian, Notion, OnlyOffice, Thunderbird) from dropping diacritics. Supports `space-backspace`, `shift-left`, and `direct` (pure backspace for editors sensitive to space insertion).
  - `Standard VI`: Always starts in Vietnamese Telex mode.
  - Add any running app (with window title shown) from **VINput Settings -> App Profiles -> Pick Window**, or click **Merge Office Defaults** to add modern web/chat/office defaults without overwriting custom rules.
- **Macros (shorthand)**: Add triggers (plain words or prefixed with `;`, `/`, `:` plus digits like `ko`, `;sig`, `/date`, `q1`) and single-line or multi-line expansions in **VINput Settings -> Macros**. Supports automatic capitalization (`ko`/`Ko`/`KO`), live local date/time tokens (`{date}`, `{date_iso}`, `{date_vn}`, `{time}`), a 1-click **Office Starter Pack**, and **Import / Export Clipboard** (compatible with UniKey `trigger:replacement` and TOML).
- **Switch Light / Dark appearance**: Open **VINput Settings -> General -> Appearance** and pick **System**, **Light**, or **Dark**. Your selection is saved separately in `~/.config/wayland-vinput/gui.json` and updates the native overlay live.
- **Enable Chinese (Pinyin) or multiple languages**: Open **VINput Settings -> General -> Input Languages** and turn on **Chinese (Pinyin)**. No extra background service is required because `wayland-vinput-tray.service` renders the candidate card natively near the caret or pointer. Your toggle hotkey then cycles `EN -> VI -> ZH -> EN`, the tray, mode pill, and Settings header show the crimson `ZH` badge, and you can pick Hanzi with `1`-`9`, `Space`, mouse click, or page with `-`/`=` / `PageUp`/`PageDown` (`Enter` commits raw ASCII, `Esc` cancels). Leaving only `vi-telex` enabled keeps the exact 2-state `VI <-> EN` flow with zero extra RAM.

---

### Configuration File

Configuration lives at `~/.config/wayland-vinput/config.toml` (or `$XDG_CONFIG_HOME/wayland-vinput/config.toml`). The Settings window theme preference lives separately in `~/.config/wayland-vinput/gui.json`. You can edit `config.toml` through `wayland-vinput gui` or copy the starter file:

```sh
install -Dm644 packaging/config.example.toml ~/.config/wayland-vinput/config.toml
wayland-vinput reload
```

Key options in `config.toml`:

| Field | Default | What it does |
| :--- | :--- | :--- |
| `enabled_engines` | `["vi-telex"]` | Ordered list of active input engines (`vi-telex`, `zh-pinyin`). With one engine, the toggle hotkey flips `VI <-> EN`; with two or more, it cycles `EN -> engine[0] -> engine[1] -> EN`. |
| `toggle_hotkey` | `"ctrl+shift"` | Language toggle shortcut. Accepts 2+ modifier chords (`ctrl+shift`, `alt+shift`, `ctrl+alt`, `super+shift`), modifier+key chords (`alt+z`, `ctrl+space`, `ctrl+shift+space`, `alt+grave`), or standalone function/dedicated keys (`f1`..`f12`, `pause`, `scrolllock`, `insert`, `capslock`). |
| `default_profile` | `"standard-vi"` | Fallback profile for apps not listed under `[profiles]` (`standard-vi`, `browser-safe`, or `auto-en`). |
| `browser_safe_strategy` | `"space-backspace"` | Commit workaround for browsers and web/Electron editors (`space-backspace`, `shift-left`, or `direct`). |
| `restore_double_tone_undo` | `false` | `false` (**Strict Telex Undo**, default) is pure WYSIWYG mid-word undo: once you double-press a Telex key to clear a mark (`t-u-r-r-n` -> `turn`, `u-s-s-e-r` -> `user`, `m-a-n-a-a-g-e` -> `manage`, `l-o-o-o-k` -> `look`, `o-f-f` -> `of`), subsequent letters never re-double it (type a 3rd key like `c-o-f-f-f-e-e` -> `coffee` when needed). Set to `true` to auto-restore raw double letters for straight-through English typing (`coffee`, `buffer`, `office`, `pass`, `veneer`). |
| `[profiles]` | Built-in lists | `standard_vi`, `browser_safe`, and `auto_en` lists of `app_id` patterns (case-insensitive, supports trailing `*` wildcard). Precedence: `standard_vi` -> `browser_safe` -> `auto_en` -> `default_profile`. |
| `[macros]` | `{}` | Shorthand expansions triggered on word boundaries with automatic capitalization. |

---

### CLI Commands & Bar / Quickshell IPC

#### CLI

```sh
wayland-vinput status              # Print current daemon state as JSON
wayland-vinput toggle              # Toggle VI / EN on the focused window
wayland-vinput on                  # Switch focused window to Vietnamese
wayland-vinput off                 # Switch focused window to English
wayland-vinput reload              # Reload config.toml without restarting
wayland-vinput watch               # Stream live state JSONL events (for Quickshell / Waybar)
wayland-vinput gui [--page general|profiles|macros|sandbox] # Open pure-Rust Iced Settings window
wayland-vinput install [--skip-systemd]              # Install binary, icon, desktop entry, and systemd units
wayland-vinput uninstall [--purge-config]            # Remove installed user files and services
wayland-vinput --simulate "nhungw"                   # Test VI Telex offline (loads config.toml macros)
wayland-vinput --simulate "nihao1" --engine zh-pinyin # Test ZH Pinyin offline with candidate trace
```

Pass `--socket <path>` to target a custom Unix socket (default: `$XDG_RUNTIME_DIR/wayland-vinput.sock`, override with `WAYLAND_VINPUT_SOCKET`).

#### JSONL IPC commands

Connect to `$XDG_RUNTIME_DIR/wayland-vinput.sock` (mode `0600`). The daemon immediately sends the current state line and broadcasts updates on every change. Supported client commands (one JSON object per line):

```json
{"cmd":"toggle"}
{"cmd":"set_enabled","enabled":true}
{"cmd":"set_active_engine","engine":"zh-pinyin"}
{"cmd":"set_enabled_engines","engines":["vi-telex","zh-pinyin"],"persist":true}
{"cmd":"select_candidate","index":0}
{"cmd":"get_state"}
{"cmd":"reload_config"}
{"cmd":"set_app_profile","app_id":"helium","profile":"browser-safe","persist":true}
{"cmd":"set_restore_double_tone_undo","enabled":false,"persist":true}
{"cmd":"set_toggle_hotkey","hotkey":"alt+z","persist":true}
{"cmd":"set_hotkey_capture","active":true}
```

---

### Troubleshooting

- **Daemon fails to start or cannot grab keyboard**: Run `groups` and confirm `input` is listed. If you just ran `usermod -aG input "$USER"`, reboot once so `systemd --user` picks up the new group. Check logs with:
  ```sh
  journalctl --user -u wayland-vinput.service -u wayland-vinput-tray.service -n 50 --no-pager
  ```
- **Nothing happens when typing in a terminal or editor**: Terminals and IDEs (`kitty`, `alacritty`, `code`, etc.) belong to `Auto-English` by default. Tap `Ctrl+Shift` (or your configured hotkey) to switch that window to `VI`, or move its `app_id` in **VINput Settings -> App Profiles**.
- **Shortcut does not trigger**: Check **VINput Settings -> General -> Shortcuts** for a Niri `config.kdl` conflict advisory, or pick another preset like `Alt+Z` or `Ctrl+Space`.
- **Keyboard feels stuck**: Press `Ctrl+Alt+Shift+Esc` to immediately release all keyboards, then inspect `journalctl --user -u wayland-vinput.service`.

---

### Uninstall

```sh
systemctl --user disable --now wayland-vinput-tray.service wayland-vinput.service 2>/dev/null || true
systemctl --user disable --now wayland-vinput-candidates.service 2>/dev/null || true
rm -f ~/.config/systemd/user/wayland-vinput.service ~/.config/systemd/user/wayland-vinput-tray.service ~/.config/systemd/user/wayland-vinput-candidates.service
systemctl --user daemon-reload
rm -f ~/.local/bin/wayland-vinput ~/.local/share/applications/wayland-vinput.desktop ~/.local/share/icons/hicolor/scalable/apps/wayland-vinput.svg
rm -rf ~/.local/share/wayland-vinput
sudo rm -f /etc/udev/rules.d/99-wayland-vinput.rules
sudo udevadm control --reload-rules
```

Optional: remove your personal settings with `rm -rf ~/.config/wayland-vinput`.

### Development & Testing

```sh
./scripts/check.sh
```

Visual design guidelines for the pure-Rust Settings GUI, candidate popup, and tray icon are documented in [DESIGN.md](DESIGN.md). To fork this project and add a new language engine without touching Vietnamese Telex, follow [docs/ADDING_AN_ENGINE.md](docs/ADDING_AN_ENGINE.md).

---

## Tiếng Việt

### `wayland-vinput` là gì?

Gõ tiếng Việt trên Wayland (đặc biệt trên các trình duyệt nhân Chromium/Helium và app Electron) rất hay gặp tình trạng mất dấu, nhảy chữ trên thanh địa chỉ, hoặc phải kéo theo cả hệ thống IME cồng kềnh. `wayland-vinput` (tên hiển thị **VINput**) giải quyết vấn đề này bằng kiến trúc gọn nhẹ viết bằng Rust:

- **Gõ mượt và siêu nhẹ**: Đọc bàn phím trực tiếp qua `evdev`, chuyển thẳng phím tiếng Anh qua `uinput` và gõ chữ tiếng Việt qua `zwp_virtual_keyboard_v1` bằng cặp bảng phím XKB tĩnh cấp phát sẵn (~5 MB RAM, 1 luồng duy nhất, độ trễ xử lý lõi Telex `90 ns` p50, không nạp lại keymap giữa câu khi gõ `Space`/`Enter`/`Tab`/dấu câu ASCII).
- **Bộ gõ Telex chuẩn xác và dễ đoán**: Bỏ dấu kiểu mới (`hoà`, `uý`, `tưởng`), hỗ trợ gõ chữ `đ` tự do toàn âm tiết (`d-o-d-o-n-g-j` -> `động`, `d-o-o-n-g-d-j` -> `động`, `d-u-o-w-n-g-f-d` -> `đường`), đổi nhanh dấu mũ và dấu móc (`t-o-w-o` -> `tô`, `t-o-o-w` -> `tơ`), hỗ trợ đầy đủ `uwo`/`uwow`/`bwow` cho vần `ươ`, sửa dấu nhầm sau vần tắc (`b-a-t-f-s` -> `bát`, `v-i-e-e-t-f-s` -> `viết`), từ điển **14.956 âm tiết** tiếng Việt kèm chữ đơn lập (`â`, `ă`, `đ`), **Strict Telex Undo** chuẩn WYSIWYG làm mặc định (đã bấm đúp để khử dấu giữa từ thì không bao giờ tự nhân đôi chữ ngược lại: `t-u-r-r-n` -> `turn`, `u-s-s-e-r` -> `user`, `m-a-n-a-a-g-e` -> `manage`, `l-o-o-o-k` -> `look`; tắt tùy chọn này nếu thích gõ lướt thẳng để tự khôi phục từ tiếng Anh chữ đôi như `coffee`, `buffer`, `pass`), phím **`Alt+Backspace`** khôi phục 1 chạm về ASCII thô (`dóc` -> `docs`, `tét` -> `test`), Undo sâu 12 từ hỗ trợ Backspace xuyên dấu câu (`, `, `. `, `) `), và tự động bảo vệ email (`docs@company.com`, vẫn giữ `@Hùng`), URL (`https://...`), `www.`, công thức bảng tính (`=MAX(`, `=NOW(`), `camelCase` (`macOS`, `eDocs`), và sở hữu cách tiếng Việt (`Hùng's`).
- **Tự nhận diện ứng dụng theo cửa sổ trên hầu hết compositor wlroots**: Nhớ riêng trạng thái `VI` / `ZH` / `EN` cho từng cửa sổ và tự áp dụng `Auto-English`, `Browser-Safe` (`space-backspace`, `shift-left`, hoặc `direct`), `Standard VI` qua IPC gốc của **Niri**, **Hyprland**, **Sway**, cùng giao thức chuẩn `zwlr_foreign_toplevel_manager_v1` cho **River**, **Labwc**, **Wayfire** và các compositor wlroots khác. Hỗ trợ hiển thị tiêu đề cửa sổ trong **Pick Window** và nút **Merge Office Defaults** 1 chạm.
- **Tự do đổi phím tắt chuyển VI-EN**: Hỗ trợ cả kiểu bấm thả phím bổ trợ (`Ctrl+Shift`, `Alt+Shift`, `Ctrl+Alt`, `Super+Shift` kèm N-key rollover) lẫn tổ hợp phím nhấn không làm rò ký tự (`Alt+Z`, `Ctrl+Space`, ``Alt+` ``, `F12`). Có thể ghi phím trực tiếp trong cài đặt kèm cảnh báo nếu bị trùng phím tắt với `config.kdl` của Niri.
- **Khay hệ thống, lớp phủ an toàn lockscreen và cửa sổ Settings 100% Rust**: Dịch vụ `wayland-vinput-tray.service` (`ksni`) vừa hiển thị icon khay hệ thống (chuột trái chuyển ngôn ngữ, chuột phải mở menu nhanh kèm công tắc **Show Mode Popup**), vừa tự vẽ cả huy hiệu báo chế độ (`VI` xanh dương `#0071E3`, `ZH` đỏ thẫm `#C9342B`, `EN` xám than) lẫn bảng chọn chữ tiếng Trung `1-9` bằng Pango/Cairo ngay trong `src/overlay/` với cơ chế định vị 3 tầng. Tự động ẩn lớp phủ trên màn hình khóa/overview để tránh lỗi compositor, kèm tùy chọn bật huy hiệu khi đổi cửa sổ (`0,7s`, tắt mặc định). Cửa sổ cài đặt `wayland-vinput gui` viết thuần Rust bằng Iced 0.14 (`tiny-skia`, không cần Python, GTK4 hay Libadwaita) theo [DESIGN.md](DESIGN.md) với nút chuyển **System / Light / Dark** đồng bộ tức thì sang lớp phủ.
- **Gõ tắt văn phòng & kiến trúc modular đa ngôn ngữ**: Hỗ trợ từ khóa gõ tắt có tiền tố `;`, `/`, `:` và chữ số (`ko`, `;sig`, `/date`, `q1`), nội dung nhiều dòng, tự đồng bộ chữ hoa (`ko`/`Ko`/`KO`), biến ngày/giờ động (`{date}`, `{date_iso}`, `{date_vn}`, `{time}`), bộ mẫu **Office Starter Pack**, và **Nhập / Xuất Clipboard** tương thích UniKey/TOML. Bộ gõ Telex (`vi-telex`) được cô lập hoàn toàn và bật mặc định duy nhất (`enabled_engines = ["vi-telex"]`), đi kèm bộ gõ **Tiếng Trung giản thể Pinyin (`zh-pinyin`)** bật tùy chọn. Xem [docs/ADDING_AN_ENGINE.md](docs/ADDING_AN_ENGINE.md).

### Xem nhanh giao diện

<table width="100%">
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/profiles-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/profiles-light.png" />
        <img src="docs/screenshots/profiles-dark.png" alt="Quản lý App Profiles theo 3 nhóm bằng Iced 0.14" width="100%" />
      </picture><br />
      <sub><strong>App Profiles</strong> · Chia 3 nhóm gọn gàng, nút Merge Office Defaults &amp; chọn cửa sổ theo tiêu đề</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/macros-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/macros-light.png" />
        <img src="docs/screenshots/macros-dark.png" alt="Quản lý từ gõ tắt Macros nhiều dòng và biến ngày giờ" width="100%" />
      </picture><br />
      <sub><strong>Gõ tắt (Macros)</strong> · Soạn thảo nhiều dòng, biến <code>{date_vn}</code>/<code>{time}</code>, Office Starter Pack &amp; nhập UniKey/TOML</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/sandbox-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/sandbox-light.png" />
        <img src="docs/screenshots/sandbox-dark.png" alt="Gõ thử Sandbox và tình trạng hệ thống" width="100%" />
      </picture><br />
      <sub><strong>Gõ thử &amp; Chẩn đoán</strong> · Ô gõ thử trực tiếp, trace bộ gõ VI Telex / ZH Pinyin &amp; tình trạng service</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/candidates-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/candidates-light.png" />
        <img src="docs/screenshots/candidates-dark.png" alt="Bảng chọn chữ tiếng Trung Pinyin thuần Rust trên Wayland" width="100%" />
      </picture><br />
      <sub><strong>Bảng ứng viên thuần Rust</strong> · Tiếng Trung Pinyin (<code>zh-pinyin</code>) tích hợp thẳng trong <code>wayland-vinput-tray.service</code>, không cướp focus</sub>
    </td>
  </tr>
</table>

---

### Tương thích Compositor & Yêu cầu hệ thống

`wayland-vinput` chạy tốt trên **hầu hết các Wayland compositor gốc wlroots và Smithay** có hỗ trợ `zwp_virtual_keyboard_v1`:

| Compositor | Gõ phím lõi (`zwp_virtual_keyboard_v1`) | Lớp phủ con trỏ & ứng viên (`input-method-v2` + `layer-shell`) | Nhớ VI/EN theo cửa sổ & App Profiles |
| :--- | :---: | :---: | :--- |
| **Niri** | Có | Có | Trực tiếp (`NIRI_SOCKET`, tự tạm dừng khi mở Overview & kiểm tra trùng `config.kdl`) |
| **Hyprland** | Có | Có | Trực tiếp (`HYPRLAND_INSTANCE_SIGNATURE`) |
| **Sway** | Có | Có | Trực tiếp (`SWAYSOCK` i3-IPC) |
| **River, Labwc, Wayfire, dwl, Cage** | Có | Có | Tự động qua `zwlr_foreign_toplevel_manager_v1` |
| **GNOME (Mutter), KDE (KWin), Weston** | Không | Không | Chưa hỗ trợ do các compositor này không mở giao thức `zwp_virtual_keyboard_v1` |

Yêu cầu hệ thống:

- **Chạy bản dựng sẵn**: Linux `x86_64` với `glibc >= 2.39` (Ubuntu 24.04+, Fedora 40+, Arch Linux, Debian 13+). **Không cần cài Python, GTK4 hay Libadwaita** (`ldd` chỉ liên kết `libc`, `libm`, `libgcc_s`; `libcairo`/`libpangocairo` chỉ nạp lười qua `dlopen` khi mở bảng ứng viên tiếng Trung).
- **Tự biên dịch từ mã nguồn**: **Rust 1.88+** (edition 2024) và `cargo`.
- **Quyền truy cập bàn phím**: Module kernel `uinput` và tài khoản thuộc nhóm `input` (xem Bước 4).

---

### Hướng dẫn tải xuống và cài đặt từng bước

#### Cách 1: Tải 1 file binary duy nhất trên GitHub Releases (Linux x86_64 — Nhanh nhất)

Tải tệp `wayland-vinput-v0.4.0-linux-x86_64` tại trang [GitHub Releases](https://github.com/longme179/wayland-VINput/releases), cấp quyền chạy rồi gọi lệnh cài đặt tích hợp sẵn:

```sh
chmod +x wayland-vinput-v0.4.0-linux-x86_64
./wayland-vinput-v0.4.0-linux-x86_64 install
```

Lệnh `install` tích hợp sẵn sẽ tự chép binary vào `~/.local/bin/wayland-vinput`, cài biểu tượng, shortcut mở ứng dụng và 2 dịch vụ systemd, đồng thời in ra bộ lệnh `sudo` một lần duy nhất cho `/dev/uinput` và nhóm `input` nếu máy bạn chưa cấp quyền. Khi cần gỡ, chỉ cần chạy `wayland-vinput uninstall` (thêm `--purge-config` nếu muốn xóa cả `~/.config/wayland-vinput`).

#### Cách 2: Tự biên dịch từ mã nguồn

##### Bước 1: Cài công cụ biên dịch

Chọn lệnh tương ứng với bản phân phối Linux bạn đang dùng:

- **Fedora (42, 43, 44)**:
  ```sh
  sudo dnf install git rust cargo
  ```
- **Arch Linux / CachyOS**:
  ```sh
  sudo pacman -S git rust
  ```
- **Ubuntu / Debian**:
  ```sh
  sudo apt install git build-essential
  ```
  Nếu bản Ubuntu/Debian của bạn có `rustc` cũ hơn 1.88, hãy cài Rust mới nhất qua [rustup.rs](https://rustup.rs):
  ```sh
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

#### Bước 2: Tải mã nguồn về máy

```sh
git clone https://github.com/longme179/wayland-VINput.git
cd wayland-VINput
```

#### Bước 3: Biên dịch và cài đặt

Biên dịch bản release (thêm `--no-default-features` nếu muốn bản gọn không kèm Settings GUI) rồi chạy lệnh `install` tích hợp sẵn:

```sh
cargo build --release
./target/release/wayland-vinput install
```

Đảm bảo thư mục `~/.local/bin` nằm trong biến `$PATH` để bạn có thể chạy lệnh `wayland-vinput` và mở **VINput Settings** từ app launcher.

#### Bước 4: Cấp quyền đọc bàn phím và tạo phím ảo (chỉ làm một lần)

```sh
sudo install -Dm644 packaging/99-wayland-vinput.rules /etc/udev/rules.d/99-wayland-vinput.rules
sudo modprobe uinput
sudo udevadm control --reload-rules
sudo udevadm trigger --sysname-match=uinput
sudo usermod -aG input "$USER"
```

**Lưu ý quan trọng: Hãy khởi động lại máy (reboot) một lần sau lệnh `usermod`.** Chỉ đăng xuất rồi đăng nhập lại thường không đủ vì `systemd --user` vẫn giữ danh sách nhóm quyền cũ cho đến khi khởi động lại.

#### Bước 5: Tắt bộ gõ cũ và bật `wayland-vinput` tự chạy cùng hệ thống

```sh
install -Dm644 packaging/wayland-vinput.service ~/.config/systemd/user/wayland-vinput.service
install -Dm644 packaging/wayland-vinput-tray.service ~/.config/systemd/user/wayland-vinput-tray.service
systemctl --user daemon-reload

# Tắt fcitx5 nếu trước đó bạn đang dùng để tránh xung đột bộ gõ
systemctl --user disable --now fcitx5.service 2>/dev/null || true

# Dọn service bảng ứng viên cũ nếu bạn nâng cấp từ bản trước
systemctl --user disable --now wayland-vinput-candidates.service 2>/dev/null || true
rm -f ~/.config/systemd/user/wayland-vinput-candidates.service

systemctl --user enable --now wayland-vinput.service wayland-vinput-tray.service
```

Nếu trước đây bạn có khai báo `XMODIFIERS="@im=fcitx"` trong cấu hình compositor hoặc `~/.config/environment.d/`, bạn có thể xóa dòng đó đi cho sạch hệ thống.

#### Bước 6: Kiểm tra và bắt đầu gõ

Chạy hai lệnh sau để xác nhận cả bộ gõ và icon khay hệ thống đều đã sẵn sàng:

```sh
systemctl --user is-active wayland-vinput.service wayland-vinput-tray.service
wayland-vinput status
```

Nếu thấy hai dòng `active` kèm một dòng JSON trạng thái (`"toggle_hotkey":"ctrl+shift"`) là bạn đã cài thành công.

Để mở giao diện cài đặt bất cứ lúc nào, tìm **VINput Settings** trong app launcher, chuột phải vào icon trên khay hệ thống rồi chọn **Open Settings...**, hoặc chạy:

```sh
wayland-vinput gui
```

---

### Hướng dẫn sử dụng hằng ngày

- **Chuyển nhanh ngôn ngữ**: Bấm rồi thả tổ hợp **`Ctrl+Shift`** (mặc định), hoặc bấm chuột trái vào biểu tượng **`VI` / `ZH` / `EN`** trên khay hệ thống. Huy hiệu báo chế độ (`VI` xanh dương, `ZH` đỏ thẫm `#C9342B`, `EN` xám than) hiện xuyên chuột ngay cạnh con trỏ văn bản trên ứng dụng `text-input-v3`, hoặc gần con trỏ chuột trong terminal/XWayland, rồi tự ẩn sau 1,1 giây. Bạn có thể tắt/bật nhanh huy hiệu từ **General -> Appearance** hoặc menu chuột phải Tray, và tùy chọn bật thêm **Show Badge on Window Switch** (`0,7s`).
- **Khôi phục nhanh 1 từ về ASCII thô**: Nhấn **`Alt+Backspace`** để hoàn nguyên từ đang gõ hoặc vừa gõ xong về nguyên bản tiếng Anh (`dóc` -> `docs`, `tét` -> `test`, `lít` -> `list`). Nếu từ đó chưa bị biến đổi dấu, `Alt+Backspace` vẫn truyền thẳng cho ứng dụng như bình thường.
- **Đổi phím tắt theo thói quen của bạn**: Mở **VINput Settings -> General -> Shortcuts**, bấm **Record...** rồi nhấn tổ hợp muốn dùng (ví dụ `Alt+Z` kiểu EVKey/UniKey, `Ctrl+Space`, `Alt+Shift`, ``Alt+` ``, `F12`), hoặc chọn nhanh trong **Presets**. Phím tắt có hiệu lực ngay lập tức và sẽ báo nhẹ nếu trùng với phím tắt sẵn có trong `config.kdl` của Niri.
- **Phím thoát khẩn cấp nhả bàn phím**: Luôn có tổ hợp an toàn **`Ctrl+Alt+Shift+Esc`** để nhả toàn bộ bàn phím và dừng daemon ngay lập tức nếu gặp sự cố. Tổ hợp này không thể bị ghi đè.
- **Cài đặt nhanh bằng chuột phải trên Tray**: Chuột phải vào icon `VI` / `EN` để bật/tắt tiếng Việt, đổi profile cho đúng cửa sổ đang mở, bật/tắt Strict Telex Undo hoặc Show Mode Popup, mở Settings, tải lại cấu hình hoặc khởi động lại daemon.
- **Phân loại ứng dụng thông minh (App Profiles)**:
  - `Auto-English`: Tự chuyển sang tiếng Anh khi vào terminal, IDE, game và chính cửa sổ VINput Settings (`kitty`, `foot`, `alacritty`, `code`, `steam_app_*`, `io.github.longme179.WaylandVinput`...). Khi cần gõ tiếng Việt ngay trong cửa sổ đó, bạn chỉ cần bấm phím tắt chuyển sang `VI`.
  - `Browser-Safe`: Dùng cơ chế gõ an toàn cho trình duyệt và app web/Electron (Chrome, Chromium, Helium, Firefox, Zen, Flatpak browser, PWA, Slack, Discord, Obsidian, Notion, OnlyOffice, Thunderbird). Hỗ trợ `space-backspace`, `shift-left`, và `direct` (xóa thuần không chèn khoảng trắng cho khung nhập nhạy dấu cách).
  - `Standard VI`: Luôn mở sẵn tiếng Việt (phù hợp cho Telegram, ứng dụng ghi chú, soạn thảo).
  - Thêm nhanh ứng dụng đang mở (kèm tiêu đề cửa sổ) qua **App Profiles -> Pick Window**, hoặc bấm **Merge Office Defaults** để gộp nhanh danh sách app văn phòng/chat mà không ghi đè luật bạn đã tự cấu hình.
- **Từ gõ tắt (Macros)**: Hỗ trợ từ khóa thường hoặc có tiền tố `;`, `/`, `:` và chữ số (`ko`, `;sig`, `/date`, `q1`), nội dung 1 dòng hoặc nhiều dòng, tự đồng bộ chữ hoa (`ko`/`Ko`/`KO`), biến ngày/giờ động (`{date}`, `{date_iso}`, `{date_vn}`, `{time}`), bộ **Office Starter Pack** 1 chạm, và **Nhập / Xuất Clipboard** (hỗ trợ cả định dạng UniKey `trigger:replacement` lẫn TOML).
- **Đổi giao diện Sáng / Tối**: Mở **VINput Settings -> General -> Appearance** rồi chọn **System**, **Light**, hoặc **Dark**. Lựa chọn này được lưu riêng trong `~/.config/wayland-vinput/gui.json` và tự cập nhật ngay cho lớp phủ Wayland.
- **Bật thêm Tiếng Trung (Pinyin) hoặc đa ngôn ngữ**: Mở **VINput Settings -> General -> Input Languages** rồi bật **Chinese (Pinyin)**. Không cần cài thêm service thứ ba vì `wayland-vinput-tray.service` đã dựng sẵn bảng chọn chữ ngay trong tiến trình Rust. Phím tắt khi đó xoay vòng `EN -> VI -> ZH -> EN`, khay hệ thống, huy hiệu báo chế độ và thanh tiêu đề Settings hiển thị màu đỏ thẫm `ZH`, và bạn có thể chọn chữ Hán bằng phím `1`-`9`, `Space`, click chuột hoặc lật trang bằng `-`/`=` / `PageUp`/`PageDown` (`Enter` xuất chữ Latin gốc, `Esc` hủy). Nếu chỉ giữ nguyên `vi-telex`, toàn bộ thao tác `VI <-> EN` và mức RAM giữ nguyên không đổi.

---

### Tệp cấu hình (`config.toml`)

Cấu hình cá nhân được lưu tại `~/.config/wayland-vinput/config.toml` (hoặc `$XDG_CONFIG_HOME/wayland-vinput/config.toml`). Tùy chọn giao diện của cửa sổ Settings được lưu riêng tại `~/.config/wayland-vinput/gui.json`. Mọi thao tác trong `wayland-vinput gui` đều tự lưu và áp dụng ngay. Nếu thích chỉnh tay, bạn có thể chép file mẫu:

```sh
install -Dm644 packaging/config.example.toml ~/.config/wayland-vinput/config.toml
wayland-vinput reload
```

Các tùy chọn chính:

| Khóa cấu hình | Mặc định | Ý nghĩa |
| :--- | :--- | :--- |
| `enabled_engines` | `["vi-telex"]` | Danh sách bộ gõ đang bật (`vi-telex`, `zh-pinyin`). Khi chỉ có 1 bộ gõ, phím tắt đảo đúng `VI <-> EN`; khi có từ 2 bộ gõ trở lên, phím tắt xoay vòng `EN -> engine[0] -> engine[1] -> EN`. |
| `toggle_hotkey` | `"ctrl+shift"` | Phím tắt chuyển ngôn ngữ. Hỗ trợ tổ hợp từ 2 phím bổ trợ (`ctrl+shift`, `alt+shift`, `ctrl+alt`, `super+shift`), tổ hợp bổ trợ + phím (`alt+z`, `ctrl+space`, `ctrl+shift+space`, `alt+grave`), hoặc phím chức năng đơn (`f1`..`f12`, `pause`, `scrolllock`, `insert`, `capslock`). |
| `default_profile` | `"standard-vi"` | Profile áp dụng cho ứng dụng chưa có trong `[profiles]` (`standard-vi`, `browser-safe`, hoặc `auto-en`). |
| `browser_safe_strategy` | `"space-backspace"` | Cơ chế xử lý trình duyệt và app web/Electron (`space-backspace`, `shift-left`, hoặc `direct`). |
| `restore_double_tone_undo` | `false` | `false` (**Strict Telex Undo**, mặc định) hoạt động theo WYSIWYG tuyệt đối khi sửa giữa từ: hễ đã bấm đúp phím Telex để khử dấu (`t-u-r-r-n` -> `turn`, `u-s-s-e-r` -> `user`, `m-a-n-a-a-g-e` -> `manage`, `l-o-o-o-k` -> `look`, `o-f-f` -> `of`), các chữ sau không bao giờ bị tự nhân đôi lại (khi cần gõ 2 chữ như `coffee`/`off` chỉ cần bấm thêm phím thứ 3: `c-o-f-f-f-e-e`, `o-f-f-f`). Đổi thành `true` nếu bạn quen gõ lướt thẳng không sửa giữa từ để tự khôi phục từ tiếng Anh chữ đôi (`coffee`, `buffer`, `office`, `pass`, `veneer`). |
| `[profiles]` | Danh sách mặc định | 3 danh sách `standard_vi`, `browser_safe`, `auto_en` khớp theo `app_id` (không phân biệt hoa/thường, hỗ trợ dấu `*` ở cuối). Thứ tự ưu tiên: `standard_vi` -> `browser_safe` -> `auto_en` -> `default_profile`. |
| `[macros]` | `{}` | Bảng từ gõ tắt, mở rộng khi gõ khoảng trắng hoặc dấu câu và tự đồng bộ chữ hoa/thường. |

---

### Lệnh dòng lệnh (CLI) và tích hợp thanh trạng thái (Quickshell / Waybar)

#### Các lệnh CLI thường dùng

```sh
wayland-vinput status              # Xem trạng thái hiện tại dưới dạng JSON
wayland-vinput toggle              # Đảo VI / EN cho cửa sổ đang mở
wayland-vinput on                  # Bật tiếng Việt cho cửa sổ đang mở
wayland-vinput off                 # Chuyển sang tiếng Anh cho cửa sổ đang mở
wayland-vinput reload              # Tải lại config.toml không cần khởi động lại daemon
wayland-vinput watch               # Theo dõi luồng sự kiện JSONL liên tục (dùng cho Quickshell / Waybar)
wayland-vinput gui [--page general|profiles|macros|sandbox] # Mở cửa sổ cài đặt
wayland-vinput install [--skip-systemd]              # Cài binary, icon, desktop entry và systemd units
wayland-vinput uninstall [--purge-config]            # Gỡ sạch file người dùng và service đã cài
wayland-vinput --simulate "nhungw"                   # Chạy thử VI Telex (tự nạp macro trong config.toml)
wayland-vinput --simulate "nihao1" --engine zh-pinyin # Chạy thử ZH Pinyin kèm danh sách chữ ứng viên
```

Thêm `--socket <đường_dẫn>` nếu muốn trỏ tới Unix socket khác (mặc định: `$XDG_RUNTIME_DIR/wayland-vinput.sock`, hoặc biến môi trường `WAYLAND_VINPUT_SOCKET`).

#### Giao thức IPC JSONL

Daemon mở Unix socket quyền `0600` tại `$XDG_RUNTIME_DIR/wayland-vinput.sock`. Ngay khi kết nối, daemon gửi 1 dòng JSON trạng thái hiện tại và tự phát sóng mỗi khi đổi chế độ, đổi cửa sổ hoặc đổi cấu hình. Các lệnh client hỗ trợ (mỗi dòng 1 object JSON):

```json
{"cmd":"toggle"}
{"cmd":"set_enabled","enabled":true}
{"cmd":"set_active_engine","engine":"zh-pinyin"}
{"cmd":"set_enabled_engines","engines":["vi-telex","zh-pinyin"],"persist":true}
{"cmd":"select_candidate","index":0}
{"cmd":"get_state"}
{"cmd":"reload_config"}
{"cmd":"set_app_profile","app_id":"helium","profile":"browser-safe","persist":true}
{"cmd":"set_restore_double_tone_undo","enabled":false,"persist":true}
{"cmd":"set_toggle_hotkey","hotkey":"alt+z","persist":true}
{"cmd":"set_hotkey_capture","active":true}
```

---

### Khắc phục nhanh sự cố thường gặp

- **Service báo lỗi hoặc không bắt được bàn phím**: Chạy lệnh `groups` xem đã có chữ `input` chưa. Nếu bạn vừa chạy `usermod -aG input "$USER"` ở Bước 4 thì cần **khởi động lại máy một lần**. Xem nhật ký chi tiết bằng:
  ```sh
  journalctl --user -u wayland-vinput.service -u wayland-vinput-tray.service -n 50 --no-pager
  ```
- **Gõ trong terminal hoặc VS Code không ra tiếng Việt**: Các ứng dụng terminal và trình soạn thảo mặc định nằm trong nhóm `Auto-English` để tránh gõ nhầm dấu khi viết lệnh/code. Bạn chỉ cần bấm `Ctrl+Shift` (hoặc phím tắt đã chọn) để bật `VI` tạm thời, hoặc chuyển ứng dụng đó sang nhóm khác trong **App Profiles**.
- **Bấm phím tắt mới không ăn**: Mở **VINput Settings -> General -> Shortcuts** để xem cảnh báo nếu tổ hợp đang bị Niri chiếm trước trong `config.kdl`, hoặc thử các preset phổ biến như `Alt+Z` và `Ctrl+Space`.
- **Bàn phím có cảm giác bị kẹt**: Bấm ngay `Ctrl+Alt+Shift+Esc` để nhả toàn bộ bàn phím và thoát daemon an toàn, sau đó kiểm tra log bằng `journalctl`.

---

### Gỡ cài đặt hoàn toàn

```sh
systemctl --user disable --now wayland-vinput-tray.service wayland-vinput.service 2>/dev/null || true
systemctl --user disable --now wayland-vinput-candidates.service 2>/dev/null || true
rm -f ~/.config/systemd/user/wayland-vinput.service ~/.config/systemd/user/wayland-vinput-tray.service ~/.config/systemd/user/wayland-vinput-candidates.service
systemctl --user daemon-reload
rm -f ~/.local/bin/wayland-vinput ~/.local/share/applications/wayland-vinput.desktop ~/.local/share/icons/hicolor/scalable/apps/wayland-vinput.svg
rm -rf ~/.local/share/wayland-vinput
sudo rm -f /etc/udev/rules.d/99-wayland-vinput.rules
sudo udevadm control --reload-rules
```

Nếu muốn xóa luôn cấu hình cá nhân, chạy thêm `rm -rf ~/.config/wayland-vinput`.

### Phát triển và chạy bộ kiểm thử

```sh
./scripts/check.sh
```

Quy chuẩn thiết kế giao diện thuần Rust, bảng ứng viên nổi và tray được ghi rõ tại [DESIGN.md](DESIGN.md). Nếu muốn fork dự án và tự thêm ngôn ngữ mới mà không làm ảnh hưởng đến chế độ tiếng Việt, hãy xem cẩm nang [docs/ADDING_AN_ENGINE.md](docs/ADDING_AN_ENGINE.md).
