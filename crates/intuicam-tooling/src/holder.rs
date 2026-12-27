//! Toolholder bodies: the dimensions of a rectangular-shank holder (ISO 5610-1 symbols)
//! and its radial projection in the lathe half-plane, the region a collision check
//! sweeps along the toolpath beside the insert.
//!
//! The holder of an external tool lies below the cutting edge plane: ISO 5608:2012
//! §3.6.1 sets the height of the cutting edge `h1` equal to the shank height `h`, so the
//! shank's top face is the plane through the axis that holds the cutting edge. The
//! distance from the spindle axis of a point `(x, y)` of the holder is `√(x² + y²)`,
//! smallest at `y = 0`: the holder's radial projection is its plan view at centre
//! height, whatever its height `h`.

use crate::iso::{BarSpec, Hand, HolderSpec};
use crate::tool::CuttingGeometry;
use intuicam_geom::Zr;
use serde::{Deserialize, Serialize};

/// Dimensions of a toolholder body, named as in ISO 5610-1 (mm).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HolderBody {
    /// Shank height `h` (ISO 5608 position 6).
    pub h: f64,
    /// Shank width `b` (ISO 5608 position 7).
    pub b: f64,
    /// `f`: from the cutting corner to the back face of the shank, across the shank.
    /// For an either-hand (`N`) holder, from the nose centre, `b/2` by symmetry.
    pub f: f64,
    /// Tool length `l1`: from the cutting corner to the end of the shank (ISO 5608
    /// position 8, Table 6).
    pub l1: f64,
    /// Head length `l2`: from the cutting corner to where the head meets the plain shank.
    pub l2: f64,
    /// Where the numbers come from, and which of them are unverified.
    #[serde(default)]
    pub source: String,
    /// The measured plan view of the whole holder, when known: rows `[s, c_lo, c_hi]`
    /// (mm) about the insert's nose centre, `s` along the shank from the tip end, `c`
    /// across it, as the tool is (not mirrored for a left hand), straight between rows,
    /// a step where two rows share `s`. For an external tool `c` is `z` and `s` is `r`;
    /// for a boring bar `s` runs along the axis (`z`) and `c` is `−r`. When given, it
    /// replaces the box head and shank built from `b`, `f`, `l1` and `l2`, which then
    /// only describe the holder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<[f64; 3]>,
    /// `true` for a bar of round section (a boring bar `A08H`, a collar on it): across the
    /// spindle axis each row's `[c_lo, c_hi]` is then the diameter of a circle, not the
    /// side of a rectangle of height `h`. Ignored for external tools, whose projection is
    /// the plan whatever the section.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub round: bool,
}

/// `f` of ISO 5610 offset-shank holders by shank width `b`, and whether a source this
/// project could check confirms it: `b = 12 → 16` (Hoffmann Group data sheets for
/// SCLCR/SDJCR/SSSCR 1212F..), `b = 25 → 32` (Hoffmann PCLNR 2525M12). The other widths follow the
/// same catalogues' pattern and are **unverified**.
#[must_use]
pub fn offset_shank_f(b: f64) -> (f64, bool) {
    const TABLE: [(f64, f64, bool); 8] = [
        (8.0, 10.0, false),
        (10.0, 12.0, false),
        (12.0, 16.0, true),
        (16.0, 20.0, false),
        (20.0, 25.0, false),
        (25.0, 32.0, true),
        (32.0, 40.0, false),
        (40.0, 50.0, false),
    ];
    TABLE
        .iter()
        .find(|(w, _, _)| (w - b).abs() < 1e-9)
        .map_or((1.25 * b, false), |&(_, f, ok)| (f, ok))
}

/// How far (mm) the front of a bar known by its code only stands behind the nose centre of
/// its insert. No standard or catalogue read gives it: **assumed**, as in the tool models of
/// the Intui lathe (`IntuiLATHE`, `mechanics/params/tools.yaml`).
pub const BAR_FRONT: f64 = 0.5;

