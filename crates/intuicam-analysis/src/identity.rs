//! Which surface of the record each surface of a new drawing or scan is (issue #754).
//!
//! A surface gets its ID once. When the part is saved again, by another program too, or its
//! drawing changes, [`add_drawing`] finds each surface again by what fits, in this order:
//!
//! 1. the lasting name a drawing program gives the face. SolidCraft writes them on request
//!    (`persistent_face_names`); a face it had to split is `F2:side:l2#[...]`, the name of the
//!    face before and what bounds the part (seen in the files of its versions 0.72 and 0.81);
//! 2. the UUID of the face (ISO 10303-242 edition 4; MBx-IF Recommended Practices for Persistent
//!    IDs 1.7, 4.3.2);
//! 3. the shape: kind, place, size and neighbours.
//!
//! A mark (name or UUID) counts only if one surface has it, and only as long as the shapes do not
//! speak against it: some programs just number the faces, and a new groove moves the numbers.
//!
//! **Never silently wrong.** Where two surfaces fit equally well, or what is left does not fit
//! well, the surfaces on both sides are marked [`Certainty::Check`], and `View::to_check` lists
//! them until a person has answered ([`settle`]). There is no standard for the comparison of
//! shapes; its rules are ours.

use std::collections::BTreeSet;

use intui_model::{
    Bulge, Certainty, Design, Drawing, Evidence, Extensions, Facts, Id, Inspection, Link, Part,
    Place, Problem, Shape, Side, Sighting, Surface, Towards,
};

use crate::surfaces::{Found, FoundSurface};

/// Up to here (mm) two sizes in drawings are the same: a tenth of a micrometre, more than the
/// rounding of any STEP writer and less than a third of the finest tolerance of ISO 286-1 (IT01
/// up to 3 mm, 0.3 µm).
pub const DRAWN_ALIKE: f64 = 1e-4;

/// What [`add_drawing`] and [`add_scan`] found out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recognised {
    /// The surface of the record for each of [`Found::surfaces`]; `None` only in a scan, for what
    /// belongs to no surface of the part.
    pub ids: Vec<Option<Id<Surface>>>,
}

impl Recognised {
    /// The surfaces that have these faces: where a tolerance of the file belongs whose callout
    /// names them (`ToleranceCallout::face_indices`).
    #[must_use]
    pub fn of_faces(&self, found: &Found, face_indices: &[usize]) -> BTreeSet<Id<Surface>> {
        let has = |s: &FoundSurface| s.faces.iter().any(|f| face_indices.contains(f));
        let all = found.surfaces.iter().zip(&self.ids);
        all.filter(|(s, _)| has(s))
            .filter_map(|(_, i)| *i)
            .collect()
    }
}

/// Puts a drawing into the record as the design that counts from now on, and finds its surfaces.
/// Those of the design before keep their IDs. One that was split or merged is gone, and what came
/// of it replaces it, so that its requirements still hold. `file_sha256` is the fingerprint of the
/// drawing's file; the IDs of new surfaces are made from it and from `id`.
///
/// If the design `id` is there already, nothing is changed: the surfaces are only looked up, as
/// when a saved part is opened.
///
/// # Errors
/// While a surface of the design before is still to be checked by a person, and if the record does
/// not hold together.
pub fn add_drawing(
    facts: &mut Facts,
    id: Id<Design>,
    mut drawing: Drawing,
    found: &Found,
    file_sha256: &[u8; 32],
) -> Result<Recognised, Problem> {
    let place = Place::Design(id);
    match facts.designs.get(&id) {
        Some(Design::Drawing(there)) => {
            let old = seen_at(facts, place, Some(there.part_frame.clone()));
            return look_up(&old, found, DRAWN_ALIKE);
        }
        Some(_) => return Err(Problem(format!("the design {id} is no drawing"))),
        None => {}
    }
    let (before, old) = known(facts)?;
    let answer = compare(&old, found, DRAWN_ALIKE);

    drawing.part_frame = found.frame.clone();
    facts.designs.insert(id, Design::Drawing(drawing));
    if let Some(before) = before {
        facts.link(Link::ReplacesDesign {
            new: id,
            old: before,
        });
    }
    let mut ids = Vec::new();
    for (n, surface) in found.surfaces.iter().enumerate() {
        let from = answer.olds_of(n);
        let open = answer.open_new.contains(&n);
        let same = match from.as_slice() {
            [o] if answer.news_of(*o).len() == 1 && !open => Some(&old[*o]),
            _ => None,
        };
        let shape = match same {
            // the same size, but for the last digits another program writes: nothing changed
            Some(o) if answer.untouched.contains(&n) => o.shape.clone(),
            _ => surface.shape.clone(),
        };
        let sighting = Sighting {
            state: if open {
                Certainty::Check
            } else {
                Certainty::Certain
            },
            evidence: evidence(surface),
            shape,
            extensions: Extensions::new(),
        };
        let surface = same.map_or_else(
            || Id::of_import(file_sha256, &format!("{id}/{n}")),
            |o| o.id,
        );
        let entry = facts.surfaces.entry(surface).or_default();
        entry.seen.insert(place, sighting);
        if same.is_none() && !open {
            for o in from {
                facts.link(Link::ReplacesSurface {
                    new: surface,
                    old: old[o].id,
                });
            }
        }
        ids.push(Some(surface));
    }
    for (o, surface) in old.iter().enumerate() {
        let state = if answer.open_old.contains(&o) {
            Certainty::Check
        } else {
            Certainty::Gone
        };
        if let Some(s) = facts.surfaces.get_mut(&surface.id) {
            s.seen.entry(place).or_insert_with(|| blank(state));
        }
    }
    Ok(Recognised { ids })
}

