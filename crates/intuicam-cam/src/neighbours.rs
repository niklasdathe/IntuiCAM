//! The tools beside the cutting one on a turret, against the chuck, the work and the
//! tailstock centre.
//!
//! The simulation ([`crate::simulate`]) checks the cutting tool and its holder. On a disc
//! turret the tools in the stations beside it come along: when the cutting tool faces to
//! the centre, the boring bar next to it dips into the jaws.
//!
//! Everything the spindle turns is a body of revolution, so the gap to it is a distance in
//! the lathe half-plane (ISO 841 `z`, `r`): a neighbour is cut into slices along `Z`, and
//! the nearest point of each slice's cross-section to the spindle axis gives its `r`. An
//! outside tool's section is the rectangle of its plan by its height, a bar's or drill's a
//! circle.
//!
//! Needs a turret whose geometry is known ([`MachineProfile::turret_geometry`]) and a
//! library made for it ([`ToolLibrary::stations`]).
//!
//! The disc itself, the turret housing and the sheet of the slide behind it are checked the
//! same way where their outlines are known ([`MachineProfile::slide_parts`]): a thick bar
//! that reaches past the tool plane can meet them when the tool goes to the centre.
//!
//! Compared with IntuiLATHE's `turret.reach`, which measures the same gaps on the solid
//! models (`tests/reference/turret/`): at most 0.5 mm above it, up to 3 mm
//! below, because the heads of bars and the points of drills are taken as full circles.

use geo::{Distance, Euclidean, MultiPolygon, Polygon};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{
    DerivedStations, HolderBody, MachineProfile, SlidePart, SlideSlab, StationAssignment,
    StationMountKind, Tool, ToolKind, ToolLibrary, TurretGeometry,
};

use crate::config::rect;
use crate::finding::Finding;
use crate::path::Toolpath;
use crate::plan::Operation;
use crate::workpiece::Workpiece;

/// How far (mm) a blade's head stands above its cutting edge and below its shank
/// (IntuiLATHE `params/tools.yaml`, `head_up` and `head_down`, assumed there).
const BLADE_HEAD: (f64, f64) = (5.0, 4.0);

/// How far (mm) the jaws reach out over the diameter they grip, when the jaws' shape is
/// not known: IntuiLATHE's `turret.reach` takes jaws of radius 62 on a Ø100 disc (assumed
/// there).
const JAW_OVER_GRIP: f64 = 12.0;

/// Gaps (mm) below this are worth a note. No outside reference.
const CLOSE: f64 = 1.0;

/// Longest step (mm) along a path at which a pose is checked.
const STEP: f64 = 0.5;

/// Thickest slice (mm) of a part whose width changes along it.
const SLICE: f64 = 2.0;

/// Radius (mm) that stands for "far out" in the half-plane.
const FAR: f64 = 1e4;

/// A cross-section in a station's own frame: `u` outwards from the index axis, `v` across,
/// up out of the cutting face of an outside tool.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Section {
    /// `[u_lo, u_hi] x [v_lo, v_hi]`.
    Rect([f64; 4]),
    /// A circle about `(u, 0)` with this radius.
    Circle(f64, f64),
}

impl Section {
    /// Distance of the point `(u, v)` from the section, 0 inside.
    fn distance(self, u: f64, v: f64) -> f64 {
        match self {
            Self::Rect([u0, u1, v0, v1]) => {
                let out = |x: f64, lo: f64, hi: f64| (lo - x).max(x - hi).max(0.0);
                out(u, u0, u1).hypot(out(v, v0, v1))
            }
            Self::Circle(c, a) => ((u - c).hypot(v) - a).max(0.0),
        }
    }
}

/// A tool in its station.
#[derive(Debug, Clone, PartialEq)]
pub struct StationedTool {
    /// The tool's reference point (nose centre, drill tip): from the turret's tool plane
    /// along `z`.
    ref_z: f64,
    /// From the spindle axis to the index axis when the reference point is at `r = 0`.
    ref_x: f64,
    /// Slices `(z0, z1, section)`, `z` from the tool plane.
    slices: Vec<(f64, f64, Section)>,
}

