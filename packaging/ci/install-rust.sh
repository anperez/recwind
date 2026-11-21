#!/usr/bin/env bash
# Install a stable Rust toolchain with rustup (Linux and macOS). Adds extra targets passed as arguments.
set -euo pipefail
if ! command -v rustup >/dev/null; then
  curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable -c clippy -c rustfmt
fi
. "$HOME/.cargo/env"
for t in "$@"; do rustup target add "$t"; done
rustc --version; cargo --version
