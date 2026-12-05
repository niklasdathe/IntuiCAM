//! Interpretation of a Part 21 instance graph as B-rep geometry.

use crate::part21::{parse, Instance, Param, Record, StepFile};
use crate::StepError;
use intuicam_geom::brep::{
    BSplineCurveDef, BSplineSurfaceDef, BodyDef, BrepModel, CurveDef, EdgeDef, FaceDef, LoopDef,
    OrientedEdgeDef, ShellDef, SurfaceDef,
};
use intuicam_geom::{DMat4, DVec3, Frame};
use std::collections::HashMap;

/// Reads a STEP file into a neutral B-rep model in millimetres, with every body
/// placed by its assembly transforms.
///
/// # Errors
///
/// [`StepError::Syntax`] for malformed files, [`StepError::NoGeometry`] when no
/// solid or shell could be read.
pub fn read_step(data: &[u8]) -> Result<BrepModel, StepError> {
    let file = parse(data)?;
    let model = Reader::new(&file).read();
    if model.bodies.is_empty() {
        return Err(StepError::NoGeometry);
    }
    Ok(model)
}

/// Top-level shape items that become bodies.
const BODY_TYPES: [&str; 3] = ["MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS", "SHELL_BASED_SURFACE_MODEL"];

/// Representation types that can hold shape items.
const REP_TYPES: [&str; 6] = [
    "SHAPE_REPRESENTATION",
    "ADVANCED_BREP_SHAPE_REPRESENTATION",
    "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
    "FACETED_BREP_SHAPE_REPRESENTATION",
    "GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION",
    "EDGE_BASED_WIREFRAME_SHAPE_REPRESENTATION",
];

struct Reader<'a> {
    f: &'a StepFile,
    /// Millimetres per file length unit.
    length_scale: f64,
    /// Radians per file plane-angle unit.
    angle_scale: f64,
    warnings: Vec<String>,
}

/// Per-shell state while reading faces: edges are deduplicated by STEP id.
#[derive(Default)]
struct ShellBuilder {
    shell: ShellDef,
    edge_index: HashMap<u64, usize>,
}

impl<'a> Reader<'a> {
    fn new(f: &'a StepFile) -> Self {
        let mut r = Self { f, length_scale: 1.0, angle_scale: 1.0, warnings: Vec::new() };
        r.detect_units();
        r
    }

    fn warn(&mut self, msg: String) {
        log::warn!("STEP: {msg}");
        if self.warnings.len() < 200 {
            self.warnings.push(msg);
        }
    }

    // ---- units ------------------------------------------------------------------------

    fn detect_units(&mut self) {
        // Use the units of the first geometric representation context that declares them.
        for id in self.f.ids_of("GLOBAL_UNIT_ASSIGNED_CONTEXT") {
            let Some(rec) = self.f.get(id).and_then(|i| i.record("GLOBAL_UNIT_ASSIGNED_CONTEXT")) else {
                continue;
            };
            let Some(units) = rec.params.first().and_then(Param::as_list) else { continue };
            for u in units {
                let Some(uid) = u.as_ref_id() else { continue };
                let Some(inst) = self.f.get(uid) else { continue };
                if inst.is("LENGTH_UNIT") {
                    if let Some(s) = self.unit_factor(inst, true) {
                        self.length_scale = s;
                    }
                } else if inst.is("PLANE_ANGLE_UNIT") {
                    if let Some(s) = self.unit_factor(inst, false) {
                        self.angle_scale = s;
                    }
                }
            }
            return;
        }
    }

