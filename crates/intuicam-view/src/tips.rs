//! The card of a setting's tip (`intuicam-tips`): title, a sentence or two, and the
//! drawing of the setting's effect, painted with egui in the current theme.
//!
//! Plan: IntuiCAM `docs/plans/setting-tips.md`.

use egui::epaint::Mesh;
use egui::{Color32, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, Vec2};
use geo::TriangulateEarcut;
use intuicam_theme::ViewColors;
use intuicam_tips::svg::Fit;
use intuicam_tips::{Illustration, Item, Panel, Role, Tip};

/// The theme colour of a drawing role.
#[must_use]
pub fn colour(role: Role, v: &ViewColors) -> Color32 {
    match role {
        Role::Stock => v.raw_stock.c(),
        Role::Part => v.part.c(),
        // the insert's colour, light: what the next (finishing) cut takes
        Role::Leftover => v.insert.c().gamma_multiply(0.45),
        Role::Feed => v.feed.c(),
        Role::Rapid => v.rapid.c(),
        Role::Finish => v.insert.c(),
        Role::Ink => v.caption.c(),
        Role::Chuck => v.jaw.c(),
    }
}

/// Width of one drawing in the card (points).
pub const PANEL_WIDTH: f32 = 230.0;
/// Height of one drawing in the card (points).
pub const PANEL_HEIGHT: f32 = 130.0;

/// Paints `panel` into a newly allocated `size` box.
pub fn paint_panel(ui: &mut Ui, panel: &Panel, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let tv = intuicam_theme::current(ui.ctx()).view;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, tv.background.c());
    let fit = Fit::new(panel, f64::from(size.x), f64::from(size.y));
    let to = |q| {
        let (x, y) = fit.at(q);
        rect.min + Vec2::new(x as f32, y as f32)
    };
    for item in &panel.items {
        match item {
            Item::Region {
                rings,
                role,
                outline,
            } => {
                let col = colour(*role, &tv);
                for ring in rings {
                    if ring.len() < 3 {
                        continue;
                    }
                    let coords: Vec<geo::Coord<f64>> =
                        ring.iter().map(|p| geo::Coord { x: p.z, y: p.r }).collect();
                    let gp = geo::Polygon::new(geo::LineString::new(coords), vec![]);
                    let mut m = Mesh::default();
                    for t in gp.earcut_triangles() {
                        let base = m.vertices.len() as u32;
                        for c in [t.v1(), t.v2(), t.v3()] {
                            m.colored_vertex(to(intuicam_geom::lathe::Zr::new(c.x, c.y)), col);
                        }
                        m.add_triangle(base, base + 1, base + 2);
                    }
                    painter.add(Shape::mesh(m));
                    if *outline {
                        let mut pts: Vec<Pos2> = ring.iter().map(|p| to(*p)).collect();
                        pts.push(pts[0]);
                        painter.add(Shape::line(pts, Stroke::new(1.0, tv.section.c())));
                    }
                }
            }
            Item::Line { pts, role, width } => {
                painter.add(Shape::line(
                    pts.iter().map(|p| to(*p)).collect(),
                    Stroke::new(*width, colour(*role, &tv)),
                ));
            }
            Item::Dim { a, b, label } => {
                let ink = colour(Role::Ink, &tv);
                let (pa, pb) = (to(*a), to(*b));
                let stroke = Stroke::new(1.2, ink);
                painter.line_segment([pa, pb], stroke);
                for (tip, from) in [(pa, pb), (pb, pa)] {
                    let d = (tip - from).normalized() * 5.0;
                    let n = Vec2::new(-d.y, d.x) * 0.6;
                    painter.add(Shape::convex_polygon(
                        vec![tip, tip - d + n, tip - d - n],
                        ink,
                        Stroke::NONE,
                    ));
                }
                // a dimension along z has its value centred above it, one along r beside it
                let (at, align) = if (pb.x - pa.x).abs() > (pb.y - pa.y).abs() {
                    (
                        Pos2::new((pa.x + pb.x) / 2.0, pa.y.min(pb.y) - 3.0),
                        egui::Align2::CENTER_BOTTOM,
                    )
                } else {
                    (
                        Pos2::new(pa.x.max(pb.x) + 5.0, pa.y.min(pb.y) - 2.0),
                        egui::Align2::LEFT_BOTTOM,
                    )
                };
                painter.text(
                    at,
                    align,
                    label,
                    egui::FontId::proportional(11.0),
                    ink,
                );
            }
        }
    }
}

/// The card: title and standard, summary, the drawing (or a note while it is being
/// computed), legend and note, and the `F1` hint unless `more` is shown.
pub fn card(ui: &mut Ui, tip: &Tip, ill: Option<&Illustration>, more: bool) {
    let t = intuicam_theme::current(ui.ctx());
    let n = ill.map_or(2, |i| i.panels.len().max(1)) as f32;
    let width = n * PANEL_WIDTH + (n - 1.0) * 10.0;
    ui.set_min_width(width);
    ui.set_max_width(width);
    ui.horizontal(|ui| {
        ui.label(RichText::new(tip.title).strong().size(14.0));
        if !tip.standard.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(tip.standard)
                        .small()
                        .color(t.ui.ink_muted.c()),
                );
            });
        }
    });
    ui.label(tip.summary);
    ui.add_space(4.0);
    match ill {
        Some(ill) if !ill.panels.is_empty() => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for p in &ill.panels {
                    ui.vertical(|ui| {
                        paint_panel(ui, p, Vec2::new(PANEL_WIDTH, PANEL_HEIGHT));
                        ui.add_sized(
                            [PANEL_WIDTH, 16.0],
                            egui::Label::new(RichText::new(&p.caption).small()),
                        );
                    });
                }
            });
            if !ill.legend.is_empty() {
                let tv = &t.view;
                ui.horizontal_wrapped(|ui| {
                    for (role, text) in &ill.legend {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, 8.0), Sense::hover());
                        ui.painter().rect_filled(
                            Rect::from_center_size(r.center(), Vec2::new(14.0, 4.0)),
                            1.0,
                            colour(*role, tv),
                        );
                        ui.label(RichText::new(*text).small());
                    }
                });
            }
            ui.label(RichText::new(&ill.note).small().color(t.ui.ink_muted.c()));
        }
        _ => {
            ui.label(RichText::new("Drawing…").small().color(t.ui.ink_muted.c()));
        }
    }
    if more {
        ui.separator();
        ui.label(tip.more);
    } else {
        ui.label(
            RichText::new("F1: more about this setting")
                .small()
                .color(t.ui.ink_muted.c()),
        );
    }
}
