//! The stock that earlier transverse passes left standing, as a holder keep-out.
//!
//! A transverse (G72-pattern) pass feeds towards −x and its holder trails towards +r
//! and +z, over the columns the passes before it cut. Where a holder kept an earlier
//! pass short, that pass left stock standing above the part, and the next pass's holder
//! must clear that stock too, not only the part: the swept holder envelope against the
//! part alone runs straight through it (issue #251). The trailing-edge shadow of
//! [`crate::config::shadow`] models the stock a longitudinal pass (feed −z) leaves
//! under its holder; for transverse passes this module tracks it instead, pass by pass.
//!
//! The stock is kept as the upper envelope of columns of width [`Standing::dz`] over
//! the part (an outer profile seen from above, `r` a function of `z`). Every step
//! rounds the safe way: a column's top is lowered only to the highest point of the
//! insert's lower boundary over the whole column, and a holder's bottom over a column is
//! its lowest point there. Both boundaries are those of the convex outlines, evaluated
//! at the column edges and at every outline vertex between them (a convex polygon's
//! lower boundary is convex in `z`, so these are its extremes over the column).

use intuicam_geom::lathe::Zr;

/// Lowest (`upper` false) or highest (`upper` true) `r` of the convex polygon `poly`
/// on the vertical line at `z`, `None` where the line misses it.
fn boundary_at(poly: &[Zr], z: f64, upper: bool) -> Option<f64> {
    let n = poly.len();
    let mut best: Option<f64> = None;
    let mut take = |r: f64| {
        best = Some(best.map_or(r, |b| if upper { b.max(r) } else { b.min(r) }));
    };
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.z - z).abs() < 1e-12 {
            take(a.r);
        }
        if (a.z < z) != (b.z < z) && (b.z - a.z).abs() > 1e-15 {
            take(a.r + (b.r - a.r) * (z - a.z) / (b.z - a.z));
        }
    }
    best
}

/// Extreme of the lower boundary of the convex `poly` over `z ∈ [z0, z1]`: its lowest
/// point (`highest` false) or highest point (`highest` true); `None` where the column
/// misses the polygon (and, for `highest`, where the polygon does not span the whole
/// column, since the insert then leaves part of it uncut).
fn lower_over(poly: &[Zr], z0: f64, z1: f64, highest: bool) -> Option<f64> {
    let (lo, hi) = poly
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p.z), hi.max(p.z))
        });
    if hi < z0 || lo > z1 {
        return None;
    }
    if highest && (lo > z0 + 1e-12 || hi < z1 - 1e-12) {
        return None;
    }
    let mut zs = vec![z0.max(lo), z1.min(hi)];
    zs.extend(poly.iter().map(|p| p.z).filter(|&z| z > z0 && z < z1));
    zs.into_iter()
        .filter_map(|z| boundary_at(poly, z, false))
        .reduce(if highest { f64::max } else { f64::min })
}

/// The stock standing over the part during transverse roughing, column by column.
#[derive(Debug, Clone)]
pub struct Standing {
    /// z of the first column's −z edge.
    pub z0: f64,
    /// Column width (mm).
    pub dz: f64,
    /// Top of the material in each column (`−∞`: nothing stands there).
    pub top: Vec<f64>,
    insert: Vec<Zr>,
    holder: Vec<Vec<Zr>>,
    /// z extent of each holder part about the reference point.
    part_spans: Vec<(f64, f64)>,
    /// z extent of the holder about the reference point.
    holder_span: (f64, f64),
    insert_span: (f64, f64),
}

/// Column width (mm): the keep-out errs on the safe side by at most a column's worth
/// of the holder's slope.
pub const COLUMN: f64 = 0.02;

