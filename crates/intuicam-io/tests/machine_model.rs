//! The native B-rep model of ModuLathe v2 (`intuicam_io::machine_model`).
//!
//! References (CLAUDE.md rule 1):
//! - closed forms: Pappus' theorem for revolves (`V = 2π·r̄·A`), prism volume
//!   (area × length), the area of a slot between two circles (`∫ √(R²−y²) dy`);
//! - Open CASCADE 7.8 (OCP), a known working implementation, on the upstream ModuLathe
//!   v2 FreeCAD parts placed by `Assembly.FCStd` (`tests/reference/machines/modulathe_v2/
//!   assembly_occt.json`) and on the owner's VEVOR 125 mm chuck STEP
//!   (`chuck125_vevor_occt.json`; the file itself is third-party and not in the
//!   repository: set `INTUICAM_CHUCK125_STEP` to run the test that reads it);
//! - the ISO 841 frame: `Z` towards the tailstock, jaw front face at `z = 0`.

use std::f64::consts::PI;

use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3};
use intuicam_io::machine_model::{
    from_assembly, modulathe_chuck_body_section, modulathe_chuck_shown, modulathe_spindle_section,
    modulathe_v2, MachineModel,
};
use intuicam_io::{mesh_brep, read_step, read_stl, write_stl, StepOptions};
use intuicam_tooling::assembly::{AssemblyComponentKind, MachinePose};
use intuicam_tooling::MachineProfile;

fn reference(file: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/reference/machines/modulathe_v2")
        .join(file);
    serde_json::from_str(&std::fs::read_to_string(path).expect("reference file")).expect("json")
}

fn v3(x: &serde_json::Value) -> [f64; 3] {
    let a = x.as_array().expect("array");
    [0, 1, 2].map(|i| a[i].as_f64().expect("number"))
}

/// OCCT's placed part `link` of `assembly_occt.json`: (volume, min, max) in the
/// assembly's frame.
fn occt_part(link: &str) -> (f64, [f64; 3], [f64; 3]) {
    let v = reference("assembly_occt.json");
    let p = v["parts"]
        .as_array()
        .expect("parts")
        .iter()
        .find(|p| p["link"] == link)
        .unwrap_or_else(|| panic!("part {link}"));
    (
        p["volume"].as_f64().expect("volume"),
        v3(&p["min"]),
        v3(&p["max"]),
    )
}

/// The box of an assembly-frame box in the machine-part frame (a proper rotation and a
/// shift, written out here as the frame's definition: `(x, 15 − y, −115.5 − z)`).
fn machine_box(min: [f64; 3], max: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let a = [min[0], 15.0 - min[1], -115.5 - min[2]];
    let b = [max[0], 15.0 - max[1], -115.5 - max[2]];
    (
        [0, 1, 2].map(|k| a[k].min(b[k])),
        [0, 1, 2].map(|k| a[k].max(b[k])),
    )
}

fn model() -> MachineModel {
    modulathe_v2(15.0).expect("model")
}

fn vol(m: &MachineModel, name: &str) -> f64 {
    m.component(name)
        .unwrap_or_else(|| panic!("component {name}"))
        .body
        .volume(1e-9)
        .expect("volume")
}

fn close(got: f64, want: f64, rel: f64, what: &str) {
    assert!(
        (got - want).abs() <= rel * want.abs(),
        "{what}: {got} vs {want} (relative {:e}, allowed {rel:e})",
        (got - want).abs() / want.abs()
    );
}

/// Volume of the revolve of the closed (z, r) polygon: Pappus, `V = 2π·∫∫ r dA`, with
/// `∫∫ r dA = ⅙ Σ (rᵢ + rᵢ₊₁)(rᵢ zᵢ₊₁ − rᵢ₊₁ zᵢ)` (polygon centroid formula).
fn pappus(points: &[(f64, f64)]) -> f64 {
    let n = points.len();
    let s: f64 = (0..n)
        .map(|i| {
            let ((z0, r0), (z1, r1)) = (points[i], points[(i + 1) % n]);
            (r0 + r1) * (r0 * z1 - r1 * z0)
        })
        .sum();
    2.0 * PI * (s / 6.0).abs()
}

