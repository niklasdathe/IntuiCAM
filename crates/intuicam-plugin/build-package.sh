#!/usr/bin/env bash
# Builds the SolidCraft plugin package in crates/intuicam-plugin/package/intuicam-lathe:
# the WebAssembly module, wrapped as a component (needs `cargo install wasm-tools`).
# Then check and test it with SolidCraft's own tools:
#   solidcraft-cli plugin check crates/intuicam-plugin/package/intuicam-lathe
#   solidcraft-cli plugin test  crates/intuicam-plugin/package/intuicam-lathe --require-cases
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
cargo build -p intuicam-plugin --release --target wasm32-unknown-unknown
wasm-tools component new target/wasm32-unknown-unknown/release/intuicam_plugin.wasm \
    -o crates/intuicam-plugin/package/intuicam-lathe/intuicam-lathe.wasm
wasm-tools validate crates/intuicam-plugin/package/intuicam-lathe/intuicam-lathe.wasm
echo "built crates/intuicam-plugin/package/intuicam-lathe"
