//! Between the saved form and the types programs work with.
//!
//! Every conversion takes its value apart field by field, so that the compiler points here when
//! a schema gains one.

pub(crate) mod job;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{facts as m, profile as p, saved as s, shape as g};
use crate::{Extensions, Facts, Id, Job, KeptJob, Link, Operation, Problem, Side, Things};

type Result<T> = std::result::Result<T, Problem>;

fn not(text: &str, what: &str) -> Problem {
    Problem(format!("{text} is no {what}"))
}

fn id<T>(text: &str) -> Result<Id<T>> {
    Id::parse(text).ok_or_else(|| not(text, "UUID"))
}

fn maybe<A, B>(a: Option<A>, f: impl FnOnce(A) -> Result<B>) -> Result<Option<B>> {
    a.map(f).transpose()
}

fn list<A, B>(a: Vec<A>, f: impl FnMut(A) -> Result<B>) -> Result<Vec<B>> {
    a.into_iter().map(f).collect()
}

fn ids<T>(a: &[String]) -> Result<Vec<Id<T>>> {
    a.iter().map(|t| id(t)).collect()
}

fn things<A, T>(a: BTreeMap<String, A>, mut f: impl FnMut(A) -> Result<T>) -> Result<Things<T>> {
    a.into_iter().map(|(k, v)| Ok((id(&k)?, f(v)?))).collect()
}

fn keyed<T, A, B>(a: &BTreeMap<Id<T>, A>, f: impl Fn(&A) -> B) -> BTreeMap<String, B> {
    a.iter().map(|(k, v)| (k.to_string(), f(v))).collect()
}

fn texts<T>(a: &[Id<T>]) -> Vec<String> {
    a.iter().map(Id::to_string).collect()
}

fn text<T>(a: Option<Id<T>>) -> Option<String> {
    a.map(|i| i.to_string())
}

macro_rules! word {
    ($ty:ty, $text:expr) => {
        <$ty>::from_word(&$text).ok_or_else(|| not(&$text, stringify!($ty)))
    };
}
pub(crate) use word;

fn side(text: String) -> Result<Side> {
    word!(Side, text)
}

fn time(text: String) -> Result<m::Time> {
    m::Time::parse(&text).ok_or_else(|| not(&text, "time"))
}

fn unknown(mut rest: Map<String, Value>) -> m::Unknown {
    let kind = match rest.remove("kind") {
        Some(Value::String(kind)) => kind,
        _ => String::new(),
    };
    m::Unknown { kind, rest }
}

fn known(u: &m::Unknown) -> Map<String, Value> {
    let mut all = u.rest.clone();
    all.insert("kind".into(), Value::from(u.kind.as_str()));
    all
}

// --- shapes ------------------------------------------------------------------------------

fn point(a: s::Point) -> g::Point {
    let s::Point {
        z_mm,
        diameter_mm,
        extensions,
    } = a;
    g::Point {
        z_mm,
        diameter_mm,
        extensions,
    }
}

fn point_out(a: &g::Point) -> s::Point {
    let g::Point {
        z_mm,
        diameter_mm,
        extensions,
    } = a.clone();
    s::Point {
        z_mm,
        diameter_mm,
        extensions,
    }
}

fn frame(a: s::PartFrame) -> g::Frame {
    let s::PartFrame {
        origin_mm,
        z_axis,
        x_axis,
        extensions,
    } = a;
    g::Frame {
        origin_mm,
        z_axis,
        x_axis,
        extensions,
    }
}

fn frame_out(a: &g::Frame) -> s::PartFrame {
    let g::Frame {
        origin_mm,
        z_axis,
        x_axis,
        extensions,
    } = a.clone();
    s::PartFrame {
        origin_mm,
        z_axis,
        x_axis,
        extensions,
    }
}

fn shape(a: s::Shape) -> Result<g::Shape> {
    Ok(match a {
        s::Shape::Face(s::ShapeFace {
            z_mm,
            towards,
            inner_diameter_mm,
            outer_diameter_mm,
            extensions,
        }) => g::Shape::Face {
            z_mm,
            towards: word!(g::Towards, towards)?,
            inner_diameter_mm,
            outer_diameter_mm,
            extensions,
        },
        s::Shape::Cylinder(s::ShapeCylinder {
            side: on,
            diameter_mm,
            z_front_mm,
            z_back_mm,
            extensions,
        }) => g::Shape::Cylinder {
            side: side(on)?,
            diameter_mm,
            z_front_mm,
            z_back_mm,
            extensions,
        },
        s::Shape::Cone(s::ShapeCone {
            side: on,
            front,
            back,
            extensions,
        }) => g::Shape::Cone {
            side: side(on)?,
            front: point(front),
            back: point(back),
            extensions,
        },
        s::Shape::Round(s::ShapeRound {
            side: on,
            radius_mm,
            bulge,
            front,
            back,
            extensions,
        }) => g::Shape::Round {
            side: side(on)?,
            radius_mm,
            bulge: word!(g::Bulge, bulge)?,
            front: point(front),
            back: point(back),
            extensions,
        },
        s::Shape::Contour(s::ShapeContour {
            side: on,
            front,
            back,
            extensions,
        }) => g::Shape::Contour {
            side: side(on)?,
            front: point(front),
            back: point(back),
            extensions,
        },
        s::Shape::Other(raw) => g::Shape::Other(unknown(raw)),
    })
}

