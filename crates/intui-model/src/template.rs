//! Parts from a few sizes: shaft, spacer, pin, sleeve, washer. A template is only a way to a
//! first outline. What is kept is the [`Profile`] it gives and what is wanted of it; the part
//! does not remember the template, and is changed like any other.

use crate::profile::{no, tidy, Result};
use crate::{
    Design, Extensions, Facts, Id, Link, Point, Profile, Requirement, Segment, SegmentKind,
    SizeKind, SizedBy, Surface, Tolerance, Want, WantedBy,
};

/// A turned part, by its sizes in mm.
#[derive(Debug, Clone, PartialEq)]
pub enum Template {
    /// Cylinders behind each other, from the front. The chamfer is on every outer edge.
    Shaft {
        steps: Vec<Step>,
        chamfer: Option<Chamfer>,
    },
    /// A ring that keeps two parts apart.
    Spacer {
        outside_mm: f64,
        bore_mm: f64,
        length_mm: f64,
        chamfer: Option<Chamfer>,
    },
    /// A parallel pin (ISO 2338).
    Pin {
        outside: Seat,
        length_mm: f64,
        chamfer: Option<Chamfer>,
    },
    /// A bush, with a collar at the back if there is one (ISO 4379). The length is that of the
    /// whole part.
    Sleeve {
        outside: Seat,
        bore: Seat,
        length_mm: f64,
        collar: Option<Collar>,
        chamfer: Option<Chamfer>,
    },
    /// A plain washer (ISO 7089), or with a chamfer on the front outer edge (ISO 7090).
    Washer {
        bore_mm: f64,
        outside_mm: f64,
        thickness_mm: f64,
        chamfer: Option<Chamfer>,
    },
}

/// A broken edge: width along the cylinder, angle against the axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chamfer {
    pub width_mm: f64,
    pub angle_deg: f64,
}

impl Chamfer {
    /// `width` × 45°
    #[must_use]
    pub const fn of(width_mm: f64) -> Self {
        Self {
            width_mm,
            angle_deg: 45.0,
        }
    }
}

/// A nominal diameter and what it is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Seat {
    pub diameter_mm: f64,
    pub used: Use,
}

/// What is wanted of a cylinder.
#[derive(Debug, Clone, PartialEq)]
pub enum Use {
    Plain,
    /// Tolerance class of ISO 286: `h6` outside, `H7` in a bore.
    Fit(String),
    /// Metric thread (ISO 261) of class 6g or 6H (ISO 965-1). In a bore the cylinder is drawn
    /// at the minor diameter `D1` of ISO 724.
    Thread {
        pitch_mm: f64,
    },
}

impl Seat {
    #[must_use]
    pub const fn plain(diameter_mm: f64) -> Self {
        Self {
            diameter_mm,
            used: Use::Plain,
        }
    }

    #[must_use]
    pub fn fit(diameter_mm: f64, class: impl Into<String>) -> Self {
        Self {
            diameter_mm,
            used: Use::Fit(class.into()),
        }
    }

    #[must_use]
    pub const fn thread(diameter_mm: f64, pitch_mm: f64) -> Self {
        Self {
            diameter_mm,
            used: Use::Thread { pitch_mm },
        }
    }
}

/// One cylinder of a shaft.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub seat: Seat,
    pub length_mm: f64,
    /// At each shoulder that rises from this step.
    pub corner: Corner,
    /// From the front.
    pub grooves: Vec<Groove>,
}

impl Step {
    #[must_use]
    pub const fn new(seat: Seat, length_mm: f64) -> Self {
        Self {
            seat,
            length_mm,
            corner: Corner::Sharp,
            grooves: Vec::new(),
        }
    }
}

/// A rectangular groove, for a retaining ring (DIN 471) or a seal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Groove {
    /// From the front end of the step to the front wall.
    pub from_front_mm: f64,
    pub width_mm: f64,
    /// At the bottom.
    pub diameter_mm: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collar {
    pub diameter_mm: f64,
    pub length_mm: f64,
}

/// What is in the corner between a cylinder and its shoulder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Corner {
    Sharp,
    Fillet {
        radius_mm: f64,
    },
    /// Undercut DIN 509 E: into the cylinder, whose seat can be ground.
    UndercutE,
    /// Undercut DIN 509 F: into the cylinder and the shoulder, which can both be ground.
    UndercutF,
    /// A square relief up to the shoulder, as behind a thread (DIN 76-1).
    Relief {
        width_mm: f64,
        diameter_mm: f64,
    },
}

