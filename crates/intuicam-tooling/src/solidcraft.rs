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
//! - `y` along the shank: the tip at `y = 0`, the shank towards `−y` (so that seen from
//!   above, tip up, `+x` is on the right); depths `s` behind the tip are `y = −s`;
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
use std::collections::BTreeMap;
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

/// Reads a measurement file (`{"name": "12.3 mm"}`, as [`ToolModel::measurements`]
/// writes it) into values in mm.
///
/// # Errors
///
/// When it is not such a JSON object, or a value is not a number in mm.
pub fn parse_measurements(text: &str) -> Result<BTreeMap<String, f64>, String> {
    let map: serde_json::Map<String, Value> =
        serde_json::from_str(text).map_err(|e| e.to_string())?;
    map.into_iter()
        .map(|(k, v)| {
            let s = match &v {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                _ => return Err(format!("{k}: not a length")),
            };
            let num = s.strip_suffix("mm").unwrap_or(&s).trim();
            num.parse::<f64>()
                .map(|x| (k.clone(), x))
                .map_err(|_| format!("{k}: {s} is not a length in mm"))
        })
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

/// A holder body's caliper measurements turned into the planner's collision plan: the
/// head and shank outline of [`HolderBody::plan`], rows `[s, c_lo, c_hi]` about the
/// insert's nose centre, from the same parameters the SolidCraft model takes (the
/// measurement file's values over the defaults).
///
/// Seen from above only: the head's front at `head_s`, each side's straight run,
/// shoulder and neck radius (`*_straight_to`, `*_shoulder_c`, `*_neck_r`), its widest
/// point (`*_max` at `*_full_at`), the step into the shank at `l2` with its radius
/// (`*_step_r`), and the shank to `l1`. The radii are kept as polylines through their
/// arcs; a `seat_inset` front face is left square, which only makes the plan a little
/// larger: it stays an envelope. Heights (`h1`, `head_h`, `head_d`, the clamp) do not
/// enter the plan.
///
/// # Errors
///
/// As [`tool_model`].
pub fn measured_body(
    tool: &Tool,
    measured: &BTreeMap<String, f64>,
    source: &str,
) -> Result<HolderBody, ModelError> {
    let m = tool_model_measured(tool, measured)?;
    let v = |n: &str| m.param(n).map(|q| q.value);
    let g = |n: &str| v(n).unwrap_or(0.0);
    let re = tool.nose_radius();
    let (hand, corner_side) = match &tool.kind {
        ToolKind::Turning { holder, .. } => {
            let h = HolderSpec::parse(holder).map_err(|e| ModelError::Code(e.to_string()))?;
            (h.hand, h.entering_angle_deg >= 90.0 - 1e-9)
        }
        ToolKind::Parting { .. } => (Hand::Right, true),
        _ => return Err(ModelError::Kind(tool.id.clone())),
    };
    let sig: f64 = match (corner_side, hand == Hand::Left) {
        (false, _) => 0.0,
        (true, false) => 1.0,
        (true, true) => -1.0,
    };
    let (b, f, l1, l2) = (g("b"), g("f"), g("l1"), g("l2"));
    let (shank_lo, shank_hi) = if hand == Hand::Left {
        (-f, b - f)
    } else {
        (f - b, f)
    };
    // one side as a polyline (depth, x) in the corner frame; `out` is +1 for the right
    // side (+x), −1 for the left
    let side = |name: &str, out: f64, edge: f64| -> Vec<(f64, f64)> {
        let n = |k: &str| v(&format!("{name}_{k}"));
        let front = g(&format!("{name}_front"));
        let max = g(&format!("{name}_max"));
        let mut pts = vec![(g("head_s"), front)];
        if let Some(st) = n("straight_to") {
            let c = n("shoulder_c");
            match n("neck_r") {
                Some(r) if r > 0.0 => {
                    pts.push((st - r, front));
                    for k in 1..=8 {
                        let t = f64::from(k) * std::f64::consts::FRAC_PI_2 / 8.0;
                        pts.push((st - r + r * t.sin(), front + out * (r - r * t.cos())));
                    }
                }
                _ => pts.push((st, front)),
            }
            if let Some(c) = c {
                pts.push((st, c));
            }
        }
        pts.push((g(&format!("{name}_full_at")), max));
        pts.push((l2, max));
        // the step into the shank, with its radius when the head stands out
        match n("step_r") {
            Some(r) if (max - edge) * out >= r - 1e-9 => {
                pts.push((l2, edge + out * r));
                for k in 1..=8 {
                    let t = f64::from(k) * std::f64::consts::FRAC_PI_2 / 8.0;
                    pts.push((l2 + r - r * t.cos(), edge + out * (r - r * t.sin())));
                }
            }
            _ => pts.push((l2, edge)),
        }
        pts.push((l1, edge));
        pts
    };
    let left = side("left", -1.0, shank_lo);
    let right = side("right", 1.0, shank_hi);
    // x of a side just before (`after` false) or just after a depth
    let at = |pts: &[(f64, f64)], d: f64, after: bool| -> f64 {
        let eps = 1e-9;
        if after {
            if let Some(p) = pts.iter().rev().find(|p| (p.0 - d).abs() < eps) {
                return p.1;
            }
        } else if let Some(p) = pts.iter().find(|p| (p.0 - d).abs() < eps) {
            return p.1;
        }
        for w in pts.windows(2) {
            let (a, c) = (w[0], w[1]);
            if a.0 <= d && d <= c.0 && c.0 - a.0 > eps {
                return a.1 + (d - a.0) / (c.0 - a.0) * (c.1 - a.1);
            }
        }
        pts.last().map_or(0.0, |p| p.1)
    };
    let mut depths: Vec<f64> = left.iter().chain(&right).map(|p| p.0).collect();
    depths.sort_by(f64::total_cmp);
    depths.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let row = |d: f64, lo: f64, hi: f64| [d - re, lo - sig * re, hi - sig * re];
    let mut plan: Vec<[f64; 3]> = Vec::new();
    for (i, &d) in depths.iter().enumerate() {
        let before = (at(&left, d, false), at(&right, d, false));
        let after = (at(&left, d, true), at(&right, d, true));
        if i > 0 {
            plan.push(row(d, before.0, before.1));
        }
        if i == 0 || (after.0 - before.0).abs() > 1e-9 || (after.1 - before.1).abs() > 1e-9 {
            plan.push(row(d, after.0, after.1));
        }
    }
    for r in &mut plan {
        for x in r.iter_mut() {
            *x = (*x * 1e4).round() / 1e4;
        }
    }
    Ok(HolderBody {
        h: g("h"),
        b,
        f: f - sig.abs() * re,
        l1,
        l2: l2 - re,
        source: source.into(),
        plan,
    })
}

/// The model of one tool.
///
/// # Errors
///
/// [`ModelError`] when the tool has no holder body, its codes do not decode, or its
/// kind is not modelled.
pub fn tool_model(tool: &Tool) -> Result<ToolModel, ModelError> {
    tool_model_measured(tool, &BTreeMap::new())
}

/// The model of one tool with measured values: each entry of `measured` (mm) replaces
/// the default of the parameter it names. A name that is not a default parameter turns
/// on an optional feature, see [`OPTIONAL_PARAMS`]; other names are ignored.
///
/// # Errors
///
/// As [`tool_model`].
pub fn tool_model_measured(
    tool: &Tool,
    measured: &BTreeMap<String, f64>,
) -> Result<ToolModel, ModelError> {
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
    Ok(build(
        tool,
        body,
        hand,
        g.nose_radius,
        kapr,
        &insert,
        measured,
    ))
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
    ov: &BTreeMap<String, f64>,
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
            value: ov.get(name).copied().unwrap_or_else(|| round(value)),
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
    let (head_s, mut left, mut right) = head_sides(body, re, c_shift);
    for (name, side) in [("left", &mut left), ("right", &mut right)] {
        // a measurement file decides whether a side has a straight stretch
        if !ov.is_empty() {
            side.straight_to = ov.get(&format!("{name}_straight_to")).copied();
        }
    }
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
    // a parameter's value as the script will hold it (measured, else the default)
    let value = |name: &str| {
        let default = match name {
            "l2" => body.l2 + re,
            "left_full_at" => left.full_at,
            "right_full_at" => right.full_at,
            "left_front" => left.front,
            "right_front" => right.front,
            _ => f64::NAN,
        };
        ov.get(name).copied().unwrap_or_else(|| round(default))
    };
    let mut cmds = Vec::new();
    // head: front edge left → right, down the right side, across at l2, up the left
    let mut pts: Vec<[String; 2]> = Vec::new();
    let side_pts = |name: &str, side: &Side| -> Vec<[String; 2]> {
        let mut v = vec![[format!("{name}_front"), "head_s".to_string()]];
        if side.straight_to.is_some() {
            v.push([format!("{name}_front"), format!("{name}_straight_to")]);
            if ov.contains_key(&format!("{name}_shoulder_c")) {
                v.push([format!("{name}_shoulder_c"), format!("{name}_straight_to")]);
            }
        }
        v.push([format!("{name}_max"), format!("{name}_full_at")]);
        // a side that reaches its max only at the shoulder (straight sides, no step) has
        // no stretch at full width; a second point there would be a zero-length line,
        // which SolidCraft refuses
        if value(&format!("{name}_full_at")) < value("l2") - 1e-9 {
            v.push([format!("{name}_max"), "l2".to_string()]);
        }
        v
    };
    pts.extend(side_pts("right", &right));
    let mut l = side_pts("left", &left);
    // chamfers that meet in a point at the front (no flat front face): one point there
    if (value("left_front") - value("right_front")).abs() < 1e-9 && left.straight_to.is_none() {
        l.remove(0);
    }
    l.reverse();
    pts.extend(l);
    cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":"Head outline","offset":"h - h1"}}));
    cmds.push(json!({"command":"sketch.line","params":{"points":pts,"closed":true}}));
    cmds.push(json!({"command":"sketch.finish","params":{}}));
    // a blade whose front section is deeper than the shank hangs below its underside
    let head_depth = if ov.contains_key("head_d") {
        "head_d"
    } else {
        "h"
    };
    cmds.push(json!({"command":"solid.extrude","params":{"distance":head_depth,"direction":"negative","name":"Head","body_name":"Holder"}}));
    let (lo, hi) = if mirror {
        ("-f", "b - f")
    } else {
        ("f - b", "f")
    };
    cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":"Shank outline","offset":"h - h1"}}));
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
            if let Some(&inset) = ov.get("seat_inset") {
                add(
                    "seat_inset",
                    inset,
                    "How far the insert's front cutting edge stands proud of the holder body: the body's front face follows that edge's angle this far behind it.".into(),
                );
                // The body's corner: the insert's sharp corner moved in along the
                // bisector by inset/sin(εr/2), so both edges move in by the inset.
                let w = 1.0 / (e / 2.0).to_radians().sin();
                let v = |deg: f64| (deg.to_radians().cos(), deg.to_radians().sin());
                let (bx, by) = v(start + e / 2.0);
                let corner = |t: f64, (ux, uy): (f64, f64), o: f64, (nx, ny): (f64, f64)| {
                    let x = px + t * ux + o * nx;
                    let y = py + t * uy + o * ny;
                    let xe = format!("{} + seat_inset*{}", fmt_num(x), fmt_num(w * bx));
                    let ye = format!("{} + seat_inset*{}", fmt_num(y), fmt_num(w * by));
                    [
                        json!(if mirror { format!("-({xe})") } else { xe }),
                        json!(ye),
                    ]
                };
                // what stands in front of the front edge's line, across the whole head;
                // the corner side is the measured side line itself (right_*/left_*)
                for (k, (dir, normal, from, to)) in [(*start, start - 90.0, -40.0, 60.0)]
                    .into_iter()
                    .enumerate()
                {
                    let (u, nv) = (v(dir), v(normal));
                    let quad = vec![
                        corner(from, u, 0.0, nv),
                        corner(to, u, 0.0, nv),
                        corner(to, u, 40.0, nv),
                        corner(from, u, 40.0, nv),
                    ];
                    let name = format!("Seat edge {}", k + 1);
                    cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":name,"offset":"h - h1 + 1 mm"}}));
                    cmds.push(
                        json!({"command":"sketch.line","params":{"points":quad,"closed":true}}),
                    );
                    cmds.push(json!({"command":"sketch.finish","params":{}}));
                    cmds.push(json!({"command":"solid.extrude","params":{"sketch":name,"distance":"h + 2 mm","direction":"negative","operation":"cut","targets":["Holder"],"name":format!("Body along insert edge {}", k + 1)}}));
                }
            }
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
    let tilted = matches!(insert, InsertModel::Blade { .. }) && ov.contains_key("ins_low");
    if tilted {
        tilted_blade(&mut p, &mut cmds, ov, mirror);
    } else {
        cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Insert outline","distance":depth,"direction":"negative","operation":"cut","targets":["Holder"],"name":"Insert pocket"}}));
        let mut ex = json!({"sketch":"Insert outline","distance":depth,"direction":"negative","name":"Insert","body_name":"Insert"});
        if taper != 0.0 {
            ex["taper"] = json!(format!("{} deg", fmt_num(taper)));
        }
        cmds.push(json!({"command":"solid.extrude","params":ex}));
    }
    if let Some((hx, hy, d1)) = hole {
        cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":"Insert hole"}}));
        cmds.push(json!({"command":"sketch.circle.center","params":{"center":[fmt_num(hx),fmt_num(hy)],"radius":fmt_num(d1/2.0)}}));
        cmds.push(json!({"command":"sketch.finish","params":{}}));
        cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Insert hole","distance":depth,"direction":"negative","operation":"cut","targets":["Insert"],"name":"Insert screw hole"}}));
    }
    optional_features(&mut p, &mut cmds, ov, mirror, hole);
    cmds.push(
        json!({"command":"appearance.assign","params":{"bodies":["Holder"],"color":"#3a3f46"}}),
    );
    cmds.push(
        json!({"command":"appearance.assign","params":{"bodies":["Insert"],"color":"#d4a017"}}),
    );
    // the sketches stay in the history but out of the picture
    cmds.push(
        json!({"command":"browser.visibility","params":{"visible":false,"folder":"sketches"}}),
    );
    for c in &mut cmds {
        flip_y(c);
    }
    ToolModel {
        id: tool.id.clone(),
        title: tool.name.clone(),
        params: p,
        commands: cmds,
    }
}

/// The plan is worked out with `s` running from the tip towards the shank; in the model
/// the shank runs towards `−y`, so that seen from above (`+z`), tip up, `+x` is on the
/// right as on the real tool. Negates the `y` of every point a command places.
/// The tilt of a parting insert that leans front up in its blade, from what a caliper
/// takes: `ins_l`·tan t + `s`·cos t = `h1` − `ins_low` + `up` (the drop from the tip's
/// top to the insert's lowest point, its back bottom edge, with the body's top `up`
/// above the line through the tip when the cutting land is stepped down). Solved by
/// fixed-point iteration on t = atan((c − s·cos t)/`ins_l`), which contracts fast for a
/// long, thin insert.
fn tilt_expression(up: &str) -> String {
    let c = format!("(h1 - ins_low + {up})");
    let mut t = format!("atan(({c} - s) / ins_l)");
    for _ in 0..4 {
        t = format!("atan(({c} - s * cos({t})) / ins_l)");
    }
    t
}

/// The chip step's height when `ins_step_at` is measured (0.3 mm, unverified, unless
/// `ins_step_h` is), else none.
fn insert_step(ov: &BTreeMap<String, f64>) -> &'static str {
    if !ov.contains_key("ins_step_at") {
        "0 mm"
    } else if ov.contains_key("ins_step_h") {
        "ins_step_h"
    } else {
        "0.3 mm"
    }
}

