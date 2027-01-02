//! Requirements of the record, and the settings they are: quality, edge break, fits, threads,
//! chamfers and roundovers. One that IntuiCAM cannot use stays in the record as it is.

use std::collections::BTreeSet;

use intui_model::{
    Certainty, Design, Extensions, Facts, Id, Link, Place, Requirement, Shape, Side, SizeKind,
    Surface, Texture, Tolerance, Unknown, Want, WantedBy,
};
use intuicam_analysis::edges::MATCH_TOL;
use intuicam_analysis::{features, Feature};
use intuicam_cam::fit::MATCH;
use intuicam_geom::exact::{ExactSection, SectionShape, ToleranceCallout};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::thread::MetricThread;
use intuicam_tooling::{GeneralTolerance, Quality};
use serde_json::{Map, Value};

use super::{round9, settle, Settled, Wish};
use crate::{ChamferRequest, EdgeFinish, FitRequest, RoundRequest, ThreadRequest};

const GENERAL: &str = "ISO 2768-1";
const THREADS: &str = "ISO 965-1";
const CLASSES: [GeneralTolerance; 4] = [
    GeneralTolerance::Fine,
    GeneralTolerance::Medium,
    GeneralTolerance::Coarse,
    GeneralTolerance::VeryCoarse,
];

type On = BTreeSet<Id<Surface>>;

/// The settings that requirements are.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub quality: Quality,
    pub edges: EdgeFinish,
    pub fits: Vec<FitRequest>,
    pub threads: Vec<ThreadRequest>,
}

/// What a requirement says to IntuiCAM.
#[derive(Debug, Clone, PartialEq)]
enum Meaning {
    Roughness(f64),
    General(GeneralTolerance),
    Tolerance(SizeKind, f64),
    Break(f64),
    Fit(FitRequest),
    Thread(ThreadRequest),
    Chamfer(ChamferRequest),
    Round(RoundRequest),
}

/// The surfaces as the newest design has them.
pub struct Surfaces<'a> {
    shapes: Vec<(Id<Surface>, &'a Shape)>,
    section: Option<&'a ExactSection>,
    facts: &'a Facts,
}

/// The ends of a surface's outline, and whether it is straight between them.
fn ends(shape: &Shape) -> Option<(Zr, Zr, bool)> {
    let at = |p: &intui_model::Point| Zr::new(p.z_mm, p.diameter_mm / 2.0);
    match shape {
        Shape::Face {
            z_mm,
            inner_diameter_mm,
            outer_diameter_mm: Some(outer),
            ..
        } => {
            let inner = inner_diameter_mm.unwrap_or(0.0);
            Some((
                Zr::new(*z_mm, inner / 2.0),
                Zr::new(*z_mm, outer / 2.0),
                true,
            ))
        }
        Shape::Cylinder {
            diameter_mm,
            z_front_mm,
            z_back_mm,
            ..
        } => {
            let r = diameter_mm / 2.0;
            Some((Zr::new(*z_front_mm, r), Zr::new(*z_back_mm, r), true))
        }
        Shape::Cone { front, back, .. } => Some((at(front), at(back), true)),
        Shape::Round { front, back, .. } | Shape::Contour { front, back, .. } => {
            Some((at(front), at(back), false))
        }
        _ => None,
    }
}

fn cylinder(shape: &Shape) -> Option<(Side, f64, f64, f64)> {
    match *shape {
        Shape::Cylinder {
            side,
            diameter_mm,
            z_front_mm,
            z_back_mm,
            ..
        } => Some((side, diameter_mm, z_front_mm, z_back_mm)),
        _ => None,
    }
}

fn side(of: features::Side) -> Side {
    match of {
        features::Side::Outer => Side::Outer,
        features::Side::Inner => Side::Inner,
    }
}

