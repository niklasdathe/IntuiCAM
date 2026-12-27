//! The Scan tab: a profile IntuiSCAN measured on the part (`profile-v1.json`) beside the
//! planned one ([`intuicam_project::scan`]). It lists every outside diameter with its
//! ISO 14253-1 decision and draws the samples on the planned contour, with their
//! deviation below. It only shows: nothing here changes an offset, the plan or the program.

use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, Vec2};
use intuicam_geom::lathe::Zr;
use intuicam_project::gdt::GeometryCheck;
use intuicam_project::scan::{DiameterCheck, MeasuredProfile, ScanReport, Station, Use};
use intuicam_project::{Decision, Job, Settings};

/// A measured profile opened in the app.
pub struct Scan {
    /// The file it came from.
    pub name: String,
    profile: MeasuredProfile,
    /// The comparison, with the settings it was made for.
    compared: Option<(Settings, Result<Compared, String>)>,
}

/// The comparison and the planned contour it was made with.
pub struct Compared {
    /// Every sample and every outside diameter.
    pub report: ScanReport,
    /// The planned outer contour with its edges finished.
    pub outer: Vec<Zr>,
}

impl Scan {
    /// Reads a `profile-v1.json`.
    ///
    /// # Errors
    ///
    /// Not text, or not a profile this version reads.
    pub fn parse(name: &str, bytes: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        Ok(Self {
            name: name.rsplit(['/', '\\']).next().unwrap_or(name).to_string(),
            profile: MeasuredProfile::from_json(text).map_err(|e| e.to_string())?,
            compared: None,
        })
    }

    /// The comparison with the part in `job`, made again when a setting changed.
    ///
    /// # Errors
    ///
    /// Why the part cannot be planned.
    pub fn compared(&mut self, job: &mut Job) -> Result<&Compared, String> {
        if self
            .compared
            .as_ref()
            .is_none_or(|(s, _)| *s != job.settings)
        {
            let made = job
                .compare_scan(&self.profile)
                .and_then(|report| {
                    Ok(Compared {
                        report,
                        outer: job.finished()?.profile.outer,
                    })
                })
                .map_err(|e| e.to_string());
            self.compared = Some((job.settings.clone(), made));
        }
        let (_, made) = self.compared.as_ref().expect("made above");
        made.as_ref().map_err(Clone::clone)
    }
}

fn decision_text(d: Decision) -> &'static str {
    match d {
        Decision::Conform => "In tolerance",
        Decision::Indeterminate => "Not proved",
        Decision::NonConform => "Out of tolerance",
        Decision::Unmeasured => "Not measured",
    }
}

fn decision_hint(d: Decision) -> &'static str {
    match d {
        Decision::Conform => {
            "Every diameter across the part lies inside the limits by its uncertainty."
        }
        Decision::Indeterminate => {
            "A diameter across the part may lie outside a limit: out-of-roundness and \
             uncertainty reach across it, or the scan does not give them."
        }
        Decision::NonConform => "A sample lies outside a limit by more than its uncertainty.",
        Decision::Unmeasured => "No sample could be compared here.",
    }
}

fn decision_colour(d: Decision, t: &intuicam_theme::Theme) -> Color32 {
    match d {
        Decision::Conform => t.ui.ok.c(),
        Decision::Indeterminate | Decision::Unmeasured => t.ui.warning.c(),
        Decision::NonConform => t.ui.error.c(),
    }
}

/// Why a sample was left out; `None` for one that was compared.
fn left_out(used: Use) -> Option<&'static str> {
    match used {
        Use::Compared => None,
        Use::Flagged => Some("flagged by the scanner"),
        Use::Incomplete => Some("with a value missing"),
        Use::AtStep => Some("next to a step"),
        Use::OnThread => Some("on a thread"),
        Use::OffPart => Some("off the part"),
    }
}

/// How many samples were compared, and how many were left out for which reason.
fn counts(r: &ScanReport) -> String {
    let mut s = format!(
        "{} samples, {} compared",
        r.stations.len() + r.unplaced,
        r.count(Use::Compared)
    );
    let mut sep = "; left out: ";
    for used in [
        Use::Flagged,
        Use::Incomplete,
        Use::AtStep,
        Use::OnThread,
        Use::OffPart,
    ] {
        let n = r.count(used)
            + if used == Use::Incomplete {
                r.unplaced
            } else {
                0
            };
        if let (true, Some(why)) = (n > 0, left_out(used)) {
            s += &format!("{sep}{n} {why}");
            sep = ", ";
        }
    }
    s
}

