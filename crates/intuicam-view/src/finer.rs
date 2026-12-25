//! Parts made again from their B-rep, finer, when they are seen larger.

use std::sync::{Arc, Mutex, PoisonError};

use intuicam_geom::{DMat4, SurfaceMesh};

use crate::view3d::{PartMesh, Placed};

/// Each step makes the chord this much finer.
const STEP: f64 = 4.0;
/// No finer than this, mm: a hundredth of what the lathe itself holds.
const FINEST: f64 = 1e-4;

/// Makes a part's mesh to a chord, mm.
type MeshAt = Box<dyn Fn(f64) -> Option<SurfaceMesh> + Send + Sync>;

/// How a part is made finer, and the finer one.
pub(crate) struct Finer {
    /// The chord that the part itself was made to, mm.
    chord: f64,
    mesh_at: MeshAt,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The finer part and its step; `None` in it where it could not be made.
    made: Option<(i32, Option<PartMesh>)>,
    /// Being made.
    under_way: bool,
}

impl std::fmt::Debug for Finer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Finer than {} mm", self.chord)
    }
}

impl Finer {
    pub(crate) fn new(chord: f64, mesh_at: MeshAt) -> Self {
        Self {
            chord: chord.max(FINEST),
            mesh_at,
            state: Mutex::default(),
        }
    }

    /// The step that the wanted chord needs: 0 for the part as it is.
    fn step(&self, wanted: f64) -> i32 {
        let steps = |c: f64| (self.chord / c).ln() / STEP.ln();
        // to within rounding, so that a chord exactly on a step stays on it
        let needed = (steps(wanted.max(FINEST)) - 1e-9).ceil();
        needed.clamp(0.0, steps(FINEST).ceil()) as i32
    }

    fn chord_of(&self, step: i32) -> f64 {
        (self.chord / STEP.powi(step)).max(FINEST)
    }

    /// The part to draw for `wanted`, and the step to make for it if there is one to make.
    fn best(&self, part: &PartMesh, wanted: f64) -> (PartMesh, Option<i32>) {
        let step = self.step(wanted);
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if step == 0 {
            s.made = None;
            return (part.clone(), None);
        }
        let ask = !s.under_way && s.made.as_ref().is_none_or(|(at, _)| *at != step);
        s.under_way |= ask;
        // until the right one is there, the last one made is nearer to it than the part
        let made = s.made.as_ref().and_then(|(_, p)| p.clone());
        let mut shown = made.unwrap_or_else(|| part.clone());
        shown.color = part.color;
        (shown, ask.then_some(step))
    }

    fn make(&self, step: i32, part: &PartMesh) {
        let mesh = (self.mesh_at)(self.chord_of(step));
        let made = mesh.map(|m| PartMesh::from_surface(&m, part.color));
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        s.made = Some((step, made));
        s.under_way = false;
    }
}

/// The parts to draw so that none stands off its surface by more than `chord` mm, as far as
/// they are made; what is missing is made in the background for those in view.
pub(crate) fn shown(
    ctx: &egui::Context,
    chord: f64,
    parts: &[Placed<'_>],
    in_view: impl Fn(&Placed<'_>) -> bool,
) -> Vec<(PartMesh, DMat4)> {
    let mut to_make: Vec<(Arc<Finer>, i32, PartMesh)> = Vec::new();
    let out = parts
        .iter()
        .filter(|p| !p.part.is_empty())
        .map(|p| {
            let part = match p.part.finer() {
                Some(finer) if cfg!(not(target_arch = "wasm32")) && in_view(p) => {
                    let (part, ask) = finer.best(p.part, chord);
                    if let Some(step) = ask {
                        to_make.push((finer.clone(), step, p.part.clone()));
                    }
                    part
                }
                // the triangles are shared, not copied
                _ => p.part.clone(),
            };
            (part, p.transform)
        })
        .collect();
    if !to_make.is_empty() {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for (finer, step, part) in to_make {
                finer.make(step, &part);
                ctx.request_repaint();
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: closed form. Steps of 4 from 0.1 mm: 0.025, 0.00625, ... A wanted chord takes
    // the first step that is at least as fine.
    #[test]
    fn a_wanted_chord_takes_the_first_step_that_is_fine_enough() {
        let f = Finer::new(0.1, Box::new(|_| None));
        for (wanted, step, chord) in [
            (1.0, 0, 0.1),
            (0.1, 0, 0.1),
            (0.09, 1, 0.025),
            (0.025, 1, 0.025),
            (0.02, 2, 0.00625),
        ] {
            assert_eq!(f.step(wanted), step, "{wanted}");
            assert!((f.chord_of(step) - chord).abs() < 1e-12);
        }
        assert!((f.chord_of(f.step(1e-9)) - FINEST).abs() < 1e-12);
    }
}