/// `f` of a round boring bar by its diameter `d`: from the cutting corner to the bar's
/// axis. Read from makers' data (Hoffmann Group, "centre-line offset"): 8 → 5
/// (S08K-SCLCR 06), 10 → 7 (article 260342, A10K-SDUCR07), 16 → 11 (articles 250036 and
/// 260724, A16). The other diameters follow the same series and are **unverified**.
/// `None` for a diameter outside it.
#[must_use]
pub fn bar_f(d: f64) -> Option<f64> {
    const TABLE: [(f64, f64); 8] = [
        (8.0, 5.0),
        (10.0, 7.0),
        (12.0, 9.0),
        (16.0, 11.0),
        (20.0, 13.0),
        (25.0, 17.0),
        (32.0, 22.0),
        (40.0, 27.0),
    ];
    let row = TABLE.iter().find(|(w, _)| (w - d).abs() < 1e-9);
    row.map(|&(_, f)| f)
}

impl HolderBody {
    /// The round bar a boring bar code names (`A16R-SCLCR09`), about the centre of a nose
    /// of `nose_radius`: its diameter and length from the code, its axis `f` from the
    /// cutting corner ([`bar_f`]). `None` where the code or the table gives no size. The
    /// bar is taken to begin [`BAR_FRONT`] behind the nose centre and to be a whole circle
    /// there, though real heads are cut away on the insert's side: that keeps more room
    /// than the bar needs. What of the head stands out beside the insert is left out; it lies
    /// behind the insert's edges.
    #[must_use]
    pub fn from_bar(bar: &BarSpec, nose_radius: f64) -> Option<Self> {
        let (d, l1, f) = (bar.diameter, bar.length?, bar_f(bar.diameter)?);
        let axis = f - nose_radius;
        let row = |s: f64| [s, axis - d / 2.0, axis + d / 2.0];
        Some(Self {
            h: d,
            b: d,
            f,
            l1,
            l2: 0.0,
            plan: vec![row(BAR_FRONT), row(l1 - nose_radius)],
            round: true,
            source: format!("from the boring bar code {}, f of its series", bar.code),
        })
    }

    /// The body of the holder an ISO 5608 code names, or `None` when the code gives no
    /// shank size. `f` comes from [`offset_shank_f`] (offset shank), `b` (straight shank,
    /// **unverified**) or `b/2` (either hand); `l1` from the length letter, or `8·b`
    /// (**unverified**) for a dash; `l2 = 4/3·b` (**unverified**; Hoffmann PCLNR 2525M12
    /// has 33, the Paulimot 12 mm holders 14–17 on the seller's photo).
    #[must_use]
    pub fn from_code(spec: &HolderSpec) -> Option<Self> {
        let (h, b) = spec.shank?;
        if h <= 0.0 || b <= 0.0 {
            return None;
        }
        let mut unverified = Vec::new();
        let f = match spec.hand {
            Hand::Neutral => b / 2.0,
            _ if spec.straight_shank => {
                unverified.push("f");
                b
            }
            _ => {
                let (f, ok) = offset_shank_f(b);
                if !ok {
                    unverified.push("f");
                }
                f
            }
        };
        let l1 = spec.length.unwrap_or_else(|| {
            unverified.push("l1");
            8.0 * b
        });
        unverified.push("l2");
        Some(Self {
            h,
            b,
            f,
            l1,
            l2: 4.0 / 3.0 * b,
            plan: Vec::new(),
            round: false,
            source: format!(
                "from the ISO 5608 code {}; unverified: {}",
                spec.code,
                unverified.join(", ")
            ),
        })
    }

    /// The rows `[s, c_lo, c_hi]` of a bar's plan view: the measured [`HolderBody::plan`],
    /// or the plain shank `[f − b, f]` over `l1`.
    fn bar_rows(&self) -> Vec<[f64; 3]> {
        if !self.plan.is_empty() {
            return self.plan_rows(None);
        }
        if self.b <= 0.0 || self.l1 <= 0.0 {
            return Vec::new();
        }
        let row = |s: f64| [s, self.f - self.b, self.f];
        vec![row(0.0), row(self.l1)]
    }

    /// The plan view of a boring bar's body in convex parts `(z = s, r = c)`, counter-
    /// clockwise, about the insert's nose centre and as if it cut outside.
    #[must_use]
    pub fn bar_parts(&self) -> Vec<Vec<Zr>> {
        convex_runs(&self.bar_rows())
            .into_iter()
            .map(transposed)
            .collect()
    }

    /// [`HolderBody::bar_parts`] as one polygon.
    #[must_use]
    pub fn bar_outline(&self) -> Vec<Zr> {
        transposed(rows_outline(&self.bar_rows()))
    }

