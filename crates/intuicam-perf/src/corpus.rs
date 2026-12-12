//! The pinned corpus (docs/perf/methodology.md, "Corpus"): every part is built from
//! code here or read from a file committed under `tests/reference/step/`, so the inputs
//! of two runs are byte for byte the same.

use std::path::{Path, PathBuf};

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::{revolve, TriMesh};
use intuicam_geom::{DVec3, Frame};

/// What a case hands to the pipeline.
#[derive(Debug, Clone)]
pub enum Input {
    /// A triangle mesh in model space (as an STL import gives).
    Mesh(TriMesh),
    /// The text of a STEP file, read inside the timed pass.
    Step(String),
}

/// One case of the corpus.
#[derive(Debug, Clone)]
pub struct Case {
    /// Unique name, `set/name`.
    pub name: String,
    /// Scale set it belongs to (`samples`, `step`, `grooves`, `mesh`, `profile`,
    /// `step-grooves`, `haas`).
    pub set: &'static str,
    /// The size the set scales with (grooves, angular segments, profile segments).
    pub size: f64,
    /// The input.
    pub input: Input,
}

impl Case {
    fn mesh(set: &'static str, name: String, size: f64, mesh: TriMesh) -> Self {
        Self {
            name,
            set,
            size,
            input: Input::Mesh(mesh),
        }
    }
}

/// A tilted model-space frame, as a CAD file places a part (the analysis must find the
/// axis), the same for every generated part.
fn tilted() -> Frame {
    Frame::from_z(
        DVec3::new(15.0, -4.0, 8.0),
        DVec3::new(0.2, -1.0, 0.4).normalize(),
        DVec3::X,
    )
}

/// Section of a Ø24 shaft with `n` rectangular grooves 2 mm wide and 1.5 mm deep at a
/// 4 mm pitch, 4 mm of plain shaft before the first and after the last, a 0.5 × 45°
/// chamfer at the front. Counter-clockwise, front face at `z = 0`.
#[must_use]
pub fn grooved_shaft_section(n: usize) -> Vec<Zr> {
    let r = 12.0;
    let rg = r - 1.5;
    let length = 8.0 + 4.0 * n as f64;
    // top edge from the front (z = 0) to the back, then down to the axis and back
    let mut top = vec![Zr::new(0.0, r - 0.5), Zr::new(-0.5, r)];
    for i in 0..n {
        let z0 = -4.0 - 4.0 * i as f64 - 1.0;
        top.push(Zr::new(z0, r));
        top.push(Zr::new(z0, rg));
        top.push(Zr::new(z0 - 2.0, rg));
        top.push(Zr::new(z0 - 2.0, r));
    }
    top.push(Zr::new(-length, r));
    // along the axis back to front, up the front face, along the top front to back:
    // counter-clockwise in the (z, r) plane
    let mut poly = vec![Zr::new(-length, 0.0), Zr::new(0.0, 0.0)];
    poly.extend(top);
    poly
}

/// Section of a Ø20 × 60 shaft whose OD is a wave `r = 10 + 0.25·sin(2πz/7.5)` drawn
/// with `m` straight segments (the profile, not the mesh, grows with `m`).
#[must_use]
pub fn wave_shaft_section(m: usize) -> Vec<Zr> {
    let length = 60.0;
    let mut poly = vec![Zr::new(-length, 0.0), Zr::new(0.0, 0.0)];
    for i in 0..=m {
        let z = -length * i as f64 / m as f64;
        let r = 10.0 + 0.25 * (2.0 * std::f64::consts::PI * z / 7.5).sin();
        poly.push(Zr::new(z, r));
    }
    poly
}

