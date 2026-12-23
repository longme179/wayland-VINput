# wayland-vinput

`wayland-vinput` is a standalone Vietnamese Telex input method for Wayland under Niri. It uses new-style tone placement (`hoà`, `uý`, `tưởng`), uploads a static `EIGHT_LEVEL` XKB keymap over `zwp_virtual_keyboard_v1` for Vietnamese text, and forwards unmodified keys through a `uinput` passthrough device. It tracks per-window modes and profiles over `NIRI_SOCKET` and pairs the single-threaded core daemon with a lightweight Rust system tray (`ksni`) and an on-demand GTK4/libadwaita settings window.

## Components

- **`wayland-vinput daemon`**: Core input daemon (`evdev` grab, `uinput` passthrough, `zwp_virtual_keyboard_v1` injector, 14,438-syllable Telex engine, Niri IPC focus tracker, Unix socket JSONL server).
- **`wayland-vinput tray`**: Standalone `StatusNotifierItem` + `DBusMenu` tray companion (`ksni`). Displays live `VI` (Apple Blue `#0071E3`) / `EN` (Graphite `#48484A`) / `OFF` badges with the active toggle hotkey in tooltips and menu labels, toggles mode on left-click, and provides right-click quick settings (mode toggle, per-app profile switcher, Strict Telex Undo toggle, Open Settings, Reload Config, Restart Daemon).
- **`wayland-vinput gui`**: On-demand GTK4 + libadwaita settings application (`gui/wayland_vinput_gui.py`) styled to the Apple macOS System Settings specification in [DESIGN.md](DESIGN.md) (calibrated Light & Dark surfaces, header `VI | EN` switcher, live Shortcut Recorder with presets and read-only Niri `config.kdl` conflict advisory, 3-tab App Profiles with a live Niri window picker, Macros editor, and Live Typing Sandbox & Diagnostics).

## Build and install

Build requires Rust with edition 2024 support, `cargo`, Linux `evdev` and `uinput`, and a Wayland compositor implementing `zwp_virtual_keyboard_v1`. The optional settings GUI requires `python3`, `python3-gobject`, `gtk4`, and `libadwaita` 1.x.

Build and install the release binary, GUI assets, icon, and desktop entry:

```sh
cargo build --release
install -Dm755 target/release/wayland-vinput ~/.local/bin/wayland-vinput
install -Dm755 gui/wayland_vinput_gui.py ~/.local/share/wayland-vinput/gui/wayland_vinput_gui.py
install -Dm644 gui/config_store.py ~/.local/share/wayland-vinput/gui/config_store.py
install -Dm644 gui/ipc_client.py ~/.local/share/wayland-vinput/gui/ipc_client.py
install -Dm644 gui/style.css ~/.local/share/wayland-vinput/gui/style.css
install -Dm644 packaging/wayland-vinput.desktop ~/.local/share/applications/wayland-vinput.desktop
install -Dm644 packaging/wayland-vinput.svg ~/.local/share/icons/hicolor/scalable/apps/wayland-vinput.svg
```

## Permissions and udev setup

The daemon reads physical keyboards from `/dev/input/event*` and creates a virtual passthrough keyboard through `/dev/uinput`.

Install the `udev` rule, reload `udev`, and add your user to the `input` group:

```sh
sudo install -Dm644 packaging/99-wayland-vinput.rules /etc/udev/rules.d/99-wayland-vinput.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --sysname-match=uinput
sudo usermod -aG input "$USER"
```

Reboot after `usermod` so your `systemd --user` session manager picks up the `input` supplementary group.

## Systemd user services

Stop and disable `fcitx5.service` before starting `wayland-vinput.service` so the two input methods do not conflict:

```sh
install -Dm644 packaging/wayland-vinput.service ~/.config/systemd/user/wayland-vinput.service
install -Dm644 packaging/wayland-vinput-tray.service ~/.config/systemd/user/wayland-vinput-tray.service
systemctl --user daemon-reload
systemctl --user disable --now fcitx5.service
systemctl --user enable --now wayland-vinput.service wayland-vinput-tray.service
```

Follow daemon or tray logs with `journalctl`:

```sh
journalctl --user -u wayland-vinput.service -u wayland-vinput-tray.service -f
```

## Configuration

By default, the daemon reads `$XDG_CONFIG_HOME/wayland-vinput/config.toml` (falling back to `~/.config/wayland-vinput/config.toml`). Pass `--config <path>` to `wayland-vinput daemon` to override it.

Copy `packaging/config.example.toml` or save from `wayland-vinput gui`:

```sh
install -Dm644 packaging/config.example.toml ~/.config/wayland-vinput/config.toml
```

Supported fields:

