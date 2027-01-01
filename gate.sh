#!/usr/bin/env bash
# The one gate CI and `testenv --suites gate` both run. It asserts nothing itself: every
# assertion lives in a cargo test. `--build-only` compiles what the gate tests and runs none.
set -euo pipefail
case "${1-}" in
  "") ;;
  --build-only) cargo test --workspace --all-targets --locked --no-run; exit ;;
  *) echo "usage: bash gate.sh [--build-only]" >&2; exit 2 ;;
esac
rustup component add rustfmt clippy >/dev/null 2>&1 || true
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --all-targets --locked