fn shoelace(points: &[(f64, f64)]) -> f64 {
    let n = points.len();
    (0..n)
        .map(|i| {
            let ((z0, r0), (z1, r1)) = (points[i], points[(i + 1) % n]);
            z0 * r1 - z1 * r0
        })
        .sum::<f64>()
        .abs()
        / 2.0
}

/// Area between two circles (radii `r` < `big`) within the strip `|y| ≤ h`, `x ≥ 0`:
/// `2 ∫₀ʰ (√(R²−y²) − √(r²−y²)) dy`, with `∫√(R²−y²)dy = ½ (y√(R²−y²) + R² asin(y/R))`.
fn slot_area(r: f64, big: f64, h: f64) -> f64 {
    let f = |rad: f64| 0.5 * (h * (rad * rad - h * h).sqrt() + rad * rad * (h / rad).asin());
    2.0 * (f(big) - f(r))
}

fn pts(section: &[intuicam_geom::Zr]) -> Vec<(f64, f64)> {
    section.iter().map(|p| (p.z, p.r)).collect()
}

fn mesh_volume(m: &TriMesh) -> f64 {
    m.volume()
}

fn bounds(m: &TriMesh) -> ([f64; 3], [f64; 3]) {
    let b = m.bounds();
    (b.min.to_array(), b.max.to_array())
}

// ---- chuck ---------------------------------------------------------------------------

/// Reference: Pappus for the Ø125 × 57.3 ring with Ø30 bore, less three slots (closed
/// form above) of 16 mm width, 19 mm deep (floor at the jaws' back face, z = -45, to the
/// front face, z = -26).
#[test]
fn chuck_body_volume_is_the_ring_less_three_slots() {
    let m = model();
    let ring = pappus(&pts(&modulathe_chuck_body_section()));
    close(
        ring,
        PI * (62.5_f64.powi(2) - 15.0_f64.powi(2)) * 57.3,
        1e-12,
        "ring",
    );
    let slots = 3.0 * slot_area(15.0, 62.5, 8.0) * 19.0;
    close(
        vol(&m, "chuck_body"),
        ring - slots,
        1e-6,
        "chuck body volume",
    );
}

/// Reference: prism volume = polygon area (shoelace) × 16 mm, for each of the three jaws.
#[test]
fn chuck_jaws_are_prisms_of_the_jaw_section() {
    let m = model();
    let area = shoelace(
        &MachineProfile::modulathe_chuck_jaw()
            .iter()
            .map(|p| (p.z, p.r))
            .collect::<Vec<_>>(),
    );
    // 9 x 18.6 + 9 x 38 + 27 x 56 mm^2, from the section's three steps
    close(area, 9.0 * 18.6 + 9.0 * 38.0 + 27.0 * 56.0, 1e-12, "area");
    for k in 1..=3 {
        close(
            vol(&m, &format!("chuck_jaw_{k}")),
            area * 16.0,
            1e-6,
            "jaw volume",
        );
    }
}