    /// Conservative radial projection of a boring bar's body about the insert's nose
    /// centre, in convex parts `(z, r − r_tip)` of the planner's internal frame (the bar
    /// lies on the axis side of the tip, `r − r_tip < 0`; the shank runs towards `+z`,
    /// the clamping, `−z` for a left hand), for a tip at radius `r_tip` from the spindle
    /// axis. The bar's axis is parallel to the spindle axis, its cross-section the
    /// rectangle `h × b`: along the radial direction `c ∈ [c_lo, c_hi]` of the measured
    /// [`HolderBody::plan`] (or `[f − b, f]` and `s ∈ [0, l1]` without one), `h` at centre
    /// height (ISO 5608:2012 §3.6.1: `h1 = h`, the tip at `y = 0`); for a
    /// [`HolderBody::round`] bar the circle on that diameter instead
    /// ([`circle_radial_interval`]). A point `(x, y)` lies
    /// `√(x² + y²)` from the axis ([`rect_radial_interval`]): the part spans from the
    /// nearest edge (0 where the bar crosses the axis) to the farthest corner. The insert
    /// is not included. Empty for `r_tip ≤ 0` or no dimensions.
    #[must_use]
    pub fn internal_parts(&self, r_tip: f64, hand: Hand) -> Vec<Vec<Zr>> {
        if r_tip.is_nan() || r_tip <= 0.0 || self.h <= 0.0 {
            return Vec::new();
        }
        let rows = self.bar_rows();
        let hh = self.h / 2.0;
        // the radial position x = r_tip − c: the tip is at c = 0, the bar at c > 0
        let ends = |r: &[f64; 3]| {
            if self.round {
                circle_radial_interval(r_tip - (r[1] + r[2]) / 2.0, (r[2] - r[1]) / 2.0)
            } else {
                rect_radial_interval(r_tip - r[2], r_tip - r[1], hh)
            }
        };
        rows.windows(2)
            .filter(|w| w[1][0] - w[0][0] >= 1e-9)
            .map(|w| {
                band(
                    w[0][0],
                    w[1][0],
                    (ends(&w[0]).0, ends(&w[1]).0),
                    (ends(&w[0]).1, ends(&w[1]).1),
                    r_tip,
                    hand,
                )
            })
            .collect()
    }

    /// Radial projection of the holder about the insert's nose centre, for an external
    /// tool, counter-clockwise in (z, r), as [`CuttingGeometry::outline`] places the
    /// insert: the head, cut back to the insert's two cutting edge lines (no holder
    /// stands in front of its own cutting edges), and the plain shank from `l2` to `l1`.
    /// A left-hand holder is the mirror image in `z`.
    #[must_use]
    pub fn outline(&self, g: &CuttingGeometry, hand: Hand) -> Vec<Zr> {
        if !self.plan.is_empty() {
            return self.plan_outline(Some((g, hand)));
        }
        let Layout {
            mut head,
            front,
            back,
            r_head,
            r_end,
        } = self.layout(g, hand);
        // the plain shank continues the head's back face up to l1: in the CCW head the
        // top edge runs from its right end to its left end; the shank goes in between
        let on_top = |p: &Zr| (p.r - r_head).abs() < 1e-9;
        let right = head
            .iter()
            .enumerate()
            .filter(|(_, p)| on_top(p))
            .max_by(|a, b| a.1.z.total_cmp(&b.1.z));
        let mut pts = match right {
            _ if r_end <= r_head || head.len() < 3 => std::mem::take(&mut head),
            Some((i, tr)) if (tr.z - back).abs() < 1e-9 => {
                let tl = head[(i + 1) % head.len()];
                if on_top(&tl) && tl.z <= front + 1e-9 {
                    let mut p = head[..=i].to_vec();
                    p.extend([
                        Zr::new(back, r_end),
                        Zr::new(front, r_end),
                        Zr::new(front, r_head),
                    ]);
                    p.extend_from_slice(&head[i + 1..]);
                    p
                } else {
                    union_box(&head, front, back, r_head, r_end)
                }
            }
            _ => union_box(&head, front, back, r_head, r_end),
        };
        dedup(&mut pts);
        mirror_if_left(pts, hand)
    }

