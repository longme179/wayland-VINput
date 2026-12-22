# wayland-im-vtech

`wayland-im-vtech` is a standalone Vietnamese Telex input daemon for Wayland under Niri. It uses new-style tone placement, such as `hoà`, `uý`, and `tưởng`. It uploads a static `EIGHT_LEVEL` XKB keymap over the `zwp_virtual_keyboard_v1` protocol for Vietnamese text and forwards unmodified keys through a `uinput` passthrough device. It reads focus events from the `NIRI_SOCKET` IPC stream to track separate input modes and profiles per window.

## Build and install

Build requires Rust with edition 2024 support, `cargo`, Linux `evdev` and `uinput`, and a Wayland compositor that implements `zwp_virtual_keyboard_v1`.

Build the release binary and install it into `~/.local/bin`:

```sh
cargo build --release
install -Dm755 target/release/wayland-im-vtech ~/.local/bin/wayland-im-vtech
```

## Permissions and udev setup

The daemon reads physical keyboards from `/dev/input/event*` and creates a virtual passthrough keyboard through `/dev/uinput`.

Install the `udev` rule, reload `udev`, and add your user to the `input` group:

```sh
sudo install -Dm644 packaging/99-wayland-im-vtech.rules /etc/udev/rules.d/99-wayland-im-vtech.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --sysname-match=uinput
sudo usermod -aG input "$USER"
```

Reboot after `usermod`. A reboot gives your `systemd --user` session manager the `input` supplementary group.

## Systemd user service

If `fcitx5` is active, stop and disable it before you start `wayland-im-vtech`. Both input methods conflict if they run at the same time.

Install the user unit, disable `fcitx5.service`, and start `wayland-im-vtech.service`:

```sh
install -Dm644 packaging/wayland-im-vtech.service ~/.config/systemd/user/wayland-im-vtech.service
systemctl --user daemon-reload
systemctl --user disable --now fcitx5.service
systemctl --user enable --now wayland-im-vtech.service
```

If `fcitx5` starts from your compositor config instead of `systemd`, stop the running `fcitx5` process and remove its autostart entry before you run the enable command.

Follow daemon logs with `journalctl`:

```sh
journalctl --user -u wayland-im-vtech.service -f
```

## Configuration

By default, the daemon reads `$XDG_CONFIG_HOME/wayland-im-vtech/config.toml`. When `XDG_CONFIG_HOME` is unset or empty, it reads `~/.config/wayland-im-vtech/config.toml`. Pass `--config <path>` to `wayland-im-vtech daemon` to load a different file.

Copy `packaging/config.example.toml` to create your config file:

```sh
install -Dm644 packaging/config.example.toml ~/.config/wayland-im-vtech/config.toml
```

The configuration file supports these fields:

- `default_profile` sets the profile for unmatched windows. Valid values are `standard-vi`, `browser-safe`, and `auto-en`. The default is `standard-vi`.
- `browser_safe_strategy` sets how `browser-safe` windows replace preedit characters in Chromium and Firefox inputs. Valid values are `space-backspace` and `shift-left`. The default is `space-backspace`.
- `[profiles]` defines `auto_en`, `browser_safe`, and `standard_vi` lists of `app_id` patterns. Matching is case-insensitive and supports a trailing `*` wildcard. The daemon checks `standard_vi` first, then `browser_safe`, then `auto_en`, and uses `default_profile` if no pattern matches.
- `[macros]` maps ASCII triggers to replacement strings expanded on a word boundary.

Reload the configuration while the daemon runs:

```sh
wayland-im-vtech reload
```

You can also run `systemctl --user reload wayland-im-vtech.service` or send `SIGHUP` to the daemon process.

## Hotkeys

The daemon monitors two global hotkeys on grabbed keyboards:

- `Ctrl+Shift` toggles the focused window between Vietnamese and English when you release both modifiers cleanly. If you press another key or click a pointer button while you hold `Ctrl` or `Shift`, the daemon cancels the toggle.
- `Ctrl+Alt+Shift+Escape` triggers emergency ungrab. The daemon releases all grabbed keyboards and exits immediately.

## Quickshell IPC and CLI

The daemon binds a Unix domain socket with permissions `0600`. It resolves the socket path in this order:

1. `WAYLAND_IM_VTECH_SOCKET` environment variable when set and non-empty.
2. `$XDG_RUNTIME_DIR/wayland-im-vtech.sock` when `XDG_RUNTIME_DIR` is set and non-empty.
3. `/tmp/wayland-im-vtech-<uid>.sock`.

Pass `--socket <path>` to `wayland-im-vtech daemon` or any client subcommand to override the resolved path.

### JSONL protocol

Every message on the socket is a single UTF-8 JSON object terminated by `\n`. When a client connects, the daemon immediately writes the current state event. Whenever the active window, profile, or enabled state changes, the daemon broadcasts a state event to every connected client:

```json
{"enabled":true,"mode":"telex","profile":"browser-safe","app_id":"helium","window_id":12}
```

Clients can send four commands:

```json
{"cmd":"toggle"}
{"cmd":"set_enabled","enabled":true}
{"cmd":"get_state"}
{"cmd":"reload_config"}
```

Each command returns one state event line to the caller. If a command fails to parse or a config reload fails, the daemon sends an error reply and keeps running:

```json
{"ok":false,"error":"failed to parse config TOML: ..."}
```

### CLI subcommands

Every client subcommand accepts an optional `--socket <path>` flag and prints JSONL responses to stdout:

- `wayland-im-vtech status` connects, prints the current state event, and exits.
- `wayland-im-vtech toggle` toggles the active window mode and prints the updated state.
- `wayland-im-vtech on` sets the active window to Vietnamese and prints the current state.
- `wayland-im-vtech off` sets the active window to English and prints the current state.
- `wayland-im-vtech reload` reloads the configuration file and prints the updated state or an error reply.
- `wayland-im-vtech watch` streams state events to stdout and flushes after every line so Quickshell `Process` consumers receive updates immediately.
