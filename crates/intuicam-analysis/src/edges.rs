//! Edge finish of the turned part: the chamfers and roundovers the user asks for, and an
//! edge break on every other sharp outside edge.
//!
//! **ISO 13715:2019** (edges of undefined shape) gives every edge of a part a state: an
//! external edge may carry a burr (`+a`) or have material removed from it (`−a`), `a`
//! being the deviation from the ideal sharp edge measured along the faces. A drawing's
//! general edge note such as `−0.1 / −0.3` asks for every external edge without a
//! dimensioned chamfer or radius to be broken by 0.1 to 0.3 mm. That is what
//! [`finish_edges`] cuts by default: a 45° break with legs of [`DEFAULT_BREAK`] (the
//! middle of that range) on every sharp convex edge of the profile, so that no edge
//! leaves the lathe sharp. The values of the standard's table are **unverified** against
//! its text (listed in `docs/references.md`).
//!
//! A chamfer the user asks for (`0.5 × 45°`, ISO 129-1 notation; `C0.5` in drawings
//! after JIS B 0001) cuts back both faces of the edge by its size. Picked on a conical
//! face, it replaces that cone: the faces either side are extended to the sharp edge
//! they would meet in, and that edge is chamfered.
//!
//! A roundover the user asks for (`R0.5`, ISO 129-1 radius notation) replaces the edge
//! by a circular arc of that radius tangent to both faces: on an edge of angle `θ` in
//! the material each face is cut back by the tangent length `t = R / tan(θ/2)` (`t = R`
//! on a square edge), the arc's centre lies `R / sin(θ/2)` from the corner on its
//! bisector, and the arc sweeps `180° − θ`. ISO 13715 counts an edge with a dimensioned
//! radius as a defined edge, so deburring leaves it alone. In the `(z, r)` polyline the
//! arc is written as chords no more than [`ARC_SAGITTA`] from the circle, which the post
//! processor folds back into one `G02`/`G03`. Picked on a conical face, it replaces that
//! cone just as a chamfer does. Like a chamfer it is refused on an inside corner (it
//! would add material) and on the parted-off back face.
//!
//! The finish is a transformation of the `(z, r)` profile alone, applied before
//! planning: the planner then turns the edges as part of the contour, and its
//! simulation checks them like any other face.

use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

use crate::exact::ARC_SAGITTA;
use crate::features::Side;
use crate::profile::TurnProfile;
use crate::setup::reversed_profile;

/// Edge break cut on sharp edges by default (mm): the middle of the `−0.1 / −0.3`
/// removal range of an ISO 13715 general edge note.
pub const DEFAULT_BREAK: f64 = 0.2;

/// Faces meeting at less than this angle (degrees, measured in the material) form a
/// sharp edge. ISO 13715 gives every edge a state but does not say from which angle an
/// edge is sharp; 120° takes in square edges (90°) and acute ones, and leaves the two
/// edges of a 45° chamfer (135°) and of a 30° chamfer (120° and 150°) as they are. No
/// standard: a rule of this crate.
pub const SHARP_ANGLE_DEG: f64 = 120.0;

/// How far (mm) a requested chamfer's corner may lie from the profile's edge and still
/// name it.
pub const MATCH_TOL: f64 = 5e-3;

/// Below this a length counts as zero (mm).
const TOL: f64 = 1e-6;

/// How far (mm) an edge may lie from the back face `z = −length` and still be one of
/// its edges, which parting off makes: the model's accuracy (1 µm, as the planner's
/// `MODEL_TOL`). A part read from a mesh that was moved off the world axes has its back
/// face tens of nm off square (66 nm on bench seed 73), so its outer back edge missed a
/// 1 nm test, was broken, and the finishing pass left the corner the break makes with
/// the bar behind it (issue #211). No standard: a rule of this crate.
const BACK_FACE_TOL: f64 = 1e-3;

/// A chamfer the user asks for on one edge of the part.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChamferRequest {
    /// The sharp edge, in setup coordinates: a corner of the profile, or the corner the
    /// faces either side of a conical face would meet in.
    pub corner: Zr,
    /// Size `c` of the chamfer: both faces are cut back by `c` (`c × 45°` on a square
    /// edge).
    pub size: f64,
}

impl ChamferRequest {
    /// The designation in ISO 129-1 notation, e.g. `0.5 × 45°`.
    #[must_use]
    pub fn designation(&self) -> String {
        format!("{} × 45°", trim(self.size))
    }
}

/// A roundover the user asks for on one convex edge of the part: a circular arc of
/// [`RoundRequest::radius`] tangent to both faces.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RoundRequest {
    /// The sharp edge, in setup coordinates: a corner of the profile, or the corner the
    /// faces either side of a conical face would meet in.
    pub corner: Zr,
    /// Radius `R` of the arc (mm).
    pub radius: f64,
}

impl RoundRequest {
    /// The designation in ISO 129-1 radius notation, e.g. `R0.5`.
    #[must_use]
    pub fn designation(&self) -> String {
        format!("R{}", trim(self.radius))
    }
}

/// How the part's edges are finished.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EdgeFinish {
    /// Break every sharp convex edge that has no chamfer or radius (ISO 13715).
    pub deburr: bool,
    /// Size of that break (mm): the leg of a 45° chamfer on a square edge.
    pub break_size: f64,
    /// Chamfers asked for on single edges.
    pub chamfers: Vec<ChamferRequest>,
    /// Roundovers asked for on single edges. An edge with both a chamfer and a
    /// roundover gets the chamfer.
    pub rounds: Vec<RoundRequest>,
}

impl Default for EdgeFinish {
    fn default() -> Self {
        Self {
            deburr: true,
            break_size: DEFAULT_BREAK,
            chamfers: Vec::new(),
            rounds: Vec::new(),
        }
    }
}

impl EdgeFinish {
    /// No edge touched: the profile as modelled.
    #[must_use]
    pub fn none() -> Self {
        Self {
            deburr: false,
            break_size: DEFAULT_BREAK,
            chamfers: Vec::new(),
            rounds: Vec::new(),
        }
    }

    /// The ISO 13715 edge note the break satisfies, e.g. `−0.1 / −0.3` for the
    /// default 0.2 mm (the break with half of it either side).
    #[must_use]
    pub fn edge_note(&self) -> String {
        let a = self.break_size;
        format!("−{} / −{}", trim(a * 0.5), trim(a * 1.5))
    }

    /// Moves the requested chamfers and roundovers with the part when it is turned end for end in a
    /// part `length` long: `z ↦ −length − z`.
    pub fn mirror(&mut self, length: f64) {
        for c in &mut self.chamfers {
            c.corner.z = -length - c.corner.z;
        }
        for c in &mut self.rounds {
            c.corner.z = -length - c.corner.z;
        }
    }
}