pub(crate) fn shape_out(a: &g::Shape) -> s::Shape {
    match a.clone() {
        g::Shape::Face {
            z_mm,
            towards,
            inner_diameter_mm,
            outer_diameter_mm,
            extensions,
        } => s::Shape::Face(s::ShapeFace {
            z_mm,
            towards: towards.word().into(),
            inner_diameter_mm,
            outer_diameter_mm,
            extensions,
        }),
        g::Shape::Cylinder {
            side,
            diameter_mm,
            z_front_mm,
            z_back_mm,
            extensions,
        } => s::Shape::Cylinder(s::ShapeCylinder {
            side: side.word().into(),
            diameter_mm,
            z_front_mm,
            z_back_mm,
            extensions,
        }),
        g::Shape::Cone {
            side,
            front,
            back,
            extensions,
        } => s::Shape::Cone(s::ShapeCone {
            side: side.word().into(),
            front: point_out(&front),
            back: point_out(&back),
            extensions,
        }),
        g::Shape::Round {
            side,
            radius_mm,
            bulge,
            front,
            back,
            extensions,
        } => s::Shape::Round(s::ShapeRound {
            side: side.word().into(),
            radius_mm,
            bulge: bulge.word().into(),
            front: point_out(&front),
            back: point_out(&back),
            extensions,
        }),
        g::Shape::Contour {
            side,
            front,
            back,
            extensions,
        } => s::Shape::Contour(s::ShapeContour {
            side: side.word().into(),
            front: point_out(&front),
            back: point_out(&back),
            extensions,
        }),
        g::Shape::Other(u) => s::Shape::Other(known(&u)),
    }
}

// --- the outline -------------------------------------------------------------------------

fn segment(a: s::Piece) -> Result<p::Segment> {
    let made = |kind, surface: String, origin: String, extensions| {
        Ok(p::Segment {
            kind,
            surface: Some(id(&surface)?),
            origin: Some(word!(p::SizedBy, origin)?),
            extensions,
        })
    };
    let bare = |kind, extensions| p::Segment {
        kind,
        surface: None,
        origin: None,
        extensions,
    };
    match a {
        s::Piece::Face(s::PieceFace {
            z_mm,
            surface,
            origin,
            extensions,
        }) => made(p::SegmentKind::Face { z_mm }, surface, origin, extensions),
        s::Piece::Cylinder(s::PieceCylinder {
            diameter_mm,
            surface,
            origin,
            extensions,
        }) => made(
            p::SegmentKind::Cylinder { diameter_mm },
            surface,
            origin,
            extensions,
        ),
        s::Piece::Cone(s::PieceCone {
            front,
            back,
            surface,
            origin,
            extensions,
        }) => {
            let kind = p::SegmentKind::Cone {
                front: point(front),
                back: point(back),
            };
            made(kind, surface, origin, extensions)
        }
        s::Piece::Chamfer(s::PieceChamfer {
            width_mm,
            angle_deg,
            surface,
            origin,
            extensions,
        }) => made(
            p::SegmentKind::Chamfer {
                width_mm,
                angle_deg,
            },
            surface,
            origin,
            extensions,
        ),
        s::Piece::Round(s::PieceRound {
            radius_mm,
            surface,
            origin,
            extensions,
        }) => made(
            p::SegmentKind::Round { radius_mm },
            surface,
            origin,
            extensions,
        ),
        s::Piece::Axis(s::PieceAxis { extensions }) => Ok(bare(p::SegmentKind::Axis, extensions)),
        s::Piece::Unseen(s::PieceUnseen {
            front,
            back,
            extensions,
        }) => {
            let kind = p::SegmentKind::Unseen {
                front: point(front),
                back: point(back),
            };
            Ok(bare(kind, extensions))
        }
        s::Piece::Other(raw) => Ok(bare(p::SegmentKind::Other(unknown(raw)), Extensions::new())),
    }
}

fn segment_out(a: &p::Segment) -> s::Piece {
    let p::Segment {
        kind,
        surface,
        origin,
        extensions,
    } = a.clone();
    // without a surface or an origin where there has to be one, the schema refuses it
    let surface = text(surface).unwrap_or_default();
    let origin = origin.map_or(String::new(), |o| o.word().into());
    match kind {
        p::SegmentKind::Face { z_mm } => s::Piece::Face(s::PieceFace {
            z_mm,
            surface,
            origin,
            extensions,
        }),
        p::SegmentKind::Cylinder { diameter_mm } => s::Piece::Cylinder(s::PieceCylinder {
            diameter_mm,
            surface,
            origin,
            extensions,
        }),
        p::SegmentKind::Cone { front, back } => s::Piece::Cone(s::PieceCone {
            front: point_out(&front),
            back: point_out(&back),
            surface,
            origin,
            extensions,
        }),
        p::SegmentKind::Chamfer {
            width_mm,
            angle_deg,
        } => s::Piece::Chamfer(s::PieceChamfer {
            width_mm,
            angle_deg,
            surface,
            origin,
            extensions,
        }),
        p::SegmentKind::Round { radius_mm } => s::Piece::Round(s::PieceRound {
            radius_mm,
            surface,
            origin,
            extensions,
        }),
        p::SegmentKind::Axis => s::Piece::Axis(s::PieceAxis { extensions }),
        p::SegmentKind::Unseen { front, back } => s::Piece::Unseen(s::PieceUnseen {
            front: point_out(&front),
            back: point_out(&back),
            extensions,
        }),
        p::SegmentKind::Other(u) => s::Piece::Other(known(&u)),
    }
}

// --- designs and surfaces ----------------------------------------------------------------

fn design(a: s::Design) -> Result<m::Design> {
    Ok(match a {
        s::Design::File(s::DesignFile {
            file,
            part_frame,
            original_name,
            unit_mm,
            extensions,
        }) => m::Design::Drawing(m::Drawing {
            file,
            part_frame: frame(part_frame),
            original_name,
            unit_mm,
            extensions,
        }),
        s::Design::Profile(s::DesignProfile { pieces, extensions }) => {
            m::Design::Profile(p::Profile {
                segments: list(pieces, segment)?,
                extensions,
            })
        }
        s::Design::Other(raw) => m::Design::Other(unknown(raw)),
    })
}

