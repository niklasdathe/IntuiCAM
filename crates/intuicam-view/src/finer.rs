//! Parts made again from their B-rep, finer, when they are seen larger.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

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
    /// The step last wanted: the view may come closer while others are made.
    wanted: i32,
    /// The finer part and its step; `None` in it where it could not be made.
    made: Option<(i32, Option<PartMesh>)>,
    /// Being made, or waiting for it.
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

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The part to draw for `wanted`, and whether a finer one has to be made for it.
    fn best(&self, part: &PartMesh, wanted: f64) -> (PartMesh, bool) {
        let step = self.step(wanted);
        let mut s = self.state();
        s.wanted = step;
        if step == 0 {
            s.made = None;
            return (part.clone(), false);
        }
        let ask = !s.under_way && s.made.as_ref().is_none_or(|(at, _)| *at != step);
        s.under_way |= ask;
        // until the right one is there, the last one made is nearer to it than the part
        let made = s.made.as_ref().and_then(|(_, p)| p.clone());
        let mut shown = made.unwrap_or_else(|| part.clone());
        shown.color = part.color;
        (shown, ask)
    }

    /// Makes the step wanted by now, not the one wanted when it was asked for.
    fn make(&self, part: &PartMesh) {
        let step = self.state().wanted;
        let made = (step > 0).then(|| {
            // a part that the kernel fails on keeps its first mesh
            let mesh = catch_unwind(AssertUnwindSafe(|| (self.mesh_at)(self.chord_of(step))));
            let mesh = mesh.unwrap_or_default();
            (step, mesh.map(|m| PartMesh::from_surface(&m, part.color)))
        });
        let mut s = self.state();
        if s.wanted > 0 && made.is_some() {
            s.made = made;
        }
        s.under_way = false;
    }
}

/// A part to make finer.
struct Job {
    finer: Arc<Finer>,
    part: PartMesh,
    /// Distance from the middle of the view, mm.
    off: f64,
    ctx: egui::Context,
}

/// The parts waiting to be made finer, for all views, and the threads making them.
struct Pool {
    waiting: Vec<Job>,
    threads: usize,
}

static POOL: Mutex<Pool> = Mutex::new(Pool {
    waiting: Vec::new(),
    threads: 0,
});

/// How many parts are made at once: one core stays free for drawing.
fn most_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).clamp(1, 8))
}

/// Takes the job nearest to the middle of the view.
fn nearest(waiting: &mut Vec<Job>) -> Option<Job> {
    let at = (0..waiting.len()).min_by(|&a, &b| waiting[a].off.total_cmp(&waiting[b].off))?;
    Some(waiting.swap_remove(at))
}

fn make_all(jobs: Vec<Job>) {
    let pool = || POOL.lock().unwrap_or_else(PoisonError::into_inner);
    let mut p = pool();
    p.waiting.extend(jobs);
    let wanted = p.waiting.len().min(most_threads());
    for _ in p.threads..wanted {
        p.threads += 1;
        std::thread::spawn(move || loop {
            let mut p = pool();
            let Some(job) = nearest(&mut p.waiting) else {
                p.threads -= 1;
                return;
            };
            drop(p);
            job.finer.make(&job.part);
            job.ctx.request_repaint();
        });
    }
}

/// The parts to draw so that none stands off its surface by more than `chord` mm, as far as
/// they are made; what is missing is made in the background for those in view. `in_view`
/// gives a part's distance from the middle of the view, mm, and `None` for one outside.
pub(crate) fn shown(
    ctx: &egui::Context,
    chord: f64,
    parts: &[Placed<'_>],
    in_view: impl Fn(&Placed<'_>) -> Option<f64>,
) -> Vec<(PartMesh, DMat4)> {
    let mut to_make = Vec::new();
    let out = parts
        .iter()
        .filter(|p| !p.part.is_empty())
        .map(|p| {
            let finer = p.part.finer().filter(|_| cfg!(not(target_arch = "wasm32")));
            let part = match finer.zip(in_view(p)) {
                Some((finer, off)) => {
                    let (part, ask) = finer.best(p.part, chord);
                    if ask {
                        to_make.push(Job {
                            finer: finer.clone(),
                            part: p.part.clone(),
                            off,
                            ctx: ctx.clone(),
                        });
                    }
                    part
                }
                // the triangles are shared, not copied
                None => p.part.clone(),
            };
            (part, p.transform)
        })
        .collect();
    if !to_make.is_empty() {
        make_all(to_make);
    }
    out
}

#[cfg(test)]
mod tests {
    use intuicam_geom::DVec3;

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

    fn part_of(mesh_at: impl Fn(f64) -> Option<SurfaceMesh> + Send + Sync + 'static) -> PartMesh {
        let surface = SurfaceMesh {
            positions: vec![DVec3::ZERO, DVec3::X, DVec3::Y],
            normals: vec![DVec3::Z; 3],
            triangles: vec![[0, 1, 2]],
            edges: Vec::new(),
        };
        PartMesh::from_surface(&surface, egui::Color32::GRAY).refined_by(0.1, mesh_at)
    }

    // No outside reference: how the work is ordered. A view that came closer while the part
    // waited gets the step it wants now, and the one in between is never made.
    #[test]
    fn only_the_step_wanted_last_is_made() {
        let chords = Arc::new(Mutex::new(Vec::new()));
        let seen = chords.clone();
        let part = part_of(move |c| {
            seen.lock().unwrap_or_else(PoisonError::into_inner).push(c);
            None
        });
        let finer = part.finer().unwrap_or_else(|| panic!("made finer"));
        assert!(finer.best(&part, 0.05).1);
        assert!(!finer.best(&part, 0.005).1, "asked for once");
        finer.make(&part);
        // the view went away again before its turn came
        assert!(finer.best(&part, 0.05).1);
        assert!(!finer.best(&part, 1.0).1);
        finer.make(&part);
        let made = chords.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(made.as_slice(), [0.1 / 64.0]);
    }

    // No outside reference: every part is made, also after one that the kernel panics on, and
    // the nearest first.
    #[test]
    fn a_part_that_cannot_be_made_does_not_hold_up_the_others() {
        let made = Arc::new(Mutex::new(0));
        let mut parts = vec![part_of(|_| panic!("a kernel fault, on purpose"))];
        for _ in 0..20 {
            let made = made.clone();
            parts.push(part_of(move |_| {
                *made.lock().unwrap_or_else(PoisonError::into_inner) += 1;
                None
            }));
        }
        let placed: Vec<Placed<'_>> = parts
            .iter()
            .map(|part| Placed {
                part,
                transform: DMat4::IDENTITY,
            })
            .collect();
        shown(&egui::Context::default(), 0.01, &placed, |_| Some(0.0));
        let t0 = std::time::Instant::now();
        let idle = |p: &PartMesh| p.finer().is_some_and(|f| !f.state().under_way);
        while !parts.iter().all(idle) {
            assert!(t0.elapsed().as_secs() < 20, "a part is left over");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(*made.lock().unwrap_or_else(PoisonError::into_inner), 20);

        let job = |off| Job {
            finer: parts[1]
                .finer()
                .cloned()
                .unwrap_or_else(|| panic!("made finer")),
            part: parts[1].clone(),
            off,
            ctx: egui::Context::default(),
        };
        let mut waiting = vec![job(30.0), job(2.0), job(7.0)];
        let order: Vec<f64> = std::iter::from_fn(|| nearest(&mut waiting).map(|j| j.off)).collect();
        assert_eq!(order, [2.0, 7.0, 30.0]);
    }
}