/// Slope of an undercut towards the seat, and of form F towards the shoulder, degrees.
const RUN_OUT: (f64, f64) = (15.0, 8.0);

/// An undercut of DIN 509.
struct Undercut {
    /// `t1`, into the cylinder.
    depth: f64,
    /// `f`, from the shoulder.
    width: f64,
    radius: f64,
    /// `t2` of form F, into the shoulder.
    face_depth: f64,
}

/// By the diameter of the seat, as the HEIDENHAIN MANUALplus 620 manual (software 54843x-03,
/// page 619: I, K, R, P) gives DIN 509. **Unverified** against the text of the standard, which
/// was not at hand.
fn undercut(diameter: f64) -> Undercut {
    let (depth, width, radius, face_depth) = match diameter {
        d if d <= 1.6 => (0.1, 0.5, 0.1, 0.1),
        d if d <= 3.0 => (0.1, 1.0, 0.2, 0.1),
        d if d <= 10.0 => (0.2, 2.0, 0.2, 0.1),
        d if d <= 18.0 => (0.2, 2.0, 0.6, 0.1),
        d if d <= 80.0 => (0.3, 2.5, 0.6, 0.2),
        _ => (0.4, 4.0, 1.0, 0.3),
    };
    Undercut {
        depth,
        width,
        radius,
        face_depth,
    }
}

/// A piece with the name of its surface and what is wanted of it.
struct Piece {
    name: String,
    kind: SegmentKind,
    /// With the number of the seat: both halves of one with a groove share a requirement.
    want: Option<(usize, Want)>,
}

fn piece(name: impl Into<String>, kind: SegmentKind) -> Piece {
    Piece {
        name: name.into(),
        kind,
        want: None,
    }
}

fn face(name: impl Into<String>, z_mm: f64) -> Piece {
    piece(name, SegmentKind::Face { z_mm })
}

fn cylinder(name: impl Into<String>, diameter_mm: f64) -> Piece {
    piece(name, SegmentKind::Cylinder { diameter_mm })
}

fn broken(name: impl Into<String>, chamfer: Option<Chamfer>) -> Option<Piece> {
    let Chamfer {
        width_mm,
        angle_deg,
    } = chamfer?;
    let kind = SegmentKind::Chamfer {
        width_mm,
        angle_deg,
    };
    Some(piece(name, kind))
}

impl Template {
    /// A new part of this shape: one design, its surfaces with names, and the fits and threads
    /// as requirements. `new_id` gives 16 random bytes each time; this crate has no chance of
    /// its own.
    ///
    /// # Errors
    /// Why there is no such part.
    pub fn part(&self, name: &str, mut new_id: impl FnMut() -> [u8; 16]) -> Result<Facts> {
        let mut facts = Facts::new(Id::random(new_id()), name);
        let design = Id::random(new_id());
        let mut profile = Profile::default();
        let mut last: Option<(usize, Id<Requirement>)> = None;
        for p in self.pieces()? {
            if p.kind == SegmentKind::Axis {
                profile.segments.push(Segment::bare(p.kind));
                continue;
            }
            let surface: Id<Surface> = Id::random(new_id());
            facts.surfaces.insert(
                surface,
                Surface {
                    name: Some(p.name),
                    ..Surface::default()
                },
            );
            profile
                .segments
                .push(Segment::new(p.kind, surface, SizedBy::Template));
            let Some((seat, want)) = p.want else {
                continue;
            };
            let requirement = match last {
                Some((of, id)) if of == seat => id,
                _ => Id::random(new_id()),
            };
            last = Some((seat, requirement));
            facts
                .requirements
                .entry(requirement)
                .or_insert_with(|| Requirement::new(want, WantedBy::Template, Some(design)));
            facts.link(Link::Constrains {
                requirement,
                surface,
            });
        }
        profile.outline()?;
        facts.designs.insert(design, Design::Profile(profile));
        Ok(facts)
    }