- `default_profile`: Fallback profile for unmatched windows (`standard-vi`, `browser-safe`, or `auto-en`). Default is `standard-vi`.
- `browser_safe_strategy`: Replacement strategy in `browser-safe` windows (`space-backspace` or `shift-left`). Default is `space-backspace`.
- `restore_double_tone_undo`: When `false` (default, Strict Telex Undo), explicit double-key tone undo keeps the undone literal (`t-u-r-r-n` -> `turn`, `t-e-s-s-t` -> `test`, `l-o-o-o-k` -> `look`). Set to `true` to restore doubled tone keys on invalid prefixes for English words such as `coffee`, `buffer`, and `issue`.
- `toggle_hotkey`: Configurable Vietnamese/English toggle shortcut. Supports modifier-only tap-and-release chords of 2+ modifiers (`ctrl+shift`, `alt+shift`, `ctrl+alt`, `super+shift`), modifier+key swallowed chords (`alt+z`, `ctrl+space`, `ctrl+shift+space`, `alt+grave`, `super+space`), and standalone non-printing function/dedicated keys (`f1`..`f12`, `pause`, `scrolllock`, `insert`, `capslock`). Rejects bare printable keys and collisions with `ctrl+alt+shift+esc`. Default is `ctrl+shift`.
- `[profiles]`: `auto_en`, `browser_safe`, and `standard_vi` lists of `app_id` patterns (case-insensitive, optional trailing `*` wildcard). Precedence is `standard_vi`, then `browser_safe`, then `auto_en`, then `default_profile`.
- `[macros]`: ASCII triggers mapped to replacement strings expanded on word boundaries with automatic case preservation.

Reload the configuration while the daemon runs:

```sh
wayland-vinput reload
```

You can also run `systemctl --user reload wayland-vinput.service` or send `SIGHUP`.

## Hotkeys and typing behavior

- **Configurable Vi-En toggle (`toggle_hotkey`, default `Ctrl+Shift`)**:
  - **Modifier-only chords** (`Ctrl+Shift`, `Alt+Shift`, `Ctrl+Alt`, `Super+Shift`, etc.): Clean tap-and-release toggles the focused window between Vietnamese and English without swallowing modifier releases. Pressing another key or clicking a pointer button cancels the toggle.
  - **Modifier+key & function-key chords** (`Alt+Z`, `Ctrl+Space`, ``Alt+` ``, `F12`, `Pause`, etc.): Exact modifier match triggers immediately on key press and swallows press, repeat, and release so no trigger character leaks into the active application.
  - Hot-swappable live via `wayland-vinput gui` (**Record...** interactive capture or **Presets**) or IPC (`set_toggle_hotkey`).
- `Ctrl+Alt+Shift+Escape`: Emergency ungrab. Releases all grabbed keyboards and exits immediately (cannot be overridden or suspended during shortcut recording).
- `Shift+Enter` and `Shift+Tab`: Preserved while composing words in Vietnamese mode so chat apps insert newlines instead of submitting.

## IPC and CLI

The daemon binds a `0600` Unix domain socket resolved in this order:

1. `WAYLAND_VINPUT_SOCKET` when set and non-empty.
2. `$XDG_RUNTIME_DIR/wayland-vinput.sock` when `XDG_RUNTIME_DIR` is set and non-empty.
3. `/tmp/wayland-vinput-<uid>.sock`.

Pass `--socket <path>` to override the socket path.

### JSONL protocol

Every message is one UTF-8 JSON object terminated by `\n`. On connect, the daemon writes the current state event and broadcasts updates whenever mode, focus, profile, or settings change:

```json
{"enabled":true,"mode":"telex","profile":"browser-safe","app_id":"helium","window_id":12,"restore_double_tone_undo":false,"browser_safe_strategy":"space-backspace","toggle_hotkey":"ctrl+shift"}
```

Supported client commands:

```json
{"cmd":"toggle"}
{"cmd":"set_enabled","enabled":true}
{"cmd":"get_state"}
{"cmd":"reload_config"}
{"cmd":"set_app_profile","app_id":"helium","profile":"browser-safe","persist":true}
{"cmd":"set_restore_double_tone_undo","enabled":false,"persist":true}
{"cmd":"set_toggle_hotkey","hotkey":"alt+z","persist":true}
{"cmd":"set_hotkey_capture","active":true}
```

Invalid commands or failed config writes return an error reply without stopping the daemon:

```json
{"ok":false,"error":"failed to parse config TOML: ..."}
```

### CLI subcommands

- `wayland-vinput daemon [--config <path>] [--socket <path>]` runs the core input daemon.
- `wayland-vinput tray [--socket <path>]` runs the `StatusNotifierItem` + `DBusMenu` tray icon.
- `wayland-vinput gui [--socket <path>]` opens the GTK4/libadwaita settings window.
- `wayland-vinput status [--socket <path>]` prints the current state JSONL line and exits.
- `wayland-vinput toggle | on | off [--socket <path>]` updates the focused window mode.
- `wayland-vinput reload [--socket <path>]` reloads `config.toml`.
- `wayland-vinput watch [--socket <path>]` streams state events continuously for Quickshell or bar integrations.
- `wayland-vinput --simulate <keystrokes>` prints step-by-step Telex engine diffs without grabbing hardware.

## Verification

Run the Rust and Python test suites:

```sh
./scripts/check.sh
```