fn trim(x: f64) -> String {
    let s = format!("{x:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// What happened to one edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EdgeAction {
    /// Broken by the default edge break.
    Broken,
    /// Chamfered as the user asked.
    Chamfered,
    /// Rounded over as the user asked.
    Rounded,
}

impl EdgeAction {
    fn noun(self) -> &'static str {
        match self {
            EdgeAction::Broken => "edge break",
            EdgeAction::Chamfered => "chamfer",
            EdgeAction::Rounded => "roundover",
        }
    }
}

/// One edge the finish changed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EdgeChange {
    /// Broken or chamfered.
    pub action: EdgeAction,
    /// The sharp edge it replaces.
    pub corner: Zr,
    /// Length cut back along each face (mm): the legs of a break or chamfer, the
    /// tangent length of a roundover.
    pub size: f64,
    /// Radius of a roundover (mm); 0 for a break or chamfer.
    #[serde(default)]
    pub radius: f64,
    /// Outside or in the bore.
    pub side: Side,
    /// Angle of the edge in the material (degrees).
    pub angle_deg: f64,
}

/// The profile with its edges finished, and what was done.
#[derive(Debug, Clone, PartialEq)]
pub struct FinishedProfile {
    /// The profile to plan.
    pub profile: TurnProfile,
    /// The edges changed.
    pub changes: Vec<EdgeChange>,
    /// What could not be done as asked.
    pub notes: Vec<String>,
}

/// An edge of the profile: a corner of the `(z, r)` section between two faces.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Corner {
    /// Where it is.
    pub at: Zr,
    /// Outside, or in the bore (the edge of the bore's mouth counts as the bore's).
    pub side: Side,
    /// Angle of the edge in the material (degrees): below 180° convex (an edge that can
    /// be broken), above it concave (an inside corner).
    pub angle_deg: f64,
    /// On the back face, which parting off makes, or in the bore that opens there: not
    /// turned in this setup.
    pub parted: bool,
}

impl Corner {
    /// A convex edge.
    #[must_use]
    pub fn is_convex(&self) -> bool {
        self.angle_deg < 180.0 - 1e-6
    }

    /// A convex edge sharper than [`SHARP_ANGLE_DEG`].
    #[must_use]
    pub fn is_sharp(&self) -> bool {
        self.angle_deg < SHARP_ANGLE_DEG - 1e-6
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Inner,
    /// The edge of the bore's mouth, where the bore meets the front face.
    Mouth,
    Outer,
}

/// The surface of the part as one polyline with the material on its left: the bore
/// from its far end to the front (if any), then the outer profile front to back.
#[derive(Debug, Clone)]
struct Chain {
    pts: Vec<Zr>,
    tags: Vec<Tag>,
}

impl Chain {
    fn of(p: &TurnProfile) -> Self {
        let mut pts = Vec::new();
        let mut tags = Vec::new();
        let joined = match (p.inner.first(), p.outer.first()) {
            (Some(a), Some(b)) => a.distance(*b) <= TOL.max(1e-6),
            _ => false,
        };
        if joined {
            for (i, q) in p.inner.iter().enumerate().rev() {
                pts.push(*q);
                tags.push(if i == 0 { Tag::Mouth } else { Tag::Inner });
            }
            for q in &p.outer[1..] {
                pts.push(*q);
                tags.push(Tag::Outer);
            }
        } else {
            pts.extend(p.outer.iter().copied());
            tags.extend(p.outer.iter().map(|_| Tag::Outer));
        }
        Self { pts, tags }
    }

    /// The outer profile and the bore back from the chain.
    fn split(&self, p: &TurnProfile) -> (Vec<Zr>, Vec<Zr>) {
        match self.tags.iter().position(|t| *t == Tag::Mouth) {
            Some(j) => {
                let mut inner: Vec<Zr> = self.pts[..=j].to_vec();
                inner.reverse();
                (dedup(self.pts[j..].to_vec()), dedup(inner))
            }
            None => (dedup(self.pts.clone()), p.inner.clone()),
        }
    }

    /// Angle in the material (degrees) at interior point `i`.
    fn angle(&self, i: usize) -> f64 {
        let u = (self.pts[i] - self.pts[i - 1]).normalized();
        let v = (self.pts[i + 1] - self.pts[i]).normalized();
        // a left turn is convex: the material is on the left
        180.0 - u.cross(v).atan2(u.dot(v)).to_degrees()
    }

    fn corner(&self, i: usize, length: f64) -> Corner {
        let at = self.pts[i];
        Corner {
            at,
            side: if self.tags[i] == Tag::Outer {
                Side::Outer
            } else {
                Side::Inner
            },
            angle_deg: self.angle(i),
            parted: (at.z + length).abs() <= BACK_FACE_TOL,
        }
    }

    /// Interior points that are edges of the part: not on the axis, between two faces
    /// of non-zero length.
    fn edges(&self) -> impl Iterator<Item = usize> + '_ {
        (1..self.pts.len().saturating_sub(1)).filter(|&i| {
            self.pts[i].r > TOL
                && self.pts[i].distance(self.pts[i - 1]) > TOL
                && self.pts[i].distance(self.pts[i + 1]) > TOL
        })
    }

    /// The corner the faces before `i` and after `i + 1` meet in, when segment
    /// `i`–`i + 1` is a cone between them.
    fn virtual_corner(&self, i: usize) -> Option<Zr> {
        if i == 0 || i + 2 >= self.pts.len() {
            return None;
        }
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let (c, d) = (self.pts[i + 1], self.pts[i + 2]);
        let (u, v) = (b - a, d - c);
        let den = u.cross(v);
        if den.abs() <= 1e-9 * u.length() * v.length() {
            return None;
        }
        let t = (c - a).cross(v) / den;
        let x = a + u * t;
        // the faces must reach forward to it, not back
        (t >= 1.0 - 1e-9 && (c - x).dot(v) >= -1e-9).then_some(x)
    }
}

fn dedup(mut p: Vec<Zr>) -> Vec<Zr> {
    p.dedup_by(|a, b| a.distance(*b) <= TOL);
    p
}

/// Every edge of the part's profile, front to back outside and then in the bore.
#[must_use]
pub fn corners(p: &TurnProfile) -> Vec<Corner> {
    let chain = Chain::of(p);
    let mut out: Vec<Corner> = chain.edges().map(|i| chain.corner(i, p.length)).collect();
    if p.back_inner.len() >= 2 {
        // the bore at the back is the front bore of the part turned end for end
        let turned = Chain::of(&TurnProfile {
            outer: reversed_profile(&p.outer, p.length),
            inner: reversed_profile(&p.back_inner, p.length),
            ..TurnProfile::default()
        });
        out.extend(
            turned
                .edges()
                .map(|i| turned.corner(i, p.length))
                .filter(|c| c.side == Side::Inner)
                .map(|c| Corner {
                    at: Zr::new(-p.length - c.at.z, c.at.r),
                    parted: true,
                    ..c
                }),
        );
    }
    // outside first, then the bore from its mouth inwards
    out.sort_by(|a, b| {
        (a.side == Side::Inner)
            .cmp(&(b.side == Side::Inner))
            .then(b.at.z.total_cmp(&a.at.z))
    });
    out
}

