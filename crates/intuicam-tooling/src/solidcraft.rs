//! Parametric SolidCraft models of the tools in a library: one command script per tool
//! (holder, insert pocket and insert) whose parameters are the dimensions a caliper takes
//! off the real tool, so measured values drop straight in.
//!
//! The scripts run with SolidCraft's own CLI (`solidcraft-cli run <script> --params-file
//! <measurements> --save <tool>.sc`), or open in the app, where the values are edited in
//! the parameter table. The CLI's `--params-file` sets parameters the script adds, so a
//! script is a template and the measurement file its values (SolidCraft
//! `docs/book/src/guide/parameters.md`, `solidcraft-cli --help`, 0.62).
//!
//! # Frame
//!
//! Plan view from above, tip pointing away from the shank, insert up, as the tool is (a
//! left hand is not mirrored):
//!
//! - `x` (`c`) across the shank, positive to the right; for an external tool this is the
//!   lathe's `+Z`, towards the tailstock (ISO 841);
//! - `y` (`s`) along the shank, from the tip towards the shank end;
//! - `z` up; the cutting edge plane is `z = 0` (ISO 5608:2012 §3.6.1: the corner height
//!   `h1` equals the shank height `h`, so the insert's top is flush with the shank's top).
//!
//! The origin is the **cutting corner** as a caliper finds it: `y = 0` is the tip (the
//! nose's foremost point) and `x = 0` the corner side's outermost point of the nose, so
//! the nose centre lies at `(±rε, rε)`. For a tool whose cutting edge angle is under 90°
//! (45° and either-hand holders, threading tools) the nose has no outermost point on the
//! corner side, and `x = 0` passes through the nose centre instead. This is the
//! `HolderBody::plan` frame (rows about the nose centre) moved by the nose radius.
//!
//! # What a model holds
//!
//! Only what a caliper or depth gauge takes off the tool's outside is a parameter:
//!
//! - the shank: `h`, `b`, `l1`, `f` (ISO 5610-1 symbols, as in [`HolderBody`]), the corner
//!   height `h1` and the head length `l2`;
//! - the head, an envelope from the tip back to `l2`: its front face `head_s` behind the
//!   tip; on each side, the edge's distance across from the corner at the front
//!   (`*_front`), at its outermost point (`*_max`) and the depth where it gets there
//!   (`*_full_at`); a side that keeps its front width for a while (a parting blade's
//!   reach) also has the depth where it starts to widen (`*_straight_to`);
//! - for a parting or threading tool, the insert's width, length and height.
//!
//! What a standard fixes is written in as numbers: an ISO 1832 insert's shape, inscribed
//! circle, thickness, corner radius and clearance from its code, its place from the
//! holder's ISO 5608 cutting edge angle, a threading form's 60° (ISO 68-1). The insert's
//! screw hole (`d1`, typical catalogue values) is a number too, **unverified**.

use crate::holder::HolderBody;
use crate::iso::{Hand, HolderSpec, InsertShape, InsertSpec};
use crate::library::ToolLibrary;
use crate::tool::{Tool, ToolKind};
use serde_json::{json, Value};
use std::fmt::Write as _;

/// The SolidCraft release the scripts are written for and checked against.
pub const SOLIDCRAFT_VERSION: &str = "0.62.0";

/// One parameter of a model.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelParam {
    /// Name in SolidCraft's parameter table.
    pub name: String,
    /// The default: a value in `unit`.
    pub value: f64,
    /// Its unit: every parameter is a length, `mm`.
    pub unit: &'static str,
    /// What it is and how to measure it.
    pub comment: String,
    /// A dimension to measure on the real tool (listed in the measurement file); the
    /// others follow from the ISO codes and are kept as they are.
    pub measured: bool,
}

impl ModelParam {
    fn expression(&self) -> String {
        if self.unit.is_empty() {
            fmt_num(self.value)
        } else {
            format!("{} {}", fmt_num(self.value), self.unit)
        }
    }
}

/// A tool's parametric model.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolModel {
    /// The tool's id in its library.
    pub id: String,
    /// The tool's display name.
    pub title: String,
    /// Parameters, in the order the script adds them.
    pub params: Vec<ModelParam>,
    commands: Vec<Value>,
}