impl StationedTool {
    /// `tool` as it is held by `turret`. `None` for a tool whose body is not known.
    #[must_use]
    pub fn new(tool: &Tool, turret: &TurretGeometry) -> Option<Self> {
        let nose = tool.nose_radius();
        match tool.station_mount() {
            StationMountKind::TurretRadial => Self::radial(tool, turret, nose),
            StationMountKind::TurretAxial => match (tool.body(), tool.drill_holder()) {
                (Some(b), _) => Self::bar(b, turret, nose),
                (None, Some(_)) => Self::drill(tool, turret),
                _ => None,
            },
            _ => None,
        }
    }

    fn radial(tool: &Tool, turret: &TurretGeometry, nose: f64) -> Option<Self> {
        let height = tool.body()?.h;
        let (up, down) = if matches!(tool.kind, ToolKind::Parting { .. }) {
            (BLADE_HEAD.0, height + BLADE_HEAD.1)
        } else {
            (0.0, height)
        };
        let mut parts = tool.holder_parts();
        // the back of the shank lies on the slot face
        let back = parts
            .iter()
            .flatten()
            .map(|p| p.z)
            .fold(f64::NEG_INFINITY, f64::max);
        if !back.is_finite() {
            return None;
        }
        parts.extend(tool.insert_outline());
        let ref_z = turret.slot_floor_z - back;
        let ref_u = turret.tip_radius - nose;
        let mut slices = Vec::new();
        for part in &parts {
            // along the shank, where the plan is wide or narrow in z
            for (r0, r1, z0, z1) in across(part) {
                slices.push((
                    ref_z + z0,
                    ref_z + z1,
                    Section::Rect([ref_u - r1, ref_u - r0, -down, up]),
                ));
            }
        }
        Some(Self {
            ref_z,
            ref_x: ref_u,
            slices,
        })
    }

    fn bar(body: &HolderBody, turret: &TurretGeometry, nose: f64) -> Option<Self> {
        let [end, lo, hi] = *body.plan.last()?;
        // the collar lies on the disc face, its axis is the bore's
        let ref_z = turret.face_z - end;
        let axis = (lo + hi) / 2.0;
        let mut slices = Vec::new();
        for (i, w) in body.plan.windows(2).enumerate() {
            let ([s0, a0, b0], [s1, a1, b1]) = (w[0], w[1]);
            let from = if i == 0 { -nose } else { s0 };
            if s1 - from < 1e-9 {
                continue;
            }
            let (a, b) = (a0.min(a1), b0.max(b1));
            slices.push((
                ref_z + from.min(s0),
                ref_z + s1,
                Section::Circle(turret.bore_radius + (a + b) / 2.0 - axis, (b - a) / 2.0),
            ));
        }
        Some(Self {
            ref_z,
            ref_x: turret.bore_radius - axis,
            slices,
        })
    }

    fn drill(tool: &Tool, turret: &TurretGeometry) -> Option<Self> {
        let parts = tool.holder_parts();
        let ends = |p: &[Zr]| {
            p.iter().fold(
                (f64::INFINITY, f64::NEG_INFINITY, 0.0_f64),
                |(lo, hi, r), q| (lo.min(q.z), hi.max(q.z), r.max(q.r)),
            )
        };
        let bands: Vec<_> = parts.iter().map(|p| ends(p)).collect();
        let front = bands.iter().map(|b| b.0).fold(f64::INFINITY, f64::min);
        let end = bands.iter().map(|b| b.1).fold(f64::NEG_INFINITY, f64::max);
        if !(front.is_finite() && end.is_finite()) {
            return None;
        }
        let shank = match tool.kind {
            ToolKind::Drill { diameter, .. } => diameter / 2.0,
            ToolKind::CentreDrill { shank_diameter, .. } => shank_diameter / 2.0,
            _ => return None,
        };
        let ref_z = turret.face_z - end;
        Some(Self {
            ref_z,
            ref_x: turret.bore_radius,
            slices: std::iter::once((0.0, front, shank))
                .chain(bands)
                .map(|(z0, z1, r)| {
                    (
                        ref_z + z0,
                        ref_z + z1,
                        Section::Circle(turret.bore_radius, r),
                    )
                })
                .collect(),
        })
    }