    /// The same region as [`HolderBody::outline`] in convex parts, counter-clockwise:
    /// the head and the plain shank. A convex part swept along a straight move covers
    /// exactly the convex hull of its two end positions; the whole outline is not convex.
    #[must_use]
    pub fn parts(&self, g: &CuttingGeometry, hand: Hand) -> Vec<Vec<Zr>> {
        if !self.plan.is_empty() {
            return self.plan_parts(Some((g, hand)));
        }
        let Layout {
            head,
            front,
            back,
            r_head,
            r_end,
        } = self.layout(g, hand);
        let mut out = Vec::new();
        if head.len() >= 3 {
            out.push(mirror_if_left(head, hand));
        }
        if r_end > r_head && back > front {
            let shank = vec![
                Zr::new(front, r_head),
                Zr::new(back, r_head),
                Zr::new(back, r_end),
                Zr::new(front, r_end),
            ];
            out.push(mirror_if_left(shank, hand));
        }
        out
    }

    /// The right-hand layout: the head (convex, CCW), the shank's faces and the radii
    /// where the plain shank starts and ends.
    fn layout(&self, g: &CuttingGeometry, hand: Hand) -> Layout {
        let rn = g.nose_radius.max(0.0);
        // cutting corner (ISO 5610's reference for f and l1): the tangents to the nose
        // along z and r; an either-hand holder is centred on the nose
        let (z_ref, r0) = match hand {
            Hand::Neutral => (0.0, -rn),
            _ => (-rn, -rn),
        };
        let back = z_ref + self.f;
        let front = back - self.b;
        // the head reaches forward to the corner or the shank's front face, whichever
        // is further; the insert beyond it is the insert's own outline
        let reach = z_ref.min(front);
        let r_head = r0 + self.l2.max(0.0);
        let r_end = r0 + self.l1.max(self.l2);
        // behind both cutting edges, extended beyond the insert: the lines tangent to
        // the nose (one nose radius out from the centre) in the edges' directions
        let lead = g.lead_direction_deg().to_radians();
        let trail = g.trail_direction_deg().to_radians();
        let (dl, dt) = (
            Zr::new(lead.cos(), lead.sin()),
            Zr::new(trail.cos(), trail.sin()),
        );
        // The head steps over to the plain shank at l2 (as on the Paulimot holders).
        // The head starts at the nose centre's height: below it, round the nose, the
        // insert alone stands (the sharp corner ahead of the nose arc is not holder:
        // it would reach into the material the nose radius leaves on the part).
        let head = vec![
            Zr::new(reach, 0.0),
            Zr::new(back, 0.0),
            Zr::new(back, r_head),
            Zr::new(reach, r_head),
        ];
        // signed distance behind the lead edge (towards +z), above the trail edge
        // (towards +r) and below the chamfer
        let head = clip(&head, |p| rn - (dl.z * p.r - dl.r * p.z));
        let mut head = clip(&head, |p| rn + (dt.z * p.r - dt.r * p.z));
        dedup(&mut head);
        Layout {
            head,
            front,
            back,
            r_head,
            r_end,
        }
    }
}

impl HolderBody {
    /// The measured [`HolderBody::plan`] as one polygon, counter-clockwise, in the
    /// plan's own frame (`z = c`, `r = s`: the lathe frame of an external tool). With
    /// `edges`, the head (all but the plain shank, the last band) is cut back behind the
    /// insert's two cutting edges, extended (the lines tangent to the nose in the edges'
    /// directions, mirrored for a left hand), as [`HolderBody::outline`] does: for
    /// turning tools, whose photographed head includes the insert. Empty without a plan.
    #[must_use]
    pub fn plan_outline(&self, edges: Option<(&CuttingGeometry, Hand)>) -> Vec<Zr> {
        rows_outline(&self.plan_rows(edges))
    }

    /// [`HolderBody::plan_outline`] in convex parts, counter-clockwise: runs of rows over
    /// which the `c_lo` side is convex and the `c_hi` side concave (as functions of `s`),
    /// broken at every step.
    #[must_use]
    pub fn plan_parts(&self, edges: Option<(&CuttingGeometry, Hand)>) -> Vec<Vec<Zr>> {
        convex_runs(&self.plan_rows(edges))
    }

