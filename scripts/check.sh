#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

run_hygiene_checks() {
    bash -n scripts/check.sh packaging/install.sh packaging/uninstall.sh

    if grep -rnE '#!?\[allow\(' src/; then
        echo 'ERROR: #[allow(...)] / #![allow(...)] is forbidden in src/' >&2
        exit 1
    fi

    if grep -rnE '\.unwrap\(\)' src/; then
        echo 'ERROR: .unwrap() is forbidden in src/' >&2
        exit 1
    fi

    if grep -rnE '(^|[^:])//|/\*' src/; then
        echo 'ERROR: // and /* comments are forbidden in src/' >&2
        exit 1
    fi

    if grep -rnE --exclude-dir=.git --exclude-dir=target '(github_pat|ghp)_[A-Za-z0-9_]{10,}' .; then
        echo 'ERROR: potential GitHub PAT detected in repository' >&2
        exit 1
    fi
}

run_hygiene_checks

if [[ "${1:-}" == "--hygiene-only" ]]; then
    exit 0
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
cargo check --no-default-features