/// Why a tool has no model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// The tool has no measured holder body.
    NoBody(String),
    /// An ISO code would not decode.
    Code(String),
    /// The tool kind is not modelled (drills, generic grooving tools).
    Kind(String),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoBody(id) => write!(f, "{id}: no holder body"),
            Self::Code(e) => write!(f, "{e}"),
            Self::Kind(id) => write!(f, "{id}: this kind of tool is not modelled"),
        }
    }
}

impl std::error::Error for ModelError {}

impl ToolModel {
    /// The parameter `name`.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&ModelParam> {
        self.params.iter().find(|p| p.name == name)
    }

    /// The SolidCraft command script (`{"commands": [...]}`), one command per line.
    #[must_use]
    pub fn script(&self) -> String {
        let mut out = String::from("{\"commands\":[\n");
        let all: Vec<Value> = self
            .params
            .iter()
            .map(|p| {
                let mut v = json!({
                    "name": p.name,
                    "expression": p.expression(),
                    "comment": p.comment,
                });
                if p.unit.is_empty() {
                    v["unit"] = json!("");
                }
                if p.measured {
                    v["favorite"] = json!(true);
                }
                json!({"command": "parameters.add", "params": v})
            })
            .chain(self.commands.iter().cloned())
            .collect();
        for (i, c) in all.iter().enumerate() {
            let sep = if i + 1 == all.len() { "" } else { "," };
            let _ = writeln!(out, " {c}{sep}");
        }
        out.push_str("]}\n");
        out
    }

    /// The measurement file for `solidcraft-cli --params-file`: every measured
    /// parameter with its current value (`{"NAME": "EXPR"}`), one per line.
    #[must_use]
    pub fn measurements(&self) -> String {
        let rows: Vec<String> = self
            .params
            .iter()
            .filter(|p| p.measured)
            .map(|p| format!("  {}: {}", json!(p.name), json!(p.expression())))
            .collect();
        format!("{{\n{}\n}}\n", rows.join(",\n"))
    }
}

/// Models of every tool of `library` that has a holder body, in library order; the
/// others are skipped.
#[must_use]
pub fn library_models(library: &ToolLibrary) -> Vec<ToolModel> {
    library
        .tools
        .iter()
        .filter_map(|t| tool_model(t).ok())
        .collect()
}

/// The insert's shape, fixed by its code (or, for a parting or threading tool, by the
/// measured blade).
enum InsertModel {
    /// An ISO 1832 insert: its corner angles walking counter-clockwise from the cutting
    /// corner, and the first edge's direction from `+x` (degrees).
    Iso {
        spec: InsertSpec,
        corners: Vec<f64>,
        start: f64,
        /// Typical screw-hole diameter `d1` (catalogue, unverified).
        hole: f64,
    },
    /// A parting blade's tip, `width` wide.
    Blade { width: f64 },
    /// A threading form of `angle` degrees; on an internal tool, whose plan runs along
    /// the axis, it points across the bar (towards `−x`, the bore wall).
    Thread { angle: f64, internal: bool },
}

/// The model of one tool.
///
/// # Errors
///
/// [`ModelError`] when the tool has no holder body, its codes do not decode, or its
/// kind is not modelled.
pub fn tool_model(tool: &Tool) -> Result<ToolModel, ModelError> {
    let body = tool
        .body()
        .ok_or_else(|| ModelError::NoBody(tool.id.clone()))?;
    let g = tool
        .geometry()
        .map_err(|e| ModelError::Code(e.to_string()))?;
    let (hand, insert, kapr) = match &tool.kind {
        ToolKind::Turning {
            insert,
            holder,
            internal,
            ..
        } => {
            let spec = InsertSpec::parse(insert).map_err(|e| ModelError::Code(e.to_string()))?;
            let h = HolderSpec::parse(holder).map_err(|e| ModelError::Code(e.to_string()))?;
            let e = spec.shape.included_angle_deg();
            let corners: Vec<f64> = match spec.shape {
                InsertShape::C
                | InsertShape::D
                | InsertShape::E
                | InsertShape::M
                | InsertShape::V => [e, 180.0 - e].repeat(2),
                InsertShape::S => vec![90.0; 4],
                InsertShape::T => vec![60.0; 3],
                // the trigon: six corners summing to 720°, three of them εr
                InsertShape::W => [e, 240.0 - e].repeat(3),
                _ => return Err(ModelError::Kind(tool.id.clone())),
            };
            let kapr = h.entering_angle_deg;
            // A side-cutting style's minor edge leaves the corner at κr' = 180 − κr − εr
            // from +x (CuttingGeometry::trail_direction_deg). An end-cutting style on a
            // boring bar, whose plan runs along the axis, takes κr from a feed along the
            // shank (−y): its major edge leaves at κr − 90° (ISO 5608:2012 Table 3).
            let start = if h.end_cutting && *internal {
                kapr - 90.0
            } else {
                180.0 - kapr - e
            };
            let hole = if spec.ic < 8.0 { 2.8 } else { 4.4 };
            (
                h.hand,
                InsertModel::Iso {
                    spec,
                    corners,
                    start,
                    hole,
                },
                kapr,
            )
        }
        ToolKind::Parting { width, .. } => {
            (Hand::Right, InsertModel::Blade { width: *width }, 90.0)
        }
        ToolKind::Threading {
            profile_angle_deg,
            internal,
            ..
        } => (
            Hand::Neutral,
            InsertModel::Thread {
                angle: *profile_angle_deg,
                internal: *internal,
            },
            90.0 - profile_angle_deg / 2.0,
        ),
        _ => return Err(ModelError::Kind(tool.id.clone())),
    };
    Ok(build(tool, body, hand, g.nose_radius, kapr, &insert))
}