    /// The plan's rows, ordered along the shank, each with `c_lo ≤ c_hi`; with `edges`,
    /// the head's rows narrowed to the side of both edge lines that holds the nose
    /// centre, with a row added wherever a side crosses a line (so that the sides stay
    /// exact between rows), and rows the lines leave empty dropped.
    fn plan_rows(&self, edges: Option<(&CuttingGeometry, Hand)>) -> Vec<[f64; 3]> {
        let rows: Vec<[f64; 3]> = self
            .plan
            .iter()
            .filter(|r| r.iter().all(|v| v.is_finite()) && r[1] <= r[2])
            .copied()
            .collect();
        let Some((g, hand)) = edges else { return rows };
        if rows.len() < 3 {
            return rows;
        }
        // a·z + b·r + c ≥ 0 behind each edge line (see `layout`)
        let rn = g.nose_radius.max(0.0);
        let lead = g.lead_direction_deg().to_radians();
        let trail = g.trail_direction_deg().to_radians();
        let flip = if hand == Hand::Left { -1.0 } else { 1.0 };
        let lines = [
            (flip * lead.sin(), -lead.cos(), rn),
            (-flip * trail.sin(), trail.cos(), rn),
        ];
        // z bounds of one row: (lowest, highest) z the lines allow at r
        let bounds = |r: f64| {
            let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
            for &(a, b, c) in &lines {
                if a > 1e-12 {
                    lo = lo.max(-(b * r + c) / a);
                } else if a < -1e-12 {
                    hi = hi.min(-(b * r + c) / a);
                } else if b * r + c < 0.0 {
                    return (f64::INFINITY, f64::NEG_INFINITY);
                }
            }
            (lo, hi)
        };
        // the plain shank (the last band) is kept whole: an edge line, extended that
        // far, may cross it
        let head = rows.len() - 2;
        let mut dense: Vec<[f64; 3]> = Vec::new();
        for i in 0..rows.len() {
            dense.push(rows[i]);
            if i + 1 >= head || rows[i + 1][0] - rows[i][0] < 1e-9 {
                continue;
            }
            // where a side meets a bound inside the band [i, i+1]: both are straight
            // over the band only between the bounds' own corners, so sample the crossings
            // of each side with each line
            let (s0, s1) = (rows[i][0], rows[i + 1][0]);
            let mut cuts = Vec::new();
            for &(a, b, c) in &lines {
                for k in 1..=2 {
                    let f = |row: &[f64; 3]| a * row[k] + b * row[0] + c;
                    let (f0, f1) = (f(&rows[i]), f(&rows[i + 1]));
                    if f0 * f1 < 0.0 {
                        cuts.push(s0 + (s1 - s0) * f0 / (f0 - f1));
                    }
                }
            }
            // and where the two lines' bounds cross each other
            let (b0, b1) = (bounds(s0), bounds(s1));
            let g0 = b0.1 - b0.0;
            let g1 = b1.1 - b1.0;
            if g0.is_finite() && g1.is_finite() && g0 * g1 < 0.0 {
                cuts.push(s0 + (s1 - s0) * g0 / (g0 - g1));
            }
            cuts.sort_by(f64::total_cmp);
            for s in cuts {
                let t = (s - s0) / (s1 - s0);
                dense.push([
                    s,
                    rows[i][1] + t * (rows[i + 1][1] - rows[i][1]),
                    rows[i][2] + t * (rows[i + 1][2] - rows[i][2]),
                ]);
            }
        }
        let shank_from = dense.len() - 2;
        dense
            .into_iter()
            .enumerate()
            .filter_map(|(i, [s, lo, hi])| {
                if i >= shank_from {
                    return Some([s, lo, hi]);
                }
                let (bl, bh) = bounds(s);
                let (lo, hi) = (lo.max(bl), hi.min(bh));
                (lo <= hi).then_some([s, lo, hi])
            })
            .collect()
    }
}

/// Plan rows `[s, c_lo, c_hi]` as one polygon, counter-clockwise in `(z = c, r = s)`.
fn rows_outline(rows: &[[f64; 3]]) -> Vec<Zr> {
    if rows.len() < 2 {
        return Vec::new();
    }
    // up the c_hi side, down the c_lo side
    let mut p: Vec<Zr> = rows.iter().map(|r| Zr::new(r[2], r[0])).collect();
    p.extend(rows.iter().rev().map(|r| Zr::new(r[1], r[0])));
    dedup(&mut p);
    p
}