impl<'a> Surfaces<'a> {
    pub fn new(facts: &'a Facts, design: Id<Design>, section: Option<&'a ExactSection>) -> Self {
        let shape = |(id, s): (&Id<Surface>, &'a Surface)| {
            let seen = s.seen.get(&Place::Design(design))?;
            (seen.state != Certainty::Gone).then_some((*id, seen.shape.as_ref()?))
        };
        Self {
            shapes: facts.surfaces.iter().filter_map(shape).collect(),
            section,
            facts,
        }
    }

    /// The surfaces of now that a requirement is tied to, and whether it is tied to any: one on a
    /// surface also holds for those that replaced it.
    fn of(&self, requirement: Id<Requirement>) -> (On, bool) {
        let mut open: Vec<Id<Surface>> = Vec::new();
        for link in self.facts.links.keys() {
            match *link {
                Link::Constrains {
                    requirement: r,
                    surface,
                } if r == requirement => open.push(surface),
                _ => {}
            }
        }
        let tied = !open.is_empty();
        let (mut now, mut met) = (On::new(), On::new());
        while let Some(s) = open.pop() {
            if !met.insert(s) {
                continue;
            }
            if self.shapes.iter().any(|(id, _)| *id == s) {
                now.insert(s);
                continue;
            }
            for link in self.facts.links.keys() {
                match *link {
                    Link::ReplacesSurface { new, old } if old == s => open.push(new),
                    _ => {}
                }
            }
        }
        (now, tied)
    }

