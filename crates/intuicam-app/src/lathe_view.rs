//! The lathe half-plane (z along the spindle, r up; ISO 841): the bar as the operations
//! leave it, the finished section, and the toolpath of the chosen operation with the tool
//! where the scrubber puts it. Drag to pan, scroll to zoom, double-click to fit.

use std::sync::Arc;

use egui::epaint::Mesh;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use geo::{MultiPolygon, TriangulateEarcut};
use intuicam_cam::simulate::remove;
use intuicam_cam::{MoveKind, OperationKind, Plan};
use intuicam_geom::lathe::Zr;

/// Pan and zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View2 {
    /// Model point at the centre of the view.
    pub centre: Zr,
    /// Pixels per mm.
    pub scale: f64,
    /// `false` until fitted to a plan.
    pub fitted: bool,
}

impl Default for View2 {
    fn default() -> Self {
        Self {
            centre: Zr::new(0.0, 0.0),
            scale: 5.0,
            fitted: false,
        }
    }
}

/// The bar after operations `0..=k`, triangulated for drawing, per `k`.
#[derive(Default)]
pub struct MaterialCache {
    states: Vec<Option<Arc<Vec<[Zr; 3]>>>>,
}

impl MaterialCache {
    /// Forgets every state (a new plan).
    pub fn clear(&mut self) {
        self.states.clear();
    }

    /// The material left after operation `k` (`None`: the raw bar).
    fn after(&mut self, plan: &Plan, k: Option<usize>) -> Arc<Vec<[Zr; 3]>> {
        let slot = k.map_or(0, |k| k + 1);
        if self.states.len() <= plan.operations.len() {
            self.states.resize(plan.operations.len() + 1, None);
        }
        if let Some(s) = &self.states[slot] {
            return s.clone();
        }
        let stock = plan.workpiece.stock();
        let cuts: Vec<_> = plan.operations[..slot]
            .iter()
            .map(|o| (o.outline.clone(), o.path.clone()))
            .collect();
        let left: MultiPolygon<f64> = if cuts.is_empty() {
            stock
        } else {
            remove(&stock, &cuts)
        };
        let tris: Vec<[Zr; 3]> = left
            .0
            .iter()
            .flat_map(|p| p.earcut_triangles())
            .map(|t| [t.v1(), t.v2(), t.v3()].map(|c| Zr::new(c.x, c.y)))
            .collect();
        let tris = Arc::new(tris);
        self.states[slot] = Some(tris.clone());
        tris
    }
}

/// What to show.
pub struct Scene<'a> {
    /// The plan.
    pub plan: &'a Plan,
    /// The chosen operation.
    pub selected: Option<usize>,
    /// Where along the chosen operation's path the tool is (0..1).
    pub scrub: f64,
}

fn fit(view: &mut View2, plan: &Plan, rect: Rect) {
    let w = &plan.workpiece;
    let z0 = (w.stock_back() - 8.0).min(w.chuck_face - 12.0);
    let z1 = w.stock_front + 12.0;
    let (r0, r1) = (-3.0, w.stock_radius + 12.0);
    view.scale =
        (f64::from(rect.width()) / (z1 - z0)).min(f64::from(rect.height()) / (r1 - r0)) * 0.95;
    view.centre = Zr::new((z0 + z1) / 2.0, (r0 + r1) / 2.0);
    view.fitted = true;
}

/// Display edges of a holder's radial projection. For an axial drill the
/// positive-radius collision envelope is also reflected across the tool axis.
/// Omit edges lying on that axis: they are internal to the full silhouette.
fn holder_display_edges(part: &[Zr], mirror: bool) -> Vec<[Zr; 2]> {
    let mut edges = Vec::new();
    for (&a, &b) in part.iter().zip(part.iter().cycle().skip(1)) {
        if mirror && a.r == 0.0 && b.r == 0.0 {
            continue;
        }
        edges.push([a, b]);
        if mirror {
            edges.push([Zr::new(a.z, -a.r), Zr::new(b.z, -b.r)]);
        }
    }
    edges
}

