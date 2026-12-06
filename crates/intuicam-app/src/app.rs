//! The window: settings on the left, the part and the plan in the middle, operations on
//! the right. Every change re-plans what it affects (`intuicam_project::Job`), as a
//! slicer re-slices.

use std::sync::{Arc, Mutex};

use egui::{Color32, RichText, Ui};
use intuicam_analysis::features::Side;
use intuicam_analysis::FeatureKind;
use intuicam_cam::{FitRequest, ThreadRequest};
use intuicam_post::{Dialect, PostOptions};
use intuicam_project::{Job, Project, Settings};
use intuicam_tooling::fits::{
    ToleranceClass, FIRST_CHOICE_HOLES, FIRST_CHOICE_SHAFTS, GENERAL_HOLES, GENERAL_SHAFTS,
};
use intuicam_tooling::tolerance::GeneralTolerance;
use intuicam_tooling::{builtin_materials, MachineProfile, ToolLibrary};

use crate::lathe_view::{self, MaterialCache, Scene, View2};
use crate::view3d::{self, MeshView, Orbit, Overlay};

/// The sample parts bundled with the app (`assets/models/`): a shaft with a groove and
/// a blind bore, and a sleeve with an internal thread's bore and undercut.
const SAMPLES: [(&str, &[u8]); 2] = [
    (
        "collar_shaft.step",
        include_bytes!("../../../assets/models/collar_shaft.step"),
    ),
    (
        "threaded_sleeve.step",
        include_bytes!("../../../assets/models/threaded_sleeve.step"),
    ),
];

/// A file picked by the user, handed over from the dialog (async on the web).
type Picked = Arc<Mutex<Option<(String, Vec<u8>)>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Part,
    Plan,
    GCode,
}

/// The application state.
pub struct IntuiCamApp {
    job: Job,
    picked: Picked,
    tab: Tab,
    selected: Option<usize>,
    scrub: f64,
    orbit: Orbit,
    part_view: Option<MeshView>,
    view2: View2,
    material: MaterialCache,
    /// Plan the views were made for (cycle time and operation count as a cheap key).
    plan_key: Option<(usize, u64)>,
    message: Option<(String, bool)>,
}

