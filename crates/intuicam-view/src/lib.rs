//! The Intui lathe views, shared by the IntuiCAM app and IntuiGUI (its viewport, machine
//! twin and backplot), so both show a part, a toolpath and the tool the same way.
//!
//! - [`lathe`]: the lathe half-plane (ISO 841 / DIN 66217: `z` along the spindle, `r`
//!   radial): the bar as the operations leave it, the finished section, a toolpath and
//!   the tool along it.
//! - [`playback`]: the clock, transport bar and keyboard shortcuts of machining
//!   playback.
//! - [`view3d`]: the part and the machine in 3D, with picking.
//! - [`gpu`]: draws [`view3d`] with SolidCraft's viewport, once the front end calls [`gpu::install`].
//! - [`tips`]: the card of a setting's tip and its drawing (`intuicam-tips`), in the theme.
//! - [`select`]: what a 3D pick means in the part's own terms (a face or an edge of the
//!   turned profile).
//!
//! Drawing goes through egui (the 3D view: through egui's wgpu renderer), so the views run on every eframe backend
//! and in the browser (`wasm32-unknown-unknown`); colours come from [`intuicam_theme`].

mod crease;
mod finer;
pub mod gpu;
pub mod lathe;
pub mod playback;
pub mod select;
pub mod tips;
pub mod view3d;
