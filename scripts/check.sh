#!/usr/bin/env bash
# Validation ladder for avatar-generator: format, lints, tests.
# Runs the same gates as CI minus coverage and audit, in seconds.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings

if cargo nextest --version >/dev/null 2>&1; then
  cargo nextest run --all-targets
else
  cargo test --all-targets
fi