fn design_out(a: &m::Design) -> s::Design {
    match a.clone() {
        m::Design::Drawing(m::Drawing {
            file,
            part_frame,
            original_name,
            unit_mm,
            extensions,
        }) => s::Design::File(s::DesignFile {
            file,
            part_frame: frame_out(&part_frame),
            original_name,
            unit_mm,
            extensions,
        }),
        m::Design::Profile(p::Profile {
            segments,
            extensions,
        }) => s::Design::Profile(s::DesignProfile {
            pieces: segments.iter().map(segment_out).collect(),
            extensions,
        }),
        m::Design::Other(u) => s::Design::Other(known(&u)),
    }
}

fn sighting(a: s::SurfaceSeen) -> Result<m::Sighting> {
    let s::SurfaceSeen {
        state,
        shape: looks,
        evidence,
        extensions,
    } = a;
    Ok(m::Sighting {
        state: word!(m::Certainty, state)?,
        shape: maybe(looks, shape)?,
        evidence: evidence
            .into_iter()
            .map(|e| match e {
                s::SurfaceSeenEvidence::FaceName(s::SurfaceSeenEvidenceFaceName {
                    value,
                    extensions,
                }) => m::Evidence::FaceName { value, extensions },
                s::SurfaceSeenEvidence::Uuid(s::SurfaceSeenEvidenceUuid { value, extensions }) => {
                    m::Evidence::Uuid { value, extensions }
                }
                s::SurfaceSeenEvidence::Shape(s::SurfaceSeenEvidenceShape { extensions }) => {
                    m::Evidence::Shape { extensions }
                }
                s::SurfaceSeenEvidence::Person(s::SurfaceSeenEvidencePerson { extensions }) => {
                    m::Evidence::Person { extensions }
                }
                s::SurfaceSeenEvidence::Other(raw) => m::Evidence::Other(unknown(raw)),
            })
            .collect(),
        extensions,
    })
}

fn sighting_out(a: &m::Sighting) -> s::SurfaceSeen {
    let m::Sighting {
        state,
        shape,
        evidence,
        extensions,
    } = a.clone();
    s::SurfaceSeen {
        state: state.word().into(),
        shape: shape.as_ref().map(shape_out),
        evidence: evidence
            .into_iter()
            .map(|e| match e {
                m::Evidence::FaceName { value, extensions } => {
                    s::SurfaceSeenEvidence::FaceName(s::SurfaceSeenEvidenceFaceName {
                        value,
                        extensions,
                    })
                }
                m::Evidence::Uuid { value, extensions } => {
                    s::SurfaceSeenEvidence::Uuid(s::SurfaceSeenEvidenceUuid { value, extensions })
                }
                m::Evidence::Shape { extensions } => {
                    s::SurfaceSeenEvidence::Shape(s::SurfaceSeenEvidenceShape { extensions })
                }
                m::Evidence::Person { extensions } => {
                    s::SurfaceSeenEvidence::Person(s::SurfaceSeenEvidencePerson { extensions })
                }
                m::Evidence::Other(u) => s::SurfaceSeenEvidence::Other(known(&u)),
            })
            .collect(),
        extensions,
    }
}

// --- requirements ------------------------------------------------------------------------

/// What every requirement has beside its kind.
struct Common {
    origin: Option<String>,
    since: Option<String>,
    until: Option<String>,
    as_written: Option<String>,
    name: Option<String>,
    extensions: Extensions,
}

impl Common {
    fn with(self, want: m::Want) -> Result<m::Requirement> {
        let Self {
            origin,
            since,
            until,
            as_written,
            name,
            extensions,
        } = self;
        Ok(m::Requirement {
            want,
            origin: maybe(origin, |o| word!(m::WantedBy, o))?,
            since: maybe(since, |i| id(&i))?,
            until: maybe(until, |i| id(&i))?,
            as_written,
            name,
            extensions,
        })
    }

    /// Out of an unknown kind, what reads like the same words of the known ones.
    fn taken_from(rest: &mut Map<String, Value>) -> Self {
        let mut take = |key: &str, fits: &dyn Fn(&str) -> bool| {
            let text = rest
                .get(key)
                .and_then(Value::as_str)
                .filter(|t| fits(t))?
                .to_owned();
            rest.remove(key);
            Some(text)
        };
        let uuid = |t: &str| Id::<m::Design>::parse(t).is_some();
        let some = |t: &str| !t.is_empty();
        Self {
            origin: take("origin", &|t| m::WantedBy::from_word(t).is_some()),
            since: take("since", &uuid),
            until: take("until", &uuid),
            as_written: take("as_written", &some),
            name: take("name", &some),
            extensions: match rest.remove("extensions") {
                Some(Value::Object(map)) if !map.is_empty() => map.into_iter().collect(),
                Some(other) => {
                    rest.insert("extensions".into(), other);
                    Extensions::new()
                }
                None => Extensions::new(),
            },
        }
    }
}

/// Takes the fields that all known requirements share out of a saved one.
macro_rules! common {
    ($a:ident) => {
        Common {
            origin: Some($a.origin),
            since: $a.since,
            until: $a.until,
            as_written: $a.as_written,
            name: $a.name,
            extensions: $a.extensions,
        }
    };
}

