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
if [[ -x "$SCRIPT_DIR/wayland-vinput" ]]; then
    BIN_SRC="$SCRIPT_DIR/wayland-vinput"
elif [[ -x "$SCRIPT_DIR/../target/release/wayland-vinput" ]]; then
    BIN_SRC="$SCRIPT_DIR/../target/release/wayland-vinput"
else
    echo "Could not locate wayland-vinput binary. Download a release binary or run 'cargo build --release' first." >&2
    exit 1
fi

if [[ "$SKIP_SYSTEMD" -eq 1 ]]; then
    exec "$BIN_SRC" install --skip-systemd
else
    exec "$BIN_SRC" install
fi
