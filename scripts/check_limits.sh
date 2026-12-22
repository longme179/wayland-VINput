#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

MAX_LINES=250
found=0
failed=0

while IFS= read -r file; do
    found=1
    lines=$(wc -l < "$file")
    if (( lines > MAX_LINES )); then
        printf 'LOC limit exceeded (%d > %d): %s\n' "$lines" "$MAX_LINES" "$file" >&2
        failed=1
    fi
done < <(find src -type f -name '*.rs' | sort)

if (( found == 0 )); then
    echo 'No Rust source files found under src/' >&2
    exit 1
fi

if (( failed != 0 )); then
    exit 1
fi

if cargo fmt --version >/dev/null 2>&1; then
    cargo fmt --check
else
    echo 'WARNING: cargo-fmt is not installed; skipping format check' >&2
    if [[ "${CHECK_STRICT:-0}" == "1" ]]; then
        exit 1
    fi
fi

if cargo clippy --version >/dev/null 2>&1; then
    cargo clippy --all-targets -- -D warnings
else
    echo 'WARNING: cargo-clippy is not installed; running RUSTFLAGS="-D warnings" cargo check --all-targets' >&2
    RUSTFLAGS="-D warnings" cargo check --all-targets
    if [[ "${CHECK_STRICT:-0}" == "1" ]]; then
        exit 1
    fi
fi

cargo test