/// The insert's sketch outline, the corners to round (pairs of line numbers), its
/// thickness, its draft (deg) and its screw hole `(x, y, d1)`.
type InsertParts = (
    Vec<[Value; 2]>,
    Vec<(usize, usize)>,
    Value,
    f64,
    Option<(f64, f64, f64)>,
);

/// One side of the head, in the corner frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Side {
    /// `c` of the side at the head's front.
    front: f64,
    /// Depth to which the side keeps its front width, when it does for a while (a
    /// parting blade's reach); `None` when it widens from the front.
    straight_to: Option<f64>,
    /// `c` of the side's outermost point.
    max: f64,
    /// Depth at which the side reaches it.
    full_at: f64,
}

fn build(
    tool: &Tool,
    body: &HolderBody,
    hand: Hand,
    re: f64,
    kapr: f64,
    insert: &InsertModel,
) -> ToolModel {
    // The nose has an outermost point on the corner side when κr ≥ 90° (its arc then
    // reaches the edge normal −x, or +x for a left hand); otherwise x = 0 is the nose
    // centre (see the module docs). Parting blades lead with their corner.
    let corner_side = matches!(insert, InsertModel::Blade { .. }) || kapr >= 90.0 - 1e-9;
    let mirror = hand == Hand::Left;
    let sig: f64 = match (corner_side, mirror) {
        (false, _) => 0.0,
        (true, false) => 1.0,
        (true, true) => -1.0,
    };
    let mut p = Vec::new();
    let mut add = |name: &str, value: f64, comment: String| {
        p.push(ModelParam {
            name: name.into(),
            value: round(value),
            unit: "mm",
            comment,
            measured: true,
        });
    };
    let corner = if sig == 0.0 {
        "the nose centre's line"
    } else {
        "the cutting corner"
    };
    add(
        "h",
        body.h,
        "Shank height h (ISO 5610-1): caliper over the shank's top and underside.".into(),
    );
    add(
        "b",
        body.b,
        "Shank width b (ISO 5610-1): caliper across the shank.".into(),
    );
    add(
        "h1",
        body.h,
        "Corner height h1: caliper from the shank's underside over the insert's top (ISO 5608:2012 §3.6.1: h1 = h).".into(),
    );
    add(
        "l1",
        body.l1,
        "Tool length l1 (ISO 5610-1): caliper from the tip to the shank's end.".into(),
    );
    add(
        "l2",
        body.l2 + re,
        "Head length l2: depth gauge from the tip back to the shoulder where the head steps into the plain shank.".into(),
    );
    add(
        "f",
        body.f + sig.abs() * re,
        format!("f (ISO 5610-1): caliper across from {corner} to the far side of the shank."),
    );
    let c_shift = sig * re; // corner-frame c = plan c + c_shift
    let (head_s, left, right) = head_sides(body, re, c_shift);
    add(
        "head_s",
        head_s,
        "Depth gauge from the tip back to the head's front face (0 when the head is flush with the tip).".into(),
    );
    for (name, side, word, outer) in [
        ("left", &left, "left", "leftmost"),
        ("right", &right, "right", "rightmost"),
    ] {
        add(
            &format!("{name}_front"),
            side.front,
            format!(
                "Caliper across the head's front from {corner} to its {word} edge; positive to the right of {corner} (towards the tailstock on an external tool), negative to the left."
            ),
        );
        if let Some(s) = side.straight_to {
            add(
                &format!("{name}_straight_to"),
                s,
                format!("Depth from the tip to where the head's {word} side starts to widen (keeps {name}_front until then)."),
            );
        }
        add(
            &format!("{name}_max"),
            side.max,
            format!(
                "Caliper across from {corner} to the head's {outer} point; signed as {name}_front."
            ),
        );
        add(
            &format!("{name}_full_at"),
            side.full_at,
            format!("Depth from the tip to where the head's {word} side reaches {name}_max (more than head_s)."),
        );
    }
    let mut cmds = Vec::new();
    // head: front edge left → right, down the right side, across at l2, up the left
    let mut pts: Vec<[String; 2]> = Vec::new();
    let side_pts = |name: &str, side: &Side| -> Vec<[String; 2]> {
        let mut v = vec![[format!("{name}_front"), "head_s".to_string()]];
        if side.straight_to.is_some() {
            v.push([format!("{name}_front"), format!("{name}_straight_to")]);
        }
        v.push([format!("{name}_max"), format!("{name}_full_at")]);
        v.push([format!("{name}_max"), "l2".to_string()]);
        v
    };
    pts.extend(side_pts("right", &right));
    let mut l = side_pts("left", &left);
    l.reverse();
    pts.extend(l);
    cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":"Head outline","offset":"h1 - h"}}));
    cmds.push(json!({"command":"sketch.line","params":{"points":pts,"closed":true}}));
    cmds.push(json!({"command":"sketch.finish","params":{}}));
    cmds.push(json!({"command":"solid.extrude","params":{"distance":"h","direction":"negative","name":"Head","body_name":"Holder"}}));
    let (lo, hi) = if mirror {
        ("-f", "b - f")
    } else {
        ("f - b", "f")
    };
    cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":"Shank outline","offset":"h1 - h"}}));
    cmds.push(
        json!({"command":"sketch.rectangle.two_point","params":{"p0":[lo,"l2"],"p1":[hi,"l1"]}}),
    );
    cmds.push(json!({"command":"sketch.finish","params":{}}));
    cmds.push(json!({"command":"solid.extrude","params":{"distance":"h","direction":"negative","operation":"join","targets":["Holder"],"name":"Shank"}}));

    // The insert. Its shape, size, corner radius and clearance are fixed by its code and
    // its place by the holder's style, so they are numbers here, not parameters.
    let mx = |v: f64| if mirror { -v } else { v };
    let num = |v: f64| json!(fmt_num(v));
    let (outline, fillets, depth, taper, hole): InsertParts = match insert {
        InsertModel::Iso {
            spec,
            corners,
            start,
            hole,
        } => {
            let e = corners[0];
            let bis = (start + e / 2.0).to_radians();
            let (ncx, ncy) = (sig.abs() * re, re);
            let k = re / (e / 2.0).to_radians().sin();
            let (px, py) = (ncx - k * bis.cos(), ncy - k * bis.sin());
            let rho = spec.ic / 2.0;
            let cot_half = |a: f64| 1.0 / (a / 2.0).to_radians().tan();
            let n = corners.len();
            let (mut x, mut y, mut dir) = (px, py, *start);
            let mut pts = Vec::with_capacity(n);
            for i in 0..n {
                pts.push([num(mx(x)), num(y)]);
                let next = corners[(i + 1) % n];
                let len = rho * (cot_half(corners[i]) + cot_half(next));
                x += len * dir.to_radians().cos();
                y += len * dir.to_radians().sin();
                dir += 180.0 - next;
            }
            let kc = rho / (e / 2.0).to_radians().sin();
            (
                pts,
                (0..n).map(|i| ((i + n - 1) % n + 1, i + 1)).collect(),
                num(spec.thickness),
                -spec.clearance_deg,
                Some((mx(px + kc * bis.cos()), py + kc * bis.sin(), *hole)),
            )
        }
        InsertModel::Blade { width } => {
            add(
                "w",
                *width,
                "Blade width: caliper across the parting insert's cutting edge.".into(),
            );
            add("ins_l", head_s + 3.0, "Caliper along the parting insert from the tip to its back end (unverified: 3 mm into the head).".into());
            add("s", 4.0, "Caliper over the parting insert's height from its top to its underside (unverified).".into());
            let (w, l) = (json!("w"), json!("ins_l"));
            (
                vec![
                    [num(0.0), num(0.0)],
                    [w.clone(), num(0.0)],
                    [w, l.clone()],
                    [num(0.0), l],
                ],
                vec![(4, 1), (1, 2)],
                json!("s"),
                0.0,
                None,
            )
        }
        InsertModel::Thread { angle, internal } => {
            // the 60° form (ISO 68-1), its tip rounded with the tool's tip radius
            let half = (angle / 2.0).to_radians();
            let tip = re - re / half.sin();
            let t = fmt_num(half.tan());
            let pts = if *internal {
                add("ins_l", left.front + 3.0, "Caliper across the threading insert from its tip (the bore wall side) to its back end (unverified: 3 mm into the bar).".into());
                add(
                    "s",
                    3.5,
                    "Caliper over the threading insert's thickness (unverified).".into(),
                );
                // pointing to −x, its tip touching x = 0, its front edge on y = 0
                let w = format!("(ins_l - ({}))*{t}", fmt_num(tip));
                vec![
                    [num(tip), json!(w.clone())],
                    [json!("ins_l"), num(0.0)],
                    [json!("ins_l"), json!(format!("2*{w}"))],
                ]
            } else {
                add("ins_l", head_s + 3.0, "Caliper along the threading insert from its tip to its back end (unverified: 3 mm into the head).".into());
                add(
                    "s",
                    3.5,
                    "Caliper over the threading insert's thickness (unverified).".into(),
                );
                // pointing to −y, its tip touching y = 0
                let w = format!("(ins_l - ({}))*{t}", fmt_num(tip));
                vec![
                    [num(0.0), num(tip)],
                    [json!(w.clone()), json!("ins_l")],
                    [json!(format!("-{w}")), json!("ins_l")],
                ]
            };
            (pts, vec![(3, 1)], json!("s"), 0.0, None)
        }
    };
    cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":"Insert outline"}}));
    cmds.push(json!({"command":"sketch.line","params":{"points":outline,"closed":true}}));
    for (a, b) in &fillets {
        cmds.push(json!({"command":"sketch.fillet","params":{"a":format!("l{a}"),"b":format!("l{b}"),"radius":fmt_num(re)}}));
    }
    cmds.push(json!({"command":"sketch.finish","params":{}}));
    cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Insert outline","distance":depth,"direction":"negative","operation":"cut","targets":["Holder"],"name":"Insert pocket"}}));
    let mut ex = json!({"sketch":"Insert outline","distance":depth,"direction":"negative","name":"Insert","body_name":"Insert"});
    if taper != 0.0 {
        ex["taper"] = json!(format!("{} deg", fmt_num(taper)));
    }
    cmds.push(json!({"command":"solid.extrude","params":ex}));
    if let Some((hx, hy, d1)) = hole {
        cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":"Insert hole"}}));
        cmds.push(json!({"command":"sketch.circle.center","params":{"center":[fmt_num(hx),fmt_num(hy)],"radius":fmt_num(d1/2.0)}}));
        cmds.push(json!({"command":"sketch.finish","params":{}}));
        cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Insert hole","distance":depth,"direction":"negative","operation":"cut","targets":["Insert"],"name":"Insert screw hole"}}));
    }
    cmds.push(
        json!({"command":"appearance.assign","params":{"bodies":["Holder"],"color":"#3a3f46"}}),
    );
    cmds.push(
        json!({"command":"appearance.assign","params":{"bodies":["Insert"],"color":"#d4a017"}}),
    );
    ToolModel {
        id: tool.id.clone(),
        title: tool.name.clone(),
        params: p,
        commands: cmds,
    }
}