    /// mm per unit (length) or radians per unit (angle).
    fn unit_factor(&self, inst: &Instance, length: bool) -> Option<f64> {
        if let Some(si) = inst.record("SI_UNIT") {
            let prefix = si.params.first().and_then(Param::as_enum).unwrap_or("");
            let p = match prefix {
                "MILLI" => 1e-3,
                "CENTI" => 1e-2,
                "DECI" => 1e-1,
                "KILO" => 1e3,
                "MICRO" => 1e-6,
                _ => 1.0,
            };
            return Some(if length { p * 1000.0 } else { p });
        }
        if let Some(cb) = inst.record("CONVERSION_BASED_UNIT") {
            // CONVERSION_BASED_UNIT(name, MEASURE_WITH_UNIT(value, base_unit))
            let name = cb.params.first().and_then(Param::as_str).unwrap_or("").to_ascii_uppercase();
            if let Some(mwu) = cb.params.get(1).and_then(Param::as_ref_id).and_then(|i| self.f.get(i)) {
                let rec = mwu
                    .record("MEASURE_WITH_UNIT")
                    .or_else(|| mwu.record("LENGTH_MEASURE_WITH_UNIT"))
                    .or_else(|| mwu.record("PLANE_ANGLE_MEASURE_WITH_UNIT"));
                if let Some(rec) = rec {
                    let v = rec.params.first().and_then(Param::as_f64);
                    let base = rec
                        .params
                        .get(1)
                        .and_then(Param::as_ref_id)
                        .and_then(|i| self.f.get(i))
                        .and_then(|b| self.unit_factor(b, length));
                    if let (Some(v), Some(b)) = (v, base) {
                        return Some(v * b);
                    }
                }
            }
            return match name.as_str() {
                "INCH" => Some(25.4),
                "FOOT" => Some(304.8),
                "DEGREE" => Some(std::f64::consts::PI / 180.0),
                _ => None,
            };
        }
        None
    }

    // ---- primitive accessors --------------------------------------------------------

