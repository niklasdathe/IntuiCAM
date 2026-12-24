//! Real turned parts through the whole workflow (issue #184, P5): the files of
//! `tests/reference/parts/parts.json`, measured by Open CASCADE.
//!
//! The files are not in the repository: `scripts/fetch_real_parts.py` puts them in
//! `target/real-parts`, and the run is skipped where `INTUICAM_REAL_PARTS` does not name
//! that folder. CI runs the same comparison with `intuicam-bench real`.

use intuicam_bench::real::{run_all, Outcome, RealParts};

// Reference: closed form: a solid is no larger than the cylinder around it.
#[test]
fn the_manifest_is_complete() {
    let m = RealParts::builtin();
    let _ = m.settings();
    assert!(m.parts.len() >= 40);
    for s in m.sources.values() {
        assert_eq!(s.commit.len(), 40, "{}: a fixed commit", s.title);
        assert!(!s.licence.is_empty() && !s.licence_source.is_empty());
    }
    let mut ids = std::collections::BTreeSet::new();
    for p in &m.parts {
        assert!(ids.insert(&p.id), "{} twice", p.id);
        assert!(m.sources.contains_key(&p.source), "{}", p.id);
        assert_eq!(p.sha256.len(), 64, "{}", p.id);
        let around = std::f64::consts::PI / 4.0 * p.occt.diameter.powi(2) * p.occt.length;
        assert!(p.occt.volume > 0.0 && p.occt.volume <= around * 1.000_01);
        let e = &p.expect;
        assert_eq!(
            e.why.is_empty(),
            e.outcome == Outcome::Made && e.failing.is_empty(),
            "{}: every shortfall has its reason",
            p.id
        );
    }
}

// Reference: Open CASCADE's volume, diameter and length of each file, and the references
// of the bench's checks (`tests/reference/bench/SOURCE.md`).
#[test]
fn every_real_part_fares_as_recorded() {
    let Some(dir) = std::env::var_os("INTUICAM_REAL_PARTS") else {
        eprintln!("INTUICAM_REAL_PARTS is not set: real parts skipped");
        return;
    };
    let m = RealParts::builtin();
    let runs = run_all(&m.parts, dir.as_ref(), &m.settings()).expect("the parts are fetched");
    let surprises: Vec<_> = m
        .parts
        .iter()
        .zip(&runs)
        .filter_map(|(p, r)| r.surprise(&p.expect))
        .collect();
    assert!(surprises.is_empty(), "{}", surprises.join("\n"));
}