/// Differential against Open CASCADE on the owner's VEVOR 125 chuck (values in
/// `chuck125_vevor_occt.json`, file frame: body z 0 to 57.3 from the back, jaw 1 on +x):
/// the native body is the same Ø125 / Ø30 ring and slots, with the outer groove, bolt
/// holes and edge breaks of the real part filled (0.99 % of its volume), so its volume
/// is above OCCT's and within 1.5 % of it; the jaw is a stepped envelope without the serrations,
/// screws and pockets (16.3 % above OCCT's volume), within 18 %. The boxes agree to 1 µm.
#[test]
fn chuck_agrees_with_open_cascade_on_the_vevor_chuck() {
    let v = reference("chuck125_vevor_occt.json");
    let solids = v["solids"].as_array().expect("solids");
    let body = &solids[0];
    let body_vol = body["volume"].as_f64().unwrap();
    close(body_vol, 612_757.531_464, 1e-9, "OCCT body volume (sanity)");
    let (bmin, bmax) = (v3(&body["min"]), v3(&body["max"]));
    // jaw 1 is the one on +x: centroid y = 0
    let jaw = solids
        .iter()
        .find(|s| {
            (s["volume"].as_f64().unwrap() - 27_817.1).abs() < 0.1
                && v3(&s["centroid"])[1].abs() < 1e-3
        })
        .expect("jaw on +x");
    let (jmin, jmax) = (v3(&jaw["min"]), v3(&jaw["max"]));
    let jaw_vol = jaw["volume"].as_f64().unwrap();
    // grip radius: the serration tips, the box's inner x
    let grip = jmin[0];
    let m = modulathe_v2(grip).expect("model");

    let ours = vol(&m, "chuck_body");
    assert!(
        ours >= body_vol && ours <= body_vol * 1.015,
        "body {ours} vs OCCT {body_vol}"
    );
    let jaw_ours = vol(&m, "chuck_jaw_1");
    assert!(
        jaw_ours >= jaw_vol && jaw_ours <= jaw_vol * 1.18,
        "jaw {jaw_ours} vs OCCT {jaw_vol}"
    );
    // boxes: the VEVOR file has the body's back at z = 0; ours puts the jaw face at 0
    let shift = jmax[2]; // jaw front face in the file (83.3)
    let meshes = m.meshes(0.001).expect("meshes");
    let get = |n: &str| &meshes.iter().find(|(k, _)| k == n).unwrap().1;
    let (lo, hi) = bounds(get("chuck_body"));
    for k in 0..2 {
        assert!((lo[k] - bmin[k]).abs() < 1e-3 && (hi[k] - bmax[k]).abs() < 1e-3);
    }
    assert!((lo[2] - (bmin[2] - shift)).abs() < 1e-6 && (hi[2] - (bmax[2] - shift)).abs() < 1e-6);
    let (lo, hi) = bounds(get("chuck_jaw_1"));
    for k in 0..3 {
        let o = if k == 2 { shift } else { 0.0 };
        assert!(
            (lo[k] - (jmin[k] - o)).abs() < 1e-3 && (hi[k] - (jmax[k] - o)).abs() < 1e-3,
            "jaw box axis {k}: {lo:?} {hi:?} vs {jmin:?} {jmax:?}"
        );
    }
}

/// The chuck drawn in the playback is the checked one with a few details cut out of it.
/// Reference: closed forms of what is cut. Pappus for the two 1 mm edges (triangle 0.5 mm² at
/// r 62.5 - 1/3), the 4 x 3 mm grooves over the jaw's 56 mm; the key sockets are an 8 mm
/// square 11.5 mm deep below a Ø18 recess whose floor stands at r 61 (integrated).
#[test]
fn the_drawn_chuck_is_the_checked_one_with_details_cut_out() {
    let m = modulathe_v2(15.0).expect("model");
    let shown = modulathe_chuck_shown(15.0).expect("chuck");
    let volume = |name: &str| {
        let (_, brep) = shown.iter().find(|(n, _)| n == name).expect(name);
        mesh_brep(brep, 0.005).expect("mesh").volume()
    };
    assert_eq!(shown.len(), 4);
    let tau = std::f64::consts::TAU;
    // the edges run on across the jaw slots (16 mm wide) only at the front
    let ring = 0.5 * (62.5 - 1.0 / 3.0);
    let slots = 3.0 * 2.0 * (8.0_f64 / 62.0).asin();
    let edges = ring * (tau + tau - slots);
    // recess: the cylinder of r 62.5 above the plane r 61, inside the circle of r 9
    let n = 20_000;
    let recess: f64 = (0..n)
        .map(|i| {
            let y = -9.0 + 18.0 * (f64::from(i) + 0.5) / f64::from(n);
            let over = (62.5_f64.powi(2) - y * y).sqrt() - 61.0;
            over * 2.0 * (81.0 - y * y).sqrt() * 18.0 / f64::from(n)
        })
        .sum();
    let sockets = 3.0 * (recess + 8.0 * 8.0 * 11.5);
    let gone = vol(&m, "chuck_body") - volume("chuck_body");
    close(gone, edges + sockets, 5e-3, "cut out of the body");
    for k in 1..=3 {
        let jaw = format!("chuck_jaw_{k}");
        let gone = vol(&m, &jaw) - volume(&jaw);
        close(gone, 2.0 * 4.0 * 3.0 * 56.0, 1e-3, "cut out of the jaw");
    }
}