/// A parting insert that leans front up by `ins_tilt`, seen from the side: its front
/// face square to the blade (vertical), top and underside at the tilt, back face square
/// to them; tip on top at the origin. A cutting land `ins_step_at` long may sit a step
/// lower than the rest of the top. Its pocket clears the blade above its underside.
fn tilted_blade(
    p: &mut Vec<ModelParam>,
    cmds: &mut Vec<Value>,
    ov: &BTreeMap<String, f64>,
    mirror: bool,
) {
    let mut add = |name: &str, comment: &str| {
        p.push(ModelParam {
            name: name.into(),
            value: ov[name],
            unit: "mm",
            comment: comment.into(),
            measured: true,
        });
    };
    add("ins_low", "Height of the parting insert's lowest point, its back bottom edge, above the shank's underside.");
    if ov.contains_key("ins_step_at") {
        add(
            "ins_step_at",
            "From the tip back to the small step up on the parting insert's top.",
        );
        if ov.contains_key("ins_step_h") {
            add(
                "ins_step_h",
                "Height of the step up on the parting insert's top.",
            );
        }
    }
    let up = insert_step(ov);
    // derived, not measured: follows the measured heights
    cmds.push(json!({"command":"parameters.add","params":{"name":"ins_tilt","expression":tilt_expression(up),"comment":"Tilt of the parting insert, front up, from h1, ins_low, s and ins_l (derived, not measured)."}}));
    // side view on YZ in the final frame: sketch x = world y = -(depth behind the tip);
    // the body drawn with its top `up` above the tip's line, the land cut down after
    let z = |e: &str| format!("{e} + {up}");
    let pts = json!([
        ["0", z("0 mm")],
        ["-ins_l", z("-ins_l * tan(ins_tilt)")],
        [
            "-(ins_l - s * sin(ins_tilt))",
            z("-(ins_l * tan(ins_tilt) + s * cos(ins_tilt))")
        ],
        ["0", z("-s / cos(ins_tilt)")]
    ]);
    let pocket = json!([
        ["1 mm", z("-s / cos(ins_tilt) + 1 mm * tan(ins_tilt)")],
        [
            "-(ins_l - s * sin(ins_tilt))",
            z("-(ins_l * tan(ins_tilt) + s * cos(ins_tilt))")
        ],
        ["-ins_l", z("-ins_l * tan(ins_tilt)")],
        ["-ins_l", "10 mm".to_string()],
        ["1 mm", "10 mm".to_string()]
    ]);
    let off = if mirror { "-w / 2" } else { "w / 2" };
    for (name, pts) in [("Insert pocket side", pocket), ("Insert side", pts)] {
        cmds.push(json!({"command":"sketch.create","params":{"plane":"YZ","name":name,"offset":off,"_final_frame":true}}));
        cmds.push(json!({"command":"sketch.line","params":{"points":pts,"closed":true,"_final_frame":true}}));
        cmds.push(json!({"command":"sketch.finish","params":{}}));
    }
    cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Insert pocket side","distance":"w","direction":"symmetric","operation":"cut","targets":["Holder"],"name":"Insert pocket"}}));
    cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Insert side","distance":"w","direction":"symmetric","name":"Insert","body_name":"Insert"}}));
    if ov.contains_key("ins_step_at") {
        // the cutting land, ahead of the step, lies on the line through the tip
        let land = json!([
            ["1 mm", "1 mm * tan(ins_tilt)"],
            ["-ins_step_at", "-ins_step_at * tan(ins_tilt)"],
            ["-ins_step_at", "5 mm"],
            ["1 mm", "5 mm"]
        ]);
        cmds.push(json!({"command":"sketch.create","params":{"plane":"YZ","name":"Insert land","offset":off,"_final_frame":true}}));
        cmds.push(json!({"command":"sketch.line","params":{"points":land,"closed":true,"_final_frame":true}}));
        cmds.push(json!({"command":"sketch.finish","params":{}}));
        cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Insert land","distance":"w + 1 mm","direction":"symmetric","operation":"cut","targets":["Insert"],"name":"Insert cutting land"}}));
    }
}