/// Finds the surfaces of the part in a scan of a piece; `id` is an inspection of the record, and
/// its `part_frame` is the frame of `found`. `tolerance_mm` is how far a size may be from the one
/// known and still count as the same. What the scan did not see is left alone, and what it shows
/// beside the surfaces of the part gets no ID. Only a part that nobody knew before gets its
/// surfaces from the scan.
///
/// # Errors
/// As [`add_drawing`], and if there is no such inspection.
pub fn add_scan(
    facts: &mut Facts,
    id: Id<Inspection>,
    found: &Found,
    file_sha256: &[u8; 32],
    tolerance_mm: f64,
) -> Result<Recognised, Problem> {
    let place = Place::Inspection(id);
    if !facts.inspections.contains_key(&id) {
        return Err(Problem(format!("there is no inspection {id}")));
    }
    if facts.surfaces.values().any(|s| s.seen.contains_key(&place)) {
        let old = seen_at(facts, place, Some(found.frame.clone()));
        return look_up(&old, found, tolerance_mm);
    }
    let (_, old) = known(facts)?;
    let first = old.is_empty();
    let answer = compare(&old, found, tolerance_mm);
    let mut ids = Vec::new();
    for (n, surface) in found.surfaces.iter().enumerate() {
        let from = answer.olds_of(n);
        let id = match from.as_slice() {
            [o] if answer.news_of(*o).len() == 1 => Some(old[*o].id),
            [] if first => Some(Id::of_import(file_sha256, &format!("{id}/{n}"))),
            _ => None,
        };
        if let Some(id) = id {
            let sighting = Sighting {
                state: Certainty::Certain,
                shape: surface.shape.clone(),
                evidence: evidence(surface),
                extensions: Extensions::new(),
            };
            let entry = facts.surfaces.entry(id).or_default();
            entry.seen.insert(place, sighting);
        }
        ids.push(id);
    }
    for o in &answer.open_old {
        if let Some(s) = facts.surfaces.get_mut(&old[*o].id) {
            s.seen.insert(place, blank(Certainty::Check));
        }
    }
    Ok(Recognised { ids })
}

/// What a person says of a surface that is to be checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Says {
    /// The surface found in the new drawing is this one of before.
    Is(Id<Surface>),
    /// It is a part of this one.
    PartOf(Id<Surface>),
    /// It was not there before.
    New,
    /// The surface of before is no longer there.
    Gone,
}

/// A person answers for one surface that is to be checked in the design `at`.
///
/// # Errors
/// If the answer does not fit the surface; nothing is changed then.
pub fn settle(
    facts: &mut Facts,
    at: Id<Design>,
    surface: Id<Surface>,
    says: Says,
) -> Result<(), Problem> {
    let place = Place::Design(at);
    // whether it was found in this drawing, or is one of before that was not found again
    let to_check = |facts: &Facts, id: Id<Surface>| -> Option<bool> {
        let seen = facts.surfaces.get(&id)?.seen.get(&place)?;
        (seen.state == Certainty::Check).then_some(!seen.evidence.is_empty())
    };
    let Some(found) = to_check(facts, surface) else {
        return Err(Problem(format!(
            "the surface {surface} is not to be checked"
        )));
    };
    let wrong = |why: &str| Err(Problem(format!("the surface {surface} {why}")));
    let old = match says {
        Says::Is(old) | Says::PartOf(old) => Some(old),
        Says::New | Says::Gone => None,
    };
    if let Some(old) = old {
        let gone = |s: &Surface| {
            s.seen
                .get(&place)
                .is_some_and(|s| s.state == Certainty::Gone)
        };
        let part_of_one_gone =
            matches!(says, Says::PartOf(_)) && facts.surfaces.get(&old).is_some_and(gone);
        if to_check(facts, old) != Some(false) && !part_of_one_gone {
            return Err(Problem(format!("the surface {old} is not looked for")));
        }
    }
    if found == (says == Says::Gone) {
        return wrong(if found {
            "is there: say which one it is"
        } else {
            "was not found again: say of one that was found that it is this one, or that it is gone"
        });
    }
    let person = Evidence::Person {
        extensions: Extensions::new(),
    };
    if says == Says::Gone {
        if let Some(s) = facts.surfaces.get_mut(&surface) {
            let mut gone = blank(Certainty::Gone);
            gone.evidence.push(person);
            s.seen.insert(place, gone);
        }
        return Ok(());
    }
    let Some(s) = facts.surfaces.get_mut(&surface) else {
        return Ok(());
    };
    if let Some(sighting) = s.seen.get_mut(&place) {
        sighting.state = Certainty::Certain;
        sighting.evidence.push(person);
    }
    match says {
        Says::Is(old) => {
            // the ID it had for the time being goes, with everything that was tied to it since
            let sighting = s.seen.remove(&place);
            facts.surfaces.remove(&surface);
            if let (Some(sighting), Some(o)) = (sighting, facts.surfaces.get_mut(&old)) {
                o.seen.insert(place, sighting);
            }
            let moved = |s: Id<Surface>| if s == surface { old } else { s };
            facts.links = std::mem::take(&mut facts.links)
                .into_iter()
                .map(|(link, extensions)| {
                    let link = match link {
                        Link::Constrains {
                            requirement,
                            surface,
                        } => Link::Constrains {
                            requirement,
                            surface: moved(surface),
                        },
                        Link::MeasuresSurface {
                            measurement,
                            surface,
                        } => Link::MeasuresSurface {
                            measurement,
                            surface: moved(surface),
                        },
                        Link::Steers { choice, surface } => Link::Steers {
                            choice,
                            surface: moved(surface),
                        },
                        other => other,
                    };
                    (link, extensions)
                })
                .collect();
        }
        Says::PartOf(old) => {
            if let Some(o) = facts.surfaces.get_mut(&old) {
                o.seen.insert(place, blank(Certainty::Gone));
            }
            facts.link(Link::ReplacesSurface { new: surface, old });
        }
        Says::New | Says::Gone => {}
    }
    Ok(())
}

fn blank(state: Certainty) -> Sighting {
    Sighting {
        state,
        shape: None,
        evidence: Vec::new(),
        extensions: Extensions::new(),
    }
}

