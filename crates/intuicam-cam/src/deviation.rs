//! Deviation of a simulated cut part from the exact B-rep section, face by face.
//!
//! Closed-loop phase C4 (`docs/plans/closed-loop-verification.md`): the final in-process
//! material of a simulation (the plan's, the readback's or LinuxCNC's trace,
//! [`simulate`](crate::simulate)) is compared with the exact section of the model (the
//! meridian pieces of its faces of revolution, [`ExactSection`]). At stations along
//! every piece the signed distance from the nominal surface to the simulated surface is
//! measured along the nominal surface's normal: **positive where material is left,
//! negative where the part is gouged** (the sign convention of ISO 1101 profile
//! deviations seen from the material side; ISO 1101 itself defines zones, not this
//! signed number). The normal of a line piece is its perpendicular, of an arc piece the
//! radius through the station, so the distance is the local deviation in the sense of
//! ISO 14405-1:2016 §3.6 local size halved for a diameter.
//!
//! Faces the section cannot see (not surfaces of revolution about the axis) are listed as
//! not verified. Corners: a turning tool cannot leave a sharp concave corner sharper than
//! its nose radius and the post rounds convex ones by its arc tolerance, so every face
//! also reports its deviation away from its ends ([`DeviationOptions::corner_zone_mm`]),
//! the part a size or form callout on the face applies to.
//!
//! Core crate rules apply: pure Rust, no threads, clocks, or I/O.

use crate::grid::GridOps;
use geo::{Area, BoundingRect, MultiPolygon, Polygon};
use intuicam_geom::exact::{ExactSection, SectionShape};
use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

use crate::config::polygon;

/// Settings of the face deviation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviationOptions {
    /// Largest spacing (mm) of the stations along a piece.
    pub station_step_mm: f64,
    /// Deviation (mm) above which a station counts towards
    /// [`FaceDeviation::area_beyond_mm2`]. Default 1 µm (the plan's C4 build).
    pub threshold_mm: f64,
    /// Length (mm) at each end of a face that counts as its corner zone. Default 0.8 mm,
    /// the largest common nose radius (ISO 1832 code `08`) and
    /// [`DimensionOptions::corner_inset_mm`](crate::DimensionOptions).
    pub corner_zone_mm: f64,
    /// How far (mm) along the normal a station looks for the simulated surface. A face
    /// with nothing within it is reported as [`FaceDeviation::beyond_search`].
    pub search_mm: f64,
}

impl Default for DeviationOptions {
    fn default() -> Self {
        Self {
            station_step_mm: 0.02,
            threshold_mm: 0.001,
            corner_zone_mm: 0.8,
            search_mm: 1.0,
        }
    }
}

/// Signed deviation statistics of a set of stations (mm).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct DeviationRange {
    /// Stations measured.
    pub stations: usize,
    /// Smallest deviation (most gouged), mm.
    pub min_mm: f64,
    /// Largest deviation (most material left), mm.
    pub max_mm: f64,
}

impl DeviationRange {
    fn add(&mut self, d: f64) {
        if self.stations == 0 {
            self.min_mm = d;
            self.max_mm = d;
        } else {
            self.min_mm = self.min_mm.min(d);
            self.max_mm = self.max_mm.max(d);
        }
        self.stations += 1;
    }
}

/// Deviation of one B-rep face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaceDeviation {
    /// The face's index in its B-rep (`ExactFace::face_index`).
    pub face_index: usize,
    /// `line` or `arc`: the shape of its meridian.
    pub shape: String,
    /// Its meridian ends `(z, r)` (first piece's start, last piece's end).
    pub from: Zr,
    /// See `from`.
    pub to: Zr,
    /// Every station.
    pub whole: DeviationRange,
    /// Stations farther than [`DeviationOptions::corner_zone_mm`] from the face's ends.
    pub core: DeviationRange,
    /// Area (mm²) of the face (the revolved meridian, `2π·r·ds`).
    pub area_mm2: f64,
    /// Area (mm²) where `|deviation| > threshold`.
    pub area_beyond_mm2: f64,
    /// Stations where no simulated surface lies within [`DeviationOptions::search_mm`]:
    /// more material left than that (an unmachined face, a part still on the bar) or a
    /// gouge deeper than that.
    pub beyond_search: usize,
}