/// The same differential on the third-party file itself: IntuiCAM's STEP reader meshes the
/// VEVOR chuck (body, three jaws) and the native solids are compared with those meshes.
/// Needs `INTUICAM_CHUCK125_STEP` (`klauw 125 vevor v4.step`); skipped without it.
#[test]
fn chuck_agrees_with_the_vevor_step_read_by_the_solidcore_reader() {
    let Ok(path) = std::env::var("INTUICAM_CHUCK125_STEP") else {
        eprintln!("INTUICAM_CHUCK125_STEP not set: VEVOR chuck test skipped");
        return;
    };
    let text = std::fs::read_to_string(path).expect("readable STEP");
    let read = read_step(&text, &StepOptions::default()).expect("read");
    let vol_of = |b: &intuicam_io::Body| b.mesh.volume();
    let body = read
        .bodies
        .iter()
        .find(|b| (vol_of(b) - 612_757.5).abs() < 0.005 * 612_757.5)
        .expect("chuck body in the file");
    let jaws: Vec<_> = read
        .bodies
        .iter()
        .filter(|b| (vol_of(b) - 27_817.1).abs() < 0.005 * 27_817.1)
        .collect();
    assert_eq!(jaws.len(), 3);
    // reader agrees with OCCT (0.5 %), native solid holds it
    let m = modulathe_v2(21.57).expect("model");
    let body_native = vol(&m, "chuck_body");
    assert!(body_native >= vol_of(body) * 0.995 && body_native <= vol_of(body) * 1.016);
    for j in &jaws {
        let jn = vol(&m, "chuck_jaw_1");
        assert!(jn >= vol_of(j) * 0.995 && jn <= vol_of(j) * 1.19);
    }
}

// ---- spindle -------------------------------------------------------------------------

/// Reference: Pappus on the section. The profile's edges are those Open CASCADE finds in a
/// section of `Spindle125-50-45` (file `x` along the axis, front at 0): every OCCT edge
/// behind the flange front lies on an edge of the native section (10 µm; OCCT's section
/// samples the taper's end at 129.995), and Pappus on the OCCT profile with the pilot
/// agrees with OCCT's solid volume to the bolt slots' share.
#[test]
fn spindle_section_is_the_occt_section_and_revolves_to_pappus_volume() {
    let v = reference("assembly_occt.json");
    let occt: Vec<[(f64, f64); 2]> = v["spindle_section_x_r"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let p = |i: usize| {
                let a = s[i].as_array().unwrap();
                (a[0].as_f64().unwrap(), a[1].as_f64().unwrap())
            };
            [p(0), p(1)]
        })
        .collect();
    let sec = pts(&modulathe_spindle_section());
    // file x of a native point: z = -80.3 + x
    let x_of = |z: f64| z + 80.3;
    let on_edge = |p: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((a.0 + t * dx - p.0).powi(2) + (a.1 + t * dy - p.1).powi(2)).sqrt()
    };
    let mine: Vec<[(f64, f64); 2]> = (0..sec.len())
        .map(|i| {
            let (a, b) = (sec[i], sec[(i + 1) % sec.len()]);
            [(x_of(a.0), a.1), (x_of(b.0), b.1)]
        })
        .collect();
    let mut checked = 0;
    for e in &occt {
        // behind the flange front face (x = -3); the pilot (x > -3) is left out
        if e[0].0 > -3.0 + 1e-6 || e[1].0 > -3.0 + 1e-6 {
            continue;
        }
        let covered = mine
            .iter()
            .any(|m| on_edge(e[0], m[0], m[1]) < 1e-2 && on_edge(e[1], m[0], m[1]) < 1e-2);
        assert!(covered, "OCCT edge {e:?} not on the native section");
        checked += 1;
    }
    assert!(checked >= 17, "only {checked} edges compared");

    // Pappus of the OCCT profile (outline + bore) against OCCT's volume
    let m = model();
    let native = pappus(&sec);
    close(
        vol(&m, "spindle"),
        native,
        1e-6,
        "spindle revolve vs Pappus",
    );
    let (occt_vol, _, _) = occt_part("Spindle125_50_45");
    // OCCT's solid: our section plus the Ø95 x 3 pilot (annulus to the bore), less the
    // bolt slots in the flange (r 49.9 to 58.1) and other pockets: 1.97 % in all
    // frustum of the bore over the pilot's 3 mm: r 22.2 at the front, r(-3) behind
    let (r0, r3) = (22.2_f64, 22.2 + (19.25 - 22.2) * 3.0 / 130.0);
    let pilot = PI * 47.5_f64.powi(2) * 3.0 - PI * 3.0 / 3.0 * (r0 * r0 + r0 * r3 + r3 * r3);
    let with_pilot = native + pilot;
    assert!(
        with_pilot >= occt_vol && with_pilot <= occt_vol * 1.03,
        "{with_pilot} vs OCCT {occt_vol}"
    );
}