/// Whether a sample proves the diameter it lies on out of tolerance.
fn proves_out(s: &Station, diameters: &[DiameterCheck]) -> bool {
    let (Use::Compared, Some(d), Some(u)) = (s.used, s.measured_mm, s.uncertainty_mm) else {
        return false;
    };
    diameters
        .iter()
        .filter(|c| s.z <= c.z_front && s.z >= c.z_back)
        .any(|c| c.zone.evaluate(d, d, u) == Decision::NonConform)
}

/// The tab's content for an opened scan.
pub fn show(ui: &mut Ui, c: &Compared) {
    let t = intuicam_theme::current(ui.ctx());
    let r = &c.report;
    let another = r.another_part();
    let v = r.verdict();
    ui.label(
        RichText::new(&v.headline)
            .strong()
            .size(18.0)
            .color(decision_colour(v.decision, &t)),
    )
    .on_hover_text("The decisions behind it stand under \"All values\" (ISO 14253-1).");
    if let Some(open) = &v.not_checked {
        ui.label(RichText::new(open).weak());
    }
    match r.source.as_deref() {
        Some("sim") => {
            ui.label(
                RichText::new("Simulated scan, not a measurement of a real part")
                    .strong()
                    .color(t.ui.warning.c()),
            );
        }
        Some("sensor") => {}
        _ => {
            ui.colored_label(
                t.ui.warning.c(),
                "The file does not say whether this scan is measured or simulated",
            );
        }
    }
    for w in &r.warnings {
        ui.colored_label(t.ui.warning.c(), format!("Scanner: {w}"));
    }
    if another {
        ui.label(
            "Most of its outside differs from this job by more than a millimetre, so nothing is \
             judged. Open the scan of this part, or the job this scan belongs to.",
        );
        plot(ui, c, &t);
        return;
    }
    let mut note = String::from("A scan is only shown: it changes no offset, plan or program.");
    if r.inside_not_seen > 0 {
        note += &format!(
            " {} inside diameter(s) not judged: the scanner sees the outside only.",
            r.inside_not_seen
        );
    }
    if let Some(f) = r.surface {
        note += &format!(
            " {:.1} µm is added to every diameter, because a micrometer rests on the peaks of \
             a turned surface.",
            f.contact_minus_optical_um
        );
    }
    if !r.uncertainty_excludes.is_empty() {
        note += &format!(
            " The uncertainty U leaves out: {}; sizes close to a limit are less certain than \
             stated.",
            r.excluded_text()
        );
    }
    let most = (ui.available_height() * 0.45).max(80.0);
    egui::CollapsingHeader::new("All values")
        .id_salt("scan values")
        .show(ui, |ui| {
            ui.label(counts(r));
            egui::ScrollArea::both()
                .id_salt("scan diameters")
                .max_height(most)
                .show(ui, |ui| {
                    table(ui, r, &t);
                    if !r.geometry.is_empty() {
                        ui.add_space(6.0);
                        geometry_table(ui, r, &t);
                    }
                });
            ui.label(RichText::new(note).weak());
        });
    plot(ui, c, &t);
}