    /// The space this tool takes in the half-plane while `active` stands with its
    /// reference point at `at`: slices `(z0, z1, r)`, each reaching from `r` outwards.
    /// This tool's station is `steps` after the active one, of `stations` round the disc.
    #[must_use]
    pub fn beside(&self, active: &Self, at: Zr, steps: i64, stations: u32) -> Vec<(f64, f64, f64)> {
        #[allow(clippy::cast_precision_loss)]
        let angle = std::f64::consts::TAU * steps as f64 / f64::from(stations);
        let x = at.r + active.ref_x;
        let plane = at.z - active.ref_z;
        let (u, v) = (x * angle.cos(), -x * angle.sin());
        self.slices
            .iter()
            .map(|&(z0, z1, s)| (plane + z0, plane + z1, s.distance(u, v)))
            .collect()
    }
}

/// How far (mm) the outline of `slab` stays from the point `(x, y)`, 0 inside.
fn outline_distance(slab: &SlideSlab, x: f64, y: f64) -> f64 {
    let mut best = f64::INFINITY;
    for o in &slab.outlines {
        let mut inside = false;
        let mut prev = o.last().copied().unwrap_or([f64::INFINITY; 2]);
        for &q in o {
            let ([ax, ay], [bx, by]) = (prev, q);
            if (ay > y) != (by > y) && x < ax + (y - ay) / (by - ay) * (bx - ax) {
                inside = !inside;
            }
            let (dx, dy) = (bx - ax, by - ay);
            let len = dx * dx + dy * dy;
            let t = if len > 0.0 {
                (((x - ax) * dx + (y - ay) * dy) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            best = best.min((ax + t * dx - x).hypot(ay + t * dy - y));
            prev = q;
        }
        if inside {
            return 0.0;
        }
    }
    best
}

/// The space `part` of the `X` slide takes in the half-plane while the tool in station
/// `pocket`, one of `stations`, stands with its reference point at `at`: slices
/// `(z0, z1, r)`, each reaching from `r` outwards ([`gap`]).
#[must_use]
pub fn slide_part_at(
    part: &SlidePart,
    turret: &TurretGeometry,
    active: &StationedTool,
    at: Zr,
    pocket: u32,
    stations: u32,
) -> Vec<(f64, f64, f64)> {
    // the spindle axis in the part's own frame, seen from the index axis
    let (mut u, mut v) = (-(at.r + active.ref_x), 0.0);
    if part.turns {
        let a = std::f64::consts::TAU * f64::from(pocket.saturating_sub(1)) / f64::from(stations);
        (u, v) = (u * a.cos(), u * a.sin());
    }
    let plane = at.z - active.ref_z;
    part.slabs
        .iter()
        .map(|s| {
            let r = outline_distance(s, turret.tip_radius + u, v);
            (plane + s.z[0], plane + s.z[1], r)
        })
        .collect()
}

/// The path up to and with its move `n`.
fn first_moves(path: &Toolpath, n: usize) -> Toolpath {
    Toolpath {
        start: path.start,
        moves: path.moves[..n].to_vec(),
    }
}

/// The smallest gap between a slide part and the bar along `op`, `left` standing at its
/// start. Where the part would meet the bar, what the operation itself has cut away by
/// then is taken off first: up to the move before, and with the move itself when it runs
/// towards the chuck, because the part stands behind the tool.
fn slide_part_gap(
    op: &Operation,
    left: &MultiPolygon<f64>,
    slices_at: &dyn Fn(Zr) -> Vec<(f64, f64, f64)>,
) -> f64 {
    let far = along(&op.path, true, CLOSE, |at| gap(&slices_at(at), left, CLOSE));
    if far >= CLOSE {
        return far;
    }
    let mut stands = left.clone();
    let mut cut = 0;
    let mut best = CLOSE;
    for (i, (from, m)) in op.path.segments().enumerate() {
        let one = Toolpath {
            start: from,
            moves: vec![*m],
        };
        let near = |body: &MultiPolygon<f64>| {
            along(&one, true, CLOSE, |at| gap(&slices_at(at), body, CLOSE))
        };
        let mut g = near(&stands);
        let done = if m.to.z <= from.z { i + 1 } else { i };
        if g < CLOSE && done > cut {
            let path = first_moves(&op.path, done);
            stands = crate::simulate::remove(left, &[(op.outline.clone(), path)]);
            cut = done;
            g = near(&stands);
        }
        best = best.min(g);
        if best <= 0.0 {
            return 0.0;
        }
    }
    best
}

/// A convex plan part in bands along `r`: `(r0, r1, z_min, z_max)`, thin where the width
/// changes.
fn across(part: &[Zr]) -> Vec<(f64, f64, f64, f64)> {
    let mut rs: Vec<f64> = part.iter().map(|p| p.r).collect();
    rs.sort_by(f64::total_cmp);
    rs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let width = |r: f64| {
        let mut w = (f64::INFINITY, f64::NEG_INFINITY);
        for (i, a) in part.iter().enumerate() {
            let b = part[(i + 1) % part.len()];
            let (lo, hi) = (a.r.min(b.r), a.r.max(b.r));
            if r < lo - 1e-9 || r > hi + 1e-9 {
                continue;
            }
            for z in if hi - lo < 1e-9 {
                [a.z, b.z]
            } else {
                [a.z + (b.z - a.z) * (r - a.r) / (b.r - a.r); 2]
            } {
                w = (w.0.min(z), w.1.max(z));
            }
        }
        w
    };
    let mut out = Vec::new();
    for w in rs.windows(2) {
        let same = {
            let (a, b) = (width(w[0] + 1e-6), width(w[1] - 1e-6));
            (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = if same {
            1
        } else {
            ((w[1] - w[0]) / SLICE).ceil().max(1.0) as u32
        };
        for i in 0..n {
            let at = |k: u32| w[0] + (w[1] - w[0]) * f64::from(k) / f64::from(n);
            let (r0, r1) = (at(i), at(i + 1));
            // inside the band: on its edges a step's other side would count
            let (a, b) = (width(r0 + 1e-6), width(r1 - 1e-6));
            out.push((r0, r1, a.0.min(b.0), a.1.max(b.1)));
        }
    }
    out
}

/// Smallest distance (mm) between the slices of a neighbour and a body of revolution, 0
/// when they meet; distances above `limit` are not looked for.
#[must_use]
pub fn gap(slices: &[(f64, f64, f64)], body: &MultiPolygon<f64>, limit: f64) -> f64 {
    use geo::BoundingRect;
    let mut best = limit;
    let boxes: Vec<_> = body
        .iter()
        .filter_map(|p| Some((p, p.bounding_rect()?)))
        .collect();
    for &(z0, z1, r) in slices {
        for (p, b) in &boxes {
            let dz = (b.min().x - z1).max(z0 - b.max().x).max(0.0);
            let dr = (r - b.max().y).max(0.0);
            if dz.hypot(dr) >= best {
                continue;
            }
            let slice: Polygon<f64> = rect(z0, z1, r, FAR);
            best = best.min(Euclidean.distance(&slice, *p));
        }
    }
    best
}

/// The chuck with its jaws as the ring they sweep.
fn chuck_with_jaws(machine: &MachineProfile, wp: &Workpiece) -> MultiPolygon<f64> {
    let mut m = wp.fixture();
    if machine.chuck.jaw.is_empty() {
        let body = |f: fn(&Zr) -> f64| {
            machine
                .chuck
                .body
                .iter()
                .map(f)
                .fold(f64::NEG_INFINITY, f64::max)
        };
        let (front, radius) = (body(|p| p.z), body(|p| p.r));
        if front.is_finite() && front < 0.0 {
            m.0.push(rect(
                wp.chuck_face + front,
                wp.chuck_face,
                0.0,
                radius.max(wp.stock_radius + JAW_OVER_GRIP),
            ));
        }
    }
    m
}

/// The tools in the stations while the program runs: the ones it uses, and the ones the
/// set keeps in the turret all the time. Tools changed for one another by hand are all in
/// it, with the same station.
fn mounted<'a>(library: &'a ToolLibrary, stations: &DerivedStations) -> Vec<(u32, &'a Tool)> {
    let mut all: Vec<StationAssignment> = stations.with_swaps().assignments;
    for a in &library.stations {
        if all.iter().all(|m| m.pocket != a.pocket) {
            all.push(*a);
        }
    }
    all.iter()
        .filter_map(|a| {
            let t = library.tools.iter().find(|t| t.number == a.tool)?;
            Some((a.pocket, t))
        })
        .collect()
}

/// The smallest gap along `path`, looking first at the worst pose the path could have:
/// its smallest `r` with its end nearest to the body.
fn along(
    path: &Toolpath,
    towards_chuck: bool,
    limit: f64,
    mut gap_at: impl FnMut(Zr) -> f64,
) -> f64 {
    let points = || std::iter::once(path.start).chain(path.segments().map(|(_, m)| m.to));
    let r = points().map(|p| p.r).fold(f64::INFINITY, f64::min);
    let z = if towards_chuck {
        points().map(|p| p.z).fold(f64::INFINITY, f64::min)
    } else {
        points().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max)
    };
    let bound = gap_at(Zr::new(z, r));
    if bound >= limit {
        return bound;
    }
    let mut best = gap_at(path.start);
    for (from, m) in path.segments() {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = (from.distance(m.to) / STEP).ceil().max(1.0) as u32;
        for i in 1..=n {
            best = best.min(gap_at(from + (m.to - from) * (f64::from(i) / f64::from(n))));
            if best <= 0.0 {
                return 0.0;
            }
        }
    }
    best
}

/// What a slide part is called in a finding.
fn called(part: &SlidePart) -> &str {
    match part.part.as_str() {
        "turret_disc/turret_disc" => "the turret disc",
        "cross_slide_x/turret_housing" | "cross_slide_x/turret_cover" => "the turret housing",
        "cross_slide_x/turret_foot" => "the turret foot",
        "cross_slide_x/x_lip" => "the sheet over the X slide",
        "cross_slide_x/coolant_tube" => "the coolant tube",
        other => other,
    }
}

/// Findings on tools that hit the chuck, the work or the tailstock centre from the
/// stations beside the cutting tool, one per operation and body (the nearest tool), and on
/// the turret or its slide hitting the work, one per operation.
#[must_use]
pub fn neighbour_findings(
    operations: &[Operation],
    library: &ToolLibrary,
    machine: &MachineProfile,
    workpiece: &Workpiece,
    stations: &DerivedStations,
) -> Vec<Finding> {
    let geometry = machine.turret_geometry.as_ref();
    let Some(turret) = geometry.filter(|_| machine.tool_changer.is_turret()) else {
        return Vec::new();
    };
    if library.stations.is_empty() {
        return Vec::new();
    }
    let n = machine.tool_changer.stations();
    let held: Vec<(u32, &Tool, StationedTool)> = mounted(library, stations)
        .into_iter()
        .filter_map(|(p, t)| Some((p, t, StationedTool::new(t, turret)?)))
        .collect();
    // what stands in each shared station: at first the tool called first, then the last
    // one changed in
    let changes = stations
        .with_swaps()
        .hand_changes(operations.iter().map(|o| o.tool_number));
    let standing = |pocket: u32, tool: u32, i: usize| {
        if !stations.hand_swaps.iter().any(|a| a.pocket == pocket) {
            return true;
        }
        let last = changes
            .iter()
            .rfind(|c| c.pocket == pocket && c.before <= i)
            .map(|c| c.into);
        last.or_else(|| stations.map.tool_at(pocket)) == Some(tool)
    };
    let chuck = chuck_with_jaws(machine, workpiece);
    let bar = workpiece.stock();
    let mut out = Vec::new();
    for (i, op) in operations.iter().enumerate() {
        let Some(active) = library
            .tools
            .iter()
            .find(|t| t.number == op.tool_number)
            .and_then(|t| StationedTool::new(t, turret))
        else {
            continue;
        };
        // a hand-swapped tool stands in its shared station
        let Some(pocket) = stations
            .map
            .pocket_of(op.tool_number)
            .or_else(|| library.station_of(op.tool_number))
        else {
            continue;
        };
        let nearest = |body: &MultiPolygon<f64>, towards_chuck: bool| {
            held.iter()
                .filter(|(p, t, _)| *p != pocket && standing(*p, t.number, i))
                .map(|(p, tool, solid)| {
                    let steps = i64::from(*p) - i64::from(pocket);
                    let g = along(&op.path, towards_chuck, CLOSE, |at| {
                        gap(&solid.beside(&active, at, steps, n), body, CLOSE)
                    });
                    (g, *p, *tool)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|x| x.0 < CLOSE)
        };
        let mut hits = vec![("the chuck jaws", nearest(&chuck, true))];
        // against the whole bar first; only a tool or part near it needs what is left of it
        let before = std::cell::OnceCell::new();
        let left = || {
            before.get_or_init(|| {
                let cuts: Vec<(Vec<Zr>, Toolpath)> = operations[..i]
                    .iter()
                    .map(|o| (o.outline.clone(), o.path.clone()))
                    .collect();
                crate::simulate::remove(&bar, &cuts)
            })
        };
        if nearest(&bar, true).is_some() {
            hits.push(("the work", nearest(left(), true)));
        }
        let slide = machine
            .slide_parts()
            .iter()
            .filter_map(|part| {
                let slices_at = |at: Zr| slide_part_at(part, turret, &active, at, pocket, n);
                let whole = along(&op.path, true, CLOSE, |at| gap(&slices_at(at), &bar, CLOSE));
                if whole >= CLOSE {
                    return None;
                }
                let g = slide_part_gap(op, left(), &slices_at);
                (g < CLOSE).then_some((g, part))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((g, part)) = slide {
            let head = format!(
                "{} (T{}): {}",
                op.kind.label(),
                op.tool_number,
                called(part)
            );
            out.push(if g <= 0.0 {
                Finding::critical(format!(
                    "{head} hits the work; use a thinner bar, or cut less far from its end"
                ))
            } else {
                Finding::info(format!("{head} passes the work at {g:.1} mm"))
            });
        }
        if !op.centre.is_empty() {
            let centre = MultiPolygon(
                op.centre
                    .iter()
                    .map(|p| crate::config::polygon(p))
                    .collect(),
            );
            hits.push(("the tailstock centre", nearest(&centre, false)));
        }
        for (what, hit) in hits {
            let Some((g, p, tool)) = hit else { continue };
            let head = format!(
                "{} (T{}): T{} {} in station {p}",
                op.kind.label(),
                op.tool_number,
                tool.number,
                tool.name,
            );
            out.push(if g <= 0.0 {
                Finding::critical(format!(
                    "{head} hits {what}; take it out of the turret, or let the part stand \
                     further out of the chuck"
                ))
            } else {
                Finding::info(format!("{head} passes {what} at {g:.1} mm"))
            });
        }
    }
    out
}
