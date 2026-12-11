#!/usr/bin/env bash
# Smoke test of packaged binaries in bin/: the CLI plans the sample part.
# Reference: ISO 6983-1 program end (the default Fanuc-style post ends with M30;
# the LinuxCNC dialect ends with M02).
set -euo pipefail
ext=""
if [ "${RUNNER_OS:-}" = "Windows" ]; then ext=".exe"; fi
# The GUI cannot start headless: only check that it exists and is executable.
test -x "bin/intuicam-app$ext"
"./bin/intuicam$ext" --version
"./bin/intuicam$ext" plan assets/models/collar_shaft.step -o smoke.nc
test -s smoke.nc
grep -q '^M30' smoke.nc
grep -q '^G' smoke.nc
wc -l smoke.nc
