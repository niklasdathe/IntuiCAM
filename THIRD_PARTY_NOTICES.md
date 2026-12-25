# Third-party notices

IntuiCAM itself is proprietary (see [`LICENSE`](LICENSE)). The material below is not
covered by that licence: it keeps its own licence and copyright notices.

## ModuLathe v2 geometry

The ModuLathe v2 STEP files, OCCT reference outputs and measurements in
`tests/reference/machines/modulathe_v2/` come from the open-hardware ModuLathe
by Maxim Kachurovskiy (github.com/kachurovskiy/modulathe at 12fb197), MIT License,
Copyright (c) 2024 Maxim Kachurovskiy. The full licence text is in
[`tests/reference/machines/modulathe_v2/LICENSE`](tests/reference/machines/modulathe_v2/LICENSE).

## Roboto font

`crates/intuicam-theme/assets/fonts/Roboto-Regular.ttf` and `Roboto-Medium.ttf` are
Roboto 2.138 by Christian Robertson (Google), Apache License 2.0. The licence text is in
[`crates/intuicam-theme/assets/fonts/LICENSE-Roboto`](crates/intuicam-theme/assets/fonts/LICENSE-Roboto).
Both IntuiCAM and IntuiGUI use them through `intuicam-theme`.

## Reference outputs of other programs

Files under `tests/reference/` recorded from LinuxCNC (GPL-2.0) and Open CASCADE
(LGPL-2.1 with exception) are those programs' *output* for IntuiCAM's input, not their
code. Each file's origin is in [`tests/reference/SOURCE.md`](tests/reference/SOURCE.md).
No GPL or LGPL code is part of IntuiCAM.

## Quoted text and data

Short quotations and values transcribed from standards and handbooks are cited where
they are used (`docs/references.md`, `docs/standards.md`, `tests/reference/SOURCE.md`).

## SolidCraft's viewport

`third_party/solidcraft` holds four packages of SolidCraft (tangency-labs/solidcraft) that draw
the 3D views: copyright (c) 2026 SolidCraft contributors, MIT OR Apache-2.0, both licence texts
beside them; parts adapted from google/model-viewer, Apache-2.0. Its README names the commit and
the changes. SolidCraft's name and logo are not part of it.

## Rust dependencies

IntuiCAM depends on the crates listed in `Cargo.lock`, among them the solidcore crates
(tangency-labs/solidcore). They are all under permissive licences (MIT, Apache-2.0,
BSD, Zlib, ISC, BSL-1.0, Unicode-3.0, Unlicense, OFL-1.1/Ubuntu font licence for
bundled fonts) or offer one as a choice (`r-efi`, `self_cell`). Their licences
require their notices to ship with binary releases: `packaging/package.sh` collects
them with cargo-about (`about.toml`) into `THIRD_PARTY_LICENSES.html` in every package.