    fn shape(&self, id: Id<Surface>) -> Option<&'a Shape> {
        self.shapes.iter().find(|(i, _)| *i == id).map(|(_, s)| *s)
    }

    /// Every cylinder of this diameter on this side, or on either.
    fn cylinders(&self, diameter: f64, on: Option<Side>) -> On {
        let fits = |s: &Shape| {
            cylinder(s).is_some_and(|(side, d, ..)| {
                (d - diameter).abs() <= MATCH && on.is_none_or(|o| o == side)
            })
        };
        let found = self.shapes.iter().filter(|(_, s)| fits(s));
        found.map(|(id, _)| *id).collect()
    }

    /// The side and the diameter all of `on` have, if they are cylinders of one size.
    fn one_cylinder(&self, on: &On) -> Option<(Side, f64)> {
        let mut all = on.iter().map(|id| cylinder(self.shape(*id)?));
        let (side, d, ..) = all.next()??;
        all.all(|c| c.is_some_and(|(s, e, ..)| s == side && (e - d).abs() <= MATCH))
            .then_some((side, d))
    }

    /// The corner two surfaces meet in. With a cone or an arc between them it is where they
    /// would meet, as [`ChamferRequest::corner`] has it.
    fn corner(&self, a: Id<Surface>, b: Id<Surface>) -> Option<Zr> {
        let ((a0, a1, a_line), (b0, b1, b_line)) = (ends(self.shape(a)?)?, ends(self.shape(b)?)?);
        let near = |p: Zr, q: Zr| p.distance(q) <= MATCH_TOL;
        for p in [a0, a1] {
            if near(p, b0) || near(p, b1) {
                return Some(p);
            }
        }
        let touches = |p: Zr, q: Zr| (near(p, a0) || near(p, a1)) && (near(q, b0) || near(q, b1));
        let joined = self.shapes.iter().any(|(_, s)| {
            matches!(s, Shape::Cone { .. } | Shape::Round { .. })
                && ends(s).is_some_and(|(p, q, _)| touches(p, q) || touches(q, p))
        });
        if !(joined && a_line && b_line) {
            return None;
        }
        let (u, v) = (a1 - a0, b1 - b0);
        let across = u.cross(v);
        (across.abs() > 1e-9 * u.length() * v.length()).then(|| {
            let t = (b0 - a0).cross(v) / across;
            Zr::new(a0.z + t * u.z, a0.r + t * u.r)
        })
    }

    /// The two surfaces that meet in `corner`.
    fn at_corner(&self, corner: Zr) -> Option<On> {
        let n = self.shapes.len();
        let pairs = (0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j)));
        pairs
            .map(|(i, j)| (self.shapes[i].0, self.shapes[j].0))
            .find(|(a, b)| {
                self.corner(*a, *b)
                    .is_some_and(|c| c.distance(corner) <= MATCH_TOL)
            })
            .map(|(a, b)| On::from([a, b]))
    }

    /// The drawing's faces that the cylinders `on` are.
    fn faces(&self, on: &On) -> Vec<usize> {
        let ours = |a: Zr, b: Zr| {
            on.iter()
                .filter_map(|id| cylinder(self.shape(*id)?))
                .any(|(_, d, z_front, z_back)| {
                    let (lo, hi) = (a.z.min(b.z), a.z.max(b.z));
                    (2.0 * a.r - d).abs() <= MATCH
                        && (2.0 * b.r - d).abs() <= MATCH
                        && lo >= z_back - MATCH
                        && hi <= z_front + MATCH
                })
        };
        let pieces = self.section.iter().flat_map(|s| &s.pieces);
        let faces: BTreeSet<usize> = pieces
            .filter(|p| matches!(p.shape, SectionShape::Line { a, b } if ours(a, b)))
            .map(|p| p.face_index)
            .collect();
        faces.into_iter().collect()
    }

    /// What `want` on the surfaces `on` says to IntuiCAM; `None` if it has no use for it.
    fn meaning(&self, want: &Want, on: &On) -> Option<Meaning> {
        let everywhere = on.is_empty();
        match want {
            Want::Finish {
                parameter: Texture::Ra,
                max_um,
            } if everywhere => Some(Meaning::Roughness(*max_um)),
            Want::GeneralTolerance { standard, class } if everywhere && standard == GENERAL => {
                let class = CLASSES.iter().find(|c| c.letter().to_string() == *class);
                class.copied().map(Meaning::General)
            }
            Want::Size {
                characteristic: k @ (SizeKind::Diameter | SizeKind::Length),
                tolerance:
                    Tolerance::Limits {
                        lower_mm, upper_mm, ..
                    },
                nominal_mm: None,
                nominal_deg: None,
            } if everywhere && *upper_mm > 0.0 && (lower_mm + upper_mm).abs() < 1e-9 => {
                Some(Meaning::Tolerance(*k, *upper_mm))
            }
            Want::Edge { lower_mm, upper_mm }
                if everywhere && lower_mm <= upper_mm && *upper_mm < 0.0 =>
            {
                // any break in the range does; its middle is the one of `EdgeFinish::edge_note`
                Some(Meaning::Break(round9(-(lower_mm + upper_mm) / 2.0)))
            }
            Want::Size {
                characteristic: SizeKind::Diameter,
                tolerance,
                nominal_mm,
                nominal_deg: None,
            } if !everywhere => {
                let (side, drawn) = self.one_cylinder(on)?;
                let d = nominal_mm.unwrap_or(drawn);
                let mut fit = match tolerance {
                    Tolerance::Class { class, .. } => {
                        FitRequest::new(d, intuicam_tooling::ToleranceClass::parse(class)?)?
                    }
                    Tolerance::Limits {
                        lower_mm, upper_mm, ..
                    } => FitRequest::explicit(d, *lower_mm, *upper_mm)?,
                    Tolerance::Angle { .. } => return None,
                };
                if (fit.diameter() - drawn).abs() > MATCH
                    || fit.side().is_some_and(|s| self::side(s) != side)
                {
                    return None;
                }
                if *on != self.cylinders(fit.diameter(), fit.side().map(self::side)) {
                    fit.faces = self.faces(on);
                    if fit.faces.is_empty() {
                        return None;
                    }
                }
                Some(Meaning::Fit(fit))
            }
            Want::Thread {
                standard,
                designation,
                length_mm,
            } if !everywhere && standard == THREADS => {
                let (side, d) = self.one_cylinder(on)?;
                let thread = MetricThread::parse(designation, side == Side::Inner).ok()?;
                // the planner finds the cylinder by its size
                let all = *on == self.cylinders(d, Some(side));
                (all && thread.internal == (side == Side::Inner)).then_some(Meaning::Thread(
                    ThreadRequest {
                        thread,
                        length: *length_mm,
                    },
                ))
            }
            Want::Other(Unknown { kind, rest }) if on.len() == 2 => {
                let mut pair = on.iter();
                let corner = self.corner(*pair.next()?, *pair.next()?)?;
                let number = |key: &str| rest.get(key).and_then(Value::as_f64);
                match kind.as_str() {
                    "turning:chamfer" if number("angle_deg") == Some(45.0) => {
                        Some(Meaning::Chamfer(ChamferRequest {
                            corner,
                            size: number("width_mm")?,
                        }))
                    }
                    "turning:round" => Some(Meaning::Round(RoundRequest {
                        corner,
                        radius: number("radius_mm")?,
                    })),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The requirements IntuiCAM can use, with the surfaces they are on, and a sentence for each
    /// it cannot.
    fn read(&self) -> (Vec<(Id<Requirement>, On, Meaning)>, Vec<String>) {
        let line = self.facts.design_line().unwrap_or_default();
        let holds = |r: &Requirement| {
            r.until.is_none_or(|u| !line.contains(&u)) && r.since.is_none_or(|s| line.contains(&s))
        };
        let (mut used, mut left) = (Vec::new(), Vec::new());
        for (id, r) in self.facts.requirements.iter().filter(|(_, r)| holds(r)) {
            let (on, tied) = self.of(*id);
            let meaning = if tied && on.is_empty() {
                None // what it was on is gone
            } else {
                self.meaning(&r.want, &on)
            };
            let Some(meaning) = meaning else {
                left.push(format!(
                    "{}: IntuiCAM does not use this requirement; it stays in the file",
                    words(r)
                ));
                continue;
            };
            used.push((*id, on, meaning));
        }
        (used, left)
    }

    /// Where on the part, for the order of a list.
    fn z(&self, on: &On) -> f64 {
        on.iter()
            .filter_map(|id| ends(self.shape(*id)?))
            .map(|(a, b, _)| a.z.max(b.z))
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// The settings that the requirements are, from the front of the part to its back, and what
    /// could not be used.
    pub fn wanted(&self) -> (Wanted, Vec<String>) {
        let (mut used, mut notes) = self.read();
        used.sort_by(|a, b| self.z(&b.1).total_cmp(&self.z(&a.1)));
        let mut quality = Quality::default();
        let mut edges = EdgeFinish {
            deburr: false,
            ..EdgeFinish::default()
        };
        let (mut fits, mut threads) = (Vec::new(), Vec::new());
        let mut roughness: Option<f64> = None;
        for (_, _, m) in used {
            match m {
                // of several the finer one, which keeps the others too
                Meaning::Roughness(ra) => {
                    roughness = Some(roughness.map_or(ra, |r| r.min(ra)));
                }
                Meaning::General(class) => quality.general_tolerance = class,
                Meaning::Tolerance(_, t) => {
                    quality.tolerance_mm = Some(quality.tolerance_mm.map_or(t, |o| o.min(t)));
                }
                Meaning::Break(size) => {
                    edges.deburr = true;
                    edges.break_size = size;
                }
                Meaning::Fit(f) => fits.push(f),
                Meaning::Thread(t) => threads.push(t),
                Meaning::Chamfer(c) => edges.chamfers.push(c),
                Meaning::Round(r) => edges.rounds.push(r),
            }
        }
        match roughness {
            Some(ra) => quality.roughness_ra_um = ra,
            None => notes.push(format!(
                "the file asks for no roughness: Ra {} is used",
                quality.roughness_ra_um
            )),
        }
        let wanted = Wanted {
            quality,
            edges,
            fits,
            threads,
        };
        (wanted, notes)
    }

    /// The requirements `wanted` is, and what has no surface to be tied to.
    fn wishes(
        &self,
        wanted: &Wanted,
        callouts: &[ToleranceCallout],
        features: &[Feature],
    ) -> (Vec<Wish<(Want, WantedBy), On>>, Vec<String>) {
        let Wanted {
            quality,
            edges,
            fits,
            threads,
        } = wanted;
        let Quality {
            roughness_ra_um,
            general_tolerance,
            tolerance_mm,
        } = *quality;
        let EdgeFinish {
            deburr,
            break_size,
            chamfers,
            rounds,
        } = edges;
        let (mut out, mut notes) = (Vec::new(), Vec::new());
        let mut wish = |place: String, want: Want, by: WantedBy, on: On| {
            out.push(Wish {
                place,
                value: (want, by),
                on,
            });
        };
        let typed = WantedBy::Typed;
        wish(
            "finish".into(),
            Want::Finish {
                parameter: Texture::Ra,
                max_um: roughness_ra_um,
            },
            typed,
            On::new(),
        );
        wish(
            "general-tolerance".into(),
            Want::GeneralTolerance {
                standard: GENERAL.into(),
                class: general_tolerance.letter().into(),
            },
            typed,
            On::new(),
        );
        for kind in [SizeKind::Diameter, SizeKind::Length] {
            if let Some(t) = tolerance_mm {
                let want = size(kind, limits(-t, t), None);
                wish(format!("tolerance/{}", kind.word()), want, typed, On::new());
            }
        }
        if *deburr {
            // ISO 13715: the break with half of it either side, as `EdgeFinish::edge_note`
            let want = Want::Edge {
                lower_mm: round9(-1.5 * break_size),
                upper_mm: round9(-0.5 * break_size),
            };
            wish("edge".into(), want, typed, On::new());
        }
        let drawn: Vec<FitRequest> = callouts
            .iter()
            .filter_map(|c| FitRequest::from_tolerance_callout(c).ok())
            .collect();
        for fit in fits {
            let side = fit.side().map(side);
            let mut on = self.cylinders(fit.diameter(), side);
            let ranges = fit.resolved(self.section).on_um;
            if !ranges.is_empty() {
                #[allow(clippy::cast_precision_loss)] // µm of a part
                let inside = |z_front: f64, z_back: f64| {
                    ranges.iter().any(|[lo, hi]| {
                        z_back <= *hi as f64 / 1000.0 - MATCH
                            && z_front >= *lo as f64 / 1000.0 + MATCH
                    })
                };
                on.retain(|id| {
                    let c = self.shape(*id).and_then(cylinder);
                    c.is_some_and(|(_, _, front, back)| inside(front, back))
                });
            }
            let Some((_, d)) = self.one_cylinder(&on) else {
                notes.push(format!(
                    "{fit}: no cylinder of this part has it, so it is not in the file"
                ));
                continue;
            };
            let tolerance = match (&fit.class, fit.limits()) {
                (Some(c), _) => Tolerance::class(c.to_string()),
                (None, Some((lo, hi))) => limits(lo, hi),
                (None, None) => continue,
            };
            // the drawing's own size needs no second place
            let nominal = ((d - fit.diameter()).abs() > 5e-7).then(|| fit.diameter());
            let same = |f: &FitRequest| {
                (f.diameter_um, &f.class, f.limits_nm)
                    == (fit.diameter_um, &fit.class, fit.limits_nm)
            };
            let by = if drawn.iter().any(same) {
                WantedBy::Drawing
            } else {
                typed
            };
            let want = size(SizeKind::Diameter, tolerance, nominal);
            wish(format!("fit/{fit}"), want, by, on);
        }
        for t in threads {
            let name = t.thread.designation();
            let side = if t.thread.internal {
                Side::Inner
            } else {
                Side::Outer
            };
            let on = intuicam_cam::thread::place(t, features)
                .map(|p| self.cylinders(2.0 * p.model_radius, Some(side)))
                .unwrap_or_default();
            if on.is_empty() {
                notes.push(format!(
                    "{name}: no cylinder of this part takes it, so it is not in the file"
                ));
                continue;
            }
            let want = Want::Thread {
                standard: THREADS.into(),
                designation: name.clone(),
                length_mm: t.length,
            };
            wish(format!("thread/{name}"), want, typed, on);
        }
        let mut edge = |name: String, corner: Zr, kind: &str, rest: Value| {
            let Some(on) = self.at_corner(corner) else {
                notes.push(format!(
                    "{name} on Ø{:.3} at z {:.3}: no edge of this part lies there, so it is not \
                     in the file",
                    corner.diameter(),
                    corner.z
                ));
                return;
            };
            let rest: Map<String, Value> = rest.as_object().cloned().unwrap_or_default();
            let want = Want::Other(Unknown {
                kind: kind.into(),
                rest,
            });
            wish(format!("{kind}/{name}"), want, typed, on);
        };
        for c in chamfers {
            edge(
                c.designation(),
                c.corner,
                "turning:chamfer",
                serde_json::json!({ "width_mm": c.size, "angle_deg": 45.0 }),
            );
        }
        for r in rounds {
            edge(
                r.designation(),
                r.corner,
                "turning:round",
                serde_json::json!({ "radius_mm": r.radius }),
            );
        }
        (out, notes)
    }
}

fn size(characteristic: SizeKind, tolerance: Tolerance, nominal_mm: Option<f64>) -> Want {
    Want::Size {
        characteristic,
        tolerance,
        nominal_mm,
        nominal_deg: None,
    }
}

fn limits(lower_mm: f64, upper_mm: f64) -> Tolerance {
    Tolerance::Limits {
        lower_mm,
        upper_mm,
        extensions: Extensions::new(),
    }
}

/// A requirement in a few words.
fn words(r: &Requirement) -> String {
    if let Some(text) = r.as_written.as_ref().or(r.name.as_ref()) {
        return text.clone();
    }
    match &r.want {
        Want::Size { characteristic, .. } => format!("tolerance of a {}", characteristic.word()),
        Want::Thread { designation, .. } => designation.clone(),
        Want::Finish { parameter, max_um } => format!("{} {max_um}", parameter.word()),
        Want::Edge { lower_mm, upper_mm } => format!("edge {lower_mm} / {upper_mm}"),
        Want::Geometric { characteristic, .. } => characteristic.word().replace('_', " "),
        Want::Datum { label } => format!("datum {label}"),
        Want::Purpose(p) => format!("{} surface", p.word()),
        Want::Keep => "surface that stays as it is".into(),
        Want::GeneralTolerance { standard, class } => format!("{standard}-{class}"),
        Want::Other(u) => u.kind.clone(),
    }
}

/// Writes `wanted` into the facts. A requirement that says it already stays untouched, one of
/// the same surfaces is changed in its place, and one nobody wants any more is taken out. Gives
/// back what could not be written.
pub fn write(
    facts: &mut Facts,
    design: Id<Design>,
    section: Option<&ExactSection>,
    features: &[Feature],
    callouts: &[ToleranceCallout],
    wanted: &Wanted,
    file: &[u8; 32],
) -> Vec<String> {
    let surfaces = Surfaces::new(facts, design, section);
    let (wishes, notes) = surfaces.wishes(wanted, callouts, features);
    let (used, _) = surfaces.read();
    let Settled { set, gone } = settle(
        &used,
        wishes,
        |w| surfaces.meaning(&w.value.0, &w.on),
        |a, b| match (a, b) {
            (Meaning::Tolerance(a, _), Meaning::Tolerance(b, _)) => a == b,
            _ => std::mem::discriminant(a) == std::mem::discriminant(b),
        },
        |place| Id::of_import(file, place),
        |id| facts.requirements.contains_key(id),
    );
    for id in gone {
        facts.requirements.remove(&id);
        facts.links.retain(
            |l, _| !matches!(l, Link::Constrains { requirement, .. } if *requirement == id),
        );
    }
    for (id, wish) in set {
        let (want, by) = wish.value;
        match facts.requirements.get_mut(&id) {
            Some(r) => {
                r.want = want;
                r.origin = Some(by);
                r.as_written = None;
            }
            None => {
                let new = Requirement::new(want, by, Some(design));
                facts.requirements.insert(id, new);
                for surface in wish.on {
                    facts.link(Link::Constrains {
                        requirement: id,
                        surface,
                    });
                }
            }
        }
    }
    notes
}