    fn rec(&self, id: u64, name: &str) -> Option<&'a Record> {
        self.f.get(id).and_then(|i| i.record(name))
    }

    fn point(&self, id: u64) -> Option<DVec3> {
        let r = self.rec(id, "CARTESIAN_POINT")?;
        let c: Vec<f64> = r.params.get(1)?.as_list()?.iter().filter_map(Param::as_f64).collect();
        let v = DVec3::new(*c.first()?, c.get(1).copied().unwrap_or(0.0), c.get(2).copied().unwrap_or(0.0));
        Some(v * self.length_scale)
    }

    fn direction(&self, id: u64) -> Option<DVec3> {
        let r = self.rec(id, "DIRECTION")?;
        let c: Vec<f64> = r.params.get(1)?.as_list()?.iter().filter_map(Param::as_f64).collect();
        let v = DVec3::new(*c.first()?, c.get(1).copied().unwrap_or(0.0), c.get(2).copied().unwrap_or(0.0));
        v.try_normalize()
    }

    fn placement(&self, id: u64) -> Option<Frame> {
        let r = self.rec(id, "AXIS2_PLACEMENT_3D")?;
        let origin = self.point(r.params.get(1)?.as_ref_id()?)?;
        let z = r.params.get(2).and_then(Param::as_ref_id).and_then(|d| self.direction(d)).unwrap_or(DVec3::Z);
        let x = r.params.get(3).and_then(Param::as_ref_id).and_then(|d| self.direction(d)).unwrap_or(DVec3::X);
        Some(Frame::from_z(origin, z, x))
    }

    fn length(&self, p: Option<&Param>) -> Option<f64> {
        p.and_then(Param::as_f64).map(|v| v * self.length_scale)
    }

    // ---- curves -----------------------------------------------------------------------

    fn curve(&mut self, id: u64, depth: usize) -> Option<CurveDef> {
        if depth > 8 {
            return None;
        }
        let inst = self.f.get(id)?;
        if let Some(r) = inst.record("LINE") {
            let origin = self.point(r.params.get(1)?.as_ref_id()?)?;
            let v = self.rec(r.params.get(2)?.as_ref_id()?, "VECTOR")?;
            let direction = self.direction(v.params.get(1)?.as_ref_id()?)?;
            return Some(CurveDef::Line { origin, direction });
        }
        if let Some(r) = inst.record("CIRCLE") {
            let frame = self.placement(r.params.get(1)?.as_ref_id()?)?;
            let radius = self.length(r.params.get(2))?;
            return Some(CurveDef::Circle { frame, radius });
        }
        if let Some(r) = inst.record("ELLIPSE") {
            let frame = self.placement(r.params.get(1)?.as_ref_id()?)?;
            return Some(CurveDef::Ellipse {
                frame,
                semi_axis_1: self.length(r.params.get(2))?,
                semi_axis_2: self.length(r.params.get(3))?,
            });
        }
        if let Some(r) = inst.record("SURFACE_CURVE").or_else(|| inst.record("SEAM_CURVE")) {
            return self.curve(r.params.get(1)?.as_ref_id()?, depth + 1);
        }
        if let Some(r) = inst.record("TRIMMED_CURVE") {
            return self.curve(r.params.get(1)?.as_ref_id()?, depth + 1);
        }
        if inst.is("B_SPLINE_CURVE_WITH_KNOTS") {
            return self.bspline_curve(inst).map(CurveDef::BSpline);
        }
        let t = inst.type_name().to_string();
        self.warn(format!("unsupported curve type {t} (#{id})"));
        None
    }

    fn bspline_curve(&self, inst: &Instance) -> Option<BSplineCurveDef> {
        // Simple form: B_SPLINE_CURVE_WITH_KNOTS(name, degree, pts, form, closed, self_int,
        //   mults, knots, spec). Complex form: B_SPLINE_CURVE(degree, pts, form, closed,
        //   self_int) B_SPLINE_CURVE_WITH_KNOTS(mults, knots, spec) RATIONAL_B_SPLINE_CURVE(w).
        let (degree, pts, mults, knots) = match inst {
            Instance::Simple(r) => (r.params.get(1)?, r.params.get(2)?, r.params.get(6)?, r.params.get(7)?),
            Instance::Complex(_) => {
                let b = inst.record("B_SPLINE_CURVE")?;
                let k = inst.record("B_SPLINE_CURVE_WITH_KNOTS")?;
                (b.params.first()?, b.params.get(1)?, k.params.first()?, k.params.get(1)?)
            }
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let degree = degree.as_f64()? as usize;
        let points: Vec<DVec3> =
            pts.as_list()?.iter().map(|p| p.as_ref_id().and_then(|i| self.point(i))).collect::<Option<_>>()?;
        let knots = expand_knots(mults, knots)?;
        let weights = inst
            .record("RATIONAL_B_SPLINE_CURVE")
            .and_then(|r| r.params.first())
            .and_then(Param::as_list)
            .map(|l| l.iter().filter_map(Param::as_f64).collect::<Vec<_>>());
        (knots.len() == points.len() + degree + 1).then_some(BSplineCurveDef { degree, points, weights, knots })
    }

    // ---- surfaces ---------------------------------------------------------------------

    fn surface(&mut self, id: u64) -> Option<SurfaceDef> {
        let inst = self.f.get(id)?;
        if let Some(r) = inst.record("PLANE") {
            return Some(SurfaceDef::Plane { frame: self.placement(r.params.get(1)?.as_ref_id()?)? });
        }
        if let Some(r) = inst.record("CYLINDRICAL_SURFACE") {
            return Some(SurfaceDef::Cylinder {
                frame: self.placement(r.params.get(1)?.as_ref_id()?)?,
                radius: self.length(r.params.get(2))?,
            });
        }
        if let Some(r) = inst.record("CONICAL_SURFACE") {
            return Some(SurfaceDef::Cone {
                frame: self.placement(r.params.get(1)?.as_ref_id()?)?,
                radius: self.length(r.params.get(2))?,
                semi_angle: r.params.get(3)?.as_f64()? * self.angle_scale,
            });
        }
        if let Some(r) = inst.record("SPHERICAL_SURFACE") {
            return Some(SurfaceDef::Sphere {
                frame: self.placement(r.params.get(1)?.as_ref_id()?)?,
                radius: self.length(r.params.get(2))?,
            });
        }
        if let Some(r) = inst.record("TOROIDAL_SURFACE").or_else(|| inst.record("DEGENERATE_TOROIDAL_SURFACE")) {
            return Some(SurfaceDef::Torus {
                frame: self.placement(r.params.get(1)?.as_ref_id()?)?,
                major_radius: self.length(r.params.get(2))?,
                minor_radius: self.length(r.params.get(3))?,
            });
        }
        if inst.is("B_SPLINE_SURFACE_WITH_KNOTS") {
            return self.bspline_surface(inst).map(SurfaceDef::BSpline);
        }
        let t = inst.type_name().to_string();
        self.warn(format!("unsupported surface type {t} (#{id})"));
        None
    }

    fn bspline_surface(&self, inst: &Instance) -> Option<BSplineSurfaceDef> {
        // Simple: (name, u_deg, v_deg, pts, form, u_closed, v_closed, self_int,
        //   u_mults, v_mults, u_knots, v_knots, spec).
        let (ud, vd, pts, um, vm, uk, vk) = match inst {
            Instance::Simple(r) => (
                r.params.get(1)?,
                r.params.get(2)?,
                r.params.get(3)?,
                r.params.get(8)?,
                r.params.get(9)?,
                r.params.get(10)?,
                r.params.get(11)?,
            ),
            Instance::Complex(_) => {
                let b = inst.record("B_SPLINE_SURFACE")?;
                let k = inst.record("B_SPLINE_SURFACE_WITH_KNOTS")?;
                (
                    b.params.first()?,
                    b.params.get(1)?,
                    b.params.get(2)?,
                    k.params.first()?,
                    k.params.get(1)?,
                    k.params.get(2)?,
                    k.params.get(3)?,
                )
            }
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (u_degree, v_degree) = (ud.as_f64()? as usize, vd.as_f64()? as usize);
        let points: Vec<Vec<DVec3>> = pts
            .as_list()?
            .iter()
            .map(|row| {
                row.as_list()?.iter().map(|p| p.as_ref_id().and_then(|i| self.point(i))).collect::<Option<Vec<_>>>()
            })
            .collect::<Option<_>>()?;
        let u_knots = expand_knots(um, uk)?;
        let v_knots = expand_knots(vm, vk)?;
        let weights = inst
            .record("RATIONAL_B_SPLINE_SURFACE")
            .and_then(|r| r.params.first())
            .and_then(Param::as_list)
            .map(|rows| {
                rows.iter()
                    .map(|row| row.as_list().map(|l| l.iter().filter_map(Param::as_f64).collect()).unwrap_or_default())
                    .collect::<Vec<Vec<f64>>>()
            });
        let nu = points.len();
        let nv = points.first().map_or(0, Vec::len);
        (u_knots.len() == nu + u_degree + 1 && v_knots.len() == nv + v_degree + 1).then_some(BSplineSurfaceDef {
            u_degree,
            v_degree,
            points,
            weights,
            u_knots,
            v_knots,
        })
    }

    // ---- topology ---------------------------------------------------------------------

    fn edge(&mut self, sb: &mut ShellBuilder, id: u64) -> Option<usize> {
        if let Some(&i) = sb.edge_index.get(&id) {
            return Some(i);
        }
        let r = self.rec(id, "EDGE_CURVE")?;
        let vp = |s: &Self, p: &Param| -> Option<DVec3> {
            let v = s.rec(p.as_ref_id()?, "VERTEX_POINT")?;
            s.point(v.params.get(1)?.as_ref_id()?)
        };
        let start = vp(self, r.params.get(1)?)?;
        let end = vp(self, r.params.get(2)?)?;
        let curve_id = r.params.get(3)?.as_ref_id()?;
        let same_sense = r.params.get(4).and_then(Param::as_bool).unwrap_or(true);
        let curve = self.curve(curve_id, 0)?;
        sb.shell.edges.push(EdgeDef { start, end, curve, same_sense });
        let idx = sb.shell.edges.len() - 1;
        sb.edge_index.insert(id, idx);
        Some(idx)
    }

    fn face(&mut self, sb: &mut ShellBuilder, id: u64) -> Option<FaceDef> {
        let inst = self.f.get(id)?;
        let r = inst.record("ADVANCED_FACE").or_else(|| inst.record("FACE_SURFACE"))?;
        let bounds = r.params.get(1)?.as_list()?.to_vec();
        let surface_id = r.params.get(2)?.as_ref_id()?;
        let same_sense = r.params.get(3).and_then(Param::as_bool).unwrap_or(true);
        let surface = self.surface(surface_id)?;
        let mut loops = Vec::new();
        for b in bounds {
            let Some(bid) = b.as_ref_id() else { continue };
            let Some(binst) = self.f.get(bid) else { continue };
            let outer = binst.is("FACE_OUTER_BOUND");
            let Some(br) = binst.record("FACE_OUTER_BOUND").or_else(|| binst.record("FACE_BOUND")) else {
                continue;
            };
            let loop_id = br.params.get(1).and_then(Param::as_ref_id)?;
            let orientation = br.params.get(2).and_then(Param::as_bool).unwrap_or(true);
            let Some(lrec) = self.rec(loop_id, "EDGE_LOOP") else {
                // VERTEX_LOOP (apex of a cone, pole of a sphere) carries no edges.
                continue;
            };
            let mut edges = Vec::new();
            for oe in lrec.params.get(1)?.as_list()?.to_vec() {
                let oer = self.rec(oe.as_ref_id()?, "ORIENTED_EDGE")?;
                let edge_id = oer.params.get(3)?.as_ref_id()?;
                let forward = oer.params.get(4).and_then(Param::as_bool).unwrap_or(true);
                let edge = self.edge(sb, edge_id)?;
                edges.push(OrientedEdgeDef { edge, forward });
            }
            if !orientation {
                edges.reverse();
                for e in &mut edges {
                    e.forward = !e.forward;
                }
            }
            loops.push(LoopDef { edges, outer });
        }
        // Outer loop first; with no explicit outer bound keep the file's order.
        loops.sort_by_key(|l| !l.outer);
        Some(FaceDef { surface, same_sense, loops })
    }

    fn shell(&mut self, id: u64) -> Option<ShellDef> {
        let inst = self.f.get(id)?;
        let (r, closed) = if let Some(r) = inst.record("CLOSED_SHELL") {
            (r, true)
        } else if let Some(r) = inst.record("OPEN_SHELL") {
            (r, false)
        } else if let Some(r) = inst.record("ORIENTED_CLOSED_SHELL") {
            // ORIENTED_CLOSED_SHELL(name, *, closed_shell_element, orientation)
            return self.shell(r.params.get(2)?.as_ref_id()?);
        } else {
            return None;
        };
        let mut sb = ShellBuilder::default();
        sb.shell.closed = closed;
        let face_ids: Vec<u64> = r.params.get(1)?.as_list()?.iter().filter_map(Param::as_ref_id).collect();
        let mut failed = 0usize;
        for fid in face_ids {
            match self.face(&mut sb, fid) {
                Some(f) => sb.shell.faces.push(f),
                None => failed += 1,
            }
        }
        if failed > 0 {
            self.warn(format!("{failed} face(s) of shell #{id} could not be read"));
        }
        Some(sb.shell)
    }

    fn body(&mut self, id: u64) -> Option<BodyDef> {
        let inst = self.f.get(id)?;
        let name = |r: &Record| r.params.first().and_then(Param::as_str).unwrap_or("").to_string();
        if let Some(r) = inst.record("MANIFOLD_SOLID_BREP") {
            let outer = self.shell(r.params.get(1)?.as_ref_id()?)?;
            return Some(BodyDef { name: name(r), shells: vec![outer] });
        }
        if let Some(r) = inst.record("BREP_WITH_VOIDS") {
            let mut shells = vec![self.shell(r.params.get(1)?.as_ref_id()?)?];
            if let Some(voids) = r.params.get(2).and_then(Param::as_list) {
                for v in voids.to_vec() {
                    if let Some(s) = v.as_ref_id().and_then(|i| self.shell(i)) {
                        shells.push(s);
                    }
                }
            }
            return Some(BodyDef { name: name(r), shells });
        }
        if let Some(r) = inst.record("SHELL_BASED_SURFACE_MODEL") {
            let shells: Vec<ShellDef> = r
                .params
                .get(1)?
                .as_list()?
                .to_vec()
                .iter()
                .filter_map(|s| s.as_ref_id().and_then(|i| self.shell(i)))
                .collect();
            return (!shells.is_empty()).then(|| BodyDef { name: name(r), shells });
        }
        None
    }

    // ---- assembly structure -----------------------------------------------------------

    /// Groups of representations sharing a coordinate system (linked by
    /// relationships without transformation), and transformed links between groups.
    fn placements(&self) -> HashMap<u64, Vec<(DMat4, String)>> {
        // representation id -> items
        let mut rep_items: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut rep_name: HashMap<u64, String> = HashMap::new();
        for (&id, inst) in &self.f.instances {
            for t in REP_TYPES {
                if let Some(r) = inst.record(t) {
                    let items = r.params.get(1).and_then(Param::as_list).unwrap_or(&[]);
                    rep_items.insert(id, items.iter().filter_map(Param::as_ref_id).collect());
                    rep_name.insert(id, r.params.first().and_then(Param::as_str).unwrap_or("").to_string());
                    break;
                }
            }
        }
        // Product names through SHAPE_DEFINITION_REPRESENTATION.
        for id in self.f.ids_of("SHAPE_DEFINITION_REPRESENTATION") {
            let r = self.rec(id, "SHAPE_DEFINITION_REPRESENTATION");
            let (Some(pds), Some(rep)) =
                (r.and_then(|r| r.params.first()?.as_ref_id()), r.and_then(|r| r.params.get(1)?.as_ref_id()))
            else {
                continue;
            };
            if let Some(n) = self.product_name(pds) {
                rep_name.insert(rep, n);
            }
        }
        // Union-find over identity links.
        let mut parent: HashMap<u64, u64> = rep_items.keys().map(|&k| (k, k)).collect();
        fn find(p: &mut HashMap<u64, u64>, x: u64) -> u64 {
            let mut r = x;
            while let Some(&n) = p.get(&r) {
                if n == r {
                    break;
                }
                r = n;
            }
            p.insert(x, r);
            r
        }
        // child group -> (parent group, transform child->parent)
        let mut links: Vec<(u64, u64, DMat4)> = Vec::new();
        for (&id, inst) in &self.f.instances {
            let Some(rr) = inst.record("REPRESENTATION_RELATIONSHIP").or_else(|| inst.record("SHAPE_REPRESENTATION_RELATIONSHIP")) else {
                continue;
            };
            let (Some(a), Some(b)) = (rr.params.get(2).and_then(Param::as_ref_id), rr.params.get(3).and_then(Param::as_ref_id))
            else {
                continue;
            };
            if let Some(t) = inst.record("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION") {
                let m = t.params.first().and_then(Param::as_ref_id).and_then(|tid| self.item_transform(tid));
                if let Some(m) = m {
                    links.push((a, b, m));
                } else {
                    log::debug!("STEP: relationship #{id} has an unsupported transformation");
                }
            } else {
                let ra = find(&mut parent, a);
                let rb = find(&mut parent, b);
                if ra != rb {
                    parent.insert(ra, rb);
                }
            }
        }
        // MAPPED_ITEM: a representation used inside another one.
        for (&rep, items) in &rep_items {
            for &it in items {
                let Some(mi) = self.rec(it, "MAPPED_ITEM") else { continue };
                let Some(map) = mi.params.get(1).and_then(Param::as_ref_id).and_then(|m| self.rec(m, "REPRESENTATION_MAP")) else {
                    continue;
                };
                let origin = map.params.first().and_then(Param::as_ref_id).and_then(|p| self.placement(p));
                let mapped = map.params.get(1).and_then(Param::as_ref_id);
                let target = mi.params.get(2).and_then(Param::as_ref_id).and_then(|p| self.placement(p));
                if let (Some(o), Some(m), Some(t)) = (origin, mapped, target) {
                    links.push((m, rep, t.local_to_world() * o.world_to_local()));
                }
            }
        }
        let groups: Vec<u64> = rep_items.keys().copied().collect();
        let mut group_of: HashMap<u64, u64> = HashMap::new();
        for g in groups {
            let root = find(&mut parent, g);
            group_of.insert(g, root);
        }
        let mut up: HashMap<u64, Vec<(u64, DMat4)>> = HashMap::new();
        for (child, par, m) in links {
            let (Some(&c), Some(&p)) = (group_of.get(&child), group_of.get(&par)) else { continue };
            if c != p {
                up.entry(c).or_default().push((p, m));
            }
        }
        // Every placement of every group, walking up to the roots.
        let mut out: HashMap<u64, Vec<(DMat4, String)>> = HashMap::new();
        for (&rep, items) in &rep_items {
            let g = group_of[&rep];
            let mut instances = Vec::new();
            walk_up(&up, g, DMat4::IDENTITY, 0, &mut instances);
            let name = rep_name.get(&rep).cloned().unwrap_or_default();
            for &it in items {
                if BODY_TYPES.iter().any(|t| self.f.get(it).is_some_and(|i| i.is(t))) {
                    out.entry(it).or_default().extend(instances.iter().map(|m| (*m, name.clone())));
                }
            }
        }
        out
    }

    fn product_name(&self, pds: u64) -> Option<String> {
        // PRODUCT_DEFINITION_SHAPE(name, desc, definition -> PRODUCT_DEFINITION)
        let pd = self.rec(pds, "PRODUCT_DEFINITION_SHAPE")?.params.get(2)?.as_ref_id()?;
        let pdf = self.rec(pd, "PRODUCT_DEFINITION")?.params.get(2)?.as_ref_id()?;
        let inst = self.f.get(pdf)?;
        let r = inst
            .record("PRODUCT_DEFINITION_FORMATION")
            .or_else(|| inst.record("PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE"))?;
        let prod = self.rec(r.params.get(2)?.as_ref_id()?, "PRODUCT")?;
        let n = prod.params.get(1).and_then(Param::as_str).or_else(|| prod.params.first().and_then(Param::as_str))?;
        (!n.is_empty()).then(|| n.to_string())
    }

    fn item_transform(&self, id: u64) -> Option<DMat4> {
        let r = self.rec(id, "ITEM_DEFINED_TRANSFORMATION")?;
        let a = self.placement(r.params.get(2)?.as_ref_id()?)?;
        let b = self.placement(r.params.get(3)?.as_ref_id()?)?;
        // Child geometry sits at `a` in its own space and is placed at `b` in the parent.
        Some(b.local_to_world() * a.world_to_local())
    }

    fn read(mut self) -> BrepModel {
        let placements = self.placements();
        let mut ids: Vec<u64> = BODY_TYPES.iter().flat_map(|t| self.f.ids_of(t)).collect();
        ids.sort_unstable();
        ids.dedup();
        let mut bodies = Vec::new();
        for id in ids {
            let Some(body) = self.body(id) else {
                self.warn(format!("body #{id} could not be read"));
                continue;
            };
            let inst = placements.get(&id).cloned().unwrap_or_else(|| vec![(DMat4::IDENTITY, String::new())]);
            let count = inst.len();
            for (k, (m, rep_name)) in inst.into_iter().enumerate() {
                let mut b = body.clone();
                if b.name.is_empty() || b.name.eq_ignore_ascii_case("NONE") {
                    b.name.clone_from(&rep_name);
                }
                if b.name.is_empty() {
                    b.name = format!("Body #{id}");
                }
                if count > 1 {
                    b.name = format!("{} [{}]", b.name, k + 1);
                }
                if m != DMat4::IDENTITY {
                    transform_body(&mut b, &m);
                }
                bodies.push(b);
            }
        }
        BrepModel { bodies, warnings: self.warnings }
    }
}

fn walk_up(up: &HashMap<u64, Vec<(u64, DMat4)>>, g: u64, acc: DMat4, depth: usize, out: &mut Vec<DMat4>) {
    match up.get(&g) {
        Some(parents) if depth < 32 => {
            for (p, m) in parents {
                walk_up(up, *p, *m * acc, depth + 1, out);
            }
        }
        _ => out.push(acc),
    }
}

fn expand_knots(mults: &Param, knots: &Param) -> Option<Vec<f64>> {
    let m = mults.as_list()?;
    let k = knots.as_list()?;
    if m.len() != k.len() {
        return None;
    }
    let mut out = Vec::new();
    for (mm, kk) in m.iter().zip(k) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = mm.as_f64()? as usize;
        let v = kk.as_f64()?;
        out.extend(std::iter::repeat_n(v, n));
    }
    Some(out)
}