/// The head's front depth and its two sides in the corner frame, from the measured
/// plan's rows ahead of the shank step: each side's front width, how far it keeps it
/// (only when that is more than 1 mm), its outermost point and the depth that reaches
/// it. Narrowing behind the outermost point is not kept, so the head is an envelope.
fn head_sides(body: &HolderBody, re: f64, c_shift: f64) -> (f64, Side, Side) {
    let rows: Vec<[f64; 3]> = body
        .plan
        .iter()
        .copied()
        .filter(|r| r[0] < body.l2 - 1e-9)
        .collect();
    let head_s = round(rows.first().map_or(0.0, |r| r[0]) + re).max(0.0);
    let side = |k: usize, sign: f64| -> Side {
        let pts: Vec<(f64, f64)> = rows.iter().map(|r| (r[0] + re, r[k] + c_shift)).collect();
        let Some(&(_, front)) = pts.first() else {
            return Side {
                front: 0.0,
                straight_to: None,
                max: 0.0,
                full_at: head_s + 1.0,
            };
        };
        let max = pts
            .iter()
            .map(|p| p.1 * sign)
            .fold(f64::NEG_INFINITY, f64::max)
            * sign;
        let full_at = pts
            .iter()
            .find(|p| (p.1 - max).abs() < 0.1)
            .map_or(head_s, |p| p.0);
        let straight = pts
            .iter()
            .take_while(|p| (p.1 - front).abs() < 0.3)
            .last()
            .map_or(head_s, |p| p.0);
        let full_at = round(full_at).max(head_s + 0.5);
        let straight_to =
            (straight > head_s + 1.0 && straight < full_at - 0.5).then(|| round(straight));
        Side {
            front: round(front),
            straight_to,
            max: round(max),
            full_at,
        }
    };
    (head_s, side(1, -1.0), side(2, 1.0))
}