/// One station, for maps and renders.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Station {
    /// The face.
    pub face_index: usize,
    /// The nominal point.
    pub at: Zr,
    /// The unit normal out of the material.
    pub normal: Zr,
    /// The deviation (mm); `None` beyond the search distance.
    pub deviation_mm: Option<f64>,
}

/// Face deviations of a simulated part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DeviationReport {
    /// Faces in the section's order.
    pub faces: Vec<FaceDeviation>,
    /// Faces the section cannot see (not of revolution about the axis): not verified.
    pub not_verified: Vec<usize>,
    /// Every station, in face order.
    pub stations: Vec<Station>,
}

impl DeviationReport {
    /// The smallest and largest deviation over every face's core (mm).
    #[must_use]
    pub fn core_range(&self) -> Option<(f64, f64)> {
        let v: Vec<&DeviationRange> = self
            .faces
            .iter()
            .map(|f| &f.core)
            .filter(|c| c.stations > 0)
            .collect();
        (!v.is_empty()).then(|| {
            (
                v.iter().map(|c| c.min_mm).fold(f64::INFINITY, f64::min),
                v.iter().map(|c| c.max_mm).fold(f64::NEG_INFINITY, f64::max),
            )
        })
    }

    /// The face with this index.
    #[must_use]
    pub fn face(&self, face_index: usize) -> Option<&FaceDeviation> {
        self.faces.iter().find(|f| f.face_index == face_index)
    }
}

/// A point, the unit normal and the arc length of a piece at parameter `s` (mm from `a`).
struct Piece {
    shape: SectionShape,
    len: f64,
}

impl Piece {
    fn new(shape: SectionShape) -> Self {
        let len = match shape {
            SectionShape::Line { a, b } => a.distance(b),
            SectionShape::Arc { radius, .. } => radius * sweep(&shape),
        };
        Self { shape, len }
    }

    /// Point and a unit normal (not yet oriented) at arc length `s`.
    fn at(&self, s: f64) -> (Zr, Zr) {
        match self.shape {
            SectionShape::Line { a, b } => {
                let d = (b - a) * (1.0 / self.len.max(f64::MIN_POSITIVE));
                (a + d * s, Zr::new(-d.r, d.z))
            }
            SectionShape::Arc {
                a,
                centre,
                radius,
                ccw,
                ..
            } => {
                let a0 = (a.r - centre.r).atan2(a.z - centre.z);
                let t = a0 + if ccw { 1.0 } else { -1.0 } * s / radius;
                let n = Zr::new(t.cos(), t.sin());
                (centre + n * radius, n)
            }
        }
    }
}

/// The angle an arc piece turns through (radians, in `(0, 2π]`).
fn sweep(shape: &SectionShape) -> f64 {
    let SectionShape::Arc {
        a, b, centre, ccw, ..
    } = *shape
    else {
        return 0.0;
    };
    let a0 = (a.r - centre.r).atan2(a.z - centre.z);
    let a1 = (b.r - centre.r).atan2(b.z - centre.z);
    let mut d = if ccw { a1 - a0 } else { a0 - a1 };
    while d <= 1e-12 {
        d += std::f64::consts::TAU;
    }
    d
}