/// The marks of the file are always kept: by them the surface is found in the next one.
fn evidence(s: &FoundSurface) -> Vec<Evidence> {
    let extensions = Extensions::new;
    let names = s.names.iter().map(|n| Evidence::FaceName {
        value: n.clone(),
        extensions: extensions(),
    });
    let uuids = s.uuids.iter().map(|u| Evidence::Uuid {
        value: u.clone(),
        extensions: extensions(),
    });
    let mut all: Vec<_> = names.chain(uuids).collect();
    if s.shape.is_some() || all.is_empty() {
        all.push(Evidence::Shape {
            extensions: extensions(),
        });
    }
    all
}

/// A surface the record knows.
#[derive(Debug, Clone)]
struct Known {
    id: Id<Surface>,
    shape: Option<Shape>,
    names: Vec<String>,
    uuids: Vec<String>,
}

/// The surfaces known before, and where their frame lies in the file they were seen in.
struct Before {
    frame: Option<intui_model::Frame>,
    surfaces: Vec<Known>,
}

impl std::ops::Deref for Before {
    type Target = [Known];
    fn deref(&self) -> &[Known] {
        &self.surfaces
    }
}

fn marks(s: &Sighting) -> (Vec<String>, Vec<String>) {
    let (mut names, mut uuids) = (Vec::new(), Vec::new());
    for e in &s.evidence {
        match e {
            Evidence::FaceName { value, .. } => names.push(value.clone()),
            Evidence::Uuid { value, .. } => uuids.push(value.clone()),
            _ => {}
        }
    }
    (names, uuids)
}

fn seen_at(facts: &Facts, place: Place, frame: Option<intui_model::Frame>) -> Before {
    let surfaces = facts.surfaces.iter().filter_map(|(id, s)| {
        let seen = s.seen.get(&place)?;
        // also one that is to be checked, as long as it was found there
        if seen.state == Certainty::Gone || (seen.shape.is_none() && seen.evidence.is_empty()) {
            return None;
        }
        let (names, uuids) = marks(seen);
        Some(Known {
            id: *id,
            shape: seen.shape.clone(),
            names,
            uuids,
        })
    });
    Before {
        frame,
        surfaces: surfaces.collect(),
    }
}

/// The surfaces the part has now, with the design they are from.
fn known(facts: &Facts) -> Result<(Option<Id<Design>>, Before), Problem> {
    let line = facts.design_line()?;
    let Some(&last) = line.last() else {
        // as they were last seen
        let part = Part::new(facts.clone());
        let view = part.view().map_err(|e| Problem(e.to_string()))?;
        let surfaces = view.surfaces().map(|(id, shape, _)| Known {
            id,
            shape: Some(shape.clone()),
            names: Vec::new(),
            uuids: Vec::new(),
        });
        let surfaces = surfaces.collect();
        return Ok((
            None,
            Before {
                frame: None,
                surfaces,
            },
        ));
    };
    let here = Place::Design(last);
    let open = |s: &Surface| {
        s.seen
            .get(&here)
            .is_some_and(|s| s.state == Certainty::Check)
    };
    let open = facts.surfaces.values().filter(|s| open(s)).count();
    if open > 0 {
        return Err(Problem(format!(
            "{open} surfaces of the last drawing are still to be checked: say first which they are"
        )));
    }
    if let Some(Design::Drawing(d)) = facts.designs.get(&last) {
        return Ok((Some(last), seen_at(facts, here, Some(d.part_frame.clone()))));
    }
    // an outline names its surfaces itself; marks are from the last drawing before it
    let surfaces = facts.shapes_in(last)?.into_iter().map(|(id, shape)| {
        let seen = facts.surfaces.get(&id).and_then(|s| {
            let of = |d: &Id<Design>| s.seen.get(&Place::Design(*d));
            line.iter().rev().find_map(of)
        });
        let (names, uuids) = seen.map(marks).unwrap_or_default();
        Known {
            id,
            shape: Some(shape),
            names,
            uuids,
        }
    });
    Ok((
        Some(last),
        Before {
            frame: None,
            surfaces: surfaces.collect(),
        },
    ))
}

/// The same file once more: every surface is where it was.
fn look_up(old: &Before, found: &Found, tolerance: f64) -> Result<Recognised, Problem> {
    let maps = [Map::SAME];
    let answer = under(&maps[0], old, &found.surfaces, tolerance);
    let ids: Vec<_> = (0..found.surfaces.len())
        .map(|n| match answer.olds_of(n).as_slice() {
            [o] if answer.news_of(*o).len() == 1 => Some(old[*o].id),
            _ => None,
        })
        .collect();
    let known: BTreeSet<_> = ids.iter().flatten().collect();
    if known.len() == old.len() {
        Ok(Recognised { ids })
    } else {
        Err(Problem(format!(
            "this is not the file the record was made from: {} of its {} surfaces are not in it",
            old.len() - known.len(),
            old.len()
        )))
    }
}

// --- the comparison -------------------------------------------------------------------------

/// Where the part of before lies in the frame of the new one: turned, then moved along the axis.
#[derive(Debug, Clone, PartialEq)]
struct Map {
    /// Rows of a rotation that keeps the axis, or turns the part end for end.
    turn: [[f64; 3]; 3],
    dz: f64,
}

