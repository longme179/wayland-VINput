#!/usr/bin/env bash
set -euo pipefail

SKIP_SYSTEMD=0
for arg in "$@"; do
    case "$arg" in
        --skip-systemd) SKIP_SYSTEMD=1 ;;
        -h|--help)
            echo "Usage: ./install.sh [--skip-systemd]"
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [[ -f "$SCRIPT_DIR/wayland-vinput" && -d "$SCRIPT_DIR/gui" ]]; then
    ROOT_DIR="$SCRIPT_DIR"
    BIN_SRC="$SCRIPT_DIR/wayland-vinput"
elif [[ -f "$SCRIPT_DIR/../target/release/wayland-vinput" && -d "$SCRIPT_DIR/../gui" ]]; then
    ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
    BIN_SRC="$ROOT_DIR/target/release/wayland-vinput"
else
    echo "Could not locate wayland-vinput binary. Extract a release archive or run 'cargo build --release' first." >&2
    exit 1
fi

BIN_DIR="$HOME/.local/bin"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
GUI_DST="$DATA_HOME/wayland-vinput/gui"
APP_DST="$DATA_HOME/applications/wayland-vinput.desktop"
ICON_DST="$DATA_HOME/icons/hicolor/scalable/apps/wayland-vinput.svg"
UNIT_DIR="$CONFIG_HOME/systemd/user"

install -Dm755 "$BIN_SRC" "$BIN_DIR/wayland-vinput"
install -Dm755 "$ROOT_DIR/gui/wayland_vinput_gui.py" "$GUI_DST/wayland_vinput_gui.py"
install -Dm644 "$ROOT_DIR/gui/ui_common.py" "$GUI_DST/ui_common.py"
install -Dm644 "$ROOT_DIR/gui/config_store.py" "$GUI_DST/config_store.py"
install -Dm644 "$ROOT_DIR/gui/ipc_client.py" "$GUI_DST/ipc_client.py"
install -Dm644 "$ROOT_DIR/gui/style.css" "$GUI_DST/style.css"
rm -f "$GUI_DST/wayland_vinput_candidates.py"
install -Dm644 "$ROOT_DIR/packaging/wayland-vinput.desktop" "$APP_DST"
install -Dm644 "$ROOT_DIR/packaging/wayland-vinput.svg" "$ICON_DST"
install -Dm644 "$ROOT_DIR/packaging/wayland-vinput.service" "$UNIT_DIR/wayland-vinput.service"
install -Dm644 "$ROOT_DIR/packaging/wayland-vinput-tray.service" "$UNIT_DIR/wayland-vinput-tray.service"

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed wayland-vinput files into $BIN_DIR and $DATA_HOME/wayland-vinput."

NEEDS_PRIV_SETUP=0
if ! id -nG "$USER" 2>/dev/null | tr ' ' '\n' | grep -qx 'input'; then
    NEEDS_PRIV_SETUP=1
fi
if [[ ! -f /etc/udev/rules.d/99-wayland-vinput.rules ]]; then
    NEEDS_PRIV_SETUP=1
fi

if [[ "$NEEDS_PRIV_SETUP" -eq 1 ]]; then
    cat <<EOF

One-time system permission setup required (run once, then reboot):
  sudo install -Dm644 "$ROOT_DIR/packaging/99-wayland-vinput.rules" /etc/udev/rules.d/99-wayland-vinput.rules
  sudo modprobe uinput
  sudo udevadm control --reload-rules
  sudo udevadm trigger --sysname-match=uinput
  sudo usermod -aG input "\$USER"

After rebooting, enable the services:
  systemctl --user daemon-reload
  systemctl --user enable --now wayland-vinput.service wayland-vinput-tray.service
EOF
elif [[ "$SKIP_SYSTEMD" -eq 0 ]] && command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload
    systemctl --user disable --now wayland-vinput-candidates.service 2>/dev/null || true
    rm -f "$UNIT_DIR/wayland-vinput-candidates.service"
    systemctl --user enable --now wayland-vinput.service wayland-vinput-tray.service
    echo "Services enabled and started: wayland-vinput.service, wayland-vinput-tray.service"
fi