fn requirement(a: s::Requirement) -> Result<m::Requirement> {
    match a {
        s::Requirement::Size(a) => {
            let want = m::Want::Size {
                characteristic: word!(m::SizeKind, a.characteristic)?,
                tolerance: match a.tolerance {
                    s::RequirementSizeTolerance::Class(t) => m::Tolerance::Class {
                        class: t.class,
                        extensions: t.extensions,
                    },
                    s::RequirementSizeTolerance::LowerMm(t) => m::Tolerance::Limits {
                        lower_mm: t.lower_mm,
                        upper_mm: t.upper_mm,
                        extensions: t.extensions,
                    },
                    s::RequirementSizeTolerance::LowerDeg(t) => m::Tolerance::Angle {
                        lower_deg: t.lower_deg,
                        upper_deg: t.upper_deg,
                        extensions: t.extensions,
                    },
                },
                nominal_mm: a.nominal_mm,
                nominal_deg: a.nominal_deg,
            };
            common!(a).with(want)
        }
        s::Requirement::Thread(a) => {
            let want = m::Want::Thread {
                standard: a.standard,
                designation: a.designation,
                length_mm: a.length_mm,
            };
            common!(a).with(want)
        }
        s::Requirement::Finish(a) => {
            let parameter = word!(m::Texture, a.parameter)?;
            common!(a).with(m::Want::Finish {
                parameter,
                max_um: a.max_um,
            })
        }
        s::Requirement::Edge(a) => common!(a).with(m::Want::Edge {
            lower_mm: a.lower_mm,
            upper_mm: a.upper_mm,
        }),
        s::Requirement::Geometric(a) => {
            let want = m::Want::Geometric {
                characteristic: word!(m::Geometry, a.characteristic)?,
                zone_mm: a.zone_mm,
                zone_shape: maybe(a.zone_shape, |w| word!(m::ZoneShape, w))?,
                material_condition: maybe(a.material_condition, |w| {
                    word!(m::MaterialCondition, w)
                })?,
            };
            common!(a).with(want)
        }
        s::Requirement::Datum(a) => common!(a).with(m::Want::Datum { label: a.label }),
        s::Requirement::Purpose(a) => {
            let purpose = word!(m::Purpose, a.purpose)?;
            common!(a).with(m::Want::Purpose(purpose))
        }
        s::Requirement::Keep(a) => common!(a).with(m::Want::Keep),
        s::Requirement::GeneralTolerance(a) => common!(a).with(m::Want::GeneralTolerance {
            standard: a.standard,
            class: a.class,
        }),
        s::Requirement::Other(mut raw) => {
            let common = Common::taken_from(&mut raw);
            common.with(m::Want::Other(unknown(raw)))
        }
    }
}

fn requirement_out(a: &m::Requirement) -> s::Requirement {
    let m::Requirement {
        want,
        origin,
        since,
        until,
        as_written,
        name,
        extensions,
    } = a.clone();
    let origin = origin.map(|o| o.word().to_owned());
    let (since, until) = (text(since), text(until));
    if let m::Want::Other(u) = want {
        let mut raw = known(&u);
        let fields = [
            ("origin", origin),
            ("since", since),
            ("until", until),
            ("as_written", as_written),
            ("name", name),
        ];
        for (key, value) in fields {
            if let Some(value) = value {
                raw.insert(key.into(), value.into());
            }
        }
        if !extensions.is_empty() {
            raw.insert(
                "extensions".into(),
                Value::Object(extensions.into_iter().collect()),
            );
        }
        return s::Requirement::Other(raw);
    }
    // a known kind without an origin is refused by the schema
    let origin = origin.unwrap_or_default();
    macro_rules! with_common {
        ($ty:ident { $($own:tt)* }) => {
            s::$ty { $($own)*, origin, since, until, as_written, name, extensions }
        };
    }
    match want {
        m::Want::Size {
            characteristic,
            tolerance,
            nominal_mm,
            nominal_deg,
        } => {
            let tolerance = match tolerance {
                m::Tolerance::Class { class, extensions } => {
                    s::RequirementSizeTolerance::Class(s::RequirementSizeToleranceClass {
                        class,
                        extensions,
                    })
                }
                m::Tolerance::Limits {
                    lower_mm,
                    upper_mm,
                    extensions,
                } => s::RequirementSizeTolerance::LowerMm(s::RequirementSizeToleranceLowerMm {
                    lower_mm,
                    upper_mm,
                    extensions,
                }),
                m::Tolerance::Angle {
                    lower_deg,
                    upper_deg,
                    extensions,
                } => s::RequirementSizeTolerance::LowerDeg(s::RequirementSizeToleranceLowerDeg {
                    lower_deg,
                    upper_deg,
                    extensions,
                }),
            };
            s::Requirement::Size(with_common!(RequirementSize {
                characteristic: characteristic.word().into(),
                tolerance,
                nominal_mm,
                nominal_deg
            }))
        }
        m::Want::Thread {
            standard,
            designation,
            length_mm,
        } => s::Requirement::Thread(with_common!(RequirementThread {
            standard,
            designation,
            length_mm
        })),
        m::Want::Finish { parameter, max_um } => {
            s::Requirement::Finish(with_common!(RequirementFinish {
                parameter: parameter.word().into(),
                max_um
            }))
        }
        m::Want::Edge { lower_mm, upper_mm } => {
            s::Requirement::Edge(with_common!(RequirementEdge { lower_mm, upper_mm }))
        }
        m::Want::Geometric {
            characteristic,
            zone_mm,
            zone_shape,
            material_condition,
        } => s::Requirement::Geometric(with_common!(RequirementGeometric {
            characteristic: characteristic.word().into(),
            zone_mm,
            zone_shape: zone_shape.map(|w| w.word().into()),
            material_condition: material_condition.map(|w| w.word().into())
        })),
        m::Want::Datum { label } => s::Requirement::Datum(with_common!(RequirementDatum { label })),
        m::Want::Purpose(purpose) => s::Requirement::Purpose(with_common!(RequirementPurpose {
            purpose: purpose.word().into()
        })),
        m::Want::Keep => s::Requirement::Keep(s::RequirementKeep {
            origin,
            since,
            until,
            as_written,
            name,
            extensions,
        }),
        m::Want::GeneralTolerance { standard, class } => {
            s::Requirement::GeneralTolerance(with_common!(RequirementGeneralTolerance {
                standard,
                class
            }))
        }
        m::Want::Other(u) => s::Requirement::Other(known(&u)),
    }
}

// --- making ------------------------------------------------------------------------------