impl Map {
    const SAME: Self = Self {
        turn: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        dz: 0.0,
    };
    const END_FOR_END: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]];

    /// The one that leaves the part where it is in the coordinates both files share.
    fn between(old: &intui_model::Frame, new: &intui_model::Frame) -> Option<Self> {
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let origin = old.place([0.0; 3]);
        let into = |p: [f64; 3]| {
            let y = sub(new.place([0.0, 1.0, 0.0]), new.place([0.0; 3]));
            [dot(p, new.x_axis), dot(p, y), dot(p, new.z_axis)]
        };
        let axis = |k: usize| {
            let mut e = [0.0; 3];
            e[k] = 1.0;
            into(sub(old.place(e), origin))
        };
        let (x, y, z) = (axis(0), axis(1), axis(2));
        let at = into(sub(origin, new.origin_mm));
        let one_axis = z[0].hypot(z[1]) < 1e-6 && at[0].hypot(at[1]) < 1e-3;
        one_axis.then(|| Self {
            turn: std::array::from_fn(|i| [x[i], y[i], z[i]]),
            dz: at[2],
        })
    }

    fn flips(&self) -> bool {
        self.turn[2][2] < 0.0
    }
    fn z(&self, z: f64) -> f64 {
        if self.flips() {
            self.dz - z
        } else {
            self.dz + z
        }
    }
    fn rotate(&self, v: [f64; 3]) -> [f64; 3] {
        self.turn.map(|row| dot(row, v))
    }
    fn shape(&self, s: &Geo) -> Geo {
        let p = |(z, d): (f64, f64)| (self.z(z), d);
        let two = |a, b| {
            if self.flips() {
                (p(b), p(a))
            } else {
                (p(a), p(b))
            }
        };
        let at = |v| {
            let mut v = self.rotate(v);
            v[2] += self.dz;
            v
        };
        match *s {
            Geo::Face { z, front, d } => Geo::Face {
                z: self.z(z),
                front: front != self.flips(),
                d,
            },
            Geo::Turned {
                line,
                outer,
                front,
                back,
            } => {
                let (front, back) = two(front, back);
                Geo::Turned {
                    line,
                    outer,
                    front,
                    back,
                }
            }
            Geo::Flat { normal, point, z } => {
                let (a, b) = (self.z(z.0), self.z(z.1));
                Geo::Flat {
                    normal: self.rotate(normal),
                    point: at(point),
                    z: (a.max(b), a.min(b)),
                }
            }
            Geo::Hole { along, point, d } => Geo::Hole {
                along: self.rotate(along),
                point: at(point),
                d,
            },
        }
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Line {
    Cylinder,
    Cone,
    Round { radius: f64, out: bool },
    Contour,
}

/// The numbers of a [`Shape`]; places are (z, diameter).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Geo {
    Face {
        z: f64,
        front: bool,
        d: (f64, f64),
    },
    Turned {
        line: Line,
        outer: bool,
        front: (f64, f64),
        back: (f64, f64),
    },
    Flat {
        normal: [f64; 3],
        point: [f64; 3],
        z: (f64, f64),
    },
    Hole {
        along: [f64; 3],
        point: [f64; 3],
        d: f64,
    },
}

impl Geo {
    /// `None` for a kind nobody here knows.
    fn of(shape: &Shape) -> Option<Self> {
        let at = |p: &intui_model::Point| (p.z_mm, p.diameter_mm);
        let outer = |s: &Side| *s == Side::Outer;
        Some(match shape {
            Shape::Face {
                z_mm,
                towards,
                inner_diameter_mm,
                outer_diameter_mm,
                ..
            } => Self::Face {
                z: *z_mm,
                front: *towards == Towards::Front,
                d: (
                    inner_diameter_mm.unwrap_or(0.0),
                    outer_diameter_mm.unwrap_or(f64::MAX),
                ),
            },
            Shape::Cylinder {
                side,
                diameter_mm,
                z_front_mm,
                z_back_mm,
                ..
            } => Self::Turned {
                line: Line::Cylinder,
                outer: outer(side),
                front: (*z_front_mm, *diameter_mm),
                back: (*z_back_mm, *diameter_mm),
            },
            Shape::Cone {
                side, front, back, ..
            } => Self::Turned {
                line: Line::Cone,
                outer: outer(side),
                front: at(front),
                back: at(back),
            },
            Shape::Round {
                side,
                radius_mm,
                bulge,
                front,
                back,
                ..
            } => Self::Turned {
                line: Line::Round {
                    radius: *radius_mm,
                    out: *bulge == Bulge::Out,
                },
                outer: outer(side),
                front: at(front),
                back: at(back),
            },
            Shape::Contour {
                side, front, back, ..
            } => Self::Turned {
                line: Line::Contour,
                outer: outer(side),
                front: at(front),
                back: at(back),
            },
            Shape::Other(u) => {
                let number = |k: &str| u.rest.get(k)?.as_f64();
                let vector = |k: &str| -> Option<[f64; 3]> {
                    let v = u.rest.get(k)?.as_array()?;
                    let v: Vec<f64> = v.iter().filter_map(serde_json::Value::as_f64).collect();
                    v.try_into().ok()
                };
                match u.kind.as_str() {
                    "milling:flat" => Self::Flat {
                        normal: vector("normal")?,
                        point: vector("point_mm")?,
                        z: (number("z_front_mm")?, number("z_back_mm")?),
                    },
                    "milling:hole" => Self::Hole {
                        along: vector("direction")?,
                        point: vector("point_mm")?,
                        d: number("diameter_mm")?,
                    },
                    _ => return None,
                }
            }
        })
    }

    /// The same kind of surface on the same side; then one may have become the other.
    fn same_kind(&self, o: &Self) -> bool {
        match (self, o) {
            (Self::Face { front: a, .. }, Self::Face { front: b, .. }) => a == b,
            (
                Self::Turned {
                    line: a, outer: s, ..
                },
                Self::Turned {
                    line: b, outer: t, ..
                },
            ) => {
                s == t
                    && match (a, b) {
                        (Line::Round { out: a, .. }, Line::Round { out: b, .. }) => a == b,
                        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
                    }
            }
            (Self::Flat { .. }, Self::Flat { .. }) | (Self::Hole { .. }, Self::Hole { .. }) => true,
            _ => false,
        }
    }