// ---- boxes ---------------------------------------------------------------------------

/// Reference: OCCT's box of each upstream part, placed by `Assembly.FCStd`, in the machine
/// frame; the native box solid has that box (1 mm: the FreeCAD solver leaves 1e-4 and the
/// chuck-independent tailstock width 5e-5) and holds the OCCT volume (envelope).
#[test]
fn box_components_hold_the_upstream_parts() {
    let m = model();
    let meshes = m.meshes(0.01).expect("meshes");
    for (name, link) in [
        ("head", "Head"),
        ("bed", "Bed780"),
        ("carriage", "MiddlePlate"),
        ("cross_slide", "TopPlate"),
        ("toolpost", "Toolpost60"),
        ("tailstock_plate", "TailstockPlate"),
        ("tailstock_body", "Tailstock100"),
    ] {
        let (occt_vol, mut lo, mut hi) = occt_part(link);
        if link == "Toolpost60" {
            // bolted further out on the TopPlate's grid than upstream (issue #260)
            lo[0] += intuicam_io::machine_model::MODULATHE_TOOLPOST_SHIFT_X;
            hi[0] += intuicam_io::machine_model::MODULATHE_TOOLPOST_SHIFT_X;
        }
        let (want_lo, want_hi) = machine_box(lo, hi);
        let (got_lo, got_hi) = bounds(&meshes.iter().find(|(n, _)| n == name).unwrap().1);
        for k in 0..3 {
            assert!(
                (got_lo[k] - want_lo[k]).abs() < 1e-3 && (got_hi[k] - want_hi[k]).abs() < 1e-3,
                "{name} axis {k}: {got_lo:?} {got_hi:?} vs {want_lo:?} {want_hi:?}"
            );
        }
        let b = vol(&m, name);
        let prism: f64 = (0..3).map(|k| want_hi[k] - want_lo[k]).product();
        if name == "head" {
            // box less the Ø52 bore: prism volume less the cylinder
            close(
                b,
                prism - PI * 26.0_f64.powi(2) * (want_hi[2] - want_lo[2]),
                1e-6,
                name,
            );
        } else {
            close(b, prism, 1e-3, name);
        }
        assert!(b >= occt_vol, "{name}: envelope {b} below OCCT {occt_vol}");
    }
}