impl IntuiCamApp {
    /// A new app with the sample part loaded.
    #[must_use]
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        let mut app = Self {
            job: Job::new(Settings::default()),
            picked: Arc::default(),
            tab: Tab::Plan,
            selected: None,
            scrub: 0.5,
            orbit: Orbit::default(),
            part_view: None,
            view2: View2::default(),
            material: MaterialCache::default(),
            plan_key: None,
            message: None,
        };
        app.load(SAMPLES[0].0, SAMPLES[0].1);
        app
    }

    fn load(&mut self, name: &str, bytes: &[u8]) {
        let result = if name.to_ascii_lowercase().ends_with(".intuicam") {
            std::str::from_utf8(bytes)
                .map_err(|e| e.to_string())
                .and_then(|t| Project::from_json(t).map_err(|e| e.to_string()))
                .map(|p| {
                    self.job = Job::from_project(p);
                    Vec::new()
                })
        } else {
            intuicam_io::read_model(name, bytes)
                .map_err(|e| e.to_string())
                .map(|m| {
                    let stem = name.rsplit(['/', '\\']).next().unwrap_or(name);
                    let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s).to_string();
                    self.job.set_part(stem, m.merged());
                    // the part's own ISO 286 classes (STEP semantic PMI)
                    let (fits, left_out) = FitRequest::from_callouts(
                        m.callouts
                            .iter()
                            .map(|c| (c.size.as_str(), c.nominal, c.letter.as_str(), c.grade)),
                    );
                    self.job.settings.fits = fits;
                    let mut warnings = m.warnings;
                    warnings.extend(
                        left_out
                            .into_iter()
                            .map(|w| format!("tolerance class in the file not used: {w}")),
                    );
                    warnings
                })
        };
        match result {
            Ok(warnings) => {
                self.part_view = None;
                self.selected = None;
                self.view2.fitted = false;
                self.plan_key = None;
                self.message = (!warnings.is_empty()).then(|| (warnings.join("\n"), false));
            }
            Err(e) => self.message = Some((format!("{name}: {e}"), true)),
        }
    }

    fn open_dialog(&self) {
        let picked = self.picked.clone();
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Parts and projects", &["step", "stp", "stl", "intuicam"])
                .pick_file()
            {
                match std::fs::read(&path) {
                    Ok(b) => {
                        *picked.lock().unwrap() = Some((path.to_string_lossy().to_string(), b))
                    }
                    Err(e) => log::error!("{}: {e}", path.display()),
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("Parts and projects", &["step", "stp", "stl", "intuicam"])
                .pick_file()
                .await
            {
                let bytes = f.read().await;
                *picked.lock().unwrap() = Some((f.file_name(), bytes));
            }
        });
    }

    fn settings_panel(&mut self, ui: &mut Ui) {
        ui.heading("Job");
        ui.label(RichText::new(self.job.part_name()).strong());
        ui.horizontal(|ui| {
            if ui.button("Open…").clicked() {
                self.open_dialog();
            }
            for (i, (name, bytes)) in SAMPLES.into_iter().enumerate() {
                if ui.button(format!("Sample {}", i + 1)).clicked() {
                    self.load(name, bytes);
                }
            }
        });
        ui.separator();

        let s = &mut self.job.settings;
        ui.label("Material");
        egui::ComboBox::from_id_salt("material")
            .selected_text(s.material.name.clone())
            .width(200.0)
            .show_ui(ui, |ui| {
                for m in builtin_materials() {
                    let label = format!("{} ({:?})", m.name, m.group);
                    let chosen = m.id == s.material.id;
                    if ui.selectable_label(chosen, label).clicked() {
                        s.material = m;
                    }
                }
            });
        ui.label("Machine");
        egui::ComboBox::from_id_salt("machine")
            .selected_text(s.machine.name.clone())
            .width(200.0)
            .show_ui(ui, |ui| {
                for m in MachineProfile::builtin() {
                    let chosen = m.id == s.machine.id;
                    if ui.selectable_label(chosen, m.name.clone()).clicked() {
                        s.machine = m;
                    }
                }
            });
        tool_changer_ui(ui, &mut s.machine.tool_changer);
        ui.label("Tools");
        egui::ComboBox::from_id_salt("tools")
            .selected_text(s.tools.name.clone())
            .width(200.0)
            .show_ui(ui, |ui| {
                for l in ToolLibrary::builtin() {
                    let chosen = l.id == s.tools.id;
                    if ui.selectable_label(chosen, l.name.clone()).clicked() {
                        s.tools = l;
                    }
                }
            });
        ui.separator();
        ui.label("Surface roughness Ra (µm, ISO 21920-2)");
        ui.add(egui::Slider::new(&mut s.quality.roughness_ra_um, 0.4..=12.5).logarithmic(true));
        ui.label("General tolerance (ISO 2768-1)");
        egui::ComboBox::from_id_salt("tolerance")
            .selected_text(format!("{:?}", s.quality.general_tolerance))
            .show_ui(ui, |ui| {
                for t in [
                    GeneralTolerance::Fine,
                    GeneralTolerance::Medium,
                    GeneralTolerance::Coarse,
                    GeneralTolerance::VeryCoarse,
                ] {
                    ui.selectable_value(&mut s.quality.general_tolerance, t, format!("{t:?}"));
                }
            });
        ui.separator();
        ui.label("Setup");
        ui.checkbox(&mut s.analysis.flip, "Turn the part end for end");
        let mut fixed = s.analysis.stock.diameter.is_some();
        ui.horizontal(|ui| {
            ui.checkbox(&mut fixed, "Bar Ø");
            let mut d = s.analysis.stock.diameter.unwrap_or(0.0);
            if fixed {
                ui.add(
                    egui::DragValue::new(&mut d)
                        .range(1.0..=500.0)
                        .suffix(" mm"),
                );
                s.analysis.stock.diameter = Some(if d > 0.0 { d } else { 40.0 });
            } else {
                s.analysis.stock.diameter = None;
                ui.label("next EN 10060 size");
            }
        });
        ui.separator();
        self.threads_section(ui);
        ui.separator();
        self.fits_section(ui);
        let s = &mut self.job.settings;
        ui.separator();
        ui.label("G-code");
        let current = s.dialect();
        egui::ComboBox::from_id_salt("dialect")
            .selected_text(format!("{current:?}"))
            .show_ui(ui, |ui| {
                for d in [Dialect::Fanuc, Dialect::LinuxCnc] {
                    if ui
                        .selectable_label(current == d, format!("{d:?}"))
                        .clicked()
                    {
                        s.dialect = Some(d);
                    }
                }
            });
        ui.checkbox(&mut s.post.line_numbers, "Line numbers");
        let mut arcs = s.post.arc_tolerance > 0.0;
        if ui
            .checkbox(&mut arcs, "Arcs (G02/G03)")
            .on_hover_text("Runs of moves along a radius as one arc, within 3 µm")
            .changed()
        {
            s.post.arc_tolerance = if arcs {
                PostOptions::default().arc_tolerance
            } else {
                0.0
            };
        }
        if s.dialect() == Dialect::LinuxCnc && !s.threads.is_empty() {
            ui.checkbox(&mut s.post.linuxcnc_g76, "Threads as G76 cycles");
        }
    }

    /// Threads to cut: those chosen, and the ISO 261 threads that fit the part's
    /// cylinders to add (`intuicam_cam::thread::suggest`).
    fn threads_section(&mut self, ui: &mut Ui) {
        ui.label("Threads (ISO 965-1)");
        let offers = self
            .job
            .analysis()
            .map(|a| intuicam_cam::thread::suggest(&a.features))
            .unwrap_or_default();
        let threads = &mut self.job.settings.threads;
        let mut remove = None;
        for (i, t) in threads.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t.thread.designation()).monospace());
                if ui.small_button("remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            threads.remove(i);
        }
        let open: Vec<_> = offers
            .into_iter()
            .filter(|(t, _)| threads.iter().all(|r| r.thread != *t))
            .collect();
        if open.is_empty() {
            if threads.is_empty() {
                ui.label(RichText::new("no cylinder of a standard size").weak());
            }
            return;
        }
        egui::ComboBox::from_id_salt("add_thread")
            .selected_text("Add a thread…")
            .width(200.0)
            .show_ui(ui, |ui| {
                for (t, p) in open {
                    let d = 2.0 * p.model_radius;
                    let place = if t.internal {
                        format!("in the Ø{d:.1} bore")
                    } else {
                        format!("on Ø{d:.1}")
                    };
                    let label = format!(
                        "{}  {place}{}",
                        t.designation(),
                        if p.undercut.is_some() {
                            ", into the groove"
                        } else {
                            ""
                        }
                    );
                    if ui.selectable_label(false, label).clicked() {
                        threads.push(ThreadRequest {
                            thread: t,
                            length: None,
                        });
                    }
                }
            });
    }

    /// Tolerance classes on the part's cylinders (ISO 286): one picker per diameter,
    /// the framed first choice of ISO 286-1 Figures 10 and 11 above the rest.
    fn fits_section(&mut self, ui: &mut Ui) {
        ui.label("Fits (ISO 286)");
        let mut cylinders: Vec<(Side, f64)> = Vec::new();
        if let Ok(a) = self.job.analysis() {
            for f in &a.features {
                if f.kind == FeatureKind::Diameter
                    && !cylinders.iter().any(|&(s, d)| {
                        s == f.side && (d - f.d_front).abs() <= intuicam_cam::fit::MATCH
                    })
                {
                    cylinders.push((f.side, f.d_front));
                }
            }
        }
        cylinders.sort_by(|a, b| {
            (a.0 == Side::Inner)
                .cmp(&(b.0 == Side::Inner))
                .then(b.1.total_cmp(&a.1))
        });
        let fits = &mut self.job.settings.fits;
        // callouts from a project that no cylinder of this part has
        let mut remove = None;
        for (i, f) in fits.iter().enumerate() {
            let used = cylinders.iter().any(|&(s, d)| {
                s == f.side() && (d - f.diameter()).abs() <= intuicam_cam::fit::MATCH
            });
            if !used {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(f.to_string()).monospace());
                    ui.label(RichText::new("no such cylinder").weak());
                    if ui.small_button("remove").clicked() {
                        remove = Some(i);
                    }
                });
            }
        }
        if let Some(i) = remove {
            fits.remove(i);
        }
        if cylinders.is_empty() {
            ui.label(RichText::new("no cylinders").weak());
            return;
        }
        egui::Grid::new("fits").num_columns(2).show(ui, |ui| {
            for (side, d) in cylinders {
                let at = fits.iter().position(|f| {
                    f.side() == side && (d - f.diameter()).abs() <= intuicam_cam::fit::MATCH
                });
                ui.label(match side {
                    Side::Outer => format!("Ø{d:.3}"),
                    Side::Inner => format!("Ø{d:.3} bore"),
                });
                let (first, all) = match side {
                    Side::Outer => (&FIRST_CHOICE_SHAFTS[..], &GENERAL_SHAFTS[..]),
                    Side::Inner => (&FIRST_CHOICE_HOLES[..], &GENERAL_HOLES[..]),
                };
                let zone = |c: &str| {
                    let class = ToleranceClass::parse(c)?;
                    let (lo, hi) = class.limit_deviations(d)?;
                    Some((class, format!("{c:<4} {lo:+.3}/{hi:+.3}")))
                };
                let selected = at.map_or_else(
                    || "none".to_string(),
                    |i| {
                        zone(&fits[i].class.to_string())
                            .map_or_else(|| fits[i].class.to_string(), |z| z.1)
                    },
                );
                let mut choice: Option<Option<ToleranceClass>> = None;
                egui::ComboBox::from_id_salt((
                    "fit",
                    side == Side::Inner,
                    (d * 1000.0).round() as i64,
                ))
                .selected_text(RichText::new(selected).monospace())
                .width(150.0)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(at.is_none(), "none").clicked() {
                        choice = Some(None);
                    }
                    ui.label(RichText::new("first choice (ISO 286-1)").weak());
                    let rest = all.iter().filter(|c| !first.contains(c));
                    for (n, c) in first.iter().chain(rest).enumerate() {
                        if n == first.len() {
                            ui.label(RichText::new("other classes").weak());
                        }
                        let Some((class, label)) = zone(c) else {
                            continue;
                        };
                        let on = at.is_some_and(|i| fits[i].class == class);
                        if ui
                            .selectable_label(on, RichText::new(label).monospace())
                            .clicked()
                        {
                            choice = Some(Some(class));
                        }
                    }
                });
                if let Some(c) = choice {
                    if let Some(i) = at {
                        fits.remove(i);
                    }
                    if let Some(f) = c.and_then(|c| FitRequest::new(d, c)) {
                        fits.push(f);
                    }
                }
                ui.end_row();
            }
        });
    }

    fn operations_panel(&mut self, ui: &mut Ui) {
        ui.heading("Operations");
        // what the analysis found about the part: details left out, units, an open surface
        let part_warnings: Vec<String> = self
            .job
            .analysis()
            .map(|a| a.warnings.clone())
            .unwrap_or_default();
        let warn = Color32::from_rgb(200, 90, 0);
        let plan = match self.job.plan() {
            Ok(p) => p.clone(),
            Err(e) => {
                ui.colored_label(Color32::from_rgb(200, 40, 40), format!("No plan: {e}"));
                for w in &part_warnings {
                    ui.colored_label(warn, w);
                }
                return;
            }
        };
        egui::ScrollArea::vertical().show(ui, |ui| {
            if ui
                .selectable_label(self.selected.is_none(), "Bar stock")
                .clicked()
            {
                self.selected = None;
            }
            for (i, op) in plan.operations.iter().enumerate() {
                let text = format!(
                    "{}. {}\n   T{} {}  ·  {:.0} s",
                    i + 1,
                    op.kind.label(),
                    op.tool_number,
                    op.tool_name,
                    op.time_s
                );
                let r = ui.selectable_label(self.selected == Some(i), text);
                if r.clicked() {
                    self.selected = Some(i);
                    self.scrub = 0.5;
                    self.tab = Tab::Plan;
                }
                r.on_hover_text(format!(
                    "{}\nvc {:.0} m/min · f {:.3} mm/rev · ap {:.2} mm\nISO 14649: {}",
                    op.reason,
                    op.cutting.cutting_speed,
                    op.cutting.feed_per_rev,
                    op.cutting.depth_of_cut,
                    op.kind.iso_14649_name()
                ));
            }
            ui.separator();
            ui.label(format!("Cycle time {:.0} s", plan.cycle_time_s));
            let v = &plan.verification;
            ui.label(format!(
                "Simulation: gouge {:.1e} mm², material left {:.3} mm²",
                v.gouge_area, v.leftover_area
            ));
            for w in &part_warnings {
                ui.colored_label(warn, w);
            }
            for f in &plan.warnings {
                let colour = if f.is_critical() {
                    egui::Color32::from_rgb(200, 30, 30)
                } else {
                    warn
                };
                ui.colored_label(colour, format!("{}: {f}", f.severity.label()));
            }
        });
    }

    fn export(&mut self) {
        let name = self.job.part_name().to_string();
        let program = match self.job.program() {
            Ok(p) => p,
            Err(e) => {
                // a program the simulation found unsafe is not written
                self.message = Some((format!("Not exported: {e}"), true));
                return;
            }
        };
        let ext = match program.dialect {
            Dialect::Fanuc => "nc",
            Dialect::LinuxCnc => "ngc",
        };
        let file = format!("{name}.{ext}");
        save_text(&file, &program.text);
    }

    fn save_project(&mut self) {
        let file = format!("{}.intuicam", self.job.part_name());
        save_text(&file, &self.job.to_project().to_json());
    }

    fn central(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Part, "Part");
            ui.selectable_value(&mut self.tab, Tab::Plan, "Toolpaths");
            ui.selectable_value(&mut self.tab, Tab::GCode, "G-code");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Save project").clicked() {
                    self.save_project();
                }
                if ui.button(RichText::new("Export G-code").strong()).clicked() {
                    self.export();
                }
            });
        });
        ui.separator();
        match self.tab {
            Tab::Part => self.part_tab(ui),
            Tab::Plan => self.plan_tab(ui),
            Tab::GCode => {
                let text = match self.job.program() {
                    Ok(p) => p.text.clone(),
                    Err(e) => e.to_string(),
                };
                if let Ok(r) = self.job.readback() {
                    if r.findings.is_empty() {
                        ui.colored_label(
                            Color32::from_rgb(40, 140, 60),
                            format!(
                                "Read back and simulated: {} motions, no problems",
                                r.motions
                            ),
                        );
                    }
                    for f in &r.findings {
                        let colour = if f.is_critical() {
                            Color32::from_rgb(200, 30, 30)
                        } else {
                            Color32::from_rgb(190, 120, 0)
                        };
                        ui.colored_label(colour, format!("{}: {f}", f.severity.label()));
                    }
                    ui.separator();
                }
                egui::ScrollArea::both().show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(text).monospace()).selectable(true));
                });
            }
        }
    }

    fn part_tab(&mut self, ui: &mut Ui) {
        let analysis = match self.job.analysis() {
            Ok(a) => a.clone(),
            Err(e) => {
                ui.colored_label(Color32::RED, e.to_string());
                return;
            }
        };
        ui.label(format!(
            "Ø{:.3} × {:.3} mm · bar Ø{:.1} × {:.1} mm · {}",
            2.0 * analysis.profile.max_radius,
            analysis.profile.length,
            analysis.stock.diameter,
            analysis.stock.length,
            analysis.setup.reason
        ));
        if self.part_view.is_none() {
            if let Some(m) = self.job.part() {
                let local = m.to_local(&analysis.setup.frame);
                self.part_view = Some(MeshView::new(&local, Color32::from_rgb(160, 185, 220)));
            }
        }
        let st = &analysis.stock;
        let front = st.front_allowance;
        let back = st.z_back();
        let r = st.radius();
        let grey = Color32::from_rgba_unmultiplied(90, 90, 90, 160);
        let orange = Color32::from_rgb(200, 120, 0);
        let overlays = [
            Overlay {
                points: view3d::ring(front, r),
                color: grey,
                width: 1.0,
            },
            Overlay {
                points: view3d::ring(back, r),
                color: orange,
                width: 1.4,
            },
            Overlay {
                points: view3d::ring(st.chuck_face_z, r),
                color: orange,
                width: 1.8,
            },
            Overlay {
                points: vec![
                    intuicam_geom::DVec3::new(r, 0.0, back),
                    intuicam_geom::DVec3::new(r, 0.0, front),
                ],
                color: grey,
                width: 1.0,
            },
            Overlay {
                points: vec![
                    intuicam_geom::DVec3::new(-r, 0.0, back),
                    intuicam_geom::DVec3::new(-r, 0.0, front),
                ],
                color: grey,
                width: 1.0,
            },
            Overlay {
                points: vec![
                    intuicam_geom::DVec3::new(0.0, 0.0, back - 10.0),
                    intuicam_geom::DVec3::new(0.0, 0.0, front + 10.0),
                ],
                color: Color32::from_rgb(200, 40, 40),
                width: 1.0,
            },
        ];
        if let Some(v) = &mut self.part_view {
            view3d::show(ui, v, &mut self.orbit, &overlays);
        }
    }

    fn plan_tab(&mut self, ui: &mut Ui) {
        let plan = match self.job.plan() {
            Ok(p) => p.clone(),
            Err(e) => {
                ui.colored_label(Color32::RED, e.to_string());
                return;
            }
        };
        let key = (plan.operations.len(), plan.cycle_time_s.to_bits());
        if self.plan_key != Some(key) {
            self.material.clear();
            self.plan_key = Some(key);
            if self.selected.is_some_and(|k| k >= plan.operations.len()) {
                self.selected = None;
            }
        }
        if self.selected.is_some() {
            ui.add(
                egui::Slider::new(&mut self.scrub, 0.0..=1.0)
                    .text("tool position")
                    .show_value(false),
            );
        }
        lathe_view::show(
            ui,
            &mut self.view2,
            &mut self.material,
            &Scene {
                plan: &plan,
                selected: self.selected,
                scrub: self.scrub,
            },
        );
    }
}

