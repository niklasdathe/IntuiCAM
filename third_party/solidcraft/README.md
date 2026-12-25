# SolidCraft's viewport

Four packages of [SolidCraft](https://github.com/tangency-labs/solidcraft) 0.71.0, copied from
commit `b294063f26b7ab30f7e0ca9e6365f7a8d9397359` (2026-12-24), folders `crates/color`,
`crates/viewport`, `crates/viewport-gpu` and `crates/viewport-egui`. They draw IntuiCAM's and
IntuiGUI's 3D views (`crates/intuicam-view/src/gpu.rs`).

Copyright (c) 2026 SolidCraft contributors, MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`).
Parts of `viewport-gpu` (`src/environment.rs`, `shaders/viewport.wgsl`) are adapted from
google/model-viewer, Apache-2.0. SolidCraft is not affiliated with this project.

Why a copy: as a git dependency Cargo fetches all of SolidCraft, 6 minutes and 3 GB for each
fresh build.

Changes to the copy, all others belong upstream:

- `Cargo.toml` of each package: the versions stand there instead of in SolidCraft's workspace,
  the published egui and wgpu, and the solidcore commit that IntuiCAM uses.
- `viewport/src/app_icon.rs` is left out, with its line in `lib.rs`: it draws SolidCraft's logo,
  which is under a licence of its own.

SolidCraft's note that its viewport needs a patched egui-wgpu does not hold for us: that is for
views prepared in the window's own command encoder, and `intuicam-view` prepares each in one of
its own (`Renderer::prepare_view`).

To take a newer version: copy the four folders again, make the two changes, write the commit
above, move solidcore along if they need it, and run `cargo test -p intuicam-view`.