    fn identical(&self, o: &Self, tol: f64) -> bool {
        let near = |a: f64, b: f64| a == b || (a - b).abs() <= tol;
        let place = |a: (f64, f64), b: (f64, f64)| near(a.0, b.0) && near(a.1, b.1);
        let point = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| near(a[k], b[k]));
        self.same_kind(o)
            && match (self, o) {
                (Self::Face { z, d, .. }, Self::Face { z: y, d: e, .. }) => {
                    near(*z, *y) && place(*d, *e)
                }
                (
                    Self::Turned {
                        line, front, back, ..
                    },
                    Self::Turned {
                        line: other,
                        front: f,
                        back: b,
                        ..
                    },
                ) => {
                    let radius = match (line, other) {
                        (Line::Round { radius: a, .. }, Line::Round { radius: b, .. }) => {
                            near(*a, *b)
                        }
                        _ => true,
                    };
                    radius && place(*front, *f) && place(*back, *b)
                }
                (
                    Self::Flat {
                        normal,
                        point: p,
                        z,
                    },
                    Self::Flat {
                        normal: m,
                        point: q,
                        z: y,
                    },
                ) => dot(*normal, *m) > 1.0 - 1e-9 && point(*p, *q) && place(*z, *y),
                (
                    Self::Hole { along, point: p, d },
                    Self::Hole {
                        along: m,
                        point: q,
                        d: e,
                    },
                ) => dot(*along, *m).abs() > 1.0 - 1e-9 && point(*p, *q) && near(*d, *e),
                _ => false,
            }
    }

    /// How much of both lies on one cylinder, plane or cone (mm), if they do: parts of a surface
    /// that was cut or made longer.
    fn shared(&self, o: &Self, tol: f64) -> Option<f64> {
        if !self.same_kind(o) {
            return None;
        }
        let over = |a: (f64, f64), b: (f64, f64)| a.0.min(b.0) - a.1.max(b.1);
        let length = match (self, o) {
            (Self::Face { z, d, .. }, Self::Face { z: y, d: e, .. }) => {
                let on = (z - y).abs() <= tol;
                on.then(|| 0.5 * over((d.1, d.0), (e.1, e.0)))?
            }
            (
                Self::Turned {
                    line, front, back, ..
                },
                Self::Turned {
                    line: other,
                    front: f,
                    back: b,
                    ..
                },
            ) => {
                let same_end = |a: &(f64, f64), b: &(f64, f64)| {
                    (a.0 - b.0).abs() <= tol && (a.1 - b.1).abs() <= tol
                };
                let on = match (line, other) {
                    (Line::Cylinder, _) => (front.1 - f.1).abs() <= tol,
                    (Line::Cone, _) => {
                        // the longer one says where the line runs
                        let (p, q, r, s) = if front.0 - back.0 >= f.0 - b.0 {
                            (front, back, f, b)
                        } else {
                            (f, b, front, back)
                        };
                        let slope = (q.1 - p.1) / (q.0 - p.0);
                        [r, s]
                            .iter()
                            .all(|t| (p.1 + (t.0 - p.0) * slope - t.1).abs() <= tol)
                    }
                    (Line::Round { radius: a, .. }, Line::Round { radius: c, .. }) => {
                        (a - c).abs() <= tol && (same_end(front, f) || same_end(back, b))
                    }
                    _ => same_end(front, f) || same_end(back, b),
                };
                on.then(|| over((front.0, back.0), (f.0, b.0)))?
            }
            (
                Self::Flat { normal, point, z },
                Self::Flat {
                    normal: m,
                    point: q,
                    z: y,
                },
            ) => {
                let on = dot(*normal, *m) > 1.0 - 1e-9
                    && (dot(*normal, *point) - dot(*normal, *q)).abs() <= tol;
                // one square to the axis has no length along it
                on.then(|| over(*z, *y) + 2.0 * tol)?
            }
            (Self::Hole { .. }, Self::Hole { .. }) => return None,
            _ => return None,
        };
        (length > tol).then_some(length)
    }

    /// Whether both take up some of the same room, whatever their size.
    fn same_place(&self, o: &Self) -> bool {
        let over = |a: (f64, f64), b: (f64, f64)| a.0.min(b.0) > a.1.max(b.1);
        match (self, o) {
            (Self::Face { d, .. }, Self::Face { d: e, .. }) => over((d.1, d.0), (e.1, e.0)),
            (
                Self::Turned { front, back, .. },
                Self::Turned {
                    front: f, back: b, ..
                },
            ) => over((front.0, back.0), (f.0, b.0)),
            (
                Self::Flat { normal, z, .. },
                Self::Flat {
                    normal: m, z: y, ..
                },
            ) => dot(*normal, *m) > 0.999 && (over(*z, *y) || z == y),
            (
                Self::Hole { along, point, d },
                Self::Hole {
                    along: m, point: q, ..
                },
            ) => {
                let off: f64 = (0..3).map(|k| (point[k] - q[k]).powi(2)).sum();
                dot(*along, *m).abs() > 0.999 && off.sqrt() < *d
            }
            _ => false,
        }
    }

    /// Its two ends on the outline: front and back, or for a face inner and outer.
    fn ends(&self) -> Option<[(f64, f64); 2]> {
        match *self {
            Self::Face { z, d, .. } => Some([(z, d.0), (z, d.1)]),
            Self::Turned { front, back, .. } => Some([front, back]),
            _ => None,
        }
    }
}

/// What became of what.
#[derive(Debug, Clone, Default, PartialEq)]
struct Answer {
    /// Pairs (before, now) that are certain. Two or more for one surface: it was split or merged.
    pairs: BTreeSet<(usize, usize)>,
    /// Now identical to what it was, in the same place of the same frame.
    untouched: BTreeSet<usize>,
    open_old: BTreeSet<usize>,
    open_new: BTreeSet<usize>,
    /// Surfaces of before that are still on their cylinder, plane or cone.
    kept: usize,
    /// Marks that lead to an identical shape, and those the shapes speak against.
    marks_right: usize,
    marks_wrong: usize,
}

impl Answer {
    fn olds_of(&self, n: usize) -> Vec<usize> {
        let of = self.pairs.iter().filter(|p| p.1 == n);
        of.map(|p| p.0).collect()
    }
    fn news_of(&self, o: usize) -> Vec<usize> {
        let of = self.pairs.iter().filter(|p| p.0 == o);
        of.map(|p| p.1).collect()
    }
    fn open(&mut self, o: usize) {
        for n in self.news_of(o) {
            self.pairs.remove(&(o, n));
            self.open_new.insert(n);
        }
        self.open_old.insert(o);
    }
}