fn transform_frame(f: &Frame, m: &DMat4) -> Frame {
    let o = m.transform_point3(f.origin);
    let z = m.transform_vector3(f.z).normalize_or(DVec3::Z);
    let x = m.transform_vector3(f.x);
    Frame::from_z(o, z, x)
}

fn transform_curve(c: &mut CurveDef, m: &DMat4) {
    match c {
        CurveDef::Line { origin, direction } => {
            *origin = m.transform_point3(*origin);
            *direction = m.transform_vector3(*direction).normalize_or(*direction);
        }
        CurveDef::Circle { frame, .. } | CurveDef::Ellipse { frame, .. } => *frame = transform_frame(frame, m),
        CurveDef::BSpline(b) => {
            for p in &mut b.points {
                *p = m.transform_point3(*p);
            }
        }
    }
}

fn transform_surface(s: &mut SurfaceDef, m: &DMat4) {
    match s {
        SurfaceDef::Plane { frame }
        | SurfaceDef::Cylinder { frame, .. }
        | SurfaceDef::Cone { frame, .. }
        | SurfaceDef::Sphere { frame, .. }
        | SurfaceDef::Torus { frame, .. } => *frame = transform_frame(frame, m),
        SurfaceDef::BSpline(b) => {
            for row in &mut b.points {
                for p in row {
                    *p = m.transform_point3(*p);
                }
            }
        }
    }
}