impl eframe::App for IntuiCamApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let picked = self.picked.lock().unwrap().take();
        if let Some((name, bytes)) = picked {
            self.load(&name, &bytes);
        }
        egui::Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(RichText::new("IntuiCAM").strong());
                ui.label("CNC turning, as simple as slicing");
            });
        });
        if let Some((text, error)) = self.message.clone() {
            egui::Panel::bottom("message").show(ui, |ui| {
                ui.horizontal(|ui| {
                    let col = if error {
                        Color32::RED
                    } else {
                        Color32::from_rgb(200, 90, 0)
                    };
                    ui.colored_label(col, text);
                    if ui.small_button("Dismiss").clicked() {
                        self.message = None;
                    }
                });
            });
        }
        egui::Panel::left("settings")
            .default_size(250.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.settings_panel(ui));
            });
        egui::Panel::right("operations")
            .default_size(270.0)
            .show(ui, |ui| self.operations_panel(ui));
        egui::CentralPanel::default().show(ui, |ui| self.central(ui));
    }
}

/// Saves text through a save dialog (desktop) or as a download (web).
fn save_text(file: &str, text: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = rfd::FileDialog::new().set_file_name(file).save_file() {
        if let Err(e) = std::fs::write(&path, text) {
            log::error!("{}: {e}", path.display());
        }
    }
    #[cfg(target_arch = "wasm32")]
    crate::web::download(file, text);
}