fn round(v: f64) -> f64 {
    (v * 20.0).round() / 20.0
}

fn fmt_num(v: f64) -> String {
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 {
        "0".into()
    } else {
        format!("{r}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: ISO 5610-1 symbols and the library's photo-measured bodies (the
    // defaults until the owner's caliper values replace them); regression otherwise.
    #[test]
    fn defaults_are_the_library_bodies_in_the_corner_frame() {
        let lib = ToolLibrary::paulimot_12mm();
        let models = library_models(&lib);
        assert_eq!(models.len(), lib.tools.len());
        for m in &models {
            let body = lib.get(&m.id).unwrap().body().unwrap();
            let v = |n: &str| m.param(n).unwrap().value;
            assert_eq!(v("h"), body.h, "{}", m.id);
            assert_eq!(v("b"), body.b, "{}", m.id);
            assert_eq!(v("l1"), body.l1, "{}", m.id);
            // ISO 5608:2012 §3.6.1: the corner at the shank's height
            assert_eq!(v("h1"), body.h, "{}", m.id);
            // the head's depths run front to back and stay ahead of the shank
            for side in ["left", "right"] {
                let full = v(&format!("{side}_full_at"));
                assert!(v("head_s") < full && full < v("l2"), "{} {side}", m.id);
                if let Some(s) = m.param(&format!("{side}_straight_to")) {
                    assert!(v("head_s") < s.value && s.value < full, "{} {side}", m.id);
                }
            }
        }
    }

    // The owner's rule: what a standard fixes is no parameter, and every parameter is a
    // length to measure on the tool's outside.
    #[test]
    fn every_parameter_is_a_measured_length() {
        for m in library_models(&ToolLibrary::paulimot_12mm()) {
            for p in &m.params {
                assert_eq!(p.unit, "mm", "{} {}", m.id, p.name);
                assert!(p.measured, "{} {}", m.id, p.name);
            }
            let script: Value = serde_json::from_str(&m.script()).unwrap();
            let adds = script["commands"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["command"] == "parameters.add")
                .count();
            assert_eq!(adds, m.params.len());
            let sheet: serde_json::Map<String, Value> =
                serde_json::from_str(&m.measurements()).unwrap();
            assert_eq!(sheet.len(), m.params.len());
        }
    }

    // The 3 mm blade of QA1212R-03 keeps its width to its reach (#207): the model's
    // blade side runs straight until it widens.
    #[test]
    fn the_parting_blade_keeps_its_width_to_its_reach() {
        let m = tool_model(ToolLibrary::paulimot_12mm().get("qa-1212").unwrap()).unwrap();
        let s = m.param("right_straight_to").unwrap().value;
        assert!((s - 9.6).abs() < 0.6, "{s}");
        assert_eq!(m.param("w").unwrap().value, 3.0);
    }
}