fn flip_y(c: &mut Value) {
    fn neg(v: &mut Value) {
        *v = match v.take() {
            Value::Number(n) => json!(-n.as_f64().unwrap_or(0.0)),
            Value::String(s) => match s.trim().parse::<f64>() {
                Ok(x) => json!(fmt_num(-x)),
                Err(_) => json!(format!("-({s})")),
            },
            other => other,
        };
    }
    let flip_point = |p: &mut Value| {
        if let Some(y) = p.get_mut(1) {
            neg(y);
        }
    };
    let params = &mut c["params"];
    // commands already in the final frame (side-view sketches on YZ) are left alone
    if let Some(m) = params.as_object_mut() {
        if m.remove("_final_frame").is_some() {
            return;
        }
    }
    for key in ["p0", "p1", "center", "base"] {
        if let Some(p) = params.get_mut(key) {
            flip_point(p);
        }
    }
    for key in ["points", "edges"] {
        if let Some(Value::Array(ps)) = params.get_mut(key) {
            ps.iter_mut().for_each(flip_point);
        }
    }
}

/// Optional measured features, each turned on by naming its parameter in the
/// measurement file:
///
/// - `head_h`, `head_step`: the top steps down to `head_h` (from the underside) ahead of
///   `head_step`, measured from the shank's end;
/// - `right_step_r`, `left_step_r`: the radius in the inside corner where the head
///   steps into the shank on that side;
/// - `seat_inset` (ISO inserts): the body's front face follows the insert's front
///   cutting edge this far behind it (the corner side is the measured side line);
/// - `right_shoulder_c`, `left_shoulder_c` (with `*_straight_to`): a flat shoulder
///   across from the blade at `*_straight_to` out to this `c`, then the chamfer to
///   `*_max`; `right_neck_r`, `left_neck_r`: the radius between blade and shoulder;
/// - `h_screw` (with `screw_d`, default 4 mm, unverified): the insert's clamp screw head,
///   its top `h_screw` above the shank's underside;
/// - `head_d` (parting blades): the head is this deep from the shank's top, hanging
///   below the underside back to `l2`, where the underside steps down with a radius;
/// - [`CLAMP_PARAMS`] (parting blades, all ten together): the top clamp;
/// - `v_at` (with `v_d`, default 0.5 mm, unverified): a 90° locating V groove across
///   the head's top, its bottom `v_at` behind the tip and `v_d` deep;
/// - `ins_low` (parting blades): the insert leans front up; this is the height of its
///   lowest point (back bottom edge) above the shank's underside, and the tilt follows
///   from it with `h1`, `s` and `ins_l`; `ins_step_at` (with `ins_step_h`, default
///   0.3 mm, unverified): the cutting land at the tip lies this step below the rest of
///   the insert's top, and ends `ins_step_at` behind the tip.
pub const OPTIONAL_PARAMS: [&str; 27] = [
    "right_shoulder_c",
    "left_shoulder_c",
    "right_neck_r",
    "left_neck_r",
    "seat_inset",
    "head_h",
    "head_step",
    "right_step_r",
    "left_step_r",
    "h_screw",
    "screw_d",
    "head_d",
    "clamp_in",
    "clamp_gap",
    "clamp_c",
    "clamp_nose_w",
    "clamp_w",
    "clamp_h",
    "clamp_to",
    "slope_to",
    "nose_to",
    "nose_h",
    "v_at",
    "v_d",
    "ins_low",
    "ins_step_at",
    "ins_step_h",
];