fn stock(a: s::Stock) -> Result<m::Stock> {
    Ok(match a {
        s::Stock::Bar(s::StockBar {
            diameter_mm,
            bore_mm,
            length_mm,
            extensions,
        }) => m::Stock::Bar {
            diameter_mm,
            bore_mm,
            length_mm,
            extensions,
        },
        s::Stock::HexagonBar(s::StockHexagonBar {
            across_flats_mm,
            length_mm,
            extensions,
        }) => m::Stock::HexagonBar {
            across_flats_mm,
            length_mm,
            extensions,
        },
        s::Stock::Part(s::StockPart { design, extensions }) => m::Stock::Part {
            design: id(&design)?,
            extensions,
        },
        s::Stock::Other(raw) => m::Stock::Other(unknown(raw)),
    })
}

pub(crate) fn stock_out(a: &m::Stock) -> s::Stock {
    match a.clone() {
        m::Stock::Bar {
            diameter_mm,
            bore_mm,
            length_mm,
            extensions,
        } => s::Stock::Bar(s::StockBar {
            diameter_mm,
            bore_mm,
            length_mm,
            extensions,
        }),
        m::Stock::HexagonBar {
            across_flats_mm,
            length_mm,
            extensions,
        } => s::Stock::HexagonBar(s::StockHexagonBar {
            across_flats_mm,
            length_mm,
            extensions,
        }),
        m::Stock::Part { design, extensions } => s::Stock::Part(s::StockPart {
            design: design.to_string(),
            extensions,
        }),
        m::Stock::Other(u) => s::Stock::Other(known(&u)),
    }
}

fn material(a: s::Material) -> m::Material {
    let s::Material {
        name,
        standard,
        designation,
        extensions,
    } = a;
    m::Material {
        name,
        standard,
        designation,
        extensions,
    }
}

pub(crate) fn material_out(a: &m::Material) -> s::Material {
    let m::Material {
        name,
        standard,
        designation,
        extensions,
    } = a.clone();
    s::Material {
        name,
        standard,
        designation,
        extensions,
    }
}