/// Draws the scene.
pub fn show(ui: &mut Ui, view: &mut View2, cache: &mut MaterialCache, scene: &Scene<'_>) {
    let size = ui.available_size().max(Vec2::splat(64.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    if !view.fitted || resp.double_clicked() {
        fit(view, scene.plan, rect);
    }
    if resp.dragged() {
        let d = resp.drag_delta();
        view.centre.z -= f64::from(d.x) / view.scale;
        view.centre.r += f64::from(d.y) / view.scale;
    }
    if resp.hovered() {
        let s = ui.input(|i| i.smooth_scroll_delta.y);
        if s != 0.0 {
            view.scale = (view.scale * (1.0 + f64::from(s) * 0.002)).clamp(0.2, 500.0);
        }
    }
    let c = rect.center();
    let v = *view;
    let to = move |p: Zr| -> Pos2 {
        Pos2::new(
            c.x + ((p.z - v.centre.z) * v.scale) as f32,
            c.y - ((p.r - v.centre.r) * v.scale) as f32,
        )
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_rgb(248, 249, 251));
    let plan = scene.plan;
    let w = &plan.workpiece;

    let fill = |tris: &[[Zr; 3]], col: Color32| {
        let mut m = Mesh::default();
        for t in tris {
            let base = m.vertices.len() as u32;
            for p in t {
                m.colored_vertex(to(*p), col);
            }
            m.add_triangle(base, base + 1, base + 2);
        }
        Shape::mesh(m)
    };

    // material: the raw bar faintly (including clamped grip inside jaws), then remaining stock
    let shown = scene.selected;
    let raw = cache.after(plan, None);
    let left = cache.after(plan, shown);
    painter.add(fill(&raw, Color32::from_rgb(226, 230, 236)));
    painter.add(fill(&left, Color32::from_rgb(150, 170, 196)));

    // chuck body & jaws drawn over the clamped stock border so jaw engagement is visible
    if !w.chuck.is_empty() {
        let mut tris: Vec<[Zr; 3]> = Vec::new();
        for poly in &w.chuck {
            let mut coords: Vec<geo::Coord<f64>> =
                poly.iter().map(|p| geo::Coord { x: p.z, y: p.r }).collect();
            if coords.len() >= 3 {
                coords.push(coords[0]);
                let gp = geo::Polygon::new(geo::LineString::new(coords), vec![]);
                for t in gp.earcut_triangles() {
                    tris.push([t.v1(), t.v2(), t.v3()].map(|p| Zr::new(p.x, p.y)));
                }
            }
            let mut pts: Vec<Pos2> = poly.iter().map(|p| to(*p)).collect();
            if let Some(first) = pts.first().copied() {
                pts.push(first);
            }
            painter.add(Shape::line(pts, Stroke::new(1.0, Color32::from_gray(85))));
        }
        painter.add(fill(
            &tris,
            Color32::from_rgba_unmultiplied(120, 125, 134, 155),
        ));
    } else {
        let jaw_len = w.grip_length.clamp(24.0, 40.0);
        let jaw = Rect::from_two_pos(
            to(Zr::new(w.chuck_face - jaw_len, w.stock_radius + 8.0)),
            to(Zr::new(w.chuck_face, w.stock_radius)),
        );
        painter.rect_filled(jaw, 0.0, Color32::from_gray(145));
    }
    if w.grip_length > 1e-3 {
        let clamped_rect = Rect::from_two_pos(
            to(Zr::new(w.stock_back(), w.stock_radius)),
            to(Zr::new(w.chuck_face, w.stock_inner_radius)),
        );
        painter.rect_stroke(
            clamped_rect,
            0.0,
            Stroke::new(1.2, Color32::from_rgb(200, 120, 0)),
            egui::StrokeKind::Inside,
        );
    }

    // finished section and axis
    let mut section: Vec<Pos2> = w.section.iter().map(|p| to(*p)).collect();
    if let Some(f) = section.first().copied() {
        section.push(f);
    }
    painter.add(Shape::line(
        section,
        Stroke::new(1.5, Color32::from_rgb(30, 40, 60)),
    ));
    painter.add(Shape::dashed_line(
        &[
            to(Zr::new(w.stock_back().min(w.chuck_face - 30.0) - 4.0, 0.0)),
            to(Zr::new(plan.tool_change.z + 5.0, 0.0)),
        ],
        Stroke::new(1.0, Color32::from_gray(120)),
        8.0,
        4.0,
    ));

    // the chosen operation's path, the tool on it
    if let Some(op) = shown.and_then(|k| plan.operations.get(k)) {
        for (from, m) in op.path.segments() {
            let (col, width) = match m.kind {
                MoveKind::Rapid => (Color32::from_rgb(220, 60, 60), 1.0),
                _ => (Color32::from_rgb(20, 110, 220), 1.4),
            };
            painter.line_segment([to(from), to(m.to)], Stroke::new(width, col));
        }
        if let Some(p) = point_along(&op.path, scene.scrub) {
            for part in &op.holder {
                if op.kind == OperationKind::Drilling {
                    for [a, b] in holder_display_edges(part, true) {
                        painter.line_segment(
                            [to(a + p), to(b + p)],
                            Stroke::new(1.2, Color32::from_rgb(95, 105, 120)),
                        );
                    }
                } else {
                    let mut pts: Vec<Pos2> = part.iter().map(|q| to(*q + p)).collect();
                    if let Some(f) = pts.first().copied() {
                        pts.push(f);
                    }
                    painter.add(Shape::line(
                        pts,
                        Stroke::new(1.2, Color32::from_rgb(95, 105, 120)),
                    ));
                }
            }
            let mut outline: Vec<Pos2> = op.outline.iter().map(|q| to(*q + p)).collect();
            if let Some(f) = outline.first().copied() {
                outline.push(f);
            }
            painter.add(Shape::line(
                outline,
                Stroke::new(1.5, Color32::from_rgb(230, 140, 20)),
            ));
        }
        painter.text(
            rect.left_top() + Vec2::new(10.0, 8.0),
            Align2::LEFT_TOP,
            format!("{}: {}", op.kind.label(), op.tool_name),
            FontId::proportional(15.0),
            Color32::from_gray(40),
        );
    }
    painter.text(
        rect.left_bottom() + Vec2::new(10.0, -8.0),
        Align2::LEFT_BOTTOM,
        "+Z to the right, +X up   (drag: pan, scroll: zoom, double-click: fit)",
        FontId::proportional(12.0),
        Color32::from_gray(110),
    );
}

/// The tool's reference point a fraction `t` of the way along a path, by length.
fn point_along(path: &intuicam_cam::Toolpath, t: f64) -> Option<Zr> {
    let segs: Vec<(Zr, Zr)> = path.segments().map(|(a, m)| (a, m.to)).collect();
    let total: f64 = segs.iter().map(|(a, b)| (*b - *a).length()).sum();
    if segs.is_empty() || total <= 0.0 {
        return Some(path.start);
    }
    let mut left = t.clamp(0.0, 1.0) * total;
    for (a, b) in &segs {
        let l = (*b - *a).length();
        if left <= l && l > 0.0 {
            return Some(*a + (*b - *a) * (left / l));
        }
        left -= l;
    }
    segs.last().map(|s| s.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: a cylinder of radius R has an axial silhouette of height 2R,
    // symmetric under (z, r) -> (z, -r); its axis is not a silhouette edge.
    #[test]
    fn drill_holder_display_is_symmetric() {
        let part = [
            Zr::new(10.0, 0.0),
            Zr::new(20.0, 0.0),
            Zr::new(20.0, 8.0),
            Zr::new(10.0, 8.0),
        ];
        let edges = holder_display_edges(&part, true);
        assert_eq!(edges.len(), 6);
        for [a, b] in &edges {
            assert!(a.r != 0.0 || b.r != 0.0);
            let reflected = [Zr::new(a.z, -a.r), Zr::new(b.z, -b.r)];
            assert!(edges.contains(&reflected));
        }
        assert_eq!(holder_display_edges(&part, false).len(), 4);
    }

    // Reference: arc length along a polyline (closed form): an L of legs 6 and 4 is 10
    // long, so 0.3 of it is 3 along the first leg and 0.8 is 2 along the second.
    #[test]
    fn point_along_is_by_length() {
        let mut p = intuicam_cam::Toolpath::new(Zr::new(0.0, 0.0));
        p.rapid(Zr::new(-6.0, 0.0));
        p.feed(Zr::new(-6.0, 4.0), 0.2);
        let at = |t| point_along(&p, t).unwrap();
        assert!((at(0.3) - Zr::new(-3.0, 0.0)).length() < 1e-12);
        assert!((at(0.8) - Zr::new(-6.0, 2.0)).length() < 1e-12);
        assert!((at(1.0) - Zr::new(-6.0, 4.0)).length() < 1e-12);
    }
}