fn optional_features(
    p: &mut Vec<ModelParam>,
    cmds: &mut Vec<Value>,
    ov: &BTreeMap<String, f64>,
    mirror: bool,
    hole: Option<(f64, f64, f64)>,
) {
    let v = |p: &[ModelParam], n: &str| p.iter().find(|q| q.name == n).map_or(0.0, |q| q.value);
    let add = |p: &mut Vec<ModelParam>, name: &str, value: f64, comment: &str| {
        p.push(ModelParam {
            name: name.into(),
            value,
            unit: "mm",
            comment: comment.into(),
            measured: true,
        });
    };
    if let (Some(&hh), Some(&hs)) = (ov.get("head_h"), ov.get("head_step")) {
        add(
            p,
            "head_h",
            hh,
            "Height of the head's top above the shank's underside, ahead of head_step.",
        );
        add(
            p,
            "head_step",
            hs,
            "From the shank's end forward to where its top steps down to head_h.",
        );
        cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":"Head top step","offset":"head_h - h1"}}));
        cmds.push(json!({"command":"sketch.rectangle.two_point","params":{"p0":["-f - 30","-10"],"p1":["f + 30","l1 - head_step"]}}));
        cmds.push(json!({"command":"sketch.finish","params":{}}));
        cmds.push(json!({"command":"solid.extrude","params":{"distance":"h - head_h + 1 mm","direction":"positive","operation":"cut","targets":["Holder"],"name":"Head top"}}));
    }
    let (b, f, l2, h, h1) = (v(p, "b"), v(p, "f"), v(p, "l2"), v(p, "h"), v(p, "h1"));
    let (lo, hi) = if mirror { (-f, b - f) } else { (f - b, f) };
    for (side, x, outside) in [
        ("right", hi, v(p, "right_max") > hi + 1e-6),
        ("left", lo, v(p, "left_max") < lo - 1e-6),
    ] {
        let name = format!("{side}_step_r");
        if let Some(&r) = ov.get(&name) {
            add(p, &name, r, &format!("Radius in the inside corner where the head's {side} side steps into the shank."));
            if outside {
                // the inside vertical edge at the shoulder; a pick follows its edge
                cmds.push(json!({"command":"solid.fillet","params":{"body":"Holder","edges":[[x, l2, h / 2.0 - h1]],"radius":name,"name":format!("{side} shoulder radius")}}));
            }
        }
    }
    if let Some(&hd) = ov.get("head_d") {
        add(
            p,
            "head_d",
            hd,
            "Height of the deeper front section, from its underside to the shank's top; it runs back to l2.",
        );
        // the underside steps down at l2 with a radius as deep as the step (unverified
        // shape: a quarter round), across the shank's width
        let r = hd - h;
        if r > 0.05 {
            cmds.push(json!({"command":"solid.fillet","params":{"body":"Holder","edges":[[(lo + hi) / 2.0, l2, -h1]],"radius":"(head_d - h) * 0.99","name":"Underside step radius"}}));
        }
    }
    for side in ["right", "left"] {
        let sc = format!("{side}_shoulder_c");
        if let Some(&c) = ov.get(&sc) {
            add(p, &sc, c, &format!("Across from the cutting corner to where the flat shoulder behind the blade on the {side} side meets its chamfer (the shoulder lies at {side}_straight_to)."));
        }
        let nr = format!("{side}_neck_r");
        if let (Some(&r), Some(&st)) = (ov.get(&nr), ov.get(&format!("{side}_straight_to"))) {
            add(p, &nr, r, &format!("Radius in the inside corner between the blade and the shoulder on the {side} side."));
            let x = v(p, &format!("{side}_front"));
            cmds.push(json!({"command":"solid.fillet","params":{"body":"Holder","edges":[[x, st, h / 2.0 - h1]],"radius":nr,"name":format!("{side} neck radius")}}));
        }
    }
    if let Some(&at) = ov.get("v_at") {
        add(
            p,
            "v_at",
            at,
            "From the tip back to the bottom of the locating V groove across the head's top.",
        );
        let d = if let Some(&d) = ov.get("v_d") {
            add(p, "v_d", d, "Depth of the locating V groove.");
            "v_d"
        } else {
            // a 90° V, 0.5 mm deep: unverified, from the photo
            "0.5 mm"
        };
        let top = if ov.contains_key("head_h") {
            "head_h - h1"
        } else {
            "h - h1"
        };
        let y = |e: String| format!("-({e})");
        let v = json!([
            [y(format!("v_at - {d}")), top],
            [y("v_at".into()), format!("{top} - {d}")],
            [y(format!("v_at + {d}")), top],
            [y(format!("v_at + {d}")), format!("{top} + 1 mm")],
            [y(format!("v_at - {d}")), format!("{top} + 1 mm")]
        ]);
        cmds.push(json!({"command":"sketch.create","params":{"plane":"YZ","name":"Locating V","_final_frame":true}}));
        cmds.push(json!({"command":"sketch.line","params":{"points":v,"closed":true,"_final_frame":true}}));
        cmds.push(json!({"command":"sketch.finish","params":{}}));
        cmds.push(json!({"command":"solid.extrude","params":{"distance":"80 mm","direction":"symmetric","operation":"cut","targets":["Holder"],"name":"Locating V groove"}}));
    }
    if CLAMP_PARAMS.iter().all(|n| ov.contains_key(*n)) && ov.contains_key("right_straight_to") {
        clamp(p, cmds, ov, &add);
    }
    if let (Some(&hs), Some((hx, hy, _))) = (ov.get("h_screw"), hole) {
        add(
            p,
            "h_screw",
            hs,
            "Height of the clamp screw's head above the shank's underside.",
        );
        // a typical M2.5 clamp screw head, unverified, unless measured
        let d = if let Some(&d) = ov.get("screw_d") {
            add(p, "screw_d", d, "Clamp screw head diameter.");
            json!("screw_d")
        } else {
            json!("4 mm")
        };
        cmds.push(json!({"command":"solid.cylinder","params":{"diameter":d,"height":"h_screw - h1","base":[fmt_num(hx),fmt_num(hy),"0"],"operation":"new","body_name":"Screw","name":"Clamp screw"}}));
        cmds.push(
            json!({"command":"appearance.assign","params":{"bodies":["Screw"],"color":"#8a8f96"}}),
        );
    }
}