impl Standing {
    /// Bar stock of radius `stock_radius` over `z ∈ [z_back, z_front]`, nothing in
    /// front of `z_front`, for a tool whose convex cutting `insert` outline and convex
    /// `holder` parts are given about its reference point.
    #[must_use]
    pub fn bar(
        stock_radius: f64,
        z_back: f64,
        z_front: f64,
        insert: &[Zr],
        holder: &[Vec<Zr>],
    ) -> Self {
        let span = |ps: &mut dyn Iterator<Item = &Zr>| {
            ps.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.z), hi.max(p.z))
            })
        };
        let holder: Vec<Vec<Zr>> = holder.iter().filter(|p| p.len() >= 3).cloned().collect();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = ((z_front - z_back) / COLUMN).ceil().max(0.0) as usize;
        Self {
            z0: z_front - COLUMN * n as f64,
            dz: COLUMN,
            top: vec![stock_radius; n],
            insert: insert.to_vec(),
            part_spans: holder.iter().map(|p| span(&mut p.iter())).collect(),
            holder_span: span(&mut holder.iter().flatten()),
            insert_span: span(&mut insert.iter()),
            holder,
        }
    }

    fn column(&self, i: usize) -> (f64, f64) {
        #[allow(clippy::cast_precision_loss)]
        let a = self.z0 + self.dz * i as f64;
        (a, a + self.dz)
    }

    /// Indices of the columns that overlap `z ∈ [a, b]`.
    fn columns(&self, a: f64, b: f64) -> std::ops::Range<usize> {
        let n = self.top.len();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let idx = |z: f64| ((z - self.z0) / self.dz).floor().clamp(0.0, n as f64) as usize;
        idx(a)..(idx(b) + 1).min(n)
    }

    /// Top of the material at `z` (`−∞` outside the stock).
    #[must_use]
    pub fn top_at(&self, z: f64) -> f64 {
        let r = self.columns(z, z);
        self.top.get(r.start).copied().unwrap_or(f64::NEG_INFINITY)
    }

    /// The lowest reference-point `r` at `z` where no holder part, coming down from
    /// above, meets the standing stock: the largest `top − holder bottom` over the
    /// columns under the holder (`−∞` where nothing stands under it). A column does not
    /// count where the insert lies below all of the holder over it: the insert, coming
    /// down ahead of the holder, cuts it first (as
    /// [`crate::simulate::verify_with`] counts it).
    #[must_use]
    pub fn lowest(&self, z: f64) -> f64 {
        let mut need = f64::NEG_INFINITY;
        for i in self.columns(z + self.holder_span.0, z + self.holder_span.1) {
            let top = self.top[i];
            if top == f64::NEG_INFINITY {
                continue;
            }
            let (a, b) = self.column(i);
            for (part, &(lo, hi)) in self.holder.iter().zip(&self.part_spans) {
                let Some(h) = lower_over(part, a - z, b - z, false) else {
                    continue;
                };
                // only where the part stands over the column: a holder flush with the
                // insert's edge begins within the column the insert's edge is in (#657)
                let over = ((a - z).max(lo), (b - z).min(hi));
                if lower_over(&self.insert, over.0, over.1, true).is_none_or(|c| c > h) {
                    need = need.max(top - h);
                }
            }
        }
        need
    }

    /// `true` when the holder, moved by `(dz, dr)` with `dz, dr ≥ 0` from `(z, r)`, where
    /// the insert has just cut, stays clear of the standing stock. Conservative: the holder's bottom over each
    /// column is taken at its lowest anywhere along the move, at the move's start height.
    #[must_use]
    pub fn clear_moving(&self, z: f64, r: f64, dz: f64) -> bool {
        let dz = dz.max(0.0);
        self.columns(z + self.holder_span.0, z + self.holder_span.1 + dz)
            .all(|i| {
                let top = self.top[i];
                let (a, b) = self.column(i);
                top == f64::NEG_INFINITY
                    || self
                        .holder
                        .iter()
                        .zip(&self.part_spans)
                        .all(|(part, &(lo, _))| {
                            let Some(h) = lower_over(part, a - z - dz, b - z, false) else {
                                return true;
                            };
                            // the insert, which stood here, has cut below it (#657)
                            let cut = lower_over(&self.insert, (a - z).max(lo), b - z, true);
                            r + h >= top || cut.is_some_and(|c| c <= h)
                        })
            })
    }

    /// Takes the pass that brought the insert's reference point straight down to
    /// `(z, r)`: every column the insert spans whole is cut down to the insert's lower
    /// boundary there.
    pub fn cut_down_to(&mut self, z: f64, r: f64) {
        for i in self.columns(z + self.insert_span.0, z + self.insert_span.1) {
            let (a, b) = self.column(i);
            if let Some(h) = lower_over(&self.insert, a - z, b - z, true) {
                self.top[i] = self.top[i].min(r + h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(z0: f64, z1: f64, r0: f64, r1: f64) -> Vec<Zr> {
        vec![
            Zr::new(z0, r0),
            Zr::new(z1, r0),
            Zr::new(z1, r1),
            Zr::new(z0, r1),
        ]
    }

    // Reference: closed form. A flat-bottomed holder `L` long at height `b` over the
    // reference point stands clear of a column of height `t` exactly from `r = t − b`;
    // a square insert of width `w` cuts the columns it spans whole down to its bottom.
    #[test]
    fn flat_holder_over_a_flat_column_and_a_square_cut() {
        let insert = rect(0.0, 2.0, 0.0, 1.0);
        let holder = vec![rect(0.5, 10.5, 1.5, 5.0)];
        let mut s = Standing::bar(20.0, -30.0, 0.0, &insert, &holder);
        // nothing but bar: the holder clears it from 20 − 1.5
        assert!((s.lowest(-20.0) - 18.5).abs() < 1e-12);
        // in front of the face nothing stands
        assert_eq!(s.lowest(1.0), f64::NEG_INFINITY);
        // a pass down to r = 12 at z = −10 cuts z ∈ [−10, −8] to 12
        s.cut_down_to(-10.0, 12.0);
        assert!((s.top_at(-9.0) - 12.0).abs() < 1e-12);
        assert!((s.top_at(-7.9) - 20.0).abs() < 1e-12);
        // the next pass 1 mm back: its holder spans z ∈ [−10.5, −0.5], over bar at 20
        assert!((s.lowest(-11.0) - 18.5).abs() < 1e-12);
        // a shorter holder, z ∈ [1.5, 2.9] over the reference point: at z = −11 it lies
        // over the cut columns, half of them under the insert (z ∈ [−11, −9]), which
        // cuts those first and so does not count; the rest, cut to 12, need 12 − 1.5
        let short = vec![rect(1.5, 2.9, 1.5, 5.0)];
        let mut t = Standing::bar(20.0, -30.0, 0.0, &insert, &short);
        t.cut_down_to(-10.0, 12.0);
        assert!((t.lowest(-11.0) - 10.5).abs() < 1e-12);
        // moving it 0.2 towards +z at r = 10.5 reaches the uncut bar at z > −8
        assert!(t.clear_moving(-11.0, 10.5, 0.0));
        assert!(!t.clear_moving(-11.0, 10.5, 0.2));
        // a holder wholly over its own insert meets nothing the insert has not cut
        let over = vec![rect(0.5, 1.5, 1.5, 5.0)];
        let u = Standing::bar(20.0, -30.0, 0.0, &insert, &over);
        assert_eq!(u.lowest(-11.0), f64::NEG_INFINITY);
        // a holder that begins a hair behind the insert's edge and stands just above it: the
        // insert is in front of it everywhere, wherever the columns' edges lie (#657)
        let flush = vec![rect(0.000_4, 1.9, 0.01, 5.0)];
        let f = Standing::bar(20.0, -30.0, 0.0, &insert, &flush);
        for z in [-11.0, -11.003, -11.013] {
            assert_eq!(f.lowest(z), f64::NEG_INFINITY, "at {z}");
        }
        // in front of the insert's edge it meets the bar
        let proud = vec![rect(-0.001, 1.9, 0.01, 5.0)];
        let g = Standing::bar(20.0, -30.0, 0.0, &insert, &proud);
        assert!((g.lowest(-11.013) - 19.99).abs() < 1e-12);
    }

    // Reference: closed form. The lower boundary of a triangle with vertices (0, 0),
    // (10, 1), (0, 5) is the line r = z/10: lowest at the column's −z edge, highest at
    // its +z edge, and the column must lie within z ∈ [0, 10] to be cut whole.
    #[test]
    fn lower_boundary_extremes_over_a_column() {
        let tri = vec![Zr::new(0.0, 0.0), Zr::new(10.0, 1.0), Zr::new(0.0, 5.0)];
        assert!((lower_over(&tri, 2.0, 3.0, false).unwrap() - 0.2).abs() < 1e-12);
        assert!((lower_over(&tri, 2.0, 3.0, true).unwrap() - 0.3).abs() < 1e-12);
        assert_eq!(lower_over(&tri, 9.5, 10.5, true), None);
        assert!((lower_over(&tri, 9.5, 10.5, false).unwrap() - 0.95).abs() < 1e-12);
        assert_eq!(lower_over(&tri, 11.0, 12.0, false), None);
    }
}