/// Plan rows in convex parts, see [`HolderBody::plan_parts`].
fn convex_runs(rows: &[[f64; 3]]) -> Vec<Vec<Zr>> {
    let slope = |i: usize, c: usize| (rows[i + 1][c] - rows[i][c]) / (rows[i + 1][0] - rows[i][0]);
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < rows.len() {
        if rows[i + 1][0] - rows[i][0] < 1e-9 {
            i += 1;
            continue;
        }
        // extend the run [i, j] while the next band keeps both sides convex
        let mut j = i + 1;
        while j + 1 < rows.len()
            && rows[j + 1][0] - rows[j][0] >= 1e-9
            && slope(j, 1) >= slope(j - 1, 1) - 1e-12
            && slope(j, 2) <= slope(j - 1, 2) + 1e-12
        {
            j += 1;
        }
        let mut p: Vec<Zr> = rows[i..=j].iter().map(|r| Zr::new(r[2], r[0])).collect();
        p.extend(rows[i..=j].iter().rev().map(|r| Zr::new(r[1], r[0])));
        dedup(&mut p);
        if p.len() >= 3 {
            out.push(p);
        }
        i = j;
    }
    out
}

/// `p` with `z` and `r` exchanged, its orientation kept.
fn transposed(p: Vec<Zr>) -> Vec<Zr> {
    p.into_iter().rev().map(|q| Zr::new(q.r, q.z)).collect()
}

struct Layout {
    head: Vec<Zr>,
    front: f64,
    back: f64,
    r_head: f64,
    r_end: f64,
}

pub(crate) fn mirror_if_left(pts: Vec<Zr>, hand: Hand) -> Vec<Zr> {
    if hand == Hand::Left {
        pts.iter().rev().map(|p| Zr::new(-p.z, p.r)).collect()
    } else {
        pts
    }
}

/// Distances from the spindle axis `(near, far)` of a rectangular cross-section
/// `x ∈ [x0, x1]`, `y ∈ [−hh, hh]` of a bar whose axis is parallel to the spindle axis
/// (`x` radial towards the tip, `y` along the centre-height normal): a point `(x, y)` lies
/// `√(x² + y²)` from the axis. The section straddles `y = 0`, so the nearest point is on
/// that line, `0` if it straddles the axis too; the farthest is a corner.
#[must_use]
pub fn rect_radial_interval(x0: f64, x1: f64, hh: f64) -> (f64, f64) {
    let (lo, hi) = (x0.min(x1), x0.max(x1));
    let near = if lo <= 0.0 && hi >= 0.0 {
        0.0
    } else {
        lo.abs().min(hi.abs())
    };
    (near, lo.abs().max(hi.abs()).hypot(hh))
}

/// Distances from the spindle axis `(near, far)` of a round bar of radius `a` whose axis
/// parallel to the spindle axis stands `e` from it: `[max(0, |e| − a), |e| + a]`.
#[must_use]
pub fn circle_radial_interval(e: f64, a: f64) -> (f64, f64) {
    ((e.abs() - a).max(0.0), e.abs() + a)
}

/// Convex quadrilateral of a band `s ∈ [s0, s1]` in `(z, r − r_tip)`, counter-clockwise
/// (mirrored in `z` for a left hand): flat on the near side at the smaller of the two near
/// distances (the near distance is convex in `s`, so its minimum lies at an end or is 0),
/// straight between the far distances (convex in `s`, so the chord is conservative).
fn band(s0: f64, s1: f64, n: (f64, f64), f: (f64, f64), r_tip: f64, hand: Hand) -> Vec<Zr> {
    let near = n.0.min(n.1) - r_tip;
    let mut p = vec![
        Zr::new(s0, near),
        Zr::new(s1, near),
        Zr::new(s1, f.1 - r_tip),
        Zr::new(s0, f.0 - r_tip),
    ];
    if hand == Hand::Left {
        p = p.into_iter().rev().map(|q| Zr::new(-q.z, q.r)).collect();
    }
    p
}

/// Fallback when the head's top edge does not span the shank: the head, then the shank
/// box as its own loop is not representable as one simple polygon, so take the convex
/// hull of both (conservative: it contains the true union).
fn union_box(head: &[Zr], front: f64, back: f64, r0: f64, r1: f64) -> Vec<Zr> {
    let mut all: Vec<Zr> = head.to_vec();
    all.extend([
        Zr::new(front, r0),
        Zr::new(back, r0),
        Zr::new(back, r1),
        Zr::new(front, r1),
    ]);
    convex_hull(all)
}

