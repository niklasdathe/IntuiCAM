//! How far two pieces of an outline are from each other, exactly: lines and arcs.

use crate::profile::{cross, dot, length, scale, sub, sweep, Stretch};

type P = [f64; 2];

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

/// Whether `p`, seen from the centre, is in the direction of the arc.
fn in_sweep(p: P, s: &Stretch<'_>, c: P) -> bool {
    let (whole, here) = (sweep(s.start, s.end, c), sweep(s.start, p, c));
    here * whole.signum() >= 0.0 && here.abs() <= whole.abs()
}

/// Whether the foot of `p` on the line is between its ends.
fn beside(p: P, s: &Stretch<'_>) -> bool {
    let way = sub(s.end, s.start);
    (0.0..=dot(way, way)).contains(&dot(sub(p, s.start), way))
}

fn to_point(p: P, s: &Stretch<'_>) -> f64 {
    let ends = length(sub(p, s.start)).min(length(sub(p, s.end)));
    match s.centre {
        Some(c) if in_sweep(p, s, c) => (length(sub(p, c)) - length(sub(s.start, c))).abs(),
        None if beside(p, s) => {
            let way = sub(s.end, s.start);
            cross(way, sub(p, s.start)).abs() / length(way)
        }
        _ => ends,
    }
}

/// The distance between two pieces, 0 where they cross. The nearest places are a crossing, an
/// end, or where the line between them is square to both; all of these are tried.
pub(crate) fn apart(a: &Stretch<'_>, b: &Stretch<'_>) -> f64 {
    let near = [
        to_point(a.start, b),
        to_point(a.end, b),
        to_point(b.start, a),
        to_point(b.end, a),
    ]
    .into_iter()
    .fold(f64::INFINITY, f64::min);
    near.min(match (a.centre, b.centre) {
        (None, None) => lines(a, b),
        (None, Some(c)) => line_and_arc(a, b, c),
        (Some(c), None) => line_and_arc(b, a, c),
        (Some(c), Some(d)) => arcs((a, c), (b, d)),
    })
}

fn lines(a: &Stretch<'_>, b: &Stretch<'_>) -> f64 {
    let (u, v) = (sub(a.end, a.start), sub(b.end, b.start));
    let (det, between) = (cross(u, v), sub(b.start, a.start));
    let on = |t: f64| (0.0..=1.0).contains(&t);
    // side by side, the ends are nearest
    if det != 0.0 && on(cross(between, v) / det) && on(cross(between, u) / det) {
        0.0
    } else {
        f64::INFINITY
    }
}

fn line_and_arc(line: &Stretch<'_>, arc: &Stretch<'_>, c: P) -> f64 {
    let way = sub(line.end, line.start);
    let way = scale(way, 1.0 / length(way));
    let foot = add(line.start, scale(way, dot(sub(c, line.start), way)));
    let (far, radius) = (length(sub(foot, c)), length(sub(arc.start, c)));
    if far > radius {
        return if beside(foot, line) && in_sweep(foot, arc, c) {
            far - radius
        } else {
            f64::INFINITY
        };
    }
    let half = (radius * radius - far * far).sqrt();
    let crossed = [half, -half]
        .map(|t| add(foot, scale(way, t)))
        .iter()
        .any(|p| beside(*p, line) && in_sweep(*p, arc, c));
    if crossed {
        0.0
    } else {
        f64::INFINITY
    }
}

fn arcs((a, c): (&Stretch<'_>, P), (b, d): (&Stretch<'_>, P)) -> f64 {
    let (r, s) = (length(sub(a.start, c)), length(sub(b.start, d)));
    let way = sub(d, c);
    let far = length(way);
    if far == 0.0 {
        return f64::INFINITY; // about one centre, the ends are nearest
    }
    let way = scale(way, 1.0 / far);
    let along = (far * far + r * r - s * s) / (2.0 * far);
    let high = r * r - along * along;
    if high >= 0.0 {
        let foot = add(c, scale(way, along));
        let up = scale([-way[1], way[0]], high.sqrt());
        if [add(foot, up), sub(foot, up)]
            .iter()
            .any(|p| in_sweep(*p, a, c) && in_sweep(*p, b, d))
        {
            return 0.0;
        }
    }
    // on the line through both centres
    [r, -r]
        .map(|t| add(c, scale(way, t)))
        .iter()
        .filter(|p| in_sweep(**p, a, c))
        .map(|p| to_point(*p, b))
        .fold(f64::INFINITY, f64::min)
}
