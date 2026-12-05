//! Threading passes compared with LinuxCNC's G76 cycle.
//!
//! Reference: the canonical machine commands LinuxCNC's interpreter produces for three
//! G76 cycles (`tests/reference/linuxcnc/g76_*.ngc` and `.canon`, see `SOURCE.md`): an
//! external M20×2.5 at constant chip area with a 29.5° compound angle and a spring pass,
//! an internal M24×1.5 with depth degression 1.5 and two spring passes, and an external
//! M10×1.5 at constant depth with radial infeed. Our [`ThreadCycle`] built from the same
//! words must move exactly as LinuxCNC does: every traverse and every synchronised feed,
//! in order, to the 0.1 µm the canon is printed to.

use intuicam_cam::{MoveKind, ThreadCycle};
use intuicam_geom::lathe::Zr;

/// LinuxCNC's motion: (synchronised feed?, position), from the start position on.
fn canon(text: &str) -> Vec<(bool, Zr)> {
    let mut out: Vec<(bool, Zr)> = Vec::new();
    let mut synced = false;
    for line in text.lines() {
        if line.starts_with("START_SPEED_FEED_SYNC") {
            synced = true;
        } else if line.starts_with("STOP_SPEED_FEED_SYNCH") {
            synced = false;
        }
        let feed = line.starts_with("STRAIGHT_FEED");
        if !(feed || line.starts_with("STRAIGHT_TRAVERSE")) {
            continue;
        }
        let a: Vec<f64> = line
            .split('(')
            .nth(1)
            .unwrap()
            .trim_end_matches(')')
            .split(',')
            .map(|v| v.trim().parse().unwrap())
            .collect();
        assert!(!feed || synced, "a feed outside synchronisation: {line}");
        let p = Zr::new(a[2], a[0]);
        // moves that go nowhere (the cycle ends with one) are no motion
        if out.last().is_some_and(|(_, q)| q.distance(p) < 1e-9) {
            continue;
        }
        out.push((feed, p));
    }
    out
}

fn ours(c: &ThreadCycle) -> Vec<(bool, Zr)> {
    let p = c.path();
    std::iter::once((false, p.start))
        .chain(p.moves.iter().map(|m| (m.kind.cuts(), m.to)))
        .collect()
}

fn assert_same_motion(c: &ThreadCycle, reference: &str) {
    let want = canon(reference);
    let got = ours(c);
    for (i, ((f1, p1), (f2, p2))) in got.iter().zip(&want).enumerate() {
        assert_eq!(f1, f2, "move {i}: cut vs traverse");
        assert!(
            (p1.z - p2.z).abs() <= 6e-5 && (p1.r - p2.r).abs() <= 6e-5,
            "move {i}: ours {p1:?}, LinuxCNC {p2:?}"
        );
    }
    assert_eq!(got.len(), want.len(), "number of moves");
    // every cut is a synchronised move at the pitch
    for m in &c.path().moves {
        if let MoveKind::Thread { lead } = m.kind {
            assert_eq!(lead, c.pitch);
        } else {
            assert!(!m.kind.cuts());
        }
    }
}

/// A cycle from the G76 words of a reference program (diameter mode: I, J, K on the
/// diameter) and the position before it.
fn from_g76(x0: f64, z0: f64, words: [(char, f64); 8]) -> ThreadCycle {
    let w = |c: char| words.iter().find(|(k, _)| *k == c).unwrap().1;
    let drive_r = x0 / 2.0;
    let c = ThreadCycle {
        pitch: w('P'),
        z_start: z0,
        z_end: w('Z'),
        drive_r,
        crest_r: drive_r + w('I') / 2.0,
        depth: w('K') / 2.0,
        first_depth: w('J') / 2.0,
        degression: w('R'),
        compound_deg: w('Q'),
        spring_passes: w('H') as u32,
    };
    // and the cycle writes the same words back
    for ((a, x), (b, y)) in c.g76_words().iter().zip(words) {
        assert_eq!(*a, b);
        assert!((x - y).abs() < 1e-12, "{a}: {x} vs {y}");
    }
    c
}

#[test]
fn external_constant_area_with_compound_angle() {
    let c = from_g76(
        21.958,
        7.5,
        [
            ('P', 2.5),
            ('Z', -26.0),
            ('I', -2.0),
            ('J', 0.97),
            ('K', 3.0672),
            ('R', 2.0),
            ('Q', 29.5),
            ('H', 1.0),
        ],
    );
    assert_same_motion(
        &c,
        include_str!("../../../tests/reference/linuxcnc/g76_external_m20.canon"),
    );
}

#[test]
fn internal_with_degression_and_spring_passes() {
    let c = from_g76(
        20.3762,
        4.5,
        [
            ('P', 1.5),
            ('Z', -20.0),
            ('I', 2.0),
            ('J', 0.574),
            ('K', 1.6238),
            ('R', 1.5),
            ('Q', 29.5),
            ('H', 2.0),
        ],
    );
    assert_same_motion(
        &c,
        include_str!("../../../tests/reference/linuxcnc/g76_internal_m24.canon"),
    );
}

#[test]
fn external_constant_depth_radial_infeed() {
    let c = from_g76(
        11.968,
        4.5,
        [
            ('P', 1.5),
            ('Z', -15.0),
            ('I', -2.0),
            ('J', 0.3),
            ('K', 1.8402),
            ('R', 1.0),
            ('Q', 0.0),
            ('H', 0.0),
        ],
    );
    assert_same_motion(
        &c,
        include_str!("../../../tests/reference/linuxcnc/g76_external_m10_radial.canon"),
    );
}