fn table(ui: &mut Ui, r: &ScanReport, t: &intuicam_theme::Theme) {
    egui::Grid::new("scan diameters")
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for (head, hint) in [
                ("Diameter", ""),
                ("z (mm)", "Front and back end; 0 is the finished front face"),
                ("Allowed (mm)", "Smallest and largest allowed diameter"),
                (
                    "Measured (mm)",
                    "Mean, with the bounds of the diameters across the part (ISO 14405-1): an \
                     off-centre or oval part widens them",
                ),
                (
                    "± U (µm)",
                    "Largest expanded uncertainty (k = 2) of the samples",
                ),
                (
                    "Covered",
                    "The decision covers only this share of the length",
                ),
                ("Decision", "ISO 14253-1; the worst sample decides"),
            ] {
                let l = ui.label(RichText::new(head).strong());
                if !hint.is_empty() {
                    l.on_hover_text(hint);
                }
            }
            ui.end_row();
            for c in &r.diameters {
                ui.label(&c.label);
                ui.label(format!("{:.2} to {:.2}", c.z_front, c.z_back));
                ui.label(format!(
                    "{:.3} to {:.3}",
                    c.zone.lower_limit(),
                    c.zone.upper_limit()
                ))
                .on_hover_text(c.zone.source.to_string());
                match (c.mean_mm, c.local_mm) {
                    (Some(m), Some([lo, hi])) => {
                        ui.label(format!("{m:.4} ({lo:.4} to {hi:.4})"));
                    }
                    (Some(m), None) => {
                        ui.label(format!("{m:.4}"));
                    }
                    (None, _) => {
                        ui.label("none");
                    }
                }
                ui.label(
                    c.uncertainty_mm
                        .map_or_else(String::new, |u| format!("{:.1}", u * 1e3)),
                );
                ui.label(format!("{:.0} %", c.covered * 100.0));
                ui.colored_label(decision_colour(c.decision, t), decision_text(c.decision))
                    .on_hover_text(decision_hint(c.decision));
                ui.end_row();
            }
        });
}

/// The geometrical tolerances of the model (ISO 1101), which count in the verdict too.
fn geometry_table(ui: &mut Ui, r: &ScanReport, t: &intuicam_theme::Theme) {
    egui::Grid::new("scan geometry")
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for (head, hint) in [
                ("Geometrical tolerance", "As the model gives it (ISO 1101)"),
                ("On", "The cylinder it applies to"),
                (
                    "Measured (µm)",
                    "One value, or the bounds the scan can prove for it",
                ),
                ("± U (µm)", "Expanded uncertainty (k = 2)"),
                ("Decision", "ISO 14253-1"),
            ] {
                ui.label(RichText::new(head).strong()).on_hover_text(hint);
            }
            ui.end_row();
            for c in &r.geometry {
                ui.label(c.label());
                ui.label(c.on.map_or_else(String::new, |[front, back, radius]| {
                    format!("Ø{:.3}, z {front:.2} to {back:.2}", 2.0 * radius)
                }));
                ui.label(geometry_value(c));
                ui.label(
                    c.uncertainty_mm
                        .map_or_else(String::new, |u| format!("{:.1}", u * 1e3)),
                );
                ui.horizontal(|ui| {
                    ui.colored_label(decision_colour(c.decision, t), decision_text(c.decision));
                    if let Some(why) = &c.note {
                        ui.label(RichText::new("why?").weak().underline())
                            .on_hover_text(why);
                    }
                });
                ui.end_row();
            }
        });
}

/// The measured value of a geometrical tolerance (µm): its bounds where it has them.
fn geometry_value(c: &GeometryCheck) -> String {
    match (c.bounds_mm, c.value_mm) {
        (Some([lo, hi]), _) => format!("{:.1} to {:.1}", lo * 1e3, hi * 1e3),
        (None, Some(v)) => format!("{:.1}", v * 1e3),
        (None, None) => "none".into(),
    }
}

/// A step of 1, 2 or 5 × 10ⁿ that divides `span` into at most `most` parts.
fn nice_step(span: f64, most: f64) -> f64 {
    let raw = span / most;
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * p)
        .find(|s| *s >= raw * (1.0 - 1e-9))
        .unwrap_or(10.0 * p)
}

