//! STEP semantic PMI of NIST's MBE PMI test models (AP242), read against NIST's own
//! drawings of the same parts.
//!
//! The models are NIST's and not in the repository: CI downloads "NIST PMI STEP files"
//! from <https://www.nist.gov/document/nist-pmi-step-files> and sets
//! `INTUICAM_NIST_PMI_DIR` to the unpacked `NIST-PMI-STEP-Files` folder; without it the
//! tests report that they were skipped.

use std::path::PathBuf;

use intuicam_geom::exact::ExactSurface;

fn nist_dir() -> Option<PathBuf> {
    let Some(dir) = std::env::var_os("INTUICAM_NIST_PMI_DIR") else {
        eprintln!("INTUICAM_NIST_PMI_DIR not set: NIST PMI test skipped");
        return None;
    };
    Some(PathBuf::from(dir))
}

// Reference: NIST MBE PMI drawing nist_ftc_10_asme1_rb.pdf (rev B), view C: three holes
// "Ø3.5 G6" (ISO 286 class G6 on a 3.5 mm hole). Two files of the same part written by
// different CAD systems must give the same three callouts: the FTC 10 AP242 edition 2
// file (letter and grade written together, `'G6'`) and the STC 10 file (`'G'`, `'6'`).
// Each is linked (CAx-IF semantic PMI linkage) to cylindrical faces of radius 1.75, one
// hole per callout.
#[test]
fn the_g6_holes_of_test_case_10_read_as_drawn() {
    let Some(dir) = nist_dir() else { return };
    for (file, faces_per_hole) in [
        ("nist_ftc_10_asme1_ap242-e2.stp", 2),
        ("nist_stc_10_asme1_ap242-e2.stp", 1),
    ] {
        let path = dir.join(file);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        let m = intuicam_io::read_model(file, &bytes).expect("read");
        assert_eq!(m.callouts.len(), 3, "{file}: {:?}", m.callouts);
        let mut axes: Vec<[f64; 3]> = Vec::new();
        for c in &m.callouts {
            assert_eq!(
                (c.size.as_str(), c.letter.as_str(), c.grade),
                ("diameter", "G", 6),
                "{file}"
            );
            assert!((c.nominal - 3.5).abs() < 1e-9, "{file}: {}", c.nominal);
            assert_eq!(c.face_indices.len(), faces_per_hole, "{file}: {c:?}");
            let mut origin = None;
            for &i in &c.face_indices {
                let f = m.faces.iter().find(|f| f.face_index == i).expect("face");
                let ExactSurface::Cylinder {
                    origin: o,
                    axis,
                    radius,
                } = f.surface
                else {
                    panic!("{file}: face {i} is not a cylinder: {:?}", f.surface);
                };
                assert!((radius - 1.75).abs() < 1e-6, "{file}: r {radius}");
                // the faces of one callout lie on one axis
                let o0 = *origin.get_or_insert(o);
                let d = [o[0] - o0[0], o[1] - o0[1], o[2] - o0[2]];
                let along = d[0] * axis[0] + d[1] * axis[1] + d[2] * axis[2];
                let off = (d.iter().map(|v| v * v).sum::<f64>() - along * along)
                    .max(0.0)
                    .sqrt();
                assert!(off < 1e-6, "{file}: faces of one hole {off} mm apart");
            }
            axes.push(origin.unwrap());
        }
        // three different holes
        for i in 0..3 {
            for j in i + 1..3 {
                let d: f64 = (0..3)
                    .map(|k| (axes[i][k] - axes[j][k]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                assert!(d > 1.0, "{file}: callouts {i} and {j} on one hole");
            }
        }
    }
}

// Reference: NIST gives FTC 8 twice, as a B-rep (`nist_ftc_08_asme1_ap242-e2.stp`) and as
// tessellated geometry (`nist_ftc_08_asme1_ap242-e1-tg.stp`, README: "the part geometry
// uses tessellated (faceted) surfaces instead of exact b-rep geometry"). The triangles,
// read with the strip and fan conventions, must close the same solid: the same box and,
// within the facets' chord error, the same volume as solidcore's mesh of the B-rep.
#[test]
fn the_tessellated_ftc_8_is_the_same_part_as_its_brep() {
    let Some(dir) = nist_dir() else { return };
    let read = |file: &str| {
        let bytes = std::fs::read(dir.join(file)).expect("read");
        intuicam_io::read_model(file, &bytes).expect(file)
    };
    let tg = read("nist_ftc_08_asme1_ap242-e1-tg.stp");
    let brep = read("nist_ftc_08_asme1_ap242-e2.stp");
    assert!(tg.faces.is_empty(), "no exact faces from triangles");
    let (a, b) = (tg.merged(), brep.merged());
    let (va, vb) = (a.volume(), b.volume());
    eprintln!("tessellated {va:.1} mm³, B-rep {vb:.1} mm³");
    assert!(va > 0.0, "outward triangles");
    // closed and consistently oriented: every directed edge has its reverse, counted on
    // the points welded at 1 µm (faces repeat the points of the edges they share)
    let key = |i: u32| {
        let p = a.positions[i as usize];
        #[allow(clippy::cast_possible_truncation)]
        [p.x, p.y, p.z].map(|v| (v * 1000.0).round() as i64)
    };
    let mut edges = std::collections::HashMap::new();
    for t in &a.triangles {
        for k in 0..3 {
            let (u, v) = (key(t[k]), key(t[(k + 1) % 3]));
            *edges.entry((u, v)).or_insert(0i32) += 1;
        }
    }
    let open = edges
        .iter()
        .filter(|((u, v), n)| edges.get(&(*v, *u)).copied().unwrap_or(0) != **n)
        .count();
    assert_eq!(
        open,
        0,
        "{} directed edges, {open} without a matching reverse",
        edges.len()
    );
    assert!((va - vb).abs() / vb < 2e-3, "{va} vs {vb}");
    let (ba, bb) = (a.bounds(), b.bounds());
    for (p, q) in [(ba.min, bb.min), (ba.max, bb.max)] {
        assert!((p - q).length() < 0.05, "{p:?} vs {q:?}");
    }
}