    fn pieces(&self) -> Result<Vec<Piece>> {
        match self {
            Self::Shaft { steps, chamfer } => turned(steps, None, [*chamfer; 3]),
            Self::Spacer {
                outside_mm,
                bore_mm,
                length_mm,
                chamfer,
            } => turned(
                &[Step::new(Seat::plain(*outside_mm), *length_mm)],
                Some(&Seat::plain(*bore_mm)),
                [*chamfer; 3],
            ),
            Self::Pin {
                outside,
                length_mm,
                chamfer,
            } => turned(
                &[Step::new(outside.clone(), *length_mm)],
                None,
                [*chamfer; 3],
            ),
            Self::Sleeve {
                outside,
                bore,
                length_mm,
                collar,
                chamfer,
            } => {
                let behind = collar.map_or(0.0, |c| c.length_mm);
                let mut steps = vec![Step::new(outside.clone(), length_mm - behind)];
                if let Some(c) = collar {
                    if c.diameter_mm <= outside.diameter_mm {
                        return no("the collar is no wider than the sleeve");
                    }
                    steps.push(Step::new(Seat::plain(c.diameter_mm), c.length_mm));
                }
                turned(&steps, Some(bore), [*chamfer; 3])
            }
            Self::Washer {
                bore_mm,
                outside_mm,
                thickness_mm,
                chamfer,
            } => turned(
                &[Step::new(Seat::plain(*outside_mm), *thickness_mm)],
                Some(&Seat::plain(*bore_mm)),
                [*chamfer, None, None],
            ),
        }
    }
}

/// Steps from the front with a bore through them or none. The chamfers are on the front outer
/// edge, the other outer edges, and the bore.
fn turned(
    steps: &[Step],
    bore: Option<&Seat>,
    [front, others, inside]: [Option<Chamfer>; 3],
) -> Result<Vec<Piece>> {
    if steps.is_empty() {
        return no("a shaft has at least one step");
    }
    if let Some(bore) = bore {
        if steps.iter().any(|s| s.seat.diameter_mm <= bore.diameter_mm) {
            return no("the bore is as wide as the part: nothing is left between them");
        }
    }
    let mut out = vec![face("front face", 0.0)];
    out.extend(broken("front chamfer", front));
    let mut z = 0.0;
    for (i, step) in steps.iter().enumerate() {
        let n = i + 1;
        let called = if steps.len() == 1 {
            "outside".to_owned()
        } else {
            format!("step {n}")
        };
        if !(step.length_mm > 0.0 && step.length_mm.is_finite()) {
            return no(format!("{called} needs a length"));
        }
        let before = i.checked_sub(1).map(|i| &steps[i]);
        let after = steps.get(n);
        let d = step.seat.diameter_mm;
        if after.is_some_and(|a| a.seat.diameter_mm == d) {
            return no(format!("{called} and the next have one diameter"));
        }
        let rises = |beside: Option<&Step>| beside.is_some_and(|b| b.seat.diameter_mm > d);
        if before.is_some() && !rises(before) {
            out.extend(broken(format!("{called} front chamfer"), others));
        }
        let ends = [z, z - step.length_mm];
        if rises(before) {
            let mut corner = corner(step, &called, ends[0], -1.0)?;
            corner.reverse();
            out.extend(corner);
        }
        seat(&mut out, step, (n, &called), z)?;
        if rises(after) {
            out.extend(corner(step, &called, ends[1], 1.0)?);
        }
        z = ends[1];
        if after.is_some() {
            if !rises(after) {
                out.extend(broken(format!("{called} back chamfer"), others));
            }
            out.push(face(format!("shoulder {n}"), z));
        }
    }
    out.extend(broken("back chamfer", others));
    out.push(face("back face", z));
    match bore {
        None => out.push(piece("", SegmentKind::Axis)),
        Some(bore) => {
            let (drawn, want) = wanted(bore, true)?;
            out.extend(broken("bore back chamfer", inside));
            out.push(Piece {
                want: want.map(|w| (0, w)),
                ..cylinder("bore", drawn)
            });
            out.extend(broken("bore front chamfer", inside));
        }
    }
    Ok(out)
}

/// The cylinder of a step that starts at `z`, with its grooves.
fn seat(out: &mut Vec<Piece>, step: &Step, (number, called): (usize, &str), z: f64) -> Result<()> {
    let (d, want) = wanted(&step.seat, false)?;
    let part = |n: usize| Piece {
        name: if step.grooves.is_empty() {
            called.to_owned()
        } else {
            format!("{called} part {}", n + 1)
        },
        want: want.clone().map(|w| (number, w)),
        ..cylinder("", d)
    };
    out.push(part(0));
    let mut free = 0.0;
    for (i, g) in step.grooves.iter().enumerate() {
        let name = format!("{called} groove {}", i + 1);
        let end = g.from_front_mm + g.width_mm;
        if !(g.from_front_mm > free && g.width_mm > 0.0 && end < step.length_mm) {
            return no(format!("the {name} does not fit on its step"));
        }
        if g.diameter_mm >= d {
            return no(format!("the {name} is no deeper than its step"));
        }
        free = end;
        out.push(face(format!("{name} front wall"), z - g.from_front_mm));
        out.push(cylinder(format!("{name} bottom"), g.diameter_mm));
        out.push(face(format!("{name} back wall"), z - end));
        out.push(part(i + 1));
    }
    Ok(())
}

