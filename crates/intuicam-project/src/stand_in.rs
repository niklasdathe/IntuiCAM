//! Stands in for the record of a part until `Job::record` (issue #757) is there.

use intui_model::{
    Bulge, Certainty, Design, Drawing, Evidence, Extensions, Facts, Frame, Id, Part, Place, Point,
    Shape, Side, Sighting, Surface, Towards,
};
use intuicam_analysis::{Feature, FeatureKind};
use intuicam_geom::Zr;

use crate::{Job, JobError};

impl Job {
    pub(crate) fn stand_in(&mut self) -> Result<Part, JobError> {
        let features = self.analysis()?.all_features();
        let mut part = record(self.part_name(), &features);
        part.facts.material = Some(crate::handoff::material(&self.settings.material));
        part.facts.making.machine = Some(self.settings.machine.name.clone());
        Ok(part)
    }
}

pub(crate) fn record(name: &str, features: &[Feature]) -> Part {
    let name = if name.is_empty() { "part" } else { name };
    let seed = intui_model::Digest::of(format!("{name}{features:?}").as_bytes()).0;
    let design = Id::of_import(&seed, "drawing");
    let mut facts = Facts::new(Id::of_import(&seed, "part"), name);
    facts.designs.insert(
        design,
        Design::Drawing(Drawing {
            file: "design/part.step".into(),
            part_frame: Frame::default(),
            original_name: None,
            unit_mm: None,
            extensions: Extensions::new(),
        }),
    );
    for (i, shape) in features.iter().flat_map(shapes).enumerate() {
        let seen = Sighting {
            state: Certainty::Certain,
            shape: Some(shape),
            evidence: vec![Evidence::Shape {
                extensions: Extensions::new(),
            }],
            extensions: Extensions::new(),
        };
        facts.surfaces.insert(
            Id::of_import(&seed, &i.to_string()),
            Surface {
                name: None,
                seen: [(Place::Design(design), seen)].into(),
                extensions: Extensions::new(),
            },
        );
    }
    Part::new(facts)
}

fn shapes(f: &Feature) -> Vec<Shape> {
    let side = match f.side {
        intuicam_analysis::features::Side::Outer => Side::Outer,
        intuicam_analysis::features::Side::Inner => Side::Inner,
    };
    let extensions = Extensions::new;
    let point = |p: Zr| Point::new(p.z, p.diameter());
    let (a, b) = (f.profile[0], f.profile[f.profile.len() - 1]);
    match f.kind {
        FeatureKind::Round => {
            let m = f.profile[f.profile.len() / 2];
            let above = m.r > a.lerp(b, 0.5).r;
            vec![Shape::Round {
                side,
                radius_mm: f.depth,
                bulge: if above == (side == Side::Outer) {
                    Bulge::Out
                } else {
                    Bulge::In
                },
                front: point(a),
                back: point(b),
                extensions: extensions(),
            }]
        }
        FeatureKind::Contour => vec![Shape::Contour {
            side,
            front: point(a),
            back: point(b),
            extensions: extensions(),
        }],
        _ => f
            .profile
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                if (a.z - b.z).abs() < 1e-3 {
                    // the material is on the left of the way front to back outside, on the
                    // right of it inside
                    let front = match f.kind {
                        FeatureKind::FrontFace => true,
                        FeatureKind::BackFace => false,
                        _ => (b.r > a.r) == (side == Side::Outer),
                    };
                    Shape::Face {
                        z_mm: a.z,
                        towards: if front { Towards::Front } else { Towards::Back },
                        inner_diameter_mm: Some(2.0 * a.r.min(b.r)),
                        outer_diameter_mm: Some(2.0 * a.r.max(b.r)),
                        extensions: extensions(),
                    }
                } else if (a.r - b.r).abs() < 1e-3 {
                    Shape::Cylinder {
                        side,
                        diameter_mm: a.diameter(),
                        z_front_mm: a.z.max(b.z),
                        z_back_mm: a.z.min(b.z),
                        extensions: extensions(),
                    }
                } else {
                    Shape::Cone {
                        side,
                        front: point(a),
                        back: point(b),
                        extensions: extensions(),
                    }
                }
            })
            .collect(),
    }
}
