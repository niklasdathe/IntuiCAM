//! STEP semantic PMI of NIST's MBE PMI test models (AP242), read against NIST's own
//! drawings of the same parts.
//!
//! The models are NIST's and not in the repository: CI downloads "NIST PMI STEP files"
//! from <https://www.nist.gov/document/nist-pmi-step-files> and sets
//! `INTUICAM_NIST_PMI_DIR` to the unpacked `NIST-PMI-STEP-Files` folder; the tests
//! are ignored by default.

use std::path::PathBuf;

use intuicam_geom::exact::{ExactSurface, GeometricCharacteristic as G};

fn nist_dir() -> PathBuf {
    let dir = std::env::var_os("INTUICAM_NIST_PMI_DIR").expect("set INTUICAM_NIST_PMI_DIR");
    PathBuf::from(dir)
}

// Reference: NIST MBE PMI drawing nist_ftc_10_asme1_rb.pdf (rev B), view C: three holes
// "Ø3.5 G6" (ISO 286 class G6 on a 3.5 mm hole). Two files of the same part written by
// different CAD systems must give the same three callouts: the FTC 10 AP242 edition 2
// file (letter and grade written together, `'G6'`) and the STC 10 file (`'G'`, `'6'`).
// Each is linked (CAx-IF semantic PMI linkage) to cylindrical faces of radius 1.75, one
// hole per callout.
#[test]
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn the_g6_holes_of_test_case_10_read_as_drawn() {
    let dir = nist_dir();
    for (file, faces_per_hole) in [
        ("nist_ftc_10_asme1_ap242-e2.stp", 2),
        ("nist_stc_10_asme1_ap242-e2.stp", 1),
    ] {
        let path = dir.join(file);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        let m = intuicam_io::read_model(file, &bytes).expect("read");
        let classes: Vec<_> = m.callouts.iter().filter(|c| c.has_class()).collect();
        assert_eq!(classes.len(), 3, "{file}: {classes:?}");
        let mut axes: Vec<[f64; 3]> = Vec::new();
        for c in classes {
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
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn the_tessellated_ftc_8_is_the_same_part_as_its_brep() {
    let dir = nist_dir();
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

/// The model of NIST's `file`, with its callouts.
fn sizes(dir: &std::path::Path, file: &str) -> intuicam_io::Model {
    let path = dir.join(file);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    intuicam_io::read_model(file, &bytes).expect("read")
}

/// Asserts that `m` has exactly the explicit-limit sizes `want` (name, nominal, lower,
/// upper; mm) in some order, each once per count given.
fn assert_sizes(file: &str, m: &intuicam_io::Model, want: &[(&str, f64, f64, f64, usize)]) {
    let got: Vec<_> = m.callouts.iter().filter(|c| !c.has_class()).collect();
    let total: usize = want.iter().map(|w| w.4).sum();
    assert_eq!(got.len(), total, "{file}: {got:?}");
    for &(size, nominal, lo, hi, n) in want {
        let k = got
            .iter()
            .filter(|c| {
                let (l, h) = c.limits.expect("limits");
                c.size == size
                    && (c.nominal - nominal).abs() < 1e-6
                    && (l - lo).abs() < 1e-6
                    && (h - hi).abs() < 1e-6
            })
            .count();
        assert_eq!(k, n, "{file}: {size} {nominal} {lo}/{hi}: {got:?}");
    }
}

/// Every linked face of a diameter callout that is a cylinder has a diameter inside the
/// callout's zone: nominal plus its limits (the modelled size conforms to the drawing;
/// a NIST file may round the nominal, `.156` for a 5/32 in hole), or the nominal within
/// 0.1 µm for a class.
fn assert_linked_cylinders(file: &str, m: &intuicam_io::Model, at_least: usize) {
    let mut checked = 0;
    for c in m.callouts.iter().filter(|c| c.size == "diameter") {
        let (lo, hi) = match (c.has_class(), c.limits) {
            (false, Some((lo, hi))) => (c.nominal + lo, c.nominal + hi),
            _ => (c.nominal - 1e-4, c.nominal + 1e-4),
        };
        for &i in &c.face_indices {
            let f = m.faces.iter().find(|f| f.face_index == i).expect("face");
            if let ExactSurface::Cylinder { radius, .. } = f.surface {
                assert!(
                    (lo - 1e-6..=hi + 1e-6).contains(&(2.0 * radius)),
                    "{file}: Ø{} [{lo}, {hi}] linked to a cylinder of radius {radius}",
                    c.nominal
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= at_least, "{file}: {checked} linked cylinders");
}

// Reference: NIST MBE PMI drawing nist_ctc_01_asme1_rd.pdf (rev D, mm): Ø35 0/−0.2,
// Ø35 +0.2/0, Ø20 +0.05/−0.10, Ø20 +0.10/−0.05, Ø25 ±0.15 (`tolerance_value`) and two
// limit dimensions Ø34.8–35.2 (no tolerance entity: 'lower limit' and 'upper limit'
// measures, nominal 35). Each hole or boss is two half cylinders with the same four
// vertices; the callout names both, so both are linked.
#[test]
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn the_toleranced_sizes_of_test_case_1_read_as_drawn() {
    let dir = nist_dir();
    let file = "nist_ctc_01_asme1_ap242-e1.stp";
    let m = sizes(&dir, file);
    assert_sizes(
        file,
        &m,
        &[
            ("diameter", 35.0, -0.2, 0.0, 1),
            ("diameter", 35.0, 0.0, 0.2, 1),
            ("diameter", 20.0, -0.1, 0.05, 1),
            ("diameter", 20.0, -0.05, 0.1, 1),
            ("diameter", 25.0, -0.15, 0.15, 1),
            ("diameter", 35.0, -0.2, 0.2, 2),
        ],
    );
    for c in &m.callouts {
        assert_eq!(c.face_indices.len(), 2, "{file}: {c:?}");
    }
    assert_linked_cylinders(file, &m, 14);
}

// Reference: NIST MBE PMI drawing nist_ftc_06_asme1_rd.pdf (rev D, view A, inches;
// 1 in = 25.4 mm exactly): 2X CR.50 ±.02, 2X Ø.562 ±.008 (model .5625), 2X SØ1.250 ±.008,
// 2X Ø.812 ±.020 counterbore (model .8125), 4X Ø.281 ±.008, 4X Ø.40 ±.01, 4X Ø.415
// ±.008, Ø.625 ±.020 counterbore, 24X R.125 ±.020; and Ø.250 ±.008 twice (view B). The
// file is in mm and writes its tolerance bounds as simple `length_measure_with_unit`s.
#[test]
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn the_toleranced_sizes_of_test_case_6_match_the_inch_drawing() {
    let dir = nist_dir();
    let file = "nist_ftc_06_asme1_ap242-e2.stp";
    let m = sizes(&dir, file);
    let i = |v: f64| v * 25.4;
    assert_sizes(
        file,
        &m,
        &[
            ("radius", i(0.5), i(-0.02), i(0.02), 1),
            ("diameter", i(0.5625), i(-0.008), i(0.008), 1),
            ("spherical diameter", i(1.25), i(-0.008), i(0.008), 1),
            ("diameter", i(0.8125), i(-0.02), i(0.02), 1),
            ("diameter", i(0.281), i(-0.008), i(0.008), 1),
            ("diameter", i(0.4), i(-0.01), i(0.01), 1),
            ("diameter", i(0.415), i(-0.008), i(0.008), 1),
            ("diameter", i(0.625), i(-0.02), i(0.02), 1),
            ("radius", i(0.125), i(-0.02), i(0.02), 1),
            ("diameter", i(0.25), i(-0.008), i(0.008), 2),
        ],
    );
    assert_linked_cylinders(file, &m, 8);
}

// Reference: NIST MBE PMI drawing nist_ftc_10_asme1_rb.pdf (rev B, view B): 4X Ø10 ±0.25
// counterbores, Ø5.5 ±0.2 and Ø5.5 ±0.08; besides the three Ø3.5 G6 classes, the file
// has 13 sizes with explicit limits (both views).
#[test]
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn test_case_10_has_its_explicit_limits_besides_the_classes() {
    let dir = nist_dir();
    let file = "nist_ftc_10_asme1_ap242-e2.stp";
    let m = sizes(&dir, file);
    let explicit: Vec<_> = m.callouts.iter().filter(|c| !c.has_class()).collect();
    assert_eq!(explicit.len(), 13, "{file}: {explicit:?}");
    let has = |d: f64, t: f64| {
        explicit.iter().any(|c| {
            (c.nominal - d).abs() < 1e-9
                && c.limits
                    .is_some_and(|(l, h)| (l + t).abs() < 1e-9 && (h - t).abs() < 1e-9)
        })
    };
    assert!(
        has(10.0, 0.25) && has(5.5, 0.2) && has(5.5, 0.08),
        "{explicit:?}"
    );
    assert_linked_cylinders(file, &m, 20);
}

// Reference: CAx-IF Recommended Practices for PMI (AP242), semantic PMI linkage, and ISO
// 10303-41 conversion-based units (1 in = 25.4 mm). NIST's STC 9 file is in inches: the
// reader gives the B-rep in mm, so the linked faces are found only when the file's vertex
// coordinates are scaled by the context's length unit; each diameter is then linked to
// cylinders of half its nominal size in mm.
#[test]
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn links_resolve_in_a_file_in_inches() {
    let dir = nist_dir();
    let file = "nist_stc_09_asme1_ap242-e3.stp";
    let m = sizes(&dir, file);
    let diameters: Vec<_> = m.callouts.iter().filter(|c| c.size == "diameter").collect();
    assert_eq!(diameters.len(), 13, "{file}: {diameters:?}");
    assert!(
        diameters.iter().all(|c| !c.face_indices.is_empty()),
        "{file}: {diameters:?}"
    );
    assert_linked_cylinders(file, &m, 13);
}

// Reference: NIST MBE PMI Validation and Conformance Testing Project AP242 test cases
// (CTC 02/04/05, FTC 07/08/11, STC 07/08) and ISO 10303-42 B-rep face pcurves / cross-system
// solid equivalence across CAD writers.
#[test]
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn previously_failing_ap242_files_import_their_solids() {
    let dir = nist_dir();

    fn main_solid_metrics(file: &str, m: &intuicam_io::Model) -> (f64, [f64; 3]) {
        assert!(
            !m.warnings.iter().any(|w| w.contains("pcurves failed")),
            "{file}: pcurve warnings remained: {:?}",
            m.warnings
        );
        assert!(!m.faces.is_empty(), "{file}: no exact faces");
        let (_, mesh) = m
            .bodies
            .iter()
            .max_by(|a, b| a.1.volume().total_cmp(&b.1.volume()))
            .unwrap_or_else(|| panic!("{file}: no imported bodies"));
        let vol = mesh.volume();
        assert!(vol > 0.0, "{file}: main solid volume {vol} <= 0");
        let b = mesh.bounds();
        let mut ext = [b.max.x - b.min.x, b.max.y - b.min.y, b.max.z - b.min.z];
        ext.sort_by(f64::total_cmp);
        (vol, ext)
    }

    let ctc02 = sizes(&dir, "nist_ctc_02_asme1_ap242-e2.stp");
    main_solid_metrics("nist_ctc_02_asme1_ap242-e2.stp", &ctc02);
    assert_linked_cylinders("nist_ctc_02_asme1_ap242-e2.stp", &ctc02, 7);

    let ctc04 = sizes(&dir, "nist_ctc_04_asme1_ap242-e1.stp");
    main_solid_metrics("nist_ctc_04_asme1_ap242-e1.stp", &ctc04);

    let ctc05 = sizes(&dir, "nist_ctc_05_asme1_ap242-e1.stp");
    main_solid_metrics("nist_ctc_05_asme1_ap242-e1.stp", &ctc05);

    let ftc07_m = sizes(&dir, "nist_ftc_07_asme1_ap242-e2.stp");
    let ftc07 = main_solid_metrics("nist_ftc_07_asme1_ap242-e2.stp", &ftc07_m);
    assert_linked_cylinders("nist_ftc_07_asme1_ap242-e2.stp", &ftc07_m, 11);

    let ftc11 = sizes(&dir, "nist_ftc_11_asme1_ap242-e2.stp");
    main_solid_metrics("nist_ftc_11_asme1_ap242-e2.stp", &ftc11);
    assert_linked_cylinders("nist_ftc_11_asme1_ap242-e2.stp", &ftc11, 2);

    let stc07_m = sizes(&dir, "nist_stc_07_asme1_ap242-e3.stp");
    let stc07 = main_solid_metrics("nist_stc_07_asme1_ap242-e3.stp", &stc07_m);

    let stc08_m = sizes(&dir, "nist_stc_08_asme1_ap242-e3.stp");
    let stc08 = main_solid_metrics("nist_stc_08_asme1_ap242-e3.stp", &stc08_m);
    assert_linked_cylinders("nist_stc_08_asme1_ap242-e3.stp", &stc08_m, 7);

    let ftc08_m = sizes(&dir, "nist_ftc_08_asme1_ap242-e2.stp");
    let ftc08 = main_solid_metrics("nist_ftc_08_asme1_ap242-e2.stp", &ftc08_m);

    for (label, (v1, ext1), (v2, ext2)) in [
        ("ftc_07 vs stc_07", ftc07, stc07),
        ("ftc_08 vs stc_08", ftc08, stc08),
    ] {
        let rel_diff = (v1 - v2).abs() / v1.max(v2);
        assert!(
            rel_diff < 0.005,
            "{label}: volume mismatch {v1} vs {v2} (rel_diff={rel_diff})"
        );
        for (axis, (a, b)) in ext1.into_iter().zip(ext2).enumerate() {
            assert!(
                (a - b).abs() < 0.05,
                "{label}: extent axis {axis} mismatch {a} vs {b} ({ext1:?} vs {ext2:?})"
            );
        }
    }
}

// Reference: the feature control frames on NIST's drawings nist_ctc_05_asme1_rd.pdf (in
// inches) and nist_ftc_11_asme1_rb.pdf (mm): the characteristics a turned part's scan can
// be judged on, with their datums.
#[test]
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn run_out_roundness_and_concentricity_read_as_drawn() {
    let dir = nist_dir();
    const INCH: f64 = 25.4;
    type Frames = &'static [(G, f64, &'static [&'static str])];
    let expected: [(&str, Frames); 2] = [
        (
            "nist_ctc_05_asme1_ap242-e1.stp",
            &[
                (G::CircularRunout, 0.035 * INCH, &["A-B"]),
                (G::CircularRunout, 0.025 * INCH, &["A-B"]),
                (G::CircularRunout, 0.025 * INCH, &["A-B"]),
                (G::Concentricity, 0.030 * INCH, &["A"]),
                (G::Roundness, 0.002 * INCH, &[]),
                (G::TotalRunout, 0.002 * INCH, &["A"]),
                (G::TotalRunout, 0.015 * INCH, &["B"]),
            ],
        ),
        (
            "nist_ftc_11_asme1_ap242-e2.stp",
            &[
                (G::CircularRunout, 1.2, &["A", "B"]),
                (G::Roundness, 1.2, &[]),
            ],
        ),
    ];
    for (file, expected) in expected {
        let bytes = std::fs::read(dir.join(file)).unwrap();
        let m = intuicam_io::read_model(file, &bytes).expect("read");
        let is: Vec<_> = m
            .gdt
            .tolerances
            .iter()
            .filter(|t| expected.iter().any(|e| e.0 == t.characteristic))
            .collect();
        assert_eq!(is.len(), expected.len(), "{file}: {is:?}");
        for (t, (kind, value, datums)) in is.iter().zip(expected) {
            assert_eq!(t.characteristic, *kind);
            assert!((t.value - value).abs() < 1e-6, "{t:?}");
            assert_eq!(t.datums, *datums);
        }
    }
}

// Reference: the drawings nist_ctc_05_asme1_rd.pdf (view 1: concentricity .030 A on the hub
// Ø12 in; view 2: total run-out .002 A on the Ø10 in bore, whose radii are those of the
// STEP file's own `CYLINDRICAL_SURFACE`s) and nist_ftc_10_asme1_rb.pdf (view D: positions
// 0.8 on the threads M3, which the file gives as curves, not faces). The hub has no seam in
// the file and gets one when read (#647).
#[test]
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn tolerances_find_the_faces_they_name() {
    let dir = nist_dir();
    let read = |file: &str| {
        intuicam_io::read_model(file, &std::fs::read(dir.join(file)).unwrap()).expect("read")
    };
    let files = [
        read("nist_ctc_05_asme1_ap242-e1.stp"),
        read("nist_stc_10_asme1_ap242-e2.stp"),
        read("nist_ftc_10_asme1_ap242-e2.stp"),
    ];
    for t in files.iter().flat_map(|m| &m.gdt.tolerances) {
        assert_eq!(t.faces.is_empty(), t.face_indices.is_empty(), "{t:?}");
        assert!(t.face_indices.len() >= t.faces.len(), "{t:?}");
    }
    let radius = |kind: G, value: f64| {
        let mut all = files[0].gdt.tolerances.iter();
        let t = all.find(|t| t.characteristic == kind && (t.value - value * 25.4).abs() < 1e-6);
        let on = t.expect("tolerance").face_indices[0];
        let face = files[0].faces.iter().find(|f| f.face_index == on);
        match face.expect("face").surface {
            ExactSurface::Cylinder { radius, .. } => radius,
            ref other => panic!("{other:?}"),
        }
    };
    assert!((radius(G::Concentricity, 0.030) - 6.0 * 25.4).abs() < 1e-6);
    assert!((radius(G::TotalRunout, 0.002) - 5.0 * 25.4).abs() < 1e-6);
    let threads: Vec<_> = files[2]
        .gdt
        .tolerances
        .iter()
        .filter(|t| t.characteristic == G::Position && t.faces.is_empty())
        .map(|t| t.datums.join(" "))
        .collect();
    assert_eq!(threads, ["D E B", "D F B", "D G B"]);
}

// Reference: nist_ftc_10_asme1_rb.pdf, view B: position Ø0.8 to D and the common datum
// EⓂ-FⓂ-GⓂ, position Ø1Ⓜ to A, B and C.
#[test]
#[ignore = "needs INTUICAM_NIST_PMI_DIR"]
fn modifiers_stay_with_the_tolerance_or_their_datum() {
    let dir = nist_dir();
    let file = "nist_ftc_10_asme1_ap242-e2.stp";
    let m = intuicam_io::read_model(file, &std::fs::read(dir.join(file)).unwrap()).expect("read");
    let position = |value: f64, datums: &str| {
        let mut all = m.gdt.tolerances.iter();
        all.find(|t| t.value == value && t.datums.join(" ") == datums)
            .expect("tolerance")
    };
    const MAXIMUM: &str = "MAXIMUM_MATERIAL_REQUIREMENT";
    let t = position(0.8, "D E-F-G");
    assert!(t.modifiers.is_empty(), "{t:?}");
    let of: Vec<_> = t
        .datum_modifiers
        .iter()
        .map(|d| (d.datum.as_str(), d.modifiers.join(" ")))
        .collect();
    assert_eq!(of, ["E", "F", "G"].map(|l| (l, MAXIMUM.to_string())));
    let t = m
        .gdt
        .tolerances
        .iter()
        .find(|t| t.characteristic == G::Position && t.value == 1.0 && !t.modifiers.is_empty())
        .expect("tolerance");
    assert_eq!(
        (t.modifiers.join(" ").as_str(), t.datums.join(" ").as_str()),
        (MAXIMUM, "A B C")
    );
    assert!(t.datum_modifiers.is_empty(), "{t:?}");
}
