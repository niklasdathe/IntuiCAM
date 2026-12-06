# Virtual LinuxCNC Machines for IntuiCAM

Self-contained headless LinuxCNC (`uspace`) simulator configurations for the four built-in IntuiCAM lathe profiles (`bench-linuxcnc`, `modulathe-v2`, `haas-desktop-lathe`, `generic-fanuc`).

These files allow differential verification of:
- `.ini` configuration parsing (`LinuxCncIni` vs LinuxCNC's own `bin/inivar`),
- machine-coordinate soft limits (`MIN_LIMIT` / `MAX_LIMIT`), `G54` work-zero placement, tool offsets (`G43`), `G2`/`G3` arc cardinal excursions, manual `M00` toolpost stops, and `G33`/`G76` threading against a live LinuxCNC `uspace` controller (`milltask` + `rtapi_app` + `io`), in addition to `rs274` canon verification.

All configuration files, HAL wiring, and Python runners in this directory are original work under IntuiCAM's `MIT OR Apache-2.0` licence; LinuxCNC itself is built separately and invoked only via its command-line and Python IPC interfaces.

## Building LinuxCNC (`uspace`, headless)

Following `.github/workflows/ci.yml` and `docs/references.md`:

```bash
git clone --depth 1 https://github.com/LinuxCNC/linuxcnc.git ~/lcnc
cd ~/lcnc
git fetch --depth 1 origin f6d2c4efbe7be7a5d8fd3aef4f9cd42fc2ee022f
git checkout FETCH_HEAD
cd src
./autogen.sh
PATH=/usr/sbin:/usr/bin:/sbin:/bin ./configure --with-realtime=uspace --disable-gtk --disable-gui \
  --without-libusb-1.0 --disable-check-runtime-deps --disable-build-documentation
make -j"$(nproc)"
```

## Running a program in a virtual lathe

```bash
# Run a posted LinuxCNC program on the bench lathe virtual machine
python3 sim/linuxcnc/run_sim.py \
  --linuxcnc-dir ~/lcnc \
  --ini sim/linuxcnc/bench-linuxcnc.ini \
  --ngc part.ngc \
  --tool-table tool.tbl \
  --g54-x 20.0 \
  --g54-z -100.0
```

Outputs a JSON report with execution status, observed machine-coordinate envelopes, `M00` pause count, tools seen, and any LinuxCNC operator/soft-limit errors.

## Running the differential test suite

```bash
printf '#!/bin/sh\nLD_LIBRARY_PATH=%s/lib exec %s/bin/rs274 "$@"\n' ~/lcnc ~/lcnc > ~/lcnc/rs274.sh
chmod +x ~/lcnc/rs274.sh
LINUXCNC_DIR=~/lcnc LINUXCNC_RS274=~/lcnc/rs274.sh cargo test -p intuicam-nc -p intuicam-post -p intuicam-tooling
```