/// The sharp edge a conical face `a`–`b` of the profile stands in for: where the faces
/// either side of it would meet. `None` when `a`–`b` is not a segment of the profile
/// between two other faces, or they do not meet in front of it.
#[must_use]
pub fn cone_corner(p: &TurnProfile, a: Zr, b: Zr) -> Option<Zr> {
    let chain = Chain::of(p);
    (0..chain.pts.len().saturating_sub(1)).find_map(|i| {
        let (x, y) = (chain.pts[i], chain.pts[i + 1]);
        let same = (x.distance(a) <= MATCH_TOL && y.distance(b) <= MATCH_TOL)
            || (x.distance(b) <= MATCH_TOL && y.distance(a) <= MATCH_TOL);
        if same {
            chain.virtual_corner(i)
        } else {
            None
        }
    })
}

/// One edge the user asked for: a chamfer or a roundover.
#[derive(Debug, Clone, Copy)]
struct Asked {
    corner: Zr,
    /// Chamfer size or roundover radius (mm).
    size: f64,
    action: EdgeAction,
}

impl Asked {
    fn designation(&self) -> String {
        match self.action {
            EdgeAction::Rounded => format!("R{}", trim(self.size)),
            _ => format!("{} × 45°", trim(self.size)),
        }
    }
}

/// Tangent length (mm) of a roundover of radius `r` on an edge of angle `angle_deg` in
/// the material: `R / tan(θ/2)`.
fn tangent_length(r: f64, angle_deg: f64) -> f64 {
    r / (0.5 * angle_deg.to_radians()).tan()
}

/// The arc of a roundover on the edge `q` between faces going to `a` and `b` (unit
/// directions `u`, `v` from `q`), with tangent length `t` and radius `r`: its points
/// strictly between the two tangent points, chords at most [`ARC_SAGITTA`] from the
/// circle.
fn round_arc(q: Zr, u: Zr, v: Zr, t: f64, r: f64) -> Vec<Zr> {
    let a = q + u * t;
    let b = q + v * t;
    let bis = (u + v).normalized();
    let half = 0.5 * u.dot(v).clamp(-1.0, 1.0).acos();
    let centre = q + bis * (r / half.sin());
    let (ra, rb) = (a - centre, b - centre);
    let sweep = ra.cross(rb).atan2(ra.dot(rb));
    let step = 2.0 * (1.0 - (ARC_SAGITTA / r).min(1.0)).acos();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = ((sweep.abs() / step).ceil() as usize).max(1);
    (1..n)
        .map(|k| {
            #[allow(clippy::cast_precision_loss)]
            let phi = sweep * k as f64 / n as f64;
            let (s, c) = phi.sin_cos();
            centre + Zr::new(ra.z * c - ra.r * s, ra.z * s + ra.r * c)
        })
        .collect()
}

/// [`finish_edges`] on the outer profile only, the bore left as modelled: for a part
/// whose bore the plan cannot make (no drill in the library opens it). The edges of the
/// bore's mouth do not exist on the part made, so breaking them (ISO 13715) would ask
/// for a chamfer nothing cuts (issue #213). A chamfer or roundover asked for on the
/// bore gets a note instead.
#[must_use]
pub fn finish_outer_edges(p: &TurnProfile, finish: &EdgeFinish) -> FinishedProfile {
    let on_bore = |c: Zr| p.inner.iter().any(|q| q.distance(c) <= MATCH_TOL);
    let mut notes = Vec::new();
    let mut outer_only = finish.clone();
    outer_only.chamfers.retain(|c| {
        let keep = !on_bore(c.corner);
        if !keep {
            notes.push(format!(
                "chamfer {} at z {:.3}, \u{d8}{:.3}: the bore is not machined, so the edge is not made",
                c.designation(),
                c.corner.z,
                c.corner.diameter()
            ));
        }
        keep
    });
    outer_only.rounds.retain(|c| {
        let keep = !on_bore(c.corner);
        if !keep {
            notes.push(format!(
                "roundover {} at z {:.3}, \u{d8}{:.3}: the bore is not machined, so the edge is not made",
                c.designation(),
                c.corner.z,
                c.corner.diameter()
            ));
        }
        keep
    });
    let mut bare = p.clone();
    bare.inner.clear();
    let mut f = finish_edges(&bare, &outer_only);
    f.profile.inner.clone_from(&p.inner);
    notes.append(&mut f.notes);
    f.notes = notes;
    f
}