fn convex_hull(mut p: Vec<Zr>) -> Vec<Zr> {
    p.sort_by(|a, b| a.z.total_cmp(&b.z).then(a.r.total_cmp(&b.r)));
    p.dedup_by(|a, b| (a.z - b.z).abs() < 1e-12 && (a.r - b.r).abs() < 1e-12);
    if p.len() < 3 {
        return p;
    }
    let cross = |o: Zr, a: Zr, b: Zr| (a.z - o.z) * (b.r - o.r) - (a.r - o.r) * (b.z - o.z);
    let mut lower: Vec<Zr> = Vec::new();
    for &q in &p {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], q) <= 0.0 {
            lower.pop();
        }
        lower.push(q);
    }
    let mut upper: Vec<Zr> = Vec::new();
    for &q in p.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], q) <= 0.0 {
            upper.pop();
        }
        upper.push(q);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Sutherland–Hodgman: the part of `poly` where `side(p) ≥ 0`; exact for a convex
/// polygon, and for any simple one whose part on that side is connected.
fn clip(poly: &[Zr], side: impl Fn(Zr) -> f64) -> Vec<Zr> {
    let mut out = Vec::with_capacity(poly.len() + 2);
    for (i, &a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let (sa, sb) = (side(a), side(b));
        if sa >= 0.0 {
            out.push(a);
        }
        if (sa >= 0.0) != (sb >= 0.0) {
            let t = sa / (sa - sb);
            out.push(Zr::new(a.z + t * (b.z - a.z), a.r + t * (b.r - a.r)));
        }
    }
    out
}

