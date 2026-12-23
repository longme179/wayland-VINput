#!/usr/bin/env bash
set -euo pipefail

PURGE_CONFIG=0
SKIP_SYSTEMD=0
for arg in "$@"; do
    case "$arg" in
        --purge-config) PURGE_CONFIG=1 ;;
        --skip-systemd) SKIP_SYSTEMD=1 ;;
        -h|--help)
            echo "Usage: ./uninstall.sh [--purge-config] [--skip-systemd]"
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

BIN_DIR="$HOME/.local/bin"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
UNIT_DIR="$CONFIG_HOME/systemd/user"

if [[ "$SKIP_SYSTEMD" -eq 0 ]] && command -v systemctl >/dev/null 2>&1; then
    systemctl --user disable --now wayland-vinput-tray.service wayland-vinput.service 2>/dev/null || true
    systemctl --user disable --now wayland-vinput-candidates.service 2>/dev/null || true
fi

rm -f "$UNIT_DIR/wayland-vinput.service" \
    "$UNIT_DIR/wayland-vinput-tray.service" \
    "$UNIT_DIR/wayland-vinput-candidates.service"

if [[ "$SKIP_SYSTEMD" -eq 0 ]] && command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload 2>/dev/null || true
fi

rm -f "$BIN_DIR/wayland-vinput" \
    "$DATA_HOME/applications/wayland-vinput.desktop" \
    "$DATA_HOME/icons/hicolor/scalable/apps/wayland-vinput.svg"
rm -rf "$DATA_HOME/wayland-vinput"

if command -v gtk-update-icon-cache >/dev/null 2>&1 && [[ -d "$DATA_HOME/icons/hicolor" ]]; then
    gtk-update-icon-cache -f -t "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
fi

if [[ "$PURGE_CONFIG" -eq 1 ]]; then
    rm -rf "$CONFIG_HOME/wayland-vinput"
fi

echo "Removed wayland-vinput user files."
if [[ -f /etc/udev/rules.d/99-wayland-vinput.rules ]]; then
    echo "Optional system cleanup: sudo rm -f /etc/udev/rules.d/99-wayland-vinput.rules && sudo udevadm control --reload-rules"
fi