/// Applies `finish` to the profile: the requested chamfers and roundovers, then (when
/// [`EdgeFinish::deburr`] is on) a break of [`EdgeFinish::break_size`] on every other
/// sharp convex edge ([`Corner::is_sharp`]).
///
/// Edges on the back face are left: parting off makes that face, after the last cut of
/// this setup. A chamfer, roundover or break larger than a face it cuts into is reduced
/// to fit, and a note says so.
#[must_use]
pub fn finish_edges(p: &TurnProfile, finish: &EdgeFinish) -> FinishedProfile {
    let mut notes = Vec::new();
    let mut chain = Chain::of(p);
    // 1. a chamfer or roundover asked for on a conical face: extend the faces either
    //    side to their sharp edge
    let mut asked: Vec<Option<Asked>> = finish
        .chamfers
        .iter()
        .map(|c| Asked {
            corner: c.corner,
            size: c.size,
            action: EdgeAction::Chamfered,
        })
        .chain(finish.rounds.iter().map(|c| Asked {
            corner: c.corner,
            size: c.radius,
            action: EdgeAction::Rounded,
        }))
        .map(Some)
        .collect();
    let what = |req: &Asked| format!("{} {}", req.action.noun(), req.designation());
    for slot in &mut asked {
        let Some(req) = *slot else { continue };
        if p.back_inner
            .iter()
            .any(|q| q.distance(req.corner) <= MATCH_TOL)
        {
            notes.push(format!(
                "{} at z {:.3}, Ø{:.3}: the edge is in the bore that opens at the back; \
                 finish it in a second setup",
                what(&req),
                req.corner.z,
                req.corner.diameter()
            ));
            *slot = None;
            continue;
        }
        if chain
            .pts
            .iter()
            .any(|q| q.distance(req.corner) <= MATCH_TOL)
        {
            continue;
        }
        let cone = (1..chain.pts.len().saturating_sub(2)).find(|&i| {
            chain
                .virtual_corner(i)
                .is_some_and(|x| x.distance(req.corner) <= MATCH_TOL)
        });
        if let Some(i) = cone {
            let x = chain.virtual_corner(i).expect("found above");
            let tag = if chain.tags[i] == Tag::Mouth || chain.tags[i + 1] == Tag::Mouth {
                Tag::Mouth
            } else {
                chain.tags[i]
            };
            chain.pts.splice(i..=i + 1, [x]);
            chain.tags.splice(i..=i + 1, [tag]);
        } else {
            notes.push(format!(
                "{} at z {:.3}, Ø{:.3}: the part has no such edge",
                what(&req),
                req.corner.z,
                req.corner.diameter()
            ));
            *slot = None;
        }
    }

    // 2. what each edge gets: (index, wanted length along each face, action, radius)
    let mut cuts: Vec<(usize, f64, EdgeAction, f64)> = Vec::new();
    let edges: Vec<usize> = chain.edges().collect();
    for req in asked.iter().flatten() {
        let Some(&i) = edges
            .iter()
            .find(|&&i| chain.pts[i].distance(req.corner) <= MATCH_TOL)
        else {
            notes.push(format!(
                "{} at z {:.3}, Ø{:.3}: the part has no such edge",
                what(req),
                req.corner.z,
                req.corner.diameter()
            ));
            continue;
        };
        let c = chain.corner(i, p.length);
        if !c.is_convex() {
            notes.push(format!(
                "{} at z {:.3}, Ø{:.3}: an inside corner cannot be {}",
                what(req),
                c.at.z,
                c.at.diameter(),
                match req.action {
                    EdgeAction::Rounded => "rounded over",
                    _ => "chamfered",
                }
            ));
        } else if c.parted {
            notes.push(format!(
                "{} at z {:.3}, Ø{:.3}: the edge is on the back face, which parting off \
                 makes; finish it in a second setup",
                what(req),
                c.at.z,
                c.at.diameter()
            ));
        } else if cuts.iter().any(|x| x.0 == i) {
            if req.size > 0.0 {
                notes.push(format!(
                    "{} at z {:.3}, Ø{:.3}: the edge already has a chamfer, which is kept",
                    what(req),
                    c.at.z,
                    c.at.diameter()
                ));
            }
        } else if req.size > 0.0 {
            match req.action {
                EdgeAction::Rounded => cuts.push((
                    i,
                    tangent_length(req.size, c.angle_deg),
                    EdgeAction::Rounded,
                    req.size,
                )),
                _ => cuts.push((i, req.size, req.action, 0.0)),
            }
        }
    }
    let mut parted_sharp = 0;
    if finish.deburr && finish.break_size > 0.0 {
        for &i in &edges {
            let c = chain.corner(i, p.length);
            if !c.is_sharp() || cuts.iter().any(|x| x.0 == i) {
                continue;
            }
            if c.parted {
                parted_sharp += 1;
            } else {
                cuts.push((i, finish.break_size, EdgeAction::Broken, 0.0));
            }
        }
    }
    if parted_sharp > 0 {
        notes.push(format!(
            "{parted_sharp} sharp edge(s) of the back face are left as parted off: break them \
             in a second setup or by hand (ISO 13715 {})",
            finish.edge_note()
        ));
    }
    cuts.sort_by_key(|c| c.0);

    // 3. fit every cut into its faces: two cuts on one face share it
    let legs: Vec<f64> = cuts
        .iter()
        .enumerate()
        .map(|(k, &(i, want, action, _))| {
            let room = |j: usize, other: Option<&(usize, f64, EdgeAction, f64)>| {
                let len = chain.pts[i].distance(chain.pts[j]);
                if other.is_some_and(|o| o.0 == j) {
                    // shared with the cut at the face's other end, in proportion
                    let o = other.expect("checked").1;
                    len * want / (want + o)
                } else if action == EdgeAction::Broken {
                    // nobody asked for this cut: half of a short wall stays, so that a
                    // shallow groove is still one (#557)
                    len / 2.0
                } else {
                    len
                }
            };
            let before = room(i - 1, k.checked_sub(1).and_then(|k| cuts.get(k)));
            let after = room(i + 1, cuts.get(k + 1));
            want.min(before).min(after)
        })
        .collect();

    // 4. cut them
    let mut changes = Vec::new();
    let mut pts = Vec::with_capacity(chain.pts.len() + cuts.len());
    let mut tags = Vec::with_capacity(pts.capacity());
    let mut next = 0;
    for (i, (&q, &t)) in chain.pts.iter().zip(&chain.tags).enumerate() {
        let cut = cuts.get(next).filter(|c| c.0 == i);
        let Some(&(_, want, action, want_r)) = cut else {
            pts.push(q);
            tags.push(t);
            continue;
        };
        let leg = legs[next];
        next += 1;
        let c = chain.corner(i, p.length);
        // a roundover cut short keeps its tangency: its radius shrinks with the leg
        let radius = if action == EdgeAction::Rounded {
            want_r * leg / want
        } else {
            0.0
        };
        if leg < want - 1e-9 {
            let (from, to) = if action == EdgeAction::Rounded {
                (format!("R{}", trim(want_r)), format!("R{}", trim(radius)))
            } else {
                (format!("{} mm", trim(want)), format!("{} mm", trim(leg)))
            };
            notes.push(format!(
                "{} at z {:.3}, Ø{:.3} reduced from {from} to {to}: the face beside it is \
                 shorter",
                action.noun(),
                q.z,
                q.diameter(),
            ));
        }
        let u = (chain.pts[i - 1] - q).normalized();
        let v = (chain.pts[i + 1] - q).normalized();
        // the mouth's first point lies on the bore wall, its second on the front face;
        // a roundover's arc between them belongs to the bore
        let inner_tag = if t == Tag::Mouth { Tag::Inner } else { t };
        pts.push(q + u * leg);
        tags.push(inner_tag);
        if action == EdgeAction::Rounded {
            for x in round_arc(q, u, v, leg, radius) {
                pts.push(x);
                tags.push(inner_tag);
            }
        }
        pts.push(q + v * leg);
        tags.push(t);
        changes.push(EdgeChange {
            action,
            corner: q,
            size: leg,
            radius,
            side: c.side,
            angle_deg: c.angle_deg,
        });
    }
    let done = Chain { pts, tags };
    let (outer, inner) = done.split(p);
    let max_radius = outer.iter().map(|q| q.r).fold(0.0, f64::max);
    FinishedProfile {
        profile: TurnProfile {
            outer,
            inner,
            max_radius,
            ..p.clone()
        },
        changes,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::lathe::{polygon_area, revolved_volume};
    use std::f64::consts::PI;

    fn z(z: f64, r: f64) -> Zr {
        Zr::new(z, r)
    }

    /// A plain Ø20 × 40 bar, square edges.
    fn bar() -> TurnProfile {
        TurnProfile {
            outer: vec![z(0.0, 0.0), z(0.0, 10.0), z(-40.0, 10.0), z(-40.0, 0.0)],
            length: 40.0,
            max_radius: 10.0,
            ..TurnProfile::default()
        }
    }

    /// A Ø30 × 20 sleeve with a Ø12 through bore, square edges.
    fn sleeve() -> TurnProfile {
        TurnProfile {
            outer: vec![z(0.0, 6.0), z(0.0, 15.0), z(-20.0, 15.0), z(-20.0, 6.0)],
            inner: vec![z(0.0, 6.0), z(-20.0, 6.0)],
            length: 20.0,
            max_radius: 15.0,
            through_bore: true,
            ..TurnProfile::default()
        }
    }

    fn removed(before: &TurnProfile, after: &TurnProfile) -> (f64, f64) {
        let (s0, s1) = (before.section(), after.section());
        (
            polygon_area(&s0).abs() - polygon_area(&s1).abs(),
            revolved_volume(&s0) - revolved_volume(&s1),
        )
    }

    /// Pappus: a right isosceles triangle with legs `c` in the corner at radius `r`,
    /// its centroid `c/3` from the corner towards the axis (`sign` −1, an outside edge)
    /// or away from it (+1, the edge of a bore).
    fn pappus_corner(r: f64, c: f64, sign: f64) -> f64 {
        2.0 * PI * (r + sign * c / 3.0) * c * c / 2.0
    }

    // Reference: circlip grooves of DIN 471 (shafts) and DIN 472 (bores), Ø10 and Ø16, from
    // makers' tables (the standards' text is unverified), and closed form: the floor stays
    // where it was and the wall loses the break, at most half of it (issue #557). ISO 13715
    // `−0.1 / −0.3` still holds for the shallowest one, 0.1 mm off a wall of 0.2.
    #[test]
    fn a_circlip_groove_is_still_one_after_its_edges_are_broken() {
        for (d, floor, side) in [
            (10.0, 9.6, Side::Outer),
            (16.0, 15.2, Side::Outer),
            (10.0, 10.4, Side::Inner),
            (16.0, 16.8, Side::Inner),
        ] {
            let (r, rf) = (d / 2.0, floor / 2.0);
            let wall = [
                z(0.0, r),
                z(-5.0, r),
                z(-5.0, rf),
                z(-6.1, rf),
                z(-6.1, r),
                z(-20.0, r),
            ];
            let mut p = TurnProfile {
                length: 20.0,
                ..TurnProfile::default()
            };
            if side == Side::Outer {
                p.outer = [&[z(0.0, 0.0)][..], &wall, &[z(-20.0, 0.0)]].concat();
                p.max_radius = r;
            } else {
                p.outer = vec![z(0.0, r), z(0.0, 15.0), z(-20.0, 15.0), z(-20.0, r)];
                p.inner = wall.to_vec();
                p.through_bore = true;
                p.max_radius = 15.0;
            }
            let f = finish_edges(&p, &EdgeFinish::default());
            let grooves: Vec<_> = crate::recognize_features(&f.profile)
                .into_iter()
                .filter(|f| f.kind == crate::FeatureKind::Groove)
                .collect();
            assert_eq!(grooves.len(), 1, "Ø{d} to Ø{floor}");
            let g = &grooves[0];
            let out = if side == Side::Outer { -1.0 } else { 1.0 };
            assert!((g.d_front / 2.0 + out * g.depth - rf).abs() < 1e-9, "{g:?}");
            let left = (rf - r).abs() - DEFAULT_BREAK.min((rf - r).abs() / 2.0);
            assert!((g.depth - left).abs() < 1e-9, "Ø{d}: {g:?}");
        }
    }

    // Reference: closed form. A c × 45° break of a square edge removes the triangle of
    // legs c (area c²/2); revolved about the axis its volume is 2π·r̄·A with the centroid
    // r̄ = R − c/3 (Pappus). The back edge is left to parting off.
    #[test]
    fn break_of_a_square_edge_removes_the_closed_form_triangle() {
        let p = bar();
        let f = finish_edges(&p, &EdgeFinish::default());
        let c = DEFAULT_BREAK;
        assert_eq!(f.changes.len(), 1);
        let ch = f.changes[0];
        assert_eq!(ch.action, EdgeAction::Broken);
        assert!(ch.corner.distance(z(0.0, 10.0)) < 1e-12 && (ch.size - c).abs() < 1e-12);
        assert!((ch.angle_deg - 90.0).abs() < 1e-9);
        let (area, vol) = removed(&p, &f.profile);
        assert!((area - c * c / 2.0).abs() < 1e-12, "area {area}");
        assert!(
            (vol - pappus_corner(10.0, c, -1.0)).abs() < 1e-9,
            "volume {vol}"
        );
        assert_eq!(f.profile.outer[1], z(0.0, 10.0 - c));
        assert_eq!(f.profile.outer[2], z(-c, 10.0));
        assert!(
            f.notes.iter().any(|n| n.contains("parted off")),
            "{:?}",
            f.notes
        );
        // off: the profile as modelled
        let none = finish_edges(&p, &EdgeFinish::none());
        assert_eq!(none.profile, p);
        assert!(none.changes.is_empty());
    }

    // Reference: closed form (Pappus, as above) and ISO 13715 (the 0.2 mm break). A
    // Ø30 × 20 part with a Ø14 blind bore no drill opens (issue #213): only the outer
    // front edge is broken, c²/2 of section at r̄ = 15 − c/3; the bore and its mouth
    // stay as modelled, and a chamfer asked for on the mouth is reported, not made.
    #[test]
    fn outer_finish_leaves_an_unmade_bore_and_its_mouth_sharp() {
        let p = TurnProfile {
            outer: vec![z(0.0, 7.0), z(0.0, 15.0), z(-20.0, 15.0), z(-20.0, 0.0)],
            inner: vec![z(0.0, 7.0), z(-10.0, 7.0), z(-10.0, 0.0)],
            length: 20.0,
            max_radius: 15.0,
            ..TurnProfile::default()
        };
        let c = DEFAULT_BREAK;
        // the full finish breaks the mouth too
        let full = finish_edges(&p, &EdgeFinish::default());
        assert!(full
            .changes
            .iter()
            .any(|ch| ch.corner.distance(z(0.0, 7.0)) < 1e-12));
        let fin = EdgeFinish {
            chamfers: vec![ChamferRequest {
                corner: z(0.0, 7.0),
                size: 0.5,
            }],
            ..EdgeFinish::default()
        };
        let f = finish_outer_edges(&p, &fin);
        assert_eq!(f.changes.len(), 1, "{:?}", f.changes);
        assert!(f.changes[0].corner.distance(z(0.0, 15.0)) < 1e-12);
        assert_eq!(f.profile.inner, p.inner);
        assert_eq!(f.profile.outer[0], z(0.0, 7.0));
        let (area, vol) = removed(&p, &f.profile);
        assert!((area - c * c / 2.0).abs() < 1e-12, "area {area}");
        assert!(
            (vol - pappus_corner(15.0, c, -1.0)).abs() < 1e-9,
            "volume {vol}"
        );
        assert!(
            f.notes
                .iter()
                .any(|n| n.starts_with("chamfer 0.5 × 45°") && n.contains("not machined")),
            "{:?}",
            f.notes
        );
    }

    // Reference: none outside; regression test for issue #211 with the profile read from
    // bench seed 73 moved off the world axes (Ø51 × 118.3): its back face runs from
    // z −118.29999909 at the outside to −118.30006545 on the axis, 66 nm off square. Its
    // outer back edge is still an edge parting off makes, so it is left, as on the part
    // analysed where it was built; only the front edge is broken.
    #[test]
    fn a_back_face_nanometres_off_square_is_still_parted() {
        let length = 118.300_065_454_674_58;
        let p = TurnProfile {
            outer: vec![
                z(-2.447_865_627_530_632e-6, 0.0),
                z(-8.437_351_618_928_446e-6, 25.500_076),
                z(-118.299_999_090_680_07, 25.500_077),
                z(-length, 0.0),
            ],
            length,
            max_radius: 25.500_077,
            ..TurnProfile::default()
        };
        let f = finish_edges(&p, &EdgeFinish::default());
        assert_eq!(f.changes.len(), 1, "{:?}", f.changes);
        assert!(f.changes[0].corner.z > -1e-3);
        assert_eq!(f.profile.outer[f.profile.outer.len() - 2], p.outer[2]);
        assert!(
            f.notes.iter().any(|n| n.contains("parted off")),
            "{:?}",
            f.notes
        );
    }

    // Reference: closed form as above, a 1 × 45° chamfer (A = 0.5 mm²) on the outer edge
    // and 0.5 × 45° on the bore's mouth, whose triangle's centroid lies c/3 outside the
    // bore (r̄ = r + c/3).
    #[test]
    fn requested_chamfers_outside_and_on_the_bore_mouth() {
        let p = sleeve();
        let fin = EdgeFinish {
            deburr: false,
            chamfers: vec![
                ChamferRequest {
                    corner: z(0.0, 15.0),
                    size: 1.0,
                },
                ChamferRequest {
                    corner: z(0.0, 6.0),
                    size: 0.5,
                },
            ],
            ..EdgeFinish::default()
        };
        let f = finish_edges(&p, &fin);
        assert!(f.notes.is_empty(), "{:?}", f.notes);
        assert_eq!(f.changes.len(), 2);
        let (area, vol) = removed(&p, &f.profile);
        assert!((area - (0.5 + 0.125)).abs() < 1e-12, "area {area}");
        let exact = pappus_corner(15.0, 1.0, -1.0) + pappus_corner(6.0, 0.5, 1.0);
        assert!((vol - exact).abs() < 1e-9, "{vol} vs {exact}");
        // the bore now starts at the front face with its countersink
        assert_eq!(f.profile.inner[0], z(0.0, 6.5));
        assert_eq!(f.profile.inner[1], z(-0.5, 6.0));
        assert_eq!(f.profile.outer[0], z(0.0, 6.5));
        // with deburring on as well, the bore's back edge and the outer back edge are
        // parting edges, and nothing else is left sharp
        let all = finish_edges(
            &p,
            &EdgeFinish {
                deburr: true,
                ..fin
            },
        );
        assert_eq!(all.changes.len(), 2);
    }

    // Reference: closed form. Replacing the modelled 1 × 45° chamfer of the collar shaft
    // by 0.5 × 45° gives back the difference of the two triangles, 1/2 − 1/8 mm², at
    // Pappus' volumes about their centroids.
    #[test]
    fn chamfer_picked_on_a_cone_replaces_it() {
        let p = TurnProfile {
            outer: vec![
                z(0.0, 0.0),
                z(0.0, 9.0),
                z(-1.0, 10.0),
                z(-30.0, 10.0),
                z(-30.0, 0.0),
            ],
            length: 30.0,
            max_radius: 10.0,
            ..TurnProfile::default()
        };
        let corner = cone_corner(&p, z(0.0, 9.0), z(-1.0, 10.0)).expect("a cone");
        assert!(corner.distance(z(0.0, 10.0)) < 1e-12);
        let fin = EdgeFinish {
            chamfers: vec![ChamferRequest { corner, size: 0.5 }],
            ..EdgeFinish::default()
        };
        let f = finish_edges(&p, &fin);
        assert!(f.changes.iter().all(|c| c.action == EdgeAction::Chamfered));
        let (area, vol) = removed(&p, &f.profile);
        assert!((area + (0.5 - 0.125)).abs() < 1e-12, "area {area}");
        let exact = pappus_corner(10.0, 1.0, -1.0) - pappus_corner(10.0, 0.5, -1.0);
        assert!((vol + exact).abs() < 1e-9, "{vol} vs {exact}");
        // the 45° edges of a chamfer are not sharp: deburring leaves the model's alone
        let kept = finish_edges(&p, &EdgeFinish::default());
        assert!(kept.changes.is_empty(), "{:?}", kept.changes);
    }

    // Reference: closed form. Equal legs c on an edge of angle θ cut the triangle of
    // area ½·c²·sin θ; here θ = 60°, an acute edge, and the break follows both faces.
    #[test]
    fn acute_edge_gets_equal_legs() {
        let t = 30f64.to_radians().tan();
        let p = TurnProfile {
            outer: vec![
                z(0.0, 0.0),
                z(0.0, 10.0),
                z(-10.0, 10.0 - 10.0 * t),
                z(-20.0, 10.0 - 10.0 * t),
                z(-20.0, 0.0),
            ],
            length: 20.0,
            max_radius: 10.0,
            ..TurnProfile::default()
        };
        let c = 0.3;
        let f = finish_edges(
            &p,
            &EdgeFinish {
                break_size: c,
                ..EdgeFinish::default()
            },
        );
        assert_eq!(f.changes.len(), 1);
        assert!((f.changes[0].angle_deg - 60.0).abs() < 1e-9);
        let (area, _) = removed(&p, &f.profile);
        let exact = 0.5 * c * c * 60f64.to_radians().sin();
        assert!((area - exact).abs() < 1e-12, "{area} vs {exact}");
    }

    // Reference: closed form. Two 1 mm chamfers on the edges of a 1.5 mm face share it in
    // proportion (0.75 mm each), and an inside corner is refused.
    #[test]
    fn chamfers_larger_than_their_face_are_reduced_and_inside_corners_refused() {
        let p = TurnProfile {
            outer: vec![
                z(0.0, 0.0),
                z(0.0, 10.0),
                z(-20.0, 10.0),
                z(-20.0, 11.5),
                z(-30.0, 11.5),
                z(-30.0, 0.0),
            ],
            length: 30.0,
            max_radius: 11.5,
            ..TurnProfile::default()
        };
        let fin = EdgeFinish {
            deburr: false,
            chamfers: vec![
                ChamferRequest {
                    corner: z(-20.0, 11.5),
                    size: 1.0,
                },
                ChamferRequest {
                    corner: z(-20.0, 10.0),
                    size: 1.0,
                },
                ChamferRequest {
                    corner: z(5.0, 5.0),
                    size: 1.0,
                },
            ],
            ..EdgeFinish::default()
        };
        let f = finish_edges(&p, &fin);
        assert_eq!(f.changes.len(), 1);
        assert!((f.changes[0].size - 1.0).abs() < 1e-12);
        assert!(f.notes.iter().any(|n| n.contains("inside corner")));
        assert!(f.notes.iter().any(|n| n.contains("no such edge")));
        let two = finish_edges(
            &TurnProfile {
                outer: vec![
                    z(0.0, 0.0),
                    z(0.0, 10.0),
                    z(-1.5, 10.0),
                    z(-1.5, 5.0),
                    z(-30.0, 5.0),
                    z(-30.0, 0.0),
                ],
                length: 30.0,
                max_radius: 10.0,
                ..TurnProfile::default()
            },
            &EdgeFinish {
                deburr: false,
                chamfers: vec![
                    ChamferRequest {
                        corner: z(0.0, 10.0),
                        size: 1.0,
                    },
                    ChamferRequest {
                        corner: z(-1.5, 10.0),
                        size: 1.0,
                    },
                ],
                ..EdgeFinish::default()
            },
        );
        let sizes: Vec<f64> = two.changes.iter().map(|c| c.size).collect();
        assert_eq!(sizes, vec![0.75, 0.75]);
        assert_eq!(two.notes.len(), 2);
    }

    /// Area removed by a roundover of radius `r` on an edge of angle `theta_deg`: the
    /// kite of the corner and the two tangent points (`r·t`, `t = r / tan(θ/2)`) less
    /// the circular sector of `180° − θ` (`½·r²·(π − θ)`). For θ = 90° this is the
    /// spandrel `r²·(1 − π/4)`.
    fn round_area(r: f64, theta_deg: f64) -> f64 {
        let th = theta_deg.to_radians();
        r * tangent_length(r, theta_deg) - 0.5 * r * r * (PI - th)
    }

    /// The polyline arc lies inside the circle by at most the sagitta: its area may
    /// fall short of the exact one by at most the segment areas, ⅔·s·L for an arc of
    /// length `L` (each circular segment is at most ⅔·chord·sagitta).
    fn arc_area_tol(r: f64, theta_deg: f64) -> f64 {
        2.0 / 3.0 * ARC_SAGITTA * r * (PI - theta_deg.to_radians()) + 1e-12
    }

    /// Every point of `pts` between the tangent points lies on the circle about
    /// `centre`, and no chord strays further than the sagitta from it.
    fn assert_on_circle(pts: &[Zr], centre: Zr, r: f64) {
        for w in pts.windows(2) {
            for q in w {
                assert!(
                    (q.distance(centre) - r).abs() < 1e-9,
                    "{q:?} off the circle"
                );
            }
            let mid = w[0].lerp(w[1], 0.5);
            assert!(r - mid.distance(centre) <= ARC_SAGITTA + 1e-12);
        }
    }

    // Reference: closed form. A roundover R of a square edge is tangent to both faces at
    // R from the corner, its centre at (−R, r − R), and removes the spandrel
    // A = R²(1 − π/4), whose centroid lies (10 − 3π)/(12 − 3π)·R from the corner along
    // each face (standard spandrel centroid); revolved about the axis, Pappus gives
    // 2π·(r − ȳ)·A.
    #[test]
    fn roundover_of_a_square_edge_removes_the_closed_form_spandrel() {
        let p = bar();
        let rr = 1.0;
        let f = finish_edges(
            &p,
            &EdgeFinish {
                deburr: false,
                rounds: vec![RoundRequest {
                    corner: z(0.0, 10.0),
                    radius: rr,
                }],
                ..EdgeFinish::default()
            },
        );
        assert!(f.notes.is_empty(), "{:?}", f.notes);
        assert_eq!(f.changes.len(), 1);
        let ch = f.changes[0];
        assert_eq!(ch.action, EdgeAction::Rounded);
        assert!((ch.radius - rr).abs() < 1e-12 && (ch.size - rr).abs() < 1e-12);
        // tangent points on the front face and on the Ø20 cylinder
        let o = &f.profile.outer;
        assert!(o[1].distance(z(0.0, 9.0)) < 1e-12, "{:?}", o[1]);
        let k = o
            .iter()
            .position(|q| q.distance(z(-1.0, 10.0)) < 1e-12)
            .unwrap();
        assert_on_circle(&o[1..=k], z(-1.0, 9.0), rr);
        let a = rr * rr * (1.0 - PI / 4.0);
        assert!((round_area(rr, 90.0) - a).abs() < 1e-12);
        let (area, vol) = removed(&p, &f.profile);
        assert!(
            area >= a - 1e-12 && area - a <= arc_area_tol(rr, 90.0),
            "{area} vs {a}"
        );
        let ybar = (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI) * rr;
        let exact = 2.0 * PI * (10.0 - ybar) * a;
        assert!(
            (vol - exact).abs() < 2.0 * PI * 10.0 * arc_area_tol(rr, 90.0),
            "{vol} vs {exact}"
        );
        // the edges of a roundover are tangent: deburring finds nothing more to break
        let both = finish_edges(
            &p,
            &EdgeFinish {
                rounds: vec![RoundRequest {
                    corner: z(0.0, 10.0),
                    radius: rr,
                }],
                ..EdgeFinish::default()
            },
        );
        assert_eq!(both.changes.len(), 1, "{:?}", both.changes);
        assert_eq!(
            RoundRequest {
                corner: z(0.0, 0.0),
                radius: 0.5
            }
            .designation(),
            "R0.5"
        );
    }

    // Reference: closed form. On a 60° edge the tangent length is R/tan 30° = R·√3 and
    // the removed area the kite R·t less the 120° sector ½R²·(2π/3).
    #[test]
    fn roundover_of_an_acute_edge() {
        let t = 30f64.to_radians().tan();
        let p = TurnProfile {
            outer: vec![
                z(0.0, 0.0),
                z(0.0, 10.0),
                z(-10.0, 10.0 - 10.0 * t),
                z(-20.0, 10.0 - 10.0 * t),
                z(-20.0, 0.0),
            ],
            length: 20.0,
            max_radius: 10.0,
            ..TurnProfile::default()
        };
        let rr = 0.4;
        let f = finish_edges(
            &p,
            &EdgeFinish {
                deburr: false,
                rounds: vec![RoundRequest {
                    corner: z(0.0, 10.0),
                    radius: rr,
                }],
                ..EdgeFinish::default()
            },
        );
        assert_eq!(f.changes.len(), 1);
        assert!((f.changes[0].size - rr * 3f64.sqrt()).abs() < 1e-12);
        let exact = rr * rr * 3f64.sqrt() - 0.5 * rr * rr * (2.0 * PI / 3.0);
        assert!((round_area(rr, 60.0) - exact).abs() < 1e-12);
        let (area, _) = removed(&p, &f.profile);
        assert!(
            area >= exact - 1e-12 && area - exact <= arc_area_tol(rr, 60.0),
            "{area} vs {exact}"
        );
    }

    // Reference: closed form. A roundover R on the bore's mouth: the spandrel's centroid
    // lies ȳ outside the bore wall (r̄ = r + ȳ); the bore starts at the front face at
    // r + R and ends its arc at z = −R on the wall.
    #[test]
    fn roundover_on_the_bore_mouth() {
        let p = sleeve();
        let rr = 0.5;
        let f = finish_edges(
            &p,
            &EdgeFinish {
                deburr: false,
                rounds: vec![RoundRequest {
                    corner: z(0.0, 6.0),
                    radius: rr,
                }],
                ..EdgeFinish::default()
            },
        );
        assert!(f.notes.is_empty(), "{:?}", f.notes);
        let inner = &f.profile.inner;
        assert!(inner[0].distance(z(0.0, 6.5)) < 1e-12, "{:?}", inner[0]);
        assert!(f.profile.outer[0].distance(z(0.0, 6.5)) < 1e-12);
        let k = inner
            .iter()
            .position(|q| q.distance(z(-0.5, 6.0)) < 1e-12)
            .unwrap();
        assert_on_circle(&inner[..=k], z(-0.5, 6.5), rr);
        let a = rr * rr * (1.0 - PI / 4.0);
        let ybar = (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI) * rr;
        let (_, vol) = removed(&p, &f.profile);
        let exact = 2.0 * PI * (6.0 + ybar) * a;
        assert!(
            (vol - exact).abs() < 2.0 * PI * 6.5 * arc_area_tol(rr, 90.0),
            "{vol} vs {exact}"
        );
    }

    // Reference: closed form. A roundover picked on a 1 × 45° cone replaces it: the
    // faces are extended to their square edge, which gets the R1 spandrel instead of
    // the chamfer's triangle (A = ½ − (1 − π/4)).
    #[test]
    fn roundover_picked_on_a_cone_replaces_it() {
        let p = TurnProfile {
            outer: vec![
                z(0.0, 0.0),
                z(0.0, 9.0),
                z(-1.0, 10.0),
                z(-30.0, 10.0),
                z(-30.0, 0.0),
            ],
            length: 30.0,
            max_radius: 10.0,
            ..TurnProfile::default()
        };
        let corner = cone_corner(&p, z(0.0, 9.0), z(-1.0, 10.0)).expect("a cone");
        let f = finish_edges(
            &p,
            &EdgeFinish {
                rounds: vec![RoundRequest {
                    corner,
                    radius: 1.0,
                }],
                ..EdgeFinish::default()
            },
        );
        assert_eq!(f.changes.len(), 1);
        assert_eq!(f.changes[0].action, EdgeAction::Rounded);
        let (area, _) = removed(&p, &f.profile);
        // the roundover leaves more material than the chamfer did: area < 0
        let exact = (1.0 - PI / 4.0) - 0.5;
        assert!(
            area >= exact - 1e-12 && area - exact <= arc_area_tol(1.0, 90.0),
            "{area}"
        );
    }

    // Reference: closed form. Two R1 roundovers on a 1.5 mm face share it, 0.75 mm of
    // tangent length each, so both shrink to R0.75 (t = R on a square edge); an inside
    // corner and a parted edge are refused, and a chamfer on the same edge wins.
    #[test]
    fn roundovers_too_large_are_reduced_and_bad_edges_refused() {
        let p = TurnProfile {
            outer: vec![
                z(0.0, 0.0),
                z(0.0, 10.0),
                z(-1.5, 10.0),
                z(-1.5, 5.0),
                z(-30.0, 5.0),
                z(-30.0, 0.0),
            ],
            length: 30.0,
            max_radius: 10.0,
            ..TurnProfile::default()
        };
        let round = |z_: f64, r_: f64| RoundRequest {
            corner: z(z_, r_),
            radius: 1.0,
        };
        let f = finish_edges(
            &p,
            &EdgeFinish {
                deburr: false,
                rounds: vec![
                    round(0.0, 10.0),
                    round(-1.5, 10.0),
                    round(-1.5, 5.0),
                    round(-30.0, 5.0),
                ],
                ..EdgeFinish::default()
            },
        );
        let radii: Vec<f64> = f.changes.iter().map(|c| c.radius).collect();
        assert_eq!(radii.len(), 2);
        assert!(radii.iter().all(|r| (r - 0.75).abs() < 1e-12), "{radii:?}");
        assert!(
            f.notes
                .iter()
                .filter(|n| n.contains("reduced from R1 to R0.75"))
                .count()
                == 2,
            "{:?}",
            f.notes
        );
        assert!(f.notes.iter().any(|n| n.contains("cannot be rounded over")));
        assert!(f.notes.iter().any(|n| n.contains("back face")));
        let both = finish_edges(
            &p,
            &EdgeFinish {
                deburr: false,
                chamfers: vec![ChamferRequest {
                    corner: z(0.0, 10.0),
                    size: 0.5,
                }],
                rounds: vec![round(0.0, 10.0)],
                ..EdgeFinish::default()
            },
        );
        assert_eq!(both.changes.len(), 1);
        assert_eq!(both.changes[0].action, EdgeAction::Chamfered);
        assert!(both
            .notes
            .iter()
            .any(|n| n.contains("already has a chamfer")));
        // turned end for end, a roundover moves with the part
        let mut m = EdgeFinish {
            rounds: vec![round(-1.5, 10.0)],
            ..EdgeFinish::default()
        };
        m.mirror(30.0);
        assert!((m.rounds[0].corner.z + 28.5).abs() < 1e-12);
    }

    // Reference: ISO 13715 edge note for the default break: removal between half and
    // one and a half times the break, −0.1 / −0.3 for 0.2 mm.
    #[test]
    fn default_edge_note() {
        assert_eq!(EdgeFinish::default().edge_note(), "−0.1 / −0.3");
    }
}