/// The planned half-section with the samples on it, to scale, and below it the deviation
/// of the diameter with each sample's uncertainty and each diameter's tolerance.
#[allow(clippy::too_many_lines)] // one drawing
fn plot(ui: &mut Ui, c: &Compared, t: &intuicam_theme::Theme) {
    let size = ui.available_size().max(Vec2::new(200.0, 220.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    let v = &t.view;
    p.rect_filled(rect, 0.0, v.background.c());
    let r = &c.report;
    let font = FontId::proportional(12.0);
    let (compared, bad, unused) = (v.feed.c(), t.ui.error.c(), t.ui.ink_muted.c());

    let back = c.outer.iter().map(|q| q.z).fold(0.0, f64::min);
    let top = c.outer.iter().map(|q| q.r).fold(1.0, f64::max);
    let pad = 0.02 * -back;
    let (left, right) = (rect.left() + 52.0, rect.right() - 14.0);
    let top_y = rect.top() + 26.0;
    let bottom = rect.bottom() - 56.0;
    // to scale, unless that takes more than half the height
    let k = (f64::from(right - left) / (2.0 * pad - back))
        .min(f64::from(bottom - top_y) * 0.5 / (1.08 * top));
    let x0 = f64::from(left + right) / 2.0 - k * back / 2.0;
    let x = |z: f64| (x0 + k * z) as f32;
    let axis_y = top_y + (k * 1.08 * top) as f32;
    let y = |rad: f64| axis_y - (k * rad) as f32;
    let (dev_top, dev_bottom) = (axis_y + 28.0, bottom);

    // the planned part
    let mut part: Vec<Pos2> = vec![Pos2::new(x(0.0), y(0.0))];
    part.extend(c.outer.iter().map(|q| Pos2::new(x(q.z), y(q.r))));
    part.push(Pos2::new(x(back), y(0.0)));
    let mut fill = egui::Mesh::default();
    for w in c.outer.windows(2) {
        // the contour runs along z, so each piece stands on the axis on its own
        let first = u32::try_from(fill.vertices.len()).unwrap_or(0);
        for q in w {
            fill.colored_vertex(Pos2::new(x(q.z), y(0.0)), v.stock.c());
            fill.colored_vertex(Pos2::new(x(q.z), y(q.r)), v.stock.c());
        }
        fill.add_triangle(first, first + 1, first + 2);
        fill.add_triangle(first + 1, first + 3, first + 2);
    }
    p.add(Shape::mesh(fill));
    p.add(Shape::line(part, Stroke::new(1.2, v.section.c())));
    p.add(Shape::dashed_line(
        &[Pos2::new(x(back - pad), y(0.0)), Pos2::new(x(pad), y(0.0))],
        Stroke::new(1.0, v.axis.c()),
        8.0,
        4.0,
    ));

    // the deviation's frame
    let reach = r
        .stations
        .iter()
        .filter_map(|s| Some((s.deviation_mm()?.abs() + s.uncertainty_mm?) * 1e3))
        .fold(5.0, f64::max)
        * 1.15;
    let mid = f64::from(dev_top + dev_bottom) / 2.0;
    let half = f64::from(dev_bottom - dev_top) / 2.0;
    let e = |um: f64| (mid - um.clamp(-reach, reach) / reach * half) as f32;
    for d in &r.diameters {
        p.rect_filled(
            Rect::from_two_pos(
                Pos2::new(x(d.z_back), e(d.zone.lower_dev_mm * 1e3)),
                Pos2::new(x(d.z_front), e(d.zone.upper_dev_mm * 1e3)),
            ),
            0.0,
            t.ui.ok.c().gamma_multiply(0.18),
        );
    }
    let step = nice_step(
        2.0 * reach,
        f64::from((dev_bottom - dev_top) / 28.0).max(4.0),
    );
    let n = (reach / step).floor() as i32;
    for i in -n..=n {
        let um = f64::from(i) * step;
        let line = if i == 0 { v.section.c() } else { t.ui.line.c() };
        p.line_segment(
            [Pos2::new(left, e(um)), Pos2::new(right, e(um))],
            Stroke::new(1.0, line),
        );
        p.text(
            Pos2::new(left - 6.0, e(um)),
            Align2::RIGHT_CENTER,
            if i == 0 {
                "0".into()
            } else {
                format!("{um:+}")
            },
            font.clone(),
            v.caption.c(),
        );
    }

    // the samples, on the contour and as a deviation
    for s in &r.stations {
        let Some(m) = s.measured_mm else { continue };
        if s.z > pad || s.z < back - pad {
            continue;
        }
        let at = Pos2::new(x(s.z), y(m / 2.0));
        if s.used != Use::Compared {
            let q = 2.5;
            for d in [Vec2::new(q, q), Vec2::new(q, -q)] {
                p.line_segment([at - d, at + d], Stroke::new(1.0, unused));
            }
            continue;
        }
        let colour = if proves_out(s, &r.diameters) {
            bad
        } else {
            compared
        };
        p.circle_filled(at, 1.8, colour);
        if let (Some(d), Some(u)) = (s.deviation_mm(), s.uncertainty_mm) {
            let (d, u) = (d * 1e3, u * 1e3);
            p.line_segment(
                [Pos2::new(x(s.z), e(d + u)), Pos2::new(x(s.z), e(d - u))],
                Stroke::new(1.0, colour.gamma_multiply(0.4)),
            );
            p.circle_filled(Pos2::new(x(s.z), e(d)), 2.0, colour);
        }
    }

    // each size in the colour of its decision, named where there is room
    let mut taken = f32::NEG_INFINITY;
    let judged = if r.another_part() {
        &[][..]
    } else {
        &r.diameters[..]
    };
    let mut sizes: Vec<_> = judged.iter().collect();
    sizes.sort_by(|a, b| a.z_back.total_cmp(&b.z_back));
    for d in sizes {
        let colour = match d.decision {
            Decision::Unmeasured => t.ui.ink_muted.c(),
            decided => decision_colour(decided, t),
        };
        let at = y(d.zone.nominal_mm / 2.0);
        let (from, to) = (x(d.z_back), x(d.z_front));
        p.line_segment(
            [Pos2::new(from, at), Pos2::new(to, at)],
            Stroke::new(4.0, colour),
        );
        let name = p.layout_no_wrap(d.label.clone(), font.clone(), colour);
        let left = (from + to - name.size().x) / 2.0;
        if left > taken {
            taken = left + name.size().x + 6.0;
            p.galley(Pos2::new(left, at + 4.0), name, colour);
        }
    }

    // z axis
    let step = nice_step(-back.min(-1e-3), 12.0);
    let mut z = 0.0;
    while z >= back - 1e-9 {
        p.line_segment(
            [
                Pos2::new(x(z), dev_bottom),
                Pos2::new(x(z), dev_bottom + 4.0),
            ],
            Stroke::new(1.0, v.section.c()),
        );
        p.text(
            Pos2::new(x(z), dev_bottom + 6.0),
            Align2::CENTER_TOP,
            format!("{z}"),
            font.clone(),
            v.caption.c(),
        );
        z -= step;
    }
    let caption = |at: Pos2, align: Align2, s: &str| {
        p.text(at, align, s, font.clone(), v.caption.c());
    };
    caption(
        Pos2::new(left, dev_top - 6.0),
        Align2::LEFT_BOTTOM,
        "Diameter, measured minus planned (µm). Bars: uncertainty (k = 2). Green: tolerance.",
    );
    // legend, and z's name at the right
    let ly = rect.bottom() - 14.0;
    let mut lx = left;
    for (mark, colour, s) in [
        (true, compared, "compared"),
        (true, bad, "out of tolerance"),
        (false, unused, "left out"),
    ] {
        let at = Pos2::new(lx, ly);
        if mark {
            p.circle_filled(at, 3.0, colour);
        } else {
            for d in [Vec2::splat(3.0), Vec2::new(3.0, -3.0)] {
                p.line_segment([at - d, at + d], Stroke::new(1.2, colour));
            }
        }
        let drawn = p.text(
            Pos2::new(lx + 8.0, ly),
            Align2::LEFT_CENTER,
            s,
            font.clone(),
            v.caption.c(),
        );
        lx = drawn.right() + 18.0;
    }
    caption(
        Pos2::new(right, ly),
        Align2::RIGHT_CENTER,
        "z (mm), 0 on the front face",
    );

    // the sample nearest the pointer
    if let Some(at) = resp.hover_pos() {
        let z = (f64::from(at.x) - x0) / k;
        let near = r
            .stations
            .iter()
            .min_by(|a, b| (a.z - z).abs().total_cmp(&(b.z - z).abs()));
        if let Some(s) = near.filter(|s| (f64::from(x(s.z)) - f64::from(at.x)).abs() < 12.0) {
            p.line_segment(
                [Pos2::new(x(s.z), top_y), Pos2::new(x(s.z), dev_bottom)],
                Stroke::new(1.0, v.hovered.c()),
            );
            p.text(
                Pos2::new(left, rect.top() + 6.0),
                Align2::LEFT_TOP,
                sample_text(s),
                FontId::proportional(13.0),
                v.caption.c(),
            );
            return;
        }
    }
    p.text(
        Pos2::new(left, rect.top() + 6.0),
        Align2::LEFT_TOP,
        "Point at a sample to read it",
        font,
        v.hint.c(),
    );
}

/// One sample in words.
fn sample_text(s: &Station) -> String {
    let mut out = format!("z {:.2}", s.z);
    if let Some(m) = s.measured_mm {
        out += &format!("   measured Ø{m:.4}");
    }
    if let Some(p) = s.planned_mm {
        out += &format!("   planned Ø{p:.4}");
    }
    if let (Some(d), Some(u)) = (s.deviation_mm(), s.uncertainty_mm) {
        out += &format!("   difference {:+.1} ± {:.1} µm", d * 1e3, u * 1e3);
    }
    if let Some(why) = left_out(s.used) {
        out += &format!("   left out: {why}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCAN: &str = include_str!("../../../tests/reference/scan/collar_shaft_profile.json");

    fn job() -> Job {
        let mut job = Job::new(Settings::default());
        job.set_part("collar shaft", intuicam_cam::samples::collar_shaft_mesh());
        job.settings.fits = vec![intuicam_cam::FitRequest::parse("Ø20 h6").unwrap()];
        job
    }

    // Reference: the errors put into the simulated part (tests/reference/scan/SOURCE.md):
    // the front Ø20 h6 is 12 µm too large (limits 0/−13 µm, ISO 286-2 Table 22), so it is
    // out of tolerance. Without the h6 it has the general tolerance ±0.2 mm (ISO 2768-1 m),
    // which it meets: the comparison follows the settings.
    #[test]
    fn the_comparison_follows_the_settings() {
        let mut job = job();
        let mut scan = Scan::parse("a/b/profile.json", SCAN.as_bytes()).unwrap();
        assert_eq!(scan.name, "profile.json");
        let front = |c: &Compared| c.report.diameters[0].decision;
        assert_eq!(
            front(scan.compared(&mut job).unwrap()),
            Decision::NonConform
        );
        job.settings.fits.clear();
        assert_eq!(front(scan.compared(&mut job).unwrap()), Decision::Conform);
    }

    // Reference: the 5 µm eccentricity put into the simulated part
    // (tests/reference/scan/scan_collar_shaft_gdt.py); ISO 1101:2017: a coaxiality is twice
    // the distance of the axes, so 10 µm, beyond the model's Ø0.008.
    #[test]
    fn a_coaxiality_that_decides_is_shown_with_its_value() {
        let step = include_bytes!("../../../tests/reference/step/collar_shaft_gdt_occt.step");
        let text = include_bytes!("../../../tests/reference/scan/collar_shaft_gdt_profile.json");
        let loaded =
            crate::app::load_bytes(&Settings::default(), "collar_shaft.step", step).unwrap();
        // computed here, not by the planner's thread
        let mut job = Job::from_project(loaded.job.to_project());
        let mut scan = Scan::parse("profile.json", text).unwrap();
        let r = &scan.compared(&mut job).unwrap().report;
        assert_eq!(r.decision(), Decision::NonConform);
        assert!(r.diameters.iter().all(|c| c.decision == Decision::Conform));
        let c = r
            .geometry
            .iter()
            .find(|c| c.decision == Decision::NonConform)
            .unwrap();
        assert!(c.label().starts_with("coaxiality Ø0.008"), "{}", c.label());
        let shown: f64 = geometry_value(c).parse().unwrap();
        assert!((shown - 10.0).abs() < 1.0, "{shown}");
    }

    // No outside reference: every sample of the file is counted once in the summary line.
    #[test]
    fn the_counts_add_up() {
        let mut scan = Scan::parse("profile.json", SCAN.as_bytes()).unwrap();
        let mut job = job();
        let c = scan.compared(&mut job).unwrap();
        let n: Vec<usize> = counts(&c.report)
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|w| w.parse().ok())
            .collect();
        assert_eq!(n[0], n[1..].iter().sum::<usize>(), "{n:?}");
    }
}