/// Reference: the frame is a proper rotation and the model keeps the assembly's
/// relations: spindle front shoulder (assembly z = 0) is the head's front face, chuck body
/// back (z = -83.3) is the spindle flange front, tool block above `TopPlate`.
#[test]
fn frame_relations_hold() {
    let m = model();
    let meshes = m.meshes(0.01).expect("meshes");
    let b = |n: &str| bounds(&meshes.iter().find(|(k, _)| k == n).unwrap().1);
    let (spin_lo, _) = b("spindle");
    let (body_lo, body_hi) = b("chuck_body");
    assert!((spin_lo[2] - -304.5).abs() < 1e-6 || (b("spindle").1[2] - -83.3).abs() < 1e-6);
    // flange front = chuck body back
    assert!(
        (b("spindle").1[2] - body_lo[2]).abs() < 1e-6,
        "{:?}",
        b("spindle")
    );
    assert!((body_hi[2] - -26.0).abs() < 1e-6);
    // head front face = spindle's r 30 shoulder
    assert!((b("head").1[2] - -115.5).abs() < 1e-6);
    // axis through the origin: spindle box symmetric about x, y
    let (lo, hi) = b("spindle");
    assert!((lo[0] + hi[0]).abs() < 1e-3 && (lo[1] + hi[1]).abs() < 1e-3);
    // upstream point maps as defined
    assert_eq!(from_assembly([1.0, 15.0, -115.5]), [1.0, 0.0, 0.0]);
    // jaw front face at z = 0 (jaws 1 .. 3)
    for k in 1..=3 {
        assert!(b(&format!("chuck_jaw_{k}")).1[2].abs() < 1e-6);
    }
}

// ---- STEP and STL --------------------------------------------------------------------

/// Round trip: the written assembly read back by IntuiCAM's reader (solidcore) holds every
/// component by name, with the solid's volume (chord 2 µm: 0.01 % on the revolves) and box.
#[test]
fn step_round_trip_keeps_every_solid() {
    let m = model();
    let text = m.step().expect("STEP");
    assert!(text.starts_with("ISO-10303-21;"));
    let read = read_step(&text, &StepOptions::default()).expect("read back");
    assert!(read.failures.is_empty(), "{:?}", read.failures);
    assert_eq!(read.bodies.len(), m.components.len());
    let meshes = m.meshes(0.001).expect("meshes");
    for c in &m.components {
        let got = read
            .bodies
            .iter()
            .find(|b| b.name == c.name)
            .unwrap_or_else(|| panic!("body {} not read back: {:?}", c.name, names(&read)));
        assert!(got.solid);
        close(got.mesh.volume(), vol(&m, &c.name), 2e-4, &c.name);
        let (lo, hi) = bounds(&got.mesh);
        let (wlo, whi) = bounds(&meshes.iter().find(|(n, _)| *n == c.name).unwrap().1);
        for k in 0..3 {
            assert!(
                (lo[k] - wlo[k]).abs() < 5e-3 && (hi[k] - whi[k]).abs() < 5e-3,
                "{} axis {k}",
                c.name
            );
        }
    }
}

fn names(m: &intuicam_io::StepModel) -> Vec<String> {
    m.bodies.iter().map(|b| b.name.clone()).collect()
}

/// STL: binary layout (ISO-independent, 3D Systems 1989: 80 + 4 + 50 n bytes) and
/// round trip through the reader.
#[test]
fn stl_round_trip() {
    let m = model();
    for (name, mesh) in m.meshes(0.01).expect("meshes") {
        let bytes = write_stl(&name, &mesh);
        assert_eq!(bytes.len(), 84 + 50 * mesh.triangles.len());
        let back = read_stl(&bytes).expect("read STL");
        assert_eq!(back.triangles.len(), mesh.triangles.len());
        // f32 coordinates: 1e-4 relative on coordinates up to 600 mm
        close(back.volume(), mesh.volume(), 2e-4, &name);
        let (lo, hi) = bounds(&back);
        let (wlo, whi) = bounds(&mesh);
        for k in 0..3 {
            assert!((lo[k] - wlo[k]).abs() < 1e-3 && (hi[k] - whi[k]).abs() < 1e-3);
        }
    }
}

// ---- tessellated assembly ------------------------------------------------------------

/// The tessellated components' volume is the kernel's (chord 0.01 mm).
#[test]
fn meshes_have_the_kernels_volumes() {
    let m = model();
    for (name, mesh) in m.meshes(0.01).expect("meshes") {
        // the mesh is inscribed: a revolve of radius R and chord s loses about s/R of its
        // wall volume (here under 5e-4 of the solid)
        close(mesh_volume(&mesh), vol(&m, &name), 1e-3, &name);
        assert_eq!(mesh.open_edges(1e-6), 0, "{name} is not closed");
    }
}