/// Applies a rigid transformation to a body.
pub fn transform_body(b: &mut BodyDef, m: &DMat4) {
    for s in &mut b.shells {
        for e in &mut s.edges {
            e.start = m.transform_point3(e.start);
            e.end = m.transform_point3(e.end);
            transform_curve(&mut e.curve, m);
        }
        for f in &mut s.faces {
            transform_surface(&mut f.surface, m);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 10 x 10 x 10 mm cube is too long to inline; a single planar square face in an
    /// open shell exercises the whole chain.
    const SQUARE: &str = "ISO-10303-21;HEADER;FILE_SCHEMA(('CONFIG_CONTROL_DESIGN'));ENDSEC;DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));#2=CARTESIAN_POINT('',(1.,0.,0.));
#3=CARTESIAN_POINT('',(1.,1.,0.));#4=CARTESIAN_POINT('',(0.,1.,0.));
#5=VERTEX_POINT('',#1);#6=VERTEX_POINT('',#2);#7=VERTEX_POINT('',#3);#8=VERTEX_POINT('',#4);
#9=DIRECTION('',(1.,0.,0.));#10=DIRECTION('',(0.,1.,0.));#11=DIRECTION('',(0.,0.,1.));
#12=VECTOR('',#9,1.);#13=VECTOR('',#10,1.);
#14=LINE('',#1,#12);#15=LINE('',#2,#13);#16=LINE('',#4,#12);#17=LINE('',#1,#13);
#18=EDGE_CURVE('',#5,#6,#14,.T.);#19=EDGE_CURVE('',#6,#7,#15,.T.);
#20=EDGE_CURVE('',#8,#7,#16,.T.);#21=EDGE_CURVE('',#5,#8,#17,.T.);
#22=ORIENTED_EDGE('',*,*,#18,.T.);#23=ORIENTED_EDGE('',*,*,#19,.T.);
#24=ORIENTED_EDGE('',*,*,#20,.F.);#25=ORIENTED_EDGE('',*,*,#21,.F.);
#26=EDGE_LOOP('',(#22,#23,#24,#25));#27=FACE_OUTER_BOUND('',#26,.T.);
#28=AXIS2_PLACEMENT_3D('',#1,#11,#9);#29=PLANE('',#28);
#30=ADVANCED_FACE('',(#27),#29,.T.);#31=OPEN_SHELL('',(#30));
#32=SHELL_BASED_SURFACE_MODEL('sq',(#31));
#33=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.) );
#34=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#33)) REPRESENTATION_CONTEXT('','') );
#35=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#32,#28),#34);
ENDSEC;END-ISO-10303-21;";

    #[test]
    fn reads_square_in_metres() {
        let m = read_step(SQUARE.as_bytes()).unwrap();
        assert_eq!(m.bodies.len(), 1);
        let b = &m.bodies[0];
        assert_eq!(b.name, "sq");
        assert_eq!(b.face_count(), 1);
        assert_eq!(b.shells[0].edges.len(), 4);
        // metres -> millimetres
        let bb = b.vertex_bounds();
        assert!((bb.max.x - 1000.0).abs() < 1e-9);
        let l = &b.shells[0].faces[0].loops[0];
        assert!(l.outer);
        assert_eq!(l.edges.len(), 4);
    }
}
