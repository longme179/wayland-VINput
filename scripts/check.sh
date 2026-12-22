#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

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

python3 -m unittest discover -s tests -p 'test_*.py'