/// The assembly's local frames put the moving parts where the model has them at
/// `model_pose`, and `check_pose` far from the chuck gives the analytic gap: with the
/// carriage over the bed, its underside (assembly y = -125) is 30 mm above the bed's top
/// (assembly y = -155; OCCT boxes), the closest pair of all.
#[test]
fn assembly_poses_and_clearance_follow_the_model() {
    let m = model();
    let asm = m.assembly(0.05).expect("assembly");
    let meshes = m.meshes(0.05).expect("meshes");
    let world = |n: &str| &meshes.iter().find(|(k, _)| k == n).unwrap().1;
    let p = m.model_pose;
    let place = |mesh: &TriMesh, by: DVec3| {
        let mut t = mesh.clone();
        t.transform(&DMat4::from_translation(by));
        bounds(&t)
    };
    let same = |a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3]), what: &str| {
        for k in 0..3 {
            assert!(
                (a.0[k] - b.0[k]).abs() < 1e-9 && (a.1[k] - b.1[k]).abs() < 1e-9,
                "{what}: {a:?} vs {b:?}"
            );
        }
    };
    same(
        place(&asm.carriage, DVec3::new(0.0, 0.0, p.z)),
        bounds(world("carriage")),
        "carriage",
    );
    same(
        place(&asm.cross_slide, DVec3::new(p.x, 0.0, p.z)),
        bounds(world("cross_slide")),
        "cross slide",
    );
    same(
        // the pivot: 50 mm from the tip in X, 30 mm in Z (tip in the chuck-side face, #234)
        place(&asm.turret_body, DVec3::new(p.x + 50.0, 0.0, p.z + 30.0)),
        bounds(world("toolpost")),
        "tool block",
    );
    assert_eq!(asm.chuck_jaws.len(), 3);
    assert!(asm.tailstock.is_some());

    // pose: carriage centre at z = 150 (model centre is at z = 0.5), tool block ahead of
    // the chuck at x = 100
    let pose = MachinePose {
        x: 100.0,
        z: p.z + 149.5,
        ..MachinePose::default()
    };
    let report = asm.check_pose(pose, None);
    assert!(!report.has_collision(0.0));
    let (_, lo, hi) = occt_part("MiddlePlate");
    let (_, bed_lo, bed_hi) = occt_part("Bed780");
    let _ = (hi, bed_lo);
    let gap = lo[1] - bed_hi[1];
    // the FreeCAD solver's 1e-4 mm noise sits in the boxes
    assert!((gap - 30.0).abs() < 1e-3);
    assert!(
        (report.min_clearance_mm - gap).abs() < 1e-3,
        "min clearance {} vs {gap}: {:?}",
        report.min_clearance_mm,
        report.worst_pair()
    );
    let w = report.worst_pair().unwrap();
    assert_eq!(w.moving, AssemblyComponentKind::Carriage);
    assert_eq!(w.fixed, AssemblyComponentKind::Headstock);
}

// ---- start pose ---------------------------------------------------------------------

