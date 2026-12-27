#!/usr/bin/env bash
# Records the LinuxCNC runs of tests/reference/{closed_loop,playback} again, after a change
# of the planner or the post altered the programs (tests/reference/SOURCE.md says where
# each run comes from; update its dates and commits by hand).
#
#   LINUXCNC_DIR=<LinuxCNC built in place> LINUXCNC_LATHE_SIM_DIR=<checkout at the commit
#   pinned in .github/workflows/ci.yml> scripts/record_runs.sh
#
# The runs go one after the other, about 13 minutes: only one LinuxCNC runs at a time. The
# Open CASCADE volumes need `pip install cadquery-ocp==8.0.1.1` and are left out without it;
# OCC_PYTHON names a Python that has it when `python3` does not.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${LINUXCNC_DIR:?}" "${LINUXCNC_LATHE_SIM_DIR:?}"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
loop=tests/reference/closed_loop
play=tests/reference/playback

INTUICAM_KEEP_C3_TRACES="$out/c3" cargo test --locked -p intuicam-nc --test linuxcnc_sim \
  -- --ignored sabotage_runs_are_refused_at_the_right_line_live
# the sabotage programs are written by hand: only the posted one changes with the planner
cp "$out/c3/chamfered_shaft_twin_setup.ngc" "$loop/"
gzip -9 -n -c "$out/c3/chamfered_shaft_twin_setup.csv" >"$loop/chamfered_shaft_twin_setup.csv.gz"

INTUICAM_KEEP_C4_TRACES="$PWD/$loop" cargo test --locked -p intuicam-project \
  --test closed_loop_part -- --ignored _live
occ_python=${OCC_PYTHON:-python3}
if "$occ_python" -c 'import OCP' 2>/dev/null; then
  INTUICAM_C4_DUMP="$out/c4" cargo test --locked -p intuicam-project --test closed_loop_part \
    recorded || true # the volume check fails until the next line
  "$occ_python" -I "$loop/c4_occt_volumes.py" "$out/c4" >"$out/volumes.json"
  cp "$out/volumes.json" "$loop/c4_occt_volumes.json"
fi

cargo run --locked -p intuicam-cli -- verify assets/models/showcase_sleeve.intuicam \
  --linuxcnc "$LINUXCNC_DIR" --lathe-sim "$LINUXCNC_LATHE_SIM_DIR" --out "$out/sleeve" || true
cp "$out/sleeve/program.ngc" "$loop/showcase_sleeve_thread.ngc"
cp "$out/sleeve/tool.tbl" "$loop/showcase_sleeve_thread.tbl"
gzip -9 -n -c "$out/sleeve/trace.csv" >"$loop/showcase_sleeve_thread.csv.gz"

cargo run --locked -p intuicam-project --example playback_programs -- "$out/play"
for part in collar_shaft threaded_sleeve recessed_disc thin_pin; do
  read -r z _ <"$out/play/$part.g54"
  python3 "$LINUXCNC_LATHE_SIM_DIR/runner/run_sim.py" \
    --ini "$LINUXCNC_LATHE_SIM_DIR/configs/modulathe_v2/modulathe_v2_headless.ini" \
    --ngc "$out/play/$part.ngc" --tool-table "$out/play/$part.tbl" --g54-z "$z" --g54-x 0 \
    --feed-override 1 --timeout 260 --trace "$out/play/$part.csv"
  cp "$out/play/$part".{ngc,tbl,g54} "$play/"
  gzip -9 -n -c "$out/play/$part.csv" >"$play/$part.csv.gz"
done

for f in "$loop"/showcase_sleeve_thread.csv.gz "$play"/*.csv.gz; do
  echo "$f: $(zcat "$f" | tail -1 | cut -d, -f2) s"
done
git status --short tests/reference