fn dedup(p: &mut Vec<Zr>) {
    p.dedup_by(|a, b| (a.z - b.z).abs() < 1e-9 && (a.r - b.r).abs() < 1e-9);
    while p.len() > 1 {
        let (a, b) = (p[0], p[p.len() - 1]);
        if (a.z - b.z).abs() < 1e-9 && (a.r - b.r).abs() < 1e-9 {
            p.pop();
        } else {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::{Tool, ToolKind};

    fn tool(insert: &str, holder: &str) -> Tool {
        Tool {
            id: "t".into(),
            name: "t".into(),
            number: 1,
            kind: ToolKind::Turning {
                insert: insert.into(),
                holder: holder.into(),
                internal: false,
                min_bore_diameter: 0.0,
                body: None,
            },
        }
    }

    /// z extent of the polygon's section at radius `r`.
    fn slice(p: &[Zr], r: f64) -> Option<(f64, f64)> {
        let mut zs = Vec::new();
        for (i, a) in p.iter().enumerate() {
            let b = p[(i + 1) % p.len()];
            if (a.r - r) * (b.r - r) <= 0.0 && (a.r - b.r).abs() > 1e-12 {
                zs.push(a.z + (r - a.r) / (b.r - a.r) * (b.z - a.z));
            }
        }
        let lo = zs.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = zs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (lo <= hi).then_some((lo, hi))
    }

    // Reference: Hoffmann Group data sheet for PCLNR 2525M12 (dimensions to DIN ISO
    // 5610): f = 32, l1 = 150 (ISO 5608:2012 Table 6: M = 150), h = b = 25. The plain
    // shank lies between f − b and f behind the cutting corner (ISO 5610-1 definition of
    // f), up to l1 from it.
    #[test]
    fn pclnr_2525m12() {
        let spec = HolderSpec::parse("PCLNR 2525M12").unwrap();
        let body = HolderBody::from_code(&spec).unwrap();
        assert_eq!((body.h, body.b, body.f, body.l1), (25.0, 25.0, 32.0, 150.0));
        let t = tool("CNMG 120408", "PCLNR 2525M12");
        let o = t.holder_outline().unwrap();
        let rn = 0.8;
        let (lo, hi) = slice(&o, -rn + 100.0).unwrap();
        assert!((lo - (-rn + 7.0)).abs() < 1e-9, "{lo}");
        assert!((hi - (-rn + 32.0)).abs() < 1e-9, "{hi}");
        let top = o.iter().map(|p| p.r).fold(f64::NEG_INFINITY, f64::max);
        assert!((top - (-rn + 150.0)).abs() < 1e-9);
        assert!(
            intuicam_geom::lathe::polygon_area(&o) > 0.0,
            "counter-clockwise"
        );
    }

    // Reference: ISO 3002-1 — the major and minor cutting edges leave the corner at κr
    // and κr' from the feed direction; a holder stands behind its own cutting edges,
    // extended past the insert (lines tangent to the nose in the edges' directions).
    // Only the head: the plain shank beyond l2 is straight and may cross an edge line
    // extended that far.
    #[test]
    fn head_stays_behind_the_cutting_edges() {
        for (insert, holder) in [
            ("CNMG 120408", "PCLNR 2525M12"),
            ("VBMT 160404", "SVJBR 2525M16"),
            ("DCMT 070204", "SDJCR 1212F07"),
            ("SCMT 09T304", "SSSCR 1212F09"),
            ("DCMT 070204", "SDNCN 1212F07"),
        ] {
            let t = tool(insert, holder);
            let g = t.geometry().unwrap();
            let rn = g.nose_radius;
            let l2 = HolderBody::from_code(&HolderSpec::parse(holder).unwrap())
                .unwrap()
                .l2;
            let o = t.holder_outline().unwrap();
            for (deg, sign) in [
                (g.lead_direction_deg(), -1.0),
                (g.trail_direction_deg(), 1.0),
            ] {
                let d = Zr::new(deg.to_radians().cos(), deg.to_radians().sin());
                for p in o.iter().filter(|p| p.r < -rn + l2 - 1e-9) {
                    let behind = rn + sign * (d.z * p.r - d.r * p.z);
                    assert!(behind > -1e-9, "{holder}: {p:?} in front of an edge");
                }
            }
        }
    }

    // Reference: symmetry — an either-hand holder whose two edges make equal angles
    // with the feed direction (κr = κr') is its own mirror image about the nose centre.
    #[test]
    fn either_hand_is_symmetric() {
        let g = CuttingGeometry {
            nose_radius: 0.4,
            entering_angle_deg: 62.5,
            included_angle_deg: 55.0,
            edge_length: 7.75,
            width: 0.0,
            internal: false,
        };
        let body = HolderBody {
            h: 12.0,
            b: 12.0,
            f: 6.0,
            l1: 100.0,
            l2: 11.0,
            source: String::new(),
            plan: Vec::new(),
            round: false,
        };
        let o = body.outline(&g, Hand::Neutral);
        for r in [0.0, 2.0, 5.0, 10.0, 10.9, 11.0, 30.0, 99.0] {
            let (lo, hi) = slice(&o, r).unwrap();
            assert!((lo + hi).abs() < 1e-9, "r {r}: [{lo}, {hi}]");
        }
    }

    // Reference: closed form — the convex parts tile the outline: their areas add up
    // to the outline's, each is convex (all turns the same way).
    #[test]
    fn parts_tile_the_outline() {
        use intuicam_geom::lathe::polygon_area;
        for (insert, holder) in [
            ("CNMG 120408", "PCLNR 2525M12"),
            ("DCMT 070204", "SDJCR 1212F07"),
            ("SCMT 09T304", "SSSCR 1212F09"),
            ("DCMT 070204", "SDNCN 1212F07"),
            ("CCMT 060204", "SCLCL 1212F06"),
        ] {
            let t = tool(insert, holder);
            let g = t.geometry().unwrap();
            let spec = HolderSpec::parse(holder).unwrap();
            let body = HolderBody::from_code(&spec).unwrap();
            let whole = polygon_area(&body.outline(&g, spec.hand));
            let parts = body.parts(&g, spec.hand);
            let sum: f64 = parts.iter().map(|p| polygon_area(p)).sum();
            assert!(
                (whole - sum).abs() < 1e-9 * whole,
                "{holder}: {whole} vs {sum}"
            );
            for p in &parts {
                for i in 0..p.len() {
                    let (a, b, c) = (p[i], p[(i + 1) % p.len()], p[(i + 2) % p.len()]);
                    let cross = (b.z - a.z) * (c.r - b.r) - (b.r - a.r) * (c.z - b.z);
                    assert!(cross > -1e-9, "{holder}: part not convex at {b:?}");
                }
            }
        }
    }

    // Reference: ISO 5608:2012 §3.5 — a left-hand holder is the mirror image of the
    // right-hand one.
    #[test]
    fn left_hand_is_the_mirror_image() {
        let r = tool("CCMT 060204", "SCLCR 1212F06")
            .holder_outline()
            .unwrap();
        let l = tool("CCMT 060204", "SCLCL 1212F06")
            .holder_outline()
            .unwrap();
        for rr in [0.0, 3.0, 10.0, 40.0] {
            let (a, b) = (slice(&r, rr).unwrap(), slice(&l, rr).unwrap());
            assert!((a.0 + b.1).abs() < 1e-9 && (a.1 + b.0).abs() < 1e-9, "{rr}");
        }
    }
}