fn compare(old: &Before, found: &Found, tol: f64) -> Answer {
    let answer = compare_as_marked(old, found, tol);
    if answer.marks_wrong <= answer.marks_right {
        return answer;
    }
    // mostly wrong: they are numbers and no lasting marks, so the shapes alone have to do
    let mut old = Before {
        frame: old.frame.clone(),
        surfaces: old.to_vec(),
    };
    for s in &mut old.surfaces {
        s.names.clear();
        s.uuids.clear();
    }
    compare_as_marked(&old, found, tol)
}

fn compare_as_marked(old: &Before, found: &Found, tol: f64) -> Answer {
    let new = &found.surfaces;
    // where the files say it is
    let home = match &old.frame {
        Some(frame) => Map::between(frame, &found.frame),
        None => Some(Map::SAME),
    };
    let at_home = home.as_ref().map(|m| under(m, old, new, tol));
    if let Some(a) = at_home.as_ref().filter(|a| a.kept == old.len()) {
        return a.clone();
    }
    // somewhere else: another program may have moved it, and a longer part moves what is behind
    let mut best: Vec<Answer> = Vec::new();
    let mut map = Map::SAME;
    for m in others(old, new, tol) {
        let a = under(&m, old, new, tol);
        match best.first().map_or(0, |b| b.kept).cmp(&a.kept) {
            std::cmp::Ordering::Less => {
                best = vec![a];
                map = m;
            }
            std::cmp::Ordering::Equal if a.kept > 0 => best.push(a),
            _ => {}
        }
    }
    let Some(mut answer) = best.first().cloned() else {
        return at_home.unwrap_or_else(|| under(&Map::SAME, old, new, tol));
    };
    let mut rivals: Vec<Answer> = best.drain(..).skip(1).collect();
    if let Some(a) = at_home {
        if a.kept >= answer.kept {
            return a;
        }
        rivals.push(a);
    }
    // a part that is the same from both ends may be taken either way, but as a whole
    if answer.kept == old.len() && new.len() == old.len() {
        return answer;
    }
    // what moved elsewhere leaves the rest where it was: what nothing else claims and is still the
    // same in the same place of the drawing
    for a in rivals.iter().filter(|a| !a.untouched.is_empty()) {
        for &(o, n) in a.pairs.iter().filter(|p| a.untouched.contains(&p.1)) {
            if answer.news_of(o).is_empty() && answer.olds_of(n).is_empty() {
                answer.open_old.remove(&o);
                answer.open_new.remove(&n);
                answer.pairs.insert((o, n));
                answer.untouched.insert(n);
            }
        }
    }
    for rival in rivals {
        for o in 0..old.len() {
            let (here, there) = (answer.news_of(o), rival.news_of(o));
            if here.is_empty() || there.is_empty() || here == there {
                continue;
            }
            if rival.kept == answer.kept || there.iter().any(|n| rival.untouched.contains(n)) {
                answer.open(o);
                answer.open_new.extend(there);
            }
        }
    }
    let open: Vec<_> = answer.open_new.iter().copied().collect();
    for n in open {
        for o in answer.olds_of(n) {
            answer.open(o);
        }
    }
    let of = |s: Option<&Shape>| s.and_then(Geo::of);
    let was: Vec<_> = old
        .iter()
        .map(|k| of(k.shape.as_ref()).map(|g| map.shape(&g)))
        .collect();
    let now: Vec<_> = new.iter().map(|f| of(f.shape.as_ref())).collect();
    spread(&mut answer, &was, &now, tol);
    answer
}

/// Other places the part of before may have in the new frame: those that lay the most of its
/// faces on faces of the new one.
fn others(old: &Before, new: &[FoundSurface], tol: f64) -> Vec<Map> {
    const MOST: usize = 6;
    let faces = |shapes: Vec<&Shape>| -> Vec<(f64, bool, (f64, f64))> {
        let of = shapes.into_iter().filter_map(Geo::of);
        of.filter_map(|g| match g {
            Geo::Face { z, front, d } => Some((z, front, d)),
            _ => None,
        })
        .collect()
    };
    let was = faces(old.iter().filter_map(|k| k.shape.as_ref()).collect());
    let now = faces(new.iter().filter_map(|k| k.shape.as_ref()).collect());
    let mut votes: Vec<(usize, Map)> = Vec::new();
    for turn in [Map::SAME.turn, Map::END_FOR_END] {
        for (z, front, d) in &was {
            for (y, towards, e) in &now {
                let mut m = Map { turn, dz: 0.0 };
                m.dz = y - m.z(*z);
                let fits = (front != towards) == m.flips()
                    && ((d.0 - e.0).abs() <= tol || (d.1 - e.1).abs() <= tol);
                if !fits {
                    continue;
                }
                let same = |v: &&mut (usize, Map)| {
                    v.1.flips() == m.flips() && (v.1.dz - m.dz).abs() <= tol
                };
                match votes.iter_mut().find(same) {
                    Some(v) => v.0 += 1,
                    None => votes.push((1, m)),
                }
            }
        }
    }
    votes.sort_by_key(|v| std::cmp::Reverse(v.0));
    votes.truncate(MOST);
    votes.into_iter().map(|v| v.1).collect()
}

/// The marks that lead from one surface of before to one of now; for a face SolidCraft split or
/// joined again, by its name without the parts in `#[...]`.
fn by_mark(
    old: &Before,
    new: &[FoundSurface],
    of_old: fn(&Known) -> &Vec<String>,
    of_new: fn(&FoundSurface) -> &Vec<String>,
) -> BTreeSet<(usize, usize)> {
    fn whole(s: &str) -> &str {
        s.split("#[").next().unwrap_or(s)
    }
    let having = |mark: &str, cut: fn(&str) -> &str| {
        let has = |v: &Vec<String>| v.iter().any(|m| cut(m) == mark);
        let o: Vec<usize> = (0..old.len()).filter(|i| has(of_old(&old[*i]))).collect();
        let n: Vec<usize> = (0..new.len()).filter(|i| has(of_new(&new[*i]))).collect();
        (o, n)
    };
    let mut pairs = BTreeSet::new();
    for mark in old.iter().flat_map(of_old) {
        if let ([o], [n]) = (
            having(mark, |m| m).0.as_slice(),
            having(mark, |m| m).1.as_slice(),
        ) {
            pairs.insert((*o, *n));
        }
    }
    for mark in old.iter().flat_map(of_old) {
        let (o, n) = having(whole(mark), whole);
        let cut = |v: &Vec<String>| v.iter().any(|m| m.contains("#["));
        let parts =
            o.iter().any(|i| cut(of_old(&old[*i]))) || n.iter().any(|i| cut(of_new(&new[*i])));
        if parts && (o.len() == 1 || n.len() == 1) {
            pairs.extend(o.iter().flat_map(|o| n.iter().map(move |n| (*o, *n))));
        }
    }
    pairs
}