/// The cases built in code: samples and the mesh scale sets.
#[must_use]
pub fn generated() -> Vec<Case> {
    let mut v = vec![
        Case::mesh(
            "samples",
            "samples/collar_shaft".into(),
            1.0,
            intuicam_cam::samples::collar_shaft_mesh(),
        ),
        Case::mesh(
            "samples",
            "samples/threaded_sleeve".into(),
            1.0,
            intuicam_cam::samples::threaded_sleeve_mesh(),
        ),
    ];
    for n in [1usize, 4, 16, 64] {
        v.push(Case::mesh(
            "grooves",
            format!("grooves/n{n}"),
            n as f64,
            revolve(&grooved_shaft_section(n), 128, &tilted()),
        ));
    }
    for k in [64usize, 256, 1024, 4096] {
        v.push(Case::mesh(
            "mesh",
            format!("mesh/k{k}"),
            k as f64,
            revolve(&intuicam_cam::samples::collar_shaft_section(), k, &tilted()),
        ));
    }
    for m in [100usize, 1000, 10_000] {
        v.push(Case::mesh(
            "profile",
            format!("profile/m{m}"),
            m as f64,
            revolve(&wave_shaft_section(m), 64, &tilted()),
        ));
    }
    v
}

/// The grooved shafts written as STEP by `intuicam-io` (more B-rep faces with `n`).
///
/// # Errors
///
/// When the kernel cannot build or write a solid.
pub fn step_grooves() -> Result<Vec<Case>, String> {
    [1usize, 4, 16, 64]
        .into_iter()
        .map(|n| {
            let text = intuicam_io::revolved_section_step(
                &grooved_shaft_section(n),
                &format!("grooves_n{n}"),
                "IntuiCAM performance corpus",
            )
            .map_err(|e| e.to_string())?;
            Ok(Case {
                name: format!("step-grooves/n{n}"),
                set: "step-grooves",
                size: n as f64,
                input: Input::Step(text),
            })
        })
        .collect()
}

/// The reference STEP files of `tests/reference/step/` used as real input.
///
/// # Errors
///
/// When a file cannot be read.
pub fn reference_step(repo: &Path) -> Result<Vec<Case>, String> {
    ["collar_shaft_fits_occt", "fillet_head_occt"]
        .into_iter()
        .map(|stem| {
            let path = repo
                .join("tests/reference/step")
                .join(format!("{stem}.step"));
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(Case {
                name: format!("step/{stem}"),
                set: "step",
                size: 1.0,
                input: Input::Step(text),
            })
        })
        .collect()
}

/// The Haas Desktop Lathe model when `INTUICAM_HAAS_STEP` names it (never committed).
#[must_use]
pub fn haas() -> Option<Case> {
    let path = PathBuf::from(std::env::var_os("INTUICAM_HAAS_STEP")?);
    let text = std::fs::read_to_string(path).ok()?;
    Some(Case {
        name: "haas/desktop_lathe".into(),
        set: "haas",
        size: 1.0,
        input: Input::Step(text),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::lathe::revolved_volume;

    // Reference: Pappus's second theorem in closed form. The grooved shaft is a
    // Ø24 × L cylinder less the 0.5 × 45° chamfer ring and n rectangular rings
    // (π·(R² − Rg²)·w each).
    #[test]
    fn grooved_shaft_volume_is_pappus() {
        let pi = std::f64::consts::PI;
        for n in [1usize, 16] {
            let l = 8.0 + 4.0 * n as f64;
            let r: f64 = 12.0;
            let cyl = pi * r * r * l;
            let groove = pi * (r * r - 10.5f64 * 10.5) * 2.0;
            // chamfer: triangle legs 0.5, centroid at r − 0.5/3
            let chamfer = 2.0 * pi * (r - 0.5 / 3.0) * 0.125;
            let want = cyl - n as f64 * groove - chamfer;
            let got = revolved_volume(&grooved_shaft_section(n));
            assert!((got - want).abs() < 1e-9 * want, "n = {n}: {got} vs {want}");
        }
    }

    // Reference: closed form. The wave has whole periods over 60 mm (8 × 7.5), so
    // its mean radius is 10 and the volume tends to π·∫r² dz = π·60·(10² + 0.25²/2).
    #[test]
    fn wave_shaft_volume_converges() {
        let want = std::f64::consts::PI * 60.0 * (100.0 + 0.0625 / 2.0);
        let got = revolved_volume(&wave_shaft_section(10_000));
        assert!((got - want).abs() < 1e-5 * want, "{got} vs {want}");
    }
}