/// Adds one measured parameter (name, value, comment).
type AddParam = dyn Fn(&mut Vec<ModelParam>, &str, f64, &str);

/// The measured names of a parting blade's top clamp (see [`OPTIONAL_PARAMS`]).
pub const CLAMP_PARAMS: [&str; 10] = [
    "clamp_in",
    "clamp_gap",
    "clamp_c",
    "clamp_nose_w",
    "clamp_w",
    "clamp_h",
    "clamp_to",
    "slope_to",
    "nose_to",
    "nose_h",
];

/// A parting blade's top clamp, a separate body: seen from above a nose over the
/// insert, the blade's inside radius and chamfer, then a wide block; seen from the
/// side a flat top that slopes down to the nose and a chamfer at the back. It sits
/// on the head's top (`head_h`, else the shank's top) and is cut clear of the insert.
fn clamp(
    p: &mut Vec<ModelParam>,
    cmds: &mut Vec<Value>,
    ov: &BTreeMap<String, f64>,
    add: &AddParam,
) {
    let notes = [
        (
            "clamp_in",
            "Across from the head's left side in to the clamp's left side.",
        ),
        (
            "clamp_nose_w",
            "Width of the clamp's nose, the narrow part over the insert.",
        ),
        ("clamp_w", "Width of the clamp's wide block."),
        (
            "clamp_gap",
            "Gap between the head's top and the clamp's underside.",
        ),
        ("clamp_c", "Chamfer on the clamp's back top edge."),
        (
            "clamp_h",
            "Height of the clamp's top above the shank's underside.",
        ),
        ("clamp_to", "From the tip back to the clamp's back end."),
        (
            "slope_to",
            "From the tip back to where the clamp's top starts to slope down to the nose.",
        ),
        (
            "nose_to",
            "From the tip back to the front of the clamp's nose.",
        ),
        (
            "nose_h",
            "Height of the nose's front top edge above the shank's underside.",
        ),
    ];
    for (n, c) in notes {
        add(p, n, ov[n], c);
    }
    let base = if ov.contains_key("head_h") {
        "head_h - h1 + clamp_gap"
    } else {
        "h - h1 + clamp_gap"
    };
    let l = "left_front + clamp_in";
    let nr = "left_front + clamp_in + clamp_nose_w";
    let wr = "left_front + clamp_in + clamp_w";
    // the wide block's right side meets the blade's chamfer line, which runs from
    // (right_shoulder_c or the neck, right_straight_to) to (right_max, right_full_at)
    let sc = if ov.contains_key("right_shoulder_c") {
        "right_shoulder_c"
    } else {
        "right_front"
    };
    let chamfer_y = format!(
        "right_straight_to + ({wr} - {sc}) * (right_full_at - right_straight_to) / (right_max - {sc})"
    );
    let pts = json!([
        [l, "nose_to"],
        [nr, "nose_to"],
        [nr, "right_straight_to"],
        [sc, "right_straight_to"],
        [wr, chamfer_y],
        [wr, "clamp_to"],
        [l, "clamp_to"]
    ]);
    cmds.push(json!({"command":"sketch.create","params":{"plane":"XY","name":"Clamp outline","offset":base}}));
    cmds.push(json!({"command":"sketch.line","params":{"points":pts,"closed":true}}));
    cmds.push(json!({"command":"sketch.finish","params":{}}));
    cmds.push(json!({"command":"solid.extrude","params":{"distance":format!("clamp_h - h1 - ({base})"),"direction":"positive","name":"Clamp","body_name":"Clamp"}}));
    let get = |n: &str| {
        ov.get(n)
            .copied()
            .or_else(|| p.iter().find(|q| q.name == n).map(|q| q.value))
            .unwrap_or(0.0)
    };
    if let Some(&r) = ov.get("right_neck_r") {
        let x = get("left_front") + get("clamp_in") + get("clamp_nose_w");
        let top = ov.get("head_h").copied().unwrap_or_else(|| get("h")) + get("clamp_gap");
        let z = (get("clamp_h") + top) / 2.0 - get("h1");
        if x < ov.get("right_shoulder_c").copied().unwrap_or(f64::MAX) - r {
            cmds.push(json!({"command":"solid.fillet","params":{"body":"Clamp","edges":[[x, get("right_straight_to"), z]],"radius":"right_neck_r","name":"Clamp nose radius"}}));
        }
    }
    // side view, drawn on YZ in the final frame (sketch x = world y = -depth): the
    // material above the back chamfer, the flat top and the slope down to the nose
    // is cut away
    let y = |d: &str| format!("-({d})");
    let back_c = "clamp_c";
    let side = json!([
        [y("clamp_to + 1 mm"), format!("clamp_h - h1 - {back_c}")],
        [y("clamp_to"), format!("clamp_h - h1 - {back_c}")],
        [y(&format!("clamp_to - {back_c}")), "clamp_h - h1"],
        [y("slope_to"), "clamp_h - h1"],
        [y("nose_to"), "nose_h - h1"],
        [y("nose_to - 1 mm"), "nose_h - h1"],
        [y("nose_to - 1 mm"), "clamp_h - h1 + 5 mm"],
        [y("clamp_to + 1 mm"), "clamp_h - h1 + 5 mm"]
    ]);
    cmds.push(json!({"command":"sketch.create","params":{"plane":"YZ","name":"Clamp side","_final_frame":true}}));
    cmds.push(
        json!({"command":"sketch.line","params":{"points":side,"closed":true,"_final_frame":true}}),
    );
    cmds.push(json!({"command":"sketch.finish","params":{}}));
    cmds.push(json!({"command":"solid.extrude","params":{"distance":"80 mm","direction":"symmetric","operation":"cut","targets":["Clamp"],"name":"Clamp side shape"}}));
    // clear of the insert
    if ov.contains_key("ins_low") {
        // a tilted insert: the clamp's nose comes down onto the insert's top line (behind
        // its chip step, if any), and stays above it
        let step = insert_step(ov);
        let fill = json!([
            [y("nose_to"), base.to_string()],
            [y("ins_l"), base.to_string()],
            [y("ins_l"), format!("-ins_l * tan(ins_tilt) + {step}")],
            [y("nose_to"), format!("-nose_to * tan(ins_tilt) + {step}")]
        ]);
        cmds.push(json!({"command":"sketch.create","params":{"plane":"YZ","name":"Clamp nose seat","offset":"left_front + clamp_in + clamp_nose_w / 2","_final_frame":true}}));
        cmds.push(json!({"command":"sketch.line","params":{"points":fill,"closed":true,"_final_frame":true}}));
        cmds.push(json!({"command":"sketch.finish","params":{}}));
        cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Clamp nose seat","distance":"clamp_nose_w","direction":"symmetric","operation":"join","targets":["Clamp"],"name":"Clamp nose seat"}}));
        let below = json!([
            ["1 mm", format!("1 mm * tan(ins_tilt) + {step}")],
            ["-ins_l", format!("-ins_l * tan(ins_tilt) + {step}")],
            ["-ins_l", "-20 mm".to_string()],
            ["1 mm", "-20 mm".to_string()]
        ]);
        cmds.push(json!({"command":"sketch.create","params":{"plane":"YZ","name":"Clamp insert clearance","offset":"w / 2","_final_frame":true}}));
        cmds.push(json!({"command":"sketch.line","params":{"points":below,"closed":true,"_final_frame":true}}));
        cmds.push(json!({"command":"sketch.finish","params":{}}));
        cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Clamp insert clearance","distance":"w","direction":"symmetric","operation":"cut","targets":["Clamp"],"name":"Clamp insert clearance"}}));
    } else {
        cmds.push(json!({"command":"solid.extrude","params":{"sketch":"Insert outline","distance":"20 mm","direction":"negative","operation":"cut","targets":["Clamp"],"name":"Clamp insert clearance"}}));
    }
    cmds.push(
        json!({"command":"appearance.assign","params":{"bodies":["Clamp"],"color":"#1f2326"}}),
    );
}