fn choice(a: s::Choice) -> Result<m::Choice> {
    Ok(match a {
        s::Choice::Operation(s::ChoiceOperation {
            operation,
            side: on,
            clamping,
            tool,
            cutting_speed_m_per_min,
            feed_mm_per_rev,
            depth_of_cut_mm,
            allowance_mm,
            leave_out,
            extensions,
        }) => m::Choice::Operation(m::OperationChoice {
            operation: Operation::from_word(&operation),
            side: maybe(on, side)?,
            clamping,
            tool: maybe(tool, |i| id(&i))?,
            cutting_speed_m_per_min,
            feed_mm_per_rev,
            depth_of_cut_mm,
            allowance_mm,
            leave_out: leave_out.is_some(),
            extensions,
        }),
        s::Choice::Clampings(s::ChoiceClampings { count, extensions }) => {
            m::Choice::Clampings { count, extensions }
        }
        s::Choice::Tailstock(s::ChoiceTailstock {
            r#use,
            reading_mm,
            extensions,
        }) => m::Choice::Tailstock {
            when_needed: r#use == "when_needed",
            reading_mm,
            extensions,
        },
        s::Choice::BarStop(s::ChoiceBarStop { r#use, extensions }) => m::Choice::BarStop {
            pull_to_stop: r#use == "pull_to_stop",
            extensions,
        },
        s::Choice::PartOff(s::ChoicePartOff {
            separately,
            leave_web,
            extensions,
        }) => m::Choice::PartOff {
            separately: separately.is_some(),
            leave_web: leave_web.is_some(),
            extensions,
        },
        s::Choice::Program(s::ChoiceProgram {
            dialect,
            options,
            extensions,
        }) => m::Choice::Program {
            dialect,
            options,
            extensions,
        },
        s::Choice::Other(raw) => m::Choice::Other(unknown(raw)),
    })
}

fn choice_out(a: &m::Choice) -> s::Choice {
    match a.clone() {
        m::Choice::Operation(m::OperationChoice {
            operation,
            side,
            clamping,
            tool,
            cutting_speed_m_per_min,
            feed_mm_per_rev,
            depth_of_cut_mm,
            allowance_mm,
            leave_out,
            extensions,
        }) => s::Choice::Operation(s::ChoiceOperation {
            operation: operation.word().into(),
            side: side.map(|w| w.word().into()),
            clamping,
            tool: text(tool),
            cutting_speed_m_per_min,
            feed_mm_per_rev,
            depth_of_cut_mm,
            allowance_mm,
            leave_out: leave_out.then_some(true),
            extensions,
        }),
        m::Choice::Clampings { count, extensions } => {
            s::Choice::Clampings(s::ChoiceClampings { count, extensions })
        }
        m::Choice::Tailstock {
            when_needed,
            reading_mm,
            extensions,
        } => {
            let r#use = if when_needed { "when_needed" } else { "off" }.into();
            s::Choice::Tailstock(s::ChoiceTailstock {
                r#use,
                reading_mm,
                extensions,
            })
        }
        m::Choice::BarStop {
            pull_to_stop,
            extensions,
        } => {
            let r#use = if pull_to_stop { "pull_to_stop" } else { "off" }.into();
            s::Choice::BarStop(s::ChoiceBarStop { r#use, extensions })
        }
        m::Choice::PartOff {
            separately,
            leave_web,
            extensions,
        } => s::Choice::PartOff(s::ChoicePartOff {
            separately: separately.then_some(true),
            leave_web: leave_web.then_some(true),
            extensions,
        }),
        m::Choice::Program {
            dialect,
            options,
            extensions,
        } => s::Choice::Program(s::ChoiceProgram {
            dialect,
            options,
            extensions,
        }),
        m::Choice::Other(u) => s::Choice::Other(known(&u)),
    }
}

fn making(a: s::Making) -> Result<m::Making> {
    let s::Making {
        stock: from,
        machine,
        tools,
        choices,
        libraries,
        extensions,
    } = a;
    Ok(m::Making {
        stock: maybe(from, stock)?,
        machine,
        tools: things(tools, |t| {
            let s::MakingTools {
                name,
                number,
                designations,
                properties,
                extensions,
            } = t;
            Ok(m::Tool {
                name,
                number,
                designations,
                properties,
                extensions,
            })
        })?,
        choices: things(choices, choice)?,
        libraries,
        extensions,
    })
}

fn making_out(a: &m::Making) -> Option<s::Making> {
    if *a == m::Making::default() {
        return None;
    }
    let m::Making {
        stock,
        machine,
        tools,
        choices,
        libraries,
        extensions,
    } = a;
    Some(s::Making {
        stock: stock.as_ref().map(stock_out),
        machine: machine.clone(),
        tools: keyed(tools, |t| {
            let m::Tool {
                name,
                number,
                designations,
                properties,
                extensions,
            } = t.clone();
            s::MakingTools {
                name,
                number,
                designations,
                properties,
                extensions,
            }
        }),
        choices: keyed(choices, choice_out),
        libraries: libraries.clone(),
        extensions: extensions.clone(),
    })
}

// --- pieces, runs, inspections, measurements -----------------------------------------------

fn run(a: s::Run) -> Result<m::Run> {
    let s::Run {
        piece,
        job,
        program,
        origin,
        outcome,
        started,
        ended,
        machine,
        last_step,
        extensions,
    } = a;
    Ok(m::Run {
        piece: id(&piece)?,
        job: id(&job)?,
        program,
        origin: word!(m::RunOn, origin)?,
        outcome: word!(m::Outcome, outcome)?,
        started: maybe(started, time)?,
        ended: maybe(ended, time)?,
        machine,
        last_step: maybe(last_step, |i| id(&i))?,
        extensions,
    })
}

fn run_out(a: &m::Run) -> s::Run {
    let m::Run {
        piece,
        job,
        program,
        origin,
        outcome,
        started,
        ended,
        machine,
        last_step,
        extensions,
    } = a.clone();
    s::Run {
        piece: piece.to_string(),
        job: job.to_string(),
        program,
        origin: origin.word().into(),
        outcome: outcome.word().into(),
        started: started.map(|t| t.as_str().into()),
        ended: ended.map(|t| t.as_str().into()),
        machine,
        last_step: text(last_step),
        extensions,
    }
}

fn inspection(a: s::Inspection) -> Result<m::Inspection> {
    let s::Inspection {
        piece,
        origin,
        instrument,
        at,
        file,
        part_frame,
        after,
        unseen,
        extensions,
    } = a;
    Ok(m::Inspection {
        piece: id(&piece)?,
        origin: word!(m::MeasuredOn, origin)?,
        instrument,
        at: maybe(at, time)?,
        file,
        part_frame: part_frame.map(frame),
        after: maybe(after, |i| id(&i))?,
        unseen: list(unseen, |u| {
            let s::InspectionUnseen {
                side: on,
                z_front_mm,
                z_back_mm,
                extensions,
            } = u;
            Ok(m::Unseen {
                side: side(on)?,
                z_front_mm,
                z_back_mm,
                extensions,
            })
        })?,
        extensions,
    })
}

fn inspection_out(a: &m::Inspection) -> s::Inspection {
    let m::Inspection {
        piece,
        origin,
        instrument,
        at,
        file,
        part_frame,
        after,
        unseen,
        extensions,
    } = a.clone();
    s::Inspection {
        piece: piece.to_string(),
        origin: origin.word().into(),
        instrument,
        at: at.map(|t| t.as_str().into()),
        file,
        part_frame: part_frame.as_ref().map(frame_out),
        after: text(after),
        unseen: unseen
            .into_iter()
            .map(|u| {
                let m::Unseen {
                    side,
                    z_front_mm,
                    z_back_mm,
                    extensions,
                } = u;
                s::InspectionUnseen {
                    side: side.word().into(),
                    z_front_mm,
                    z_back_mm,
                    extensions,
                }
            })
            .collect(),
        extensions,
    }
}

fn measurement(a: s::Measurement) -> Result<m::Measurement> {
    // the three units differ only in the names of their fields
    macro_rules! value {
        ($a:ident, $unit:ident, $v:ident, $u:ident, $s:ident, $l:ident) => {
            (
                $a.inspection,
                $a.characteristic,
                m::Reading::Value(m::Measured {
                    unit: m::Unit::$unit,
                    value: $a.$v,
                    expanded_uncertainty: $a.$u,
                    coverage_factor: $a.coverage_factor,
                    smallest: $a.$s,
                    largest: $a.$l,
                    excludes: $a.excludes,
                }),
                $a.extensions,
            )
        };
    }
    let (inspection, characteristic, result, extensions) = match a {
        s::Measurement::ValueMm(a) => {
            value!(
                a,
                Mm,
                value_mm,
                expanded_uncertainty_mm,
                smallest_mm,
                largest_mm
            )
        }
        s::Measurement::ValueDeg(a) => {
            value!(
                a,
                Deg,
                value_deg,
                expanded_uncertainty_deg,
                smallest_deg,
                largest_deg
            )
        }
        s::Measurement::ValueUm(a) => {
            value!(
                a,
                Um,
                value_um,
                expanded_uncertainty_um,
                smallest_um,
                largest_um
            )
        }
        s::Measurement::Passed(a) => (
            a.inspection,
            a.characteristic,
            m::Reading::Passed(a.passed),
            a.extensions,
        ),
        s::Measurement::NotMeasured(a) => {
            let why = word!(m::NotMeasured, a.not_measured)?;
            (
                a.inspection,
                a.characteristic,
                m::Reading::Not(why),
                a.extensions,
            )
        }
    };
    Ok(m::Measurement {
        inspection: id(&inspection)?,
        characteristic,
        result,
        extensions,
    })
}

fn measurement_out(a: &m::Measurement) -> s::Measurement {
    let m::Measurement {
        inspection,
        characteristic,
        result,
        extensions,
    } = a.clone();
    let inspection = inspection.to_string();
    let m = match result {
        m::Reading::Passed(passed) => {
            return s::Measurement::Passed(s::MeasurementPassed {
                inspection,
                characteristic,
                passed,
                extensions,
            })
        }
        m::Reading::Not(why) => {
            return s::Measurement::NotMeasured(s::MeasurementNotMeasured {
                inspection,
                characteristic,
                not_measured: why.word().into(),
                extensions,
            })
        }
        m::Reading::Value(m) => m,
    };
    let m::Measured {
        unit,
        value,
        expanded_uncertainty,
        coverage_factor,
        smallest,
        largest,
        excludes,
    } = m;
    match unit {
        m::Unit::Mm => s::Measurement::ValueMm(s::MeasurementValueMm {
            inspection,
            characteristic,
            value_mm: value,
            expanded_uncertainty_mm: expanded_uncertainty,
            coverage_factor,
            smallest_mm: smallest,
            largest_mm: largest,
            excludes,
            extensions,
        }),
        m::Unit::Deg => s::Measurement::ValueDeg(s::MeasurementValueDeg {
            inspection,
            characteristic,
            value_deg: value,
            expanded_uncertainty_deg: expanded_uncertainty,
            coverage_factor,
            smallest_deg: smallest,
            largest_deg: largest,
            excludes,
            extensions,
        }),
        m::Unit::Um => s::Measurement::ValueUm(s::MeasurementValueUm {
            inspection,
            characteristic,
            value_um: value,
            expanded_uncertainty_um: expanded_uncertainty,
            coverage_factor,
            smallest_um: smallest,
            largest_um: largest,
            excludes,
            extensions,
        }),
    }
}

// --- links -------------------------------------------------------------------------------

/// The IDs of a record by kind, to tell what an end of a link is.
struct Known<'a>(&'a s::Record, BTreeSet<Uuid>);

impl Known<'_> {
    fn place(&self, text: &str) -> Result<m::Place> {
        let Self(r, jobs) = self;
        if r.designs.contains_key(text) {
            return Ok(m::Place::Design(id(text)?));
        }
        if r.inspections.contains_key(text) {
            return Ok(m::Place::Inspection(id(text)?));
        }
        let job: Id<Job> = id(text)?;
        if jobs.contains(&job.uuid()) {
            return Ok(m::Place::Job(job));
        }
        Err(Problem(format!(
            "{text} is no design, inspection or job of this part"
        )))
    }

    fn link(&self, a: &s::Link) -> Result<(Link, Extensions)> {
        let Self(r, _) = self;
        let lost = |text: &str, what| Problem(format!("a link to {text}, which is no {what}"));
        Ok(match a {
            s::Link::Constrains(a) => {
                let link = Link::Constrains {
                    requirement: id(&a.from)?,
                    surface: id(&a.to)?,
                };
                (link, a.extensions.clone())
            }
            s::Link::RefersTo(a) => {
                let (requirement, datum) = (id(&a.from)?, id(&a.to)?);
                (
                    Link::RefersTo {
                        requirement,
                        datum,
                        order: a.order,
                    },
                    a.extensions.clone(),
                )
            }
            s::Link::Steers(a) => {
                let link = Link::Steers {
                    choice: id(&a.from)?,
                    surface: id(&a.to)?,
                };
                (link, a.extensions.clone())
            }
            s::Link::Replaces(a) => {
                let link = if r.designs.contains_key(&a.from) {
                    Link::ReplacesDesign {
                        new: id(&a.from)?,
                        old: id(&a.to)?,
                    }
                } else if r.surfaces.contains_key(&a.from) {
                    Link::ReplacesSurface {
                        new: id(&a.from)?,
                        old: id(&a.to)?,
                    }
                } else {
                    return Err(lost(&a.from, "design or surface"));
                };
                (link, a.extensions.clone())
            }
            s::Link::ComesFrom(a) => {
                let design = id(&a.from)?;
                let link = match self.place(&a.to)? {
                    m::Place::Inspection(inspection) => {
                        Link::ComesFromInspection { design, inspection }
                    }
                    m::Place::Job(job) => Link::ComesFromJob { design, job },
                    m::Place::Design(_) => return Err(lost(&a.to, "inspection or job")),
                };
                (link, a.extensions.clone())
            }
            s::Link::Measures(a) => {
                let measurement = id(&a.from)?;
                let link = if r.surfaces.contains_key(&a.to) {
                    Link::MeasuresSurface {
                        measurement,
                        surface: id(&a.to)?,
                    }
                } else if r.requirements.contains_key(&a.to) {
                    Link::MeasuresRequirement {
                        measurement,
                        requirement: id(&a.to)?,
                    }
                } else {
                    return Err(lost(&a.to, "surface or requirement"));
                };
                (link, a.extensions.clone())
            }
        })
    }
}

pub(crate) fn link_out(a: &Link, extensions: Extensions) -> s::Link {
    macro_rules! link {
        ($variant:ident, $ty:ident, $from:expr, $to:expr) => {
            s::Link::$variant(s::$ty {
                from: $from.to_string(),
                to: $to.to_string(),
                extensions,
            })
        };
    }
    match a {
        Link::ComesFromInspection { design, inspection } => {
            link!(ComesFrom, LinkComesFrom, design, inspection)
        }
        Link::ComesFromJob { design, job } => link!(ComesFrom, LinkComesFrom, design, job),
        Link::Constrains {
            requirement,
            surface,
        } => {
            link!(Constrains, LinkConstrains, requirement, surface)
        }
        Link::MeasuresSurface {
            measurement,
            surface,
        } => {
            link!(Measures, LinkMeasures, measurement, surface)
        }
        Link::MeasuresRequirement {
            measurement,
            requirement,
        } => {
            link!(Measures, LinkMeasures, measurement, requirement)
        }
        Link::RefersTo {
            requirement,
            datum,
            order,
        } => s::Link::RefersTo(s::LinkRefersTo {
            from: requirement.to_string(),
            to: datum.to_string(),
            order: *order,
            extensions,
        }),
        Link::ReplacesDesign { new, old } => link!(Replaces, LinkReplaces, new, old),
        Link::ReplacesSurface { new, old } => link!(Replaces, LinkReplaces, new, old),
        Link::Steers { choice, surface } => link!(Steers, LinkSteers, choice, surface),
    }
}

/// Kind, from and to, by which the saved form sorts links.
fn link_key(a: &s::Link) -> (&'static str, &str, &str) {
    match a {
        s::Link::ComesFrom(l) => ("comes_from", &l.from, &l.to),
        s::Link::Constrains(l) => ("constrains", &l.from, &l.to),
        s::Link::Measures(l) => ("measures", &l.from, &l.to),
        s::Link::RefersTo(l) => ("refers_to", &l.from, &l.to),
        s::Link::Replaces(l) => ("replaces", &l.from, &l.to),
        s::Link::Steers(l) => ("steers", &l.from, &l.to),
    }
}

// --- the record --------------------------------------------------------------------------

/// The facts of `record`, whose kept jobs are `jobs`; all links that lead nowhere if there are
/// some.
pub(crate) fn facts(
    record: s::Record,
    jobs: BTreeMap<Id<Job>, KeptJob>,
    planned: &Things<Job>,
) -> std::result::Result<Facts, Vec<Problem>> {
    let all_jobs = jobs
        .keys()
        .chain(planned.keys())
        .map(|i| i.uuid())
        .collect();
    let known = Known(&record, all_jobs);
    let mut bad = Vec::new();

    if !record.links.is_sorted_by_key(link_key) {
        bad.push(Problem("the links are not in order".into()));
    }
    let mut links = BTreeMap::new();
    for l in &record.links {
        match known.link(l) {
            Ok((link, extensions)) => {
                if links.insert(link, extensions).is_some() {
                    bad.push(Problem(format!("the same link twice: {link:?}")));
                }
            }
            Err(e) => bad.push(e),
        }
    }
    let mut surfaces = Things::new();
    for (key, surface) in &record.surfaces {
        let s::Surface {
            name,
            seen,
            extensions,
        } = surface.clone();
        let mut places = BTreeMap::new();
        for (place, seen) in seen {
            match known.place(&place).and_then(|p| Ok((p, sighting(seen)?))) {
                Ok((place, seen)) => {
                    places.insert(place, seen);
                }
                Err(Problem(e)) => bad.push(Problem(format!("surface {key}: {e}"))),
            }
        }
        match id(key) {
            Ok(i) => {
                surfaces.insert(
                    i,
                    m::Surface {
                        name,
                        seen: places,
                        extensions,
                    },
                );
            }
            Err(e) => bad.push(e),
        }
    }
    if !bad.is_empty() {
        return Err(bad);
    }

    let s::Record {
        id: own,
        name,
        part_number,
        material: of,
        designs,
        surfaces: _,
        requirements,
        making: made,
        pieces,
        runs,
        inspections,
        measurements,
        links: _,
        extensions,
    } = record;
    let rest = || {
        Ok(Facts {
            id: id(&own)?,
            name,
            part_number,
            material: of.map(material),
            designs: things(designs, design)?,
            surfaces,
            requirements: things(requirements, requirement)?,
            making: maybe(made, making)?.unwrap_or_default(),
            pieces: things(pieces, |p| {
                let s::PieceReal { label, extensions } = p;
                Ok(m::Piece { label, extensions })
            })?,
            runs: things(runs, run)?,
            inspections: things(inspections, inspection)?,
            measurements: things(measurements, measurement)?,
            jobs,
            links,
            extensions,
        })
    };
    rest().map_err(|e| vec![e])
}

pub(crate) fn record_out(a: &Facts) -> s::Record {
    let Facts {
        id,
        name,
        part_number,
        material,
        designs,
        surfaces,
        requirements,
        making,
        pieces,
        runs,
        inspections,
        measurements,
        jobs: _, // files of their own
        links,
        extensions,
    } = a;
    let mut links: Vec<s::Link> = links.iter().map(|(l, e)| link_out(l, e.clone())).collect();
    links.sort_by(|a, b| link_key(a).cmp(&link_key(b)));
    s::Record {
        id: id.to_string(),
        name: name.clone(),
        part_number: part_number.clone(),
        material: material.as_ref().map(material_out),
        designs: keyed(designs, design_out),
        surfaces: keyed(surfaces, |x| s::Surface {
            name: x.name.clone(),
            seen: x
                .seen
                .iter()
                .map(|(place, seen)| {
                    let place = match place {
                        m::Place::Design(i) => i.to_string(),
                        m::Place::Inspection(i) => i.to_string(),
                        m::Place::Job(i) => i.to_string(),
                    };
                    (place, sighting_out(seen))
                })
                .collect(),
            extensions: x.extensions.clone(),
        }),
        requirements: keyed(requirements, requirement_out),
        making: making_out(making),
        pieces: keyed(pieces, |x| {
            let m::Piece { label, extensions } = x.clone();
            s::PieceReal { label, extensions }
        }),
        runs: keyed(runs, run_out),
        inspections: keyed(inspections, inspection_out),
        measurements: keyed(measurements, measurement_out),
        links,
        extensions: extensions.clone(),
    }
}

/// A requirement or choice as it is written, for its fingerprint.
pub(crate) fn requirement_json(a: &m::Requirement) -> serde_json::Result<Value> {
    serde_json::to_value(requirement_out(a))
}

pub(crate) fn choice_json(a: &m::Choice) -> serde_json::Result<Value> {
    serde_json::to_value(choice_out(a))
}
