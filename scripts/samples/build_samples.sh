#!/usr/bin/env bash
# Rebuilds the showcase sample parts in assets/models/ (see
# crates/intuicam-project/examples/write_showcase.rs): the solids revolved by solidcore,
# their ISO 286 classes added as AP242 semantic PMI by Open CASCADE's writer (offline,
# `pip install cadquery-ocp`), and the .intuicam projects made from those files.
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
cargo run -q -p intuicam-project --example write_showcase -- step "$tmp"
python3 tests/reference/step/write_fits.py "$tmp/showcase_shaft.step" \
  assets/models/showcase_shaft.step 20:h6
python3 tests/reference/step/write_fits.py "$tmp/showcase_sleeve.step" \
  assets/models/showcase_sleeve.step 30:g6
cargo run -q -p intuicam-project --example write_showcase -- project
rm -r "$tmp"