/// What is between a step and its shoulder at `z`, in the order from the step to the shoulder.
/// The step is in front of the shoulder (`way` 1) or behind it (-1).
fn corner(step: &Step, called: &str, z: f64, way: f64) -> Result<Vec<Piece>> {
    let d = step.seat.diameter_mm;
    let cone = |name: String, one: (f64, f64), other: (f64, f64)| {
        let (front, back) = if one.0 > other.0 {
            (one, other)
        } else {
            (other, one)
        };
        let [front, back] = [front, back].map(|(z, d)| Point::new(z, d));
        piece(name, SegmentKind::Cone { front, back })
    };
    Ok(match step.corner {
        Corner::Sharp => Vec::new(),
        Corner::Fillet { radius_mm } => vec![piece(
            format!("{called} fillet"),
            SegmentKind::Round { radius_mm },
        )],
        Corner::Relief {
            width_mm,
            diameter_mm,
        } => {
            if !(diameter_mm < d && width_mm > 0.0 && width_mm < step.length_mm) {
                return no(format!("the relief does not fit on {called}"));
            }
            vec![
                face(format!("{called} relief wall"), z + way * width_mm),
                cylinder(format!("{called} relief"), diameter_mm),
            ]
        }
        Corner::UndercutE | Corner::UndercutF => {
            let Undercut {
                depth,
                width,
                radius,
                face_depth,
            } = undercut(d);
            if width >= step.length_mm {
                return no(format!("the undercut does not fit on {called}"));
            }
            let (seat, shoulder) = (RUN_OUT.0.to_radians(), RUN_OUT.1.to_radians());
            let bottom = d - 2.0 * depth;
            let from = z + way * width;
            let mut out = vec![
                cone(
                    format!("{called} undercut run-out"),
                    (from, d),
                    (from - way * depth / seat.tan(), bottom),
                ),
                cylinder(format!("{called} undercut"), bottom),
                piece(
                    format!("{called} undercut radius"),
                    SegmentKind::Round { radius_mm: radius },
                ),
            ];
            if step.corner == Corner::UndercutF {
                out.push(cone(
                    format!("{called} undercut in the shoulder"),
                    (z - way * face_depth, bottom),
                    (z, bottom + 2.0 * face_depth / shoulder.tan()),
                ));
            }
            out
        }
    })
}

/// The diameter as drawn, and what is wanted of it.
fn wanted(seat: &Seat, bore: bool) -> Result<(f64, Option<Want>)> {
    let d = seat.diameter_mm;
    match &seat.used {
        Use::Plain => Ok((d, None)),
        Use::Fit(class) => {
            let digits = class.trim_start_matches(|c: char| c.is_ascii_alphabetic());
            let letters = &class[..class.len() - digits.len()];
            let grade =
                matches!(digits, "0" | "01") || (1..=18).any(|g: u8| g.to_string() == digits);
            let case = |c: char| {
                if bore {
                    c.is_ascii_uppercase()
                } else {
                    c.is_ascii_lowercase()
                }
            };
            if !(grade && (1..=2).contains(&letters.len())) {
                return no(format!("{class} is no tolerance class of ISO 286"));
            }
            if !letters.chars().all(case) {
                return no(if bore {
                    format!("{class} is for a shaft; a bore has capital letters (ISO 286-1)")
                } else {
                    format!("{class} is for a bore; a shaft has small letters (ISO 286-1)")
                });
            }
            let want = Want::Size {
                characteristic: SizeKind::Diameter,
                tolerance: Tolerance::Class {
                    class: class.clone(),
                    extensions: Extensions::new(),
                },
                nominal_mm: None,
                nominal_deg: None,
            };
            Ok((d, Some(want)))
        }
        Use::Thread { pitch_mm } => {
            // ISO 68-1: five eighths of the triangle's height on each side
            let minor = d - 1.25 * 3.0_f64.sqrt() / 2.0 * pitch_mm;
            if !(*pitch_mm > 0.0 && minor > 0.0) {
                return no(format!("there is no thread M{d}x{pitch_mm}"));
            }
            let class = if bore { "6H" } else { "6g" };
            let want = Want::Thread {
                standard: "ISO 965-1".to_owned(),
                designation: format!("M{d}x{pitch_mm}-{class}"),
                length_mm: None,
            };
            Ok((if bore { tidy(minor) } else { d }, Some(want)))
        }
    }
}