/// Reference: the upstream ModuLathe v2 README and FreeCAD assembly (MIT,
/// `github.com/kachurovskiy/modulathe`): 80 mm between the cross slide and the spindle
/// centreline, which the assembly's `TopPlate` top face (assembly `y = -65`, axis at
/// `y = 15`) reproduces; the Machineryhouse C202 sheet's gripping range Ø2.5-40 (bar radii
/// 1.25-20). At the profile's start pose the tool block clears the chuck body and every
/// jaw, for every bar radius of the range. The pose values are **unverified** (the
/// owner's LinuxCNC home is not known), the clearance is geometric.
#[test]
fn start_pose_clears_chuck_and_jaws_over_the_gripping_range() {
    use intuicam_io::machine_model::{assembly_for, modulathe_start_pose};
    let start = modulathe_start_pose();
    let p = MachineProfile::modulathe_v2();
    assert_eq!(start.x, MachineProfile::MODULATHE_START_X);
    // the start pose is in the part frame, not machine coordinates: no tool-change
    // position on the profile (the owner's LinuxCNC home is not known)
    assert!(p.tool_change_position.is_none());
    // the assembly's cross slide top face is 80 mm from the axis
    let (_, lo, hi) = occt_part("TopPlate");
    let _ = hi;
    assert!(((15.0 - (lo[1] + 20.0)).abs() - 80.0).abs() < 1e-3);
    // X within the 136 mm cross-slide travel (README) measured from the axis
    assert!(start.x > 0.0 && start.x < p.travel.unwrap().x);
    for r in [1.25, 5.0, 10.0, 15.0, 20.0] {
        let asm = assembly_for(&p, r, None, 0.05).expect("assembly");
        let rep = asm.check_pose(start, None);
        assert!(!rep.has_collision(0.0), "r {r}: {:?}", rep.worst_pair());
        for pair in &rep.pairs {
            if pair.moving == AssemblyComponentKind::TurretBody
                && matches!(
                    pair.fixed,
                    AssemblyComponentKind::ChuckBody | AssemblyComponentKind::ChuckJaw
                )
            {
                assert!(
                    pair.distance_mm > 1.0,
                    "r {r}: tool block to {:?} only {:.3} mm",
                    pair.fixed,
                    pair.distance_mm
                );
            }
        }
        assert!(rep.min_clearance_mm > 0.0, "r {r}");
    }
    // the model's own pose (the upstream assembly's) has the block inside the chuck
    let at_model = assembly_for(&p, 15.0, None, 0.05)
        .expect("assembly")
        .check_pose(modulathe_v2(15.0).unwrap().model_pose, None);
    assert!(at_model.pairs.iter().any(|p| p.colliding));
}

/// The model placed at the start pose has no overlapping solids: the pairwise Boolean
/// intersection of every two solids is empty or of zero volume (touching faces are the
/// intended contacts: jaws on the chuck body's floor, chuck on spindle, slides on each
/// other). Reference: Open CASCADE reports the upstream parts as non-interfering
/// boxes (`assembly_occt.json`), and a solid's self-consistent volume is exact.
#[test]
fn model_at_start_pose_has_no_overlapping_solids() {
    use solidcore_ops::boolean::boolean;
    let mut m = model();
    m.place_at(intuicam_io::machine_model::modulathe_start_pose())
        .expect("place");
    let meshes = m.meshes(0.05).expect("meshes");
    let bb: Vec<_> = meshes.iter().map(|(_, t)| bounds(t)).collect();
    let mut checked = 0;
    for i in 0..m.components.len() {
        for j in i + 1..m.components.len() {
            let overlap =
                (0..3).all(|k| bb[i].0[k] < bb[j].1[k] - 1e-6 && bb[j].0[k] < bb[i].1[k] - 1e-6);
            if !overlap {
                continue;
            }
            checked += 1;
            let (a, b) = (&m.components[i], &m.components[j]);
            let inter = boolean(
                a.body.copy().expect("copy"),
                b.body.copy().expect("copy"),
                solidcore_ops::BooleanOp::Intersect,
            );
            let v = match inter {
                Ok(Some(body)) => body.volume(1e-9).unwrap_or(0.0),
                Ok(None) => 0.0,
                Err(e) => panic!("{} and {}: {e:?}", a.name, b.name),
            };
            assert!(
                v.abs() < 1e-3,
                "{} and {} overlap by {v} mm3",
                a.name,
                b.name
            );
        }
    }
    eprintln!("{checked} bounding-box-overlapping pairs checked");
    // the toolpost, the moving part that was inside the chuck, meets nothing
    let t = m
        .components
        .iter()
        .position(|c| c.name == "toolpost")
        .unwrap();
    for j in 0..m.components.len() {
        if j == t {
            continue;
        }
        let overlap = (0..3).all(|k| bb[t].0[k] < bb[j].1[k] && bb[j].0[k] < bb[t].1[k]);
        assert!(
            !overlap || m.components[j].name == "cross_slide",
            "{}",
            m.components[j].name
        );
    }
}