fn under(map: &Map, old: &Before, new: &[FoundSurface], tol: f64) -> Answer {
    let was: Vec<Option<Geo>> = old
        .iter()
        .map(|k| k.shape.as_ref().and_then(Geo::of).map(|g| map.shape(&g)))
        .collect();
    let now: Vec<Option<Geo>> = new
        .iter()
        .map(|f| f.shape.as_ref().and_then(Geo::of))
        .collect();
    let both = |o: usize, n: usize| Some((was[o]?, now[n]?));
    let identical = |o, n| both(o, n).is_some_and(|(a, b)| a.identical(&b, tol));
    let shared = |o, n| both(o, n).and_then(|(a, b)| a.shared(&b, tol));
    let mut answer = Answer::default();

    // 1, 2: marks, as long as nothing speaks against them
    let mut marked = BTreeSet::new();
    let names = by_mark(old, new, |k| &k.names, |f| &f.names);
    let uuids = by_mark(old, new, |k| &k.uuids, |f| &f.uuids);
    for pairs in [names, uuids] {
        answer.marks_right += pairs.iter().filter(|(o, n)| identical(*o, *n)).count();
        let (mut asked_old, mut asked_new) = (BTreeSet::new(), BTreeSet::new());
        for &(o, n) in &pairs {
            let other_kind = both(o, n).is_some_and(|(a, b)| !a.same_kind(&b));
            let elsewhere = (0..new.len())
                .filter(|m| *m != n && identical(o, *m) && !identical(o, n))
                .filter(|m| !pairs.contains(&(o, *m)));
            let elsewhere: Vec<_> = elsewhere.collect();
            if other_kind || !elsewhere.is_empty() {
                asked_old.insert(o);
                asked_new.insert(n);
                asked_new.extend(elsewhere);
            }
        }
        if asked_old.is_empty() {
            marked.extend(pairs);
            continue;
        }
        answer.marks_wrong += asked_old.len();
        answer.open_old.extend(asked_old);
        answer.open_new.extend(asked_new);
    }
    // a name and a UUID that lead to different surfaces
    let all: Vec<_> = marked.iter().copied().collect();
    for (o, n) in &all {
        let of_o: Vec<_> = all.iter().filter(|p| p.0 == *o).collect();
        let of_n: Vec<_> = all.iter().filter(|p| p.1 == *n).collect();
        if of_o.len() > 1 && of_n.len() > 1 {
            answer.open_old.extend(of_n.iter().map(|p| p.0));
            answer.open_new.extend(of_o.iter().map(|p| p.1));
        }
    }
    marked.retain(|(o, n)| !answer.open_old.contains(o) && !answer.open_new.contains(n));
    let has_mark = |o: Option<usize>, n: Option<usize>| {
        let hit = |p: &(usize, usize)| o == Some(p.0) || n == Some(p.1);
        marked.iter().any(hit)
    };

    // 3: shapes that did not change
    let free_old: Vec<usize> = (0..old.len())
        .filter(|o| !answer.open_old.contains(o))
        .collect();
    let free_new: Vec<usize> = (0..new.len())
        .filter(|n| !answer.open_new.contains(n))
        .collect();
    let mut settled = (BTreeSet::new(), BTreeSet::new());
    for &o in &free_old {
        let to: Vec<_> = free_new.iter().filter(|n| identical(o, **n)).collect();
        let [&n] = to.as_slice() else { continue };
        let back = free_old.iter().filter(|p| identical(**p, n)).count();
        let other_mark = has_mark(Some(o), Some(n)) && !marked.contains(&(o, n));
        if back == 1 && !other_mark {
            answer.pairs.insert((o, n));
            settled.0.insert(o);
            settled.1.insert(n);
            if *map == Map::SAME {
                answer.untouched.insert(n);
            }
        }
    }
    marked.retain(|(o, n)| !settled.0.contains(o) && !settled.1.contains(n));

    // shapes that were cut, or reach further than before
    let mut links: Vec<(usize, usize, f64)> =
        marked.iter().map(|(o, n)| (*o, *n, f64::MAX)).collect();
    for &o in free_old.iter().filter(|o| !settled.0.contains(o)) {
        for &n in free_new.iter().filter(|n| !settled.1.contains(n)) {
            let (a, b) = (
                marked.iter().any(|p| p.0 == o),
                marked.iter().any(|p| p.1 == n),
            );
            if let (Some(length), false) = (shared(o, n), a && b) {
                links.push((o, n, length));
            }
        }
    }
    answer.kept = settled.0.len();
    let carried: BTreeSet<_> = links
        .iter()
        .filter(|l| l.2 < f64::MAX)
        .map(|l| l.0)
        .collect();
    answer.kept += carried.len();
    while let Some(first) = links.first() {
        let (mut os, mut ns) = (BTreeSet::from([first.0]), BTreeSet::from([first.1]));
        loop {
            let size = os.len() + ns.len();
            for l in &links {
                if os.contains(&l.0) || ns.contains(&l.1) {
                    os.insert(l.0);
                    ns.insert(l.1);
                }
            }
            if os.len() + ns.len() == size {
                break;
            }
        }
        let (group, rest): (Vec<_>, Vec<_>) = links.into_iter().partition(|l| os.contains(&l.0));
        links = rest;
        if os.len() == 1 || ns.len() == 1 {
            answer.pairs.extend(group.iter().map(|l| (l.0, l.1)));
            continue;
        }
        // each goes with the one it shares by far the most with, if that holds both ways
        let clear = |of: &dyn Fn(&(usize, usize, f64)) -> bool| {
            let mut l: Vec<_> = group.iter().filter(|l| of(l)).collect();
            l.sort_by(|a, b| b.2.total_cmp(&a.2));
            match l.as_slice() {
                [one] => Some((one.0, one.1)),
                [one, two, ..] if two.2 <= 0.5 * one.2 => Some((one.0, one.1)),
                _ => None,
            }
        };
        let best: BTreeSet<_> = os.iter().filter_map(|o| clear(&|l| l.0 == *o)).collect();
        let back: BTreeSet<_> = ns.iter().filter_map(|n| clear(&|l| l.1 == *n)).collect();
        if best == back && best.len() == os.len() && best.len() == ns.len() {
            answer.pairs.extend(best);
        } else {
            answer.open_old.extend(os);
            answer.open_new.extend(ns);
        }
    }

    by_neighbours(&mut answer, &was, &now, tol);

    // what is left over on both sides and could be the same after all is for a person to say
    let rest_old: Vec<usize> = (0..old.len())
        .filter(|o| !answer.open_old.contains(o) && answer.news_of(*o).is_empty())
        .collect();
    let rest_new: Vec<usize> = (0..new.len())
        .filter(|n| !answer.open_new.contains(n) && answer.olds_of(*n).is_empty())
        .collect();
    let formless = |v: &[usize], g: &[Option<Geo>]| -> Vec<usize> {
        v.iter().copied().filter(|i| g[*i].is_none()).collect()
    };
    let (a, b) = (formless(&rest_old, &was), formless(&rest_new, &now));
    if let ([o], [n]) = (a.as_slice(), b.as_slice()) {
        answer.pairs.insert((*o, *n));
    }
    for &o in &rest_old {
        for &n in &rest_new {
            let may = match (was[o], now[n]) {
                (Some(p), Some(q)) => p.same_kind(&q),
                (None, None) => a.len() > 1 || b.len() > 1,
                _ => false,
            };
            if may {
                answer.open_old.insert(o);
                answer.open_new.insert(n);
            }
        }
    }
    spread(&mut answer, &was, &now, tol);
    answer
}