/// Every crossing `t` of the line `p + t·n` with the rings of `material`.
fn crossings(material: &[Polygon<f64>], p: Zr, n: Zr) -> Vec<f64> {
    let mut out = Vec::new();
    for poly in material {
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
            for l in ring.lines() {
                let (a, b) = (Zr::new(l.start.x, l.start.y), Zr::new(l.end.x, l.end.y));
                let e = b - a;
                let den = n.z * e.r - n.r * e.z;
                if den.abs() < 1e-15 {
                    continue;
                }
                let w = a - p;
                // p + t n = a + u e
                let t = (w.z * e.r - w.r * e.z) / den;
                let u = (w.z * n.r - w.r * n.z) / den;
                // half-open in u so that a crossing through a vertex counts once
                if (0.0..1.0).contains(&u) {
                    out.push(t);
                }
            }
        }
    }
    out
}

/// Signed deviation at `p` along the outward normal `n`: positive where material is
/// left, negative where it is gouged; `None` when nothing lies within `search`.
fn deviation_at(material: &[Polygon<f64>], p: Zr, n: Zr, search: f64) -> Option<f64> {
    let ts = crossings(material, p, n);
    // even-odd along the ray towards +n tells whether p is in the material
    let inside = ts.iter().filter(|t| **t > 0.0).count() % 2 == 1;
    let d = if inside {
        ts.iter()
            .copied()
            .filter(|t| *t > 0.0)
            .fold(f64::INFINITY, f64::min)
    } else {
        ts.iter()
            .copied()
            .filter(|t| *t <= 0.0)
            .fold(f64::NEG_INFINITY, f64::max)
    };
    (d.abs() <= search).then_some(d)
}

/// The face deviations of the simulated `material` from the exact `section`, whose
/// closed nominal section is `nominal` (`TurnProfile::section`, same `(z, r)` frame).
///
/// Only the polygons of `material` that overlap the nominal section count (a bar stub
/// behind a parted part is not the part).
#[must_use]
pub fn face_deviations(
    material: &MultiPolygon<f64>,
    section: &ExactSection,
    nominal: &[Zr],
    options: &DeviationOptions,
) -> DeviationReport {
    let nominal_poly = MultiPolygon(vec![polygon(nominal)]);
    let part: Vec<Polygon<f64>> = material
        .0
        .iter()
        .filter(|p| {
            let (Some(a), Some(b)) = (p.bounding_rect(), nominal_poly.bounding_rect()) else {
                return false;
            };
            a.max().x >= b.min().x
                && b.max().x >= a.min().x
                && a.max().y >= b.min().y
                && b.max().y >= a.min().y
                && MultiPolygon(vec![(*p).clone()])
                    .intersection(&nominal_poly)
                    .unsigned_area()
                    > 1e-9
        })
        .cloned()
        .collect();
    let nominal_ring: Vec<Polygon<f64>> = nominal_poly.0.clone();
    let mut report = DeviationReport {
        not_verified: section.not_of_revolution.clone(),
        ..DeviationReport::default()
    };
    let step = options.station_step_mm.max(1e-4);
    for sp in &section.pieces {
        let piece = Piece::new(sp.shape);
        if piece.len < 1e-6 {
            continue;
        }
        let (a, b) = match sp.shape {
            SectionShape::Line { a, b } | SectionShape::Arc { a, b, .. } => (a, b),
        };
        if a.r.max(b.r) < 1e-9 {
            continue; // on the axis
        }
        // orient the normal out of the nominal material at the piece's middle
        let (pm, nm) = piece.at(piece.len / 2.0);
        let probe = crossings(&nominal_ring, pm + nm * 1e-6, nm)
            .iter()
            .filter(|t| **t > 0.0)
            .count();
        let flip = if probe % 2 == 1 { -1.0 } else { 1.0 };

        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let n = ((piece.len / step).ceil() as usize).max(2);
        let face = match report
            .faces
            .iter()
            .position(|f| f.face_index == sp.face_index)
        {
            Some(i) => i,
            None => {
                report.faces.push(FaceDeviation {
                    face_index: sp.face_index,
                    shape: match sp.shape {
                        SectionShape::Line { .. } => "line",
                        SectionShape::Arc { .. } => "arc",
                    }
                    .into(),
                    from: a,
                    to: b,
                    whole: DeviationRange::default(),
                    core: DeviationRange::default(),
                    area_mm2: 0.0,
                    area_beyond_mm2: 0.0,
                    beyond_search: 0,
                });
                report.faces.len() - 1
            }
        };
        report.faces[face].to = b;
        // midpoints of n equal intervals: each station stands for ds of the face
        #[allow(clippy::cast_precision_loss)]
        let ds = piece.len / n as f64;
        for k in 0..n {
            #[allow(clippy::cast_precision_loss)]
            let s = (k as f64 + 0.5) * ds;
            let (p, nrm) = piece.at(s);
            let nrm = nrm * flip;
            let d = deviation_at(&part, p, nrm, options.search_mm);
            let f = &mut report.faces[face];
            let da = std::f64::consts::TAU * p.r * ds;
            f.area_mm2 += da;
            match d {
                Some(d) => {
                    f.whole.add(d);
                    if s.min(piece.len - s) >= options.corner_zone_mm {
                        f.core.add(d);
                    }
                    if d.abs() > options.threshold_mm {
                        f.area_beyond_mm2 += da;
                    }
                }
                None => {
                    f.beyond_search += 1;
                    f.area_beyond_mm2 += da;
                }
            }
            report.stations.push(Station {
                face_index: sp.face_index,
                at: p,
                normal: nrm,
                deviation_mm: d,
            });
        }
    }
    report
}

