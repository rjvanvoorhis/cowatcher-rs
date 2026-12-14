#!/usr/bin/env bash
# Builds the deployable server: a static x86_64 Linux binary (musl, linked
# with the toolchain's rust-lld; see .cargo/config.toml). Runs the same on
# Linux and in Git Bash on Windows, with nothing beyond rustup.
#
# Prints the binary's path and sha256 on the last two lines; the infra repo's
# deploy step copies it into the container (`pct push`) and checks the hash.
#
#   scripts/build-server.sh
set -euo pipefail

cd "$(dirname "$0")/.."

target=x86_64-unknown-linux-musl
cargo build --locked --release -p bin-server --target "$target"

bin="target/$target/release/cowatcher-server"
if [[ "$(head -c 4 "$bin" | od -An -c | tr -d ' ')" != '177ELF' ]]; then
    echo "not an ELF binary: $bin" >&2
    exit 1
fi

echo "commit: $(git describe --always --dirty 2>/dev/null || echo unknown)"
echo "binary: $PWD/$bin"
echo "sha256: $(sha256sum "$bin" | cut -d' ' -f1)"