/// As long as one surface is open, no other is certain that could be it: none is called new that
/// an open one of before may have become, none gone that an open new one may be, and no part of a
/// split is left out.
fn spread(answer: &mut Answer, was: &[Option<Geo>], now: &[Option<Geo>], tol: f64) {
    let may = |o: usize, n: usize, paired: bool| match (was[o], now[n]) {
        (Some(a), Some(b)) if paired => a.shared(&b, tol).is_some(),
        (Some(a), Some(b)) => a.same_kind(&b),
        (None, None) => !paired,
        _ => false,
    };
    loop {
        let before = (answer.open_old.len(), answer.open_new.len());
        for n in 0..now.len() {
            let paired = !answer.olds_of(n).is_empty();
            if !answer.open_new.contains(&n) && answer.open_old.iter().any(|o| may(*o, n, paired)) {
                for o in answer.olds_of(n) {
                    answer.open(o);
                }
                answer.open_new.insert(n);
            }
        }
        for o in 0..was.len() {
            let paired = !answer.news_of(o).is_empty();
            if !answer.open_old.contains(&o) && answer.open_new.iter().any(|n| may(o, *n, paired)) {
                answer.open(o);
            }
        }
        if before == (answer.open_old.len(), answer.open_new.len()) {
            return;
        }
    }
}

/// A surface whose size changed is known by what it lies between: the same kind, in the same
/// place, and no other fits its neighbours as well.
fn by_neighbours(answer: &mut Answer, was: &[Option<Geo>], now: &[Option<Geo>], tol: f64) {
    // the surface that begins where each end of this one is
    let beside = |all: &[Option<Geo>], i: usize, end: usize| -> Option<usize> {
        let at = all[i]?.ends()?[end];
        if at.1 <= tol {
            return None; // on the axis
        }
        let mut next = (0..all.len()).filter(|j| *j != i).filter(|j| {
            let ends = all[*j].and_then(|g| g.ends());
            ends.is_some_and(|e| {
                let meets = |p: &(f64, f64)| {
                    (p.0 - at.0).abs() <= 2.0 * tol && (p.1 - at.1).abs() <= 2.0 * tol
                };
                e.iter().any(meets)
            })
        });
        next.next().filter(|_| next.next().is_none())
    };
    loop {
        let old: Vec<usize> = (0..was.len())
            .filter(|o| !answer.open_old.contains(o) && answer.news_of(*o).is_empty())
            .collect();
        let new: Vec<usize> = (0..now.len())
            .filter(|n| !answer.open_new.contains(n) && answer.olds_of(*n).is_empty())
            .collect();
        let fit = |o: usize, n: usize| -> usize {
            let (Some(a), Some(b)) = (was[o], now[n]) else {
                return 0;
            };
            if !a.same_kind(&b) || !a.same_place(&b) {
                return 0;
            }
            let same = |end: &usize| {
                let (p, q) = (beside(was, o, *end), beside(now, n, *end));
                matches!((p, q), (Some(p), Some(q)) if answer.pairs.contains(&(p, q)))
            };
            // not turned: nothing lies beside it on the outline, its place has to do
            if a.ends().is_none() {
                1
            } else {
                [0, 1].iter().filter(|e| same(e)).count()
            }
        };
        let mut found = Vec::new();
        for &o in &old {
            for &n in &new {
                let f = fit(o, n);
                // known from one end only: another one there may be a part of the same
                let rival = |p: usize, m: usize| {
                    let there = was[p]
                        .zip(now[m])
                        .is_some_and(|(a, b)| a.same_kind(&b) && a.same_place(&b));
                    fit(p, m) >= f || (f == 1 && there)
                };
                let better = new.iter().any(|m| *m != n && rival(o, *m))
                    || old.iter().any(|p| *p != o && rival(*p, n));
                if f > 0 && !better {
                    found.push((o, n));
                }
            }
        }
        if found.is_empty() {
            return;
        }
        answer.pairs.extend(found);
    }
}