/// The head's front depth and its two sides in the corner frame, from the measured
/// plan's rows ahead of the shank step: each side's front width, how far it keeps it
/// (only when that is more than 1 mm), its outermost point and the depth that reaches
/// it. Narrowing behind the outermost point is not kept, so the head is an envelope.
fn head_sides(body: &HolderBody, re: f64, c_shift: f64) -> (f64, Side, Side) {
    let mut rows: Vec<[f64; 3]> = body
        .plan
        .iter()
        .copied()
        .filter(|r| r[0] < body.l2 - 1e-9)
        .collect();
    // A head whose sides widen all the way back to the shoulder (a pointed SDNCN head)
    // reaches its width only in the row at l2 before the step into the shank: keep it.
    if let Some(r) = body.plan.iter().find(|r| (r[0] - body.l2).abs() < 1e-9) {
        rows.push(*r);
    }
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

/// To 0.01 mm, the resolution of the owner's caliper (photo values are ±0.5 mm anyway).
fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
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
    // No outside reference for the geometry (regression test): SolidCraft 0.62 refuses a
    // `sketch.line` with two equal consecutive points ("zero-length line"), observed on
    // the SSSCR1215H09 measured 2026-12-13 (chamfers meeting in a point at the front,
    // straight sides with no step). The head outline must name each corner once.
    #[test]
    fn a_pointed_head_with_straight_sides_has_no_repeated_corner() {
        let lib = ToolLibrary::paulimot_12mm();
        let t = lib.get("ssscr-1215").unwrap();
        let measured: BTreeMap<String, f64> = [
            ("l2", 9.95),
            ("left_front", 0.0),
            ("right_front", 0.0),
            ("left_full_at", 5.95),
            ("right_full_at", 9.95),
            ("head_s", 0.8),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let m = tool_model_measured(t, &measured).unwrap();
        let script: serde_json::Value = serde_json::from_str(&m.script()).unwrap();
        let line = script["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["command"] == "sketch.line")
            .unwrap();
        let pts = line["params"]["points"].as_array().unwrap();
        let value = |e: &serde_json::Value| -> f64 {
            let e = e
                .as_str()
                .unwrap()
                .trim_start_matches("-(")
                .trim_end_matches(')');
            m.param(e)
                .map(|p| p.value)
                .or_else(|| e.parse().ok())
                .unwrap_or(f64::NAN)
        };
        let xy: Vec<(f64, f64)> = pts.iter().map(|p| (value(&p[0]), value(&p[1]))).collect();
        for k in 0..xy.len() {
            let (a, b) = (xy[k], xy[(k + 1) % xy.len()]);
            assert!(
                (a.0 - b.0).abs() + (a.1 - b.1).abs() > 1e-9,
                "corner {k} repeated: {xy:?}"
            );
        }
        // the point, the two chamfer ends and the two shoulder corners
        assert_eq!(xy.len(), 4, "{xy:?}");
    }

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
            // the head's depths run front to back and stay ahead of the shank; a pointed
            // head (SDNCN) widens right up to the shoulder, so full_at may equal l2
            for side in ["left", "right"] {
                let full = v(&format!("{side}_full_at"));
                assert!(
                    v("head_s") < full && full <= v("l2") + 1e-9,
                    "{} {side}",
                    m.id
                );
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

    // The blade of QA1212R-03 keeps its width to its reach (#207): the model built from
    // the library's (measured) body runs its blade side straight at least that far.
    // Reference: the owner's caliper values (measurements/qa-1212.json): a 3.5 mm insert
    // on a neck that keeps its width to 10.8 mm behind the tip.
    #[test]
    fn the_parting_blade_keeps_its_width_to_its_reach() {
        let lib = ToolLibrary::paulimot_12mm();
        let t = lib.get("qa-1212").unwrap();
        let ToolKind::Parting {
            width, max_depth, ..
        } = &t.kind
        else {
            panic!("a parting tool")
        };
        assert_eq!(*width, 3.5);
        assert!((max_depth - 10.8).abs() < 1e-9, "{max_depth}");
        let m = tool_model(t).unwrap();
        let s = m.param("right_straight_to").unwrap().value;
        assert!(s >= max_depth - 0.3, "{s}");
        assert_eq!(m.param("w").unwrap().value, 3.5);
    }

    // The library's measured holder bodies reproduce the caliper values they come from.
    // Reference: the owner's caliper measurements of the real Paulimot holders,
    // assets/tools/solidcraft/measurements/<id>.json (2026-12-12); the plan is about the
    // nose centre, so a corner-frame value x sits at x − rε (right hand) or x + rε (left)
    // and a depth d at d − rε.
    #[test]
    fn measured_bodies_reproduce_the_caliper_values() {
        let lib = ToolLibrary::paulimot_12mm();
        for (id, text) in [
            (
                "sclcr-1212",
                include_str!("../../../assets/tools/solidcraft/measurements/sclcr-1212.json"),
            ),
            (
                "sclcl-1212",
                include_str!("../../../assets/tools/solidcraft/measurements/sclcl-1212.json"),
            ),
            (
                "qa-1212",
                include_str!("../../../assets/tools/solidcraft/measurements/qa-1212.json"),
            ),
        ] {
            let ov = parse_measurements(text).unwrap();
            let t = lib.get(id).unwrap();
            let b = t.body().unwrap();
            assert!(b.source.contains("caliper"), "{id}");
            let re = t.nose_radius();
            let shift = if id == "sclcl-1212" { -re } else { re };
            let lo = b.plan.iter().map(|r| r[1]).fold(f64::INFINITY, f64::min);
            let hi = b
                .plan
                .iter()
                .map(|r| r[2])
                .fold(f64::NEG_INFINITY, f64::max);
            let first = b.plan.first().unwrap();
            let last = b.plan.last().unwrap();
            let close = |a: f64, e: f64, what: &str| {
                assert!((a - e).abs() < 1e-3, "{id} {what}: {a} vs {e}")
            };
            close(first[0], ov["head_s"] - re, "head front");
            close(first[1], ov["left_front"] - shift, "left front");
            close(first[2], ov["right_front"] - shift, "right front");
            let (f, w) = (ov["f"], ov["b"]);
            let (shank_lo, shank_hi) = if id == "sclcl-1212" {
                (-f, w - f)
            } else {
                (f - w, f)
            };
            close(
                lo,
                ov["left_max"].min(ov["left_front"]).min(shank_lo) - shift,
                "leftmost",
            );
            close(
                hi,
                ov["right_max"].max(ov["right_front"]).max(shank_hi) - shift,
                "rightmost",
            );
            close(last[0], ov["l1"] - re, "shank end");
            close(last[2] - last[1], ov["b"], "shank width");
            close(b.l1, ov["l1"], "l1");
        }
    }
}