/// The tool changer: a turret (the standard), a toolpost changed by hand, or a gang
/// plate, and how many tools it holds.
fn tool_changer_ui(ui: &mut Ui, tc: &mut intuicam_tooling::ToolChanger) {
    use intuicam_tooling::{IndexAxis, ToolChanger};
    const KINDS: [&str; 3] = ["Turret", "Toolpost (manual change)", "Gang plate"];
    let mut kind = match tc {
        ToolChanger::Turret { .. } => 0,
        ToolChanger::Toolpost { .. } => 1,
        ToolChanger::Gang { .. } => 2,
    };
    let mut n = tc.stations();
    ui.label("Tool changer");
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("tool_changer")
            .selected_text(KINDS[kind])
            .show_ui(ui, |ui| {
                for (i, k) in KINDS.iter().enumerate() {
                    ui.selectable_value(&mut kind, i, *k);
                }
            });
        ui.add(egui::DragValue::new(&mut n).range(1..=24).suffix(" tools"));
    });
    let axis = match tc {
        ToolChanger::Turret { index_axis, .. } => *index_axis,
        _ => IndexAxis::Perpendicular,
    };
    let new = match kind {
        0 => ToolChanger::Turret {
            stations: n,
            index_axis: axis,
        },
        1 => ToolChanger::Toolpost { positions: n },
        _ => ToolChanger::Gang { slots: n },
    };
    if new != *tc {
        *tc = new;
    }
}