/// A section of straight pieces from a closed `(z, r)` polygon (a part known only as a
/// mesh or a polyline, such as a bench part): edge `i` from `section[i]` to `section[i+1]`
/// becomes face `i`. Edges on the axis are left out.
#[must_use]
pub fn polygon_section(section: &[Zr]) -> ExactSection {
    let n = section.len();
    let pieces = (0..n)
        .filter_map(|i| {
            let (a, b) = (section[i], section[(i + 1) % n]);
            (a.distance(b) > 1e-9 && a.r.max(b.r) > 1e-9).then_some(
                intuicam_geom::exact::SectionPiece {
                    face_index: i,
                    shape: SectionShape::Line { a, b },
                },
            )
        })
        .collect();
    ExactSection {
        pieces,
        not_of_revolution: Vec::new(),
        contacts: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::{coord, Rect};
    use intuicam_geom::exact::SectionPiece;

    fn rect(z0: f64, z1: f64, r1: f64) -> MultiPolygon<f64> {
        MultiPolygon(vec![Rect::new(
            coord! {x: z0, y: 0.0},
            coord! {x: z1, y: r1},
        )
        .to_polygon()])
    }

    fn cylinder_section(r: f64) -> (ExactSection, Vec<Zr>) {
        let z = |a, b| Zr::new(a, b);
        let pieces = vec![
            SectionPiece {
                face_index: 1,
                shape: SectionShape::Line {
                    a: z(0.0, 0.0),
                    b: z(0.0, r),
                },
            },
            SectionPiece {
                face_index: 2,
                shape: SectionShape::Line {
                    a: z(0.0, r),
                    b: z(-20.0, r),
                },
            },
            SectionPiece {
                face_index: 3,
                shape: SectionShape::Line {
                    a: z(-20.0, r),
                    b: z(-20.0, 0.0),
                },
            },
        ];
        let nominal = vec![z(-20.0, 0.0), z(-20.0, r), z(0.0, r), z(0.0, 0.0)];
        (
            ExactSection {
                pieces,
                not_of_revolution: vec![9],
                contacts: vec![],
            },
            nominal,
        )
    }

    // Reference: closed form. A Ø20 × 20 cylinder simulated as Ø20.010 × 20 (5 µm material
    // left on the radius) deviates by exactly +0.005 mm on its cylinder face and 0 on its
    // end faces; one simulated 0.003 mm short at the front is gouged −0.003 mm there.
    #[test]
    fn a_cylinder_left_large_and_short_deviates_by_the_offsets() {
        let (sec, nominal) = cylinder_section(10.0);
        let r = face_deviations(
            &rect(-20.0, -0.003, 10.005),
            &sec,
            &nominal,
            &DeviationOptions::default(),
        );
        assert_eq!(r.not_verified, vec![9]);
        let cyl = r.face(2).unwrap();
        assert!(
            (cyl.core.min_mm - 0.005).abs() < 1e-12 && (cyl.core.max_mm - 0.005).abs() < 1e-12,
            "{cyl:?}"
        );
        // Pappus: lateral area 2π·10·20
        assert!((cyl.area_mm2 - std::f64::consts::TAU * 200.0).abs() < 1e-9);
        assert!((cyl.area_beyond_mm2 - cyl.area_mm2).abs() < 1e-9);
        let front = r.face(1).unwrap();
        assert!(
            (front.whole.min_mm + 0.003).abs() < 1e-12
                && (front.whole.max_mm + 0.003).abs() < 1e-12,
            "{front:?}"
        );
        let back = r.face(3).unwrap();
        assert!(back.whole.max_mm.abs() < 1e-12 && back.whole.min_mm.abs() < 1e-12);
        assert_eq!(back.area_beyond_mm2, 0.0);
    }

    // Reference: closed form. A torus-like R2 fillet (quarter circle about (−2, 8)) on a
    // simulated part whose fillet is R2 about the same centre but 4 µm larger (R2.004) is
    // +0.004 mm everywhere along the radius through each station.
    #[test]
    fn an_arc_face_is_measured_along_its_radius() {
        let c = Zr::new(-2.0, 8.0);
        let arc = SectionShape::Arc {
            a: Zr::new(0.0, 8.0),
            b: Zr::new(-2.0, 10.0),
            centre: c,
            radius: 2.0,
            ccw: true,
        };
        let sec = ExactSection {
            pieces: vec![SectionPiece {
                face_index: 7,
                shape: arc,
            }],
            not_of_revolution: vec![],
            contacts: vec![],
        };
        let ring = |rr: f64| -> Vec<Zr> {
            let mut v = vec![
                Zr::new(-20.0, 0.0),
                Zr::new(-20.0, 8.0 + rr),
                Zr::new(-2.0, 8.0 + rr),
            ];
            for k in 0..=2000 {
                let t = std::f64::consts::FRAC_PI_2 * (1.0 - f64::from(k) / 2000.0);
                v.push(Zr::new(c.z + rr * t.cos(), c.r + rr * t.sin()));
            }
            v.push(Zr::new(-2.0 + rr, 0.0));
            v
        };
        let nominal = ring(2.0);
        let material = MultiPolygon(vec![polygon(&ring(2.004))]);
        let r = face_deviations(
            &material,
            &sec,
            &nominal,
            &DeviationOptions {
                corner_zone_mm: 0.1,
                ..Default::default()
            },
        );
        let f = r.face(7).unwrap();
        // the 2000-chord polygon lies inside its circle by at most R(1 − cos(π/4000))
        let sag = 2.004 * (1.0 - (std::f64::consts::PI / 4000.0).cos());
        assert!(
            f.core.max_mm <= 0.004 + 1e-12 && f.core.min_mm >= 0.004 - sag - 1e-12,
            "{f:?}"
        );
        assert_eq!(f.shape, "arc");
    }

    // Reference: closed form. Nothing within the search distance: a face 2 mm under stock.
    #[test]
    fn a_face_far_under_stock_is_beyond_the_search() {
        let (sec, nominal) = cylinder_section(10.0);
        let r = face_deviations(
            &rect(-20.0, 0.0, 12.0),
            &sec,
            &nominal,
            &DeviationOptions::default(),
        );
        let cyl = r.face(2).unwrap();
        assert_eq!(cyl.whole.stations, 0);
        assert!(cyl.beyond_search > 0);
    }
}
