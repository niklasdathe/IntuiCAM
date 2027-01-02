//! The window: settings on the left, the part and the plan in the middle, operations on
//! the right. Every change re-plans what it affects (`intuicam_project::Job`) off the
//! window's thread ([`crate::planning`]), as a slicer re-slices. In the Part view the user picks faces and edges of the part to
//! thread or chamfer them ([`intuicam_view::select`]).

use std::sync::{Arc, Mutex};

use egui::{Color32, RichText, Stroke, Ui, Vec2};
use intuicam_analysis::edges::{cone_corner, EdgeAction};
use intuicam_analysis::features::Side;
use intuicam_analysis::{FeatureKind, LatheSetup, PartAnalysis};
use intuicam_cam::{FitRequest, OperationKind, OperationOverride, RoughingStrategy, ThreadRequest};
use intuicam_geom::lathe::Zr;
use intuicam_post::{Dialect, PostOptions, Program};
use intuicam_project::record::{Model, Opened, Reopened, EXTENSION};
use intuicam_project::{ChamferRequest, RoundRequest};
use intuicam_project::{Job, Settings, SetupStrategy};
use intuicam_tips::TipId;
use intuicam_tooling::fits::{
    ToleranceClass, FIRST_CHOICE_HOLES, FIRST_CHOICE_SHAFTS, GENERAL_HOLES, GENERAL_SHAFTS,
};
use intuicam_tooling::tolerance::GeneralTolerance;
use intuicam_tooling::{builtin_materials, MachineProfile, TailstockUse, ToolLibrary};

use crate::planning::{self, Planning};
use intuicam_view::lathe::{self as lathe_view, MaterialCache, Scene, View2};
use intuicam_view::playback::{self as playback_view, Action};
use intuicam_view::select::{self, FaceKind, Pick};
use intuicam_view::view3d::{self, MeshView, Orbit, Overlay};

/// The theme showing now.
fn th(ui: &Ui) -> intuicam_theme::Theme {
    intuicam_theme::current(ui.ctx())
}

/// How long planning or reading a file may take before the window says so (s): below it an edit feels
/// immediate and a note would only flicker. Reference: Nielsen, Usability Engineering,
/// ch. 5 (0.1 s response-time limit); **unverified**, as in `docs/perf/budgets.md`.
const NOTE_AFTER_S: f64 = 0.1;

/// How close (screen points) the pointer must come to an edge to pick it.
const EDGE_PICK_PX: f64 = 7.0;

/// A sample part bundled with the app (`assets/models/`): its STEP file (with its ISO 286
/// classes as semantic PMI) and the setup a user would make on it
/// ([`intuicam_project::samples`]).
///
/// The web app has neither: it opens the part solved when the page was built
/// ([`crate::web::solved_sample`]).
struct Sample {
    file: &'static str,
    #[cfg(not(target_arch = "wasm32"))]
    step: &'static [u8],
    #[cfg(not(target_arch = "wasm32"))]
    settings: fn() -> Settings,
    label: &'static str,
    about: &'static str,
    /// Its outside, front to back (z, radius; mm), for a small picture.
    outline: &'static [(f32, f32)],
}

/// The two sample parts: together they use every feature of the planner. The shaft is
/// planned with warnings (its bar is thicker than the parting blade reaches), the sleeve
/// with none.
const SAMPLES: [Sample; 2] = [
    Sample {
        file: "showcase_shaft.step",
        #[cfg(not(target_arch = "wasm32"))]
        step: include_bytes!("../../../assets/models/showcase_shaft.step"),
        #[cfg(not(target_arch = "wasm32"))]
        settings: intuicam_project::samples::showcase_shaft_settings,
        label: "Sample 1: shaft",
        about: "Two setups, M24×1.5 cut in setup 2, stepped blind bore, Ø20 k5 from the \
                file's PMI, roundovers, an edited finishing feed. Planned with a warning: \
                the k5 bearing seat is finer than turning holds and needs grinding.",
        outline: &[
            (0.0, 14.0),
            (-1.0, 15.0),
            (-14.0, 15.0),
            (-14.0, 10.0),
            (-42.0, 10.0),
            (-42.0, 15.0),
            (-54.0, 15.0),
            (-54.0, 10.85),
            (-58.5, 10.85),
            (-58.5, 12.0),
            (-72.5, 12.0),
            (-74.0, 10.5),
        ],
    },
    Sample {
        file: "showcase_sleeve.step",
        #[cfg(not(target_arch = "wasm32"))]
        step: include_bytes!("../../../assets/models/showcase_sleeve.step"),
        #[cfg(not(target_arch = "wasm32"))]
        settings: intuicam_project::samples::showcase_sleeve_settings,
        label: "Sample 2: sleeve",
        about: "Two setups, M24×1 inside, stepped through bore, groove, chamfers front and back, \
                Ø30 g6 from the file's PMI, an edited roughing depth, straight moves only. \
                Planned with no finding to act on.",
        outline: &[
            (0.0, 14.0),
            (-14.0, 14.0),
            (-14.0, 15.0),
            (-19.0, 15.0),
            (-19.0, 13.0),
            (-23.0, 13.0),
            (-23.0, 15.0),
            (-28.0, 15.0),
            (-28.0, 14.5),
            (-40.0, 14.5),
        ],
    },
];

/// A sample part being fetched.
#[cfg(target_arch = "wasm32")]
type FetchedSample = std::rc::Rc<std::cell::RefCell<Option<Result<Job, String>>>>;

/// A file to open: on the desktop its path, read when its turn comes, in the browser its
/// name and content.
#[cfg(not(target_arch = "wasm32"))]
type File = std::path::PathBuf;
#[cfg(target_arch = "wasm32")]
type File = (String, Vec<u8>);

/// Files to open, handed over from the dialog (async on the web).
type Picked = Arc<Mutex<Vec<File>>>;

/// A run file picked by the user: its name and content.
type PickedRun = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// A part file being read off the window's thread ([`crate::reader`] on the desktop,
/// [`crate::kernel`] in the browser).
struct Importing {
    name: String,
    #[cfg(not(target_arch = "wasm32"))]
    reply: crate::reader::Reply<Read>,
    #[cfg(target_arch = "wasm32")]
    reply: crate::kernel::Reply<intuicam_io::Model>,
    /// The file its drawing is from.
    #[cfg(target_arch = "wasm32")]
    of: Source,
    /// The sample it is, whose setup is applied to it.
    #[cfg(not(target_arch = "wasm32"))]
    sample: Option<&'static Sample>,
    /// Since when it is read (egui's time, s), once a frame was drawn.
    since: Option<f64>,
}

/// The file whose drawing the kernel worker reads.
#[cfg(target_arch = "wasm32")]
enum Source {
    /// The drawing itself.
    Model(Vec<u8>),
    Intui(Box<Opened>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Part,
    Plan,
    GCode,
    Scan,
}

/// The application state.
pub struct IntuiCamApp {
    /// The part with the results shown, and the settings those are of: never edited here,
    /// so that no stage runs on the window's thread.
    job: Job,
    /// The settings the user edits; [`crate::planning`] brings `job` up to them.
    settings: Settings,
    planning: Planning,
    /// Since when (egui's time, s) what is shown is out of date.
    outdated_since: Option<f64>,
    picked: Picked,
    tab: Tab,
    selected: Option<usize>,
    scrub: f64,
    orbit: Orbit,
    part_view: Option<MeshView>,
    /// The setup the part view was made in (a flipped part is drawn anew).
    part_setup: Option<LatheSetup>,
    /// The face or edge picked in the part view, and the one under the pointer.
    selection: Option<Pick>,
    hovered: Option<Pick>,
    /// Size offered for a chamfer on the picked edge (mm).
    chamfer_size: f64,
    /// Radius offered for a roundover on the picked edge (mm).
    round_radius: f64,
    /// The thread chosen for the picked cylinder, before it is added.
    thread_choice: Option<intuicam_tooling::MetricThread>,
    /// Cylinders asked about that get no thread: inside or outside, and their radius.
    no_thread: Vec<(bool, f64)>,
    /// Ask which threads the part has: not for a project or a sample that has its threads.
    ask_threads: bool,
    view2: View2,
    material: MaterialCache,
    /// What the part's file says about its material, and whether the user should check it;
    /// gone once they choose one.
    material_note: Option<(String, bool)>,
    /// Show and edit the second setup (`G55`, part flipped) instead of the first.
    setup2: bool,
    /// Plan the views were made for (setup, operation count and cycle time as a cheap
    /// key).
    plan_key: Option<(bool, usize, u64)>,
    message: Option<(String, bool)>,
    /// Machining playback of the shown program, made when the Toolpaths tab first needs it.
    playback: Option<crate::playback::Playback>,
    /// Why playback is not available (the program could not be posted or read).
    playback_error: Option<String>,
    /// A LinuxCNC run played instead of the planned one.
    recorded: Option<crate::playback::Recorded>,
    /// A run file picked by the user, handed over from the dialog (async on the web).
    picked_run: PickedRun,
    /// The Toolpaths tab shows the machine in 3D instead of the 2D section.
    view_3d: bool,
    /// Playback pauses at problems on the time bar.
    stop_at_problems: bool,
    /// The machine drawn in 3D, made when first shown.
    machine3d: Option<crate::playback::Machine3d>,
    /// Camera of the 3D machine view.
    machine_orbit: Orbit,
    /// A checkout of `linuxcnc-lathe-sim` with the machines' STEP models
    /// (`LINUXCNC_LATHE_SIM_DIR`, or picked in the 3D view).
    #[cfg(not(target_arch = "wasm32"))]
    sim_dir: Option<std::path::PathBuf>,
    /// A measured profile of the part, shown in the Scan tab.
    scan: Option<crate::scan::Scan>,
    /// The G-code line highlighted last (scrolled to when it changes).
    gcode_line: Option<usize>,
    /// Frames left to scroll the highlighted line into view.
    gcode_follow: u8,
    /// Whether the operator acknowledged the safety & liability notice this session.
    safety_acknowledged: bool,
    safety_checkbox: bool,
    show_safety_dialog: bool,
    pending_export: bool,
    export_checkbox: bool,
    /// The theme file, re-read when it changes.
    #[cfg(not(target_arch = "wasm32"))]
    theme: intuicam_theme::file::Watcher,
    /// The SpaceMouse that moves the 3D views, if there is one.
    #[cfg(not(target_arch = "wasm32"))]
    pub spacemouse: crate::spacemouse::SpaceMouse,
    /// The illustrated tips on the settings.
    tips: crate::tips::Tips,
    /// Frames drawn, up to the two after which the page shows the app.
    #[cfg(target_arch = "wasm32")]
    frames: u8,
    /// The part file being read.
    importing: Option<Importing>,
    /// A sample part being fetched.
    #[cfg(target_arch = "wasm32")]
    fetching: FetchedSample,
}

impl IntuiCamApp {
    /// A new app without a part: it asks for one ([`Self::invitation`]).
    #[must_use]
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // the shared Intui theme (intuicam-theme): our own fonts first, egui's bundled
        // ones kept as fallbacks for symbols; the user's theme file where there is one
        #[cfg(not(target_arch = "wasm32"))]
        let theme = intuicam_theme::file::Watcher::install(
            &cc.egui_ctx,
            intuicam_theme::Density::Desktop,
            egui::FontDefinitions::default(),
        );
        #[cfg(target_arch = "wasm32")]
        intuicam_theme::install(
            &cc.egui_ctx,
            &intuicam_theme::Themes::default(),
            intuicam_theme::Density::Desktop,
            egui::FontDefinitions::default(),
        );
        if let Some(state) = &cc.wgpu_render_state {
            intuicam_view::gpu::install(&cc.egui_ctx, state);
        }
        let mut app = Self {
            #[cfg(not(target_arch = "wasm32"))]
            theme,
            job: Job::new(Settings::for_new_part_on_screen()),
            settings: Settings::for_new_part_on_screen(),
            planning: Planning::default(),
            outdated_since: None,
            picked: Arc::default(),
            tab: Tab::Plan,
            selected: None,
            scrub: 0.5,
            orbit: Orbit::default(),
            part_view: None,
            part_setup: None,
            selection: None,
            hovered: None,
            chamfer_size: 0.5,
            round_radius: 0.5,
            thread_choice: None,
            no_thread: Vec::new(),
            ask_threads: true,
            view2: View2::default(),
            material: MaterialCache::default(),
            material_note: None,
            setup2: false,
            plan_key: None,
            playback: None,
            playback_error: None,
            recorded: None,
            picked_run: Arc::default(),
            view_3d: false,
            machine3d: None,
            stop_at_problems: true,
            machine_orbit: Orbit::MACHINE,
            #[cfg(not(target_arch = "wasm32"))]
            sim_dir: std::env::var_os("LINUXCNC_LATHE_SIM_DIR").map(std::path::PathBuf::from),
            scan: None,
            gcode_line: None,
            gcode_follow: 0,
            message: None,
            safety_acknowledged: false,
            safety_checkbox: false,
            show_safety_dialog: false,
            pending_export: false,
            export_checkbox: false,
            #[cfg(not(target_arch = "wasm32"))]
            spacemouse: crate::spacemouse::SpaceMouse::default(),
            tips: crate::tips::Tips::default(),
            #[cfg(target_arch = "wasm32")]
            frames: 0,
            importing: None,
            #[cfg(target_arch = "wasm32")]
            fetching: FetchedSample::default(),
        };
        app.job.set_pending();
        app
    }

    /// Opens a part or project file, a recorded LinuxCNC run (`.csv`, `.csv.gz`) or a
    /// measured profile (`.json`) on a later frame, after those asked for before it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_path(&mut self, path: &std::path::Path) {
        self.picked.lock().unwrap().push(path.to_path_buf());
    }

    /// Opens a file by what its name says it is ([`FileKind`]). A part is read off the
    /// window's thread, from the disk too; [`Self::take_arrived`] opens what was read.
    #[cfg(not(target_arch = "wasm32"))]
    fn open(&mut self, ctx: &egui::Context, path: File) {
        let name = path.to_string_lossy().into_owned();
        let kind = FileKind::of(&name);
        if kind == FileKind::Part {
            let file = file_name(&name).to_string();
            let reply = crate::reader::start(ctx, {
                let file = file.clone();
                move || {
                    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                    read_part(&file, bytes)
                }
            });
            self.importing = Some(Importing {
                name: file,
                reply,
                sample: None,
                since: None,
            });
            return;
        }
        match std::fs::read(&path) {
            Ok(bytes) => self.open_companion(kind, name, bytes),
            Err(e) => self.message = Some((format!("{name}: {e}"), true)),
        }
    }

    /// Opens a file by what its name says it is ([`FileKind`]). A model goes to the kernel
    /// worker; [`Self::take_arrived`] opens what it read.
    #[cfg(target_arch = "wasm32")]
    fn open(&mut self, ctx: &egui::Context, (path, bytes): File) {
        let kind = FileKind::of(&path);
        if kind != FileKind::Part {
            self.open_companion(kind, path, bytes);
            return;
        }
        let name = file_name(&path).to_string();
        let of = if is_intui(&name) {
            match Opened::read(&bytes) {
                Ok(opened) => Source::Intui(Box::new(opened)),
                Err(e) => {
                    self.message = Some((format!("{name}: {e}"), true));
                    return;
                }
            }
        } else {
            Source::Model(bytes)
        };
        let (drawing, bytes) = match &of {
            Source::Intui(opened) => opened.drawing(),
            Source::Model(bytes) => (name.as_str(), bytes.as_slice()),
        };
        let request = intuicam_kernel_web::Request::ReadModel {
            name: drawing.to_string(),
        };
        self.importing = Some(Importing {
            reply: crate::kernel::ask(ctx, &request, bytes),
            name,
            of,
            since: None,
        });
    }

    /// Opens a file that belongs to the part that is open.
    fn open_companion(&mut self, kind: FileKind, path: String, bytes: Vec<u8>) {
        if kind == FileKind::Scan {
            self.load_scan(&path, &bytes);
        } else {
            // played once the Toolpaths tab shows
            self.picked_run.lock().unwrap().push((path, bytes));
        }
    }

    /// Shows a measured profile beside the part that is open.
    fn load_scan(&mut self, name: &str, bytes: &[u8]) {
        match crate::scan::Scan::parse(name, bytes) {
            Ok(s) => {
                self.scan = Some(s);
                self.tab = Tab::Scan;
                self.message = None;
            }
            Err(e) => self.message = Some((format!("{name}: {e}"), true)),
        }
    }

    /// The next picked file to open. One picked with a part waits until the part is read:
    /// a scan belongs to the part that is open. Another part takes the place of the one
    /// being read.
    fn next_picked(&self) -> Option<File> {
        let mut picked = self.picked.lock().unwrap();
        let next = picked.first()?;
        #[cfg(not(target_arch = "wasm32"))]
        let name = next.to_string_lossy();
        #[cfg(target_arch = "wasm32")]
        let name = &next.0;
        if self.importing.is_some() && FileKind::of(&name) != FileKind::Part {
            return None;
        }
        Some(picked.remove(0))
    }

    /// Opens the files dropped on the window, the part before what belongs to it.
    fn take_dropped(&mut self, ctx: &egui::Context) {
        let mut files = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        // as for the open dialog: nothing before the safety notice is acknowledged
        if files.is_empty() || !self.safety_acknowledged {
            return;
        }
        files.sort_by_key(|f| FileKind::of(&f.path().to_string_lossy()) != FileKind::Part);
        #[cfg(not(target_arch = "wasm32"))]
        for f in files {
            self.open_path(f.path());
        }
        #[cfg(target_arch = "wasm32")]
        {
            let (picked, ctx) = (self.picked.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                for f in files {
                    let name = f.path().to_string_lossy().into_owned();
                    match f.bytes_async().await {
                        Ok(b) => picked.lock().unwrap().push((name, b)),
                        Err(e) => log::error!("{name}: {e}"),
                    }
                }
                ctx.request_repaint();
            });
        }
    }

    /// Shows the job just loaded, which is planned if it has no results yet, or why it
    /// was not loaded.
    fn show_loaded(&mut self, name: &str, loaded: Result<Loaded, String>) {
        match loaded {
            Ok(Loaded {
                job,
                warnings,
                material_note,
                choose_end,
            }) => {
                self.material_note = material_note;
                self.settings = job.settings.clone();
                self.job = job;
                self.planning.new_part(choose_end);
                self.part_view = None;
                self.selection = None;
                self.hovered = None;
                self.selected = None;
                self.thread_choice = None;
                self.no_thread.clear();
                self.ask_threads = self.settings.threads.is_empty();
                self.view2.fitted = false;
                self.setup2 = false;
                self.plan_key = None;
                // a scan belongs to the part it was measured on
                self.scan = None;
                if self.tab == Tab::Scan {
                    self.tab = Tab::Part;
                }
                self.message = (!warnings.is_empty()).then(|| (warnings.join("\n"), false));
            }
            Err(e) => self.message = Some((format!("{name}: {e}"), true)),
        }
    }

    /// Opens a sample part, on a later frame.
    fn open_sample(&mut self, ctx: &egui::Context, sample: &'static Sample) {
        #[cfg(not(target_arch = "wasm32"))]
        self.load_sample(ctx, sample);
        #[cfg(target_arch = "wasm32")]
        self.fetch_sample(ctx, sample);
    }

    /// Reads a sample's STEP file; [`Self::take_arrived`] opens it with its setup, keeping
    /// the classes its PMI gave.
    #[cfg(not(target_arch = "wasm32"))]
    fn load_sample(&mut self, ctx: &egui::Context, sample: &'static Sample) {
        self.importing = Some(Importing {
            name: sample.file.into(),
            reply: crate::reader::start(ctx, || read_part(sample.file, sample.step.to_vec())),
            sample: Some(sample),
            since: None,
        });
    }

    /// Fetches a solved sample; [`Self::take_arrived`] opens it.
    #[cfg(target_arch = "wasm32")]
    fn fetch_sample(&mut self, ctx: &egui::Context, sample: &Sample) {
        let name = sample.file.trim_end_matches(".step");
        let (slot, ctx) = (self.fetching.clone(), ctx.clone());
        self.importing = None;
        wasm_bindgen_futures::spawn_local(async move {
            let solved = crate::web::solved_sample(name).await;
            *slot.borrow_mut() = Some(solved);
            ctx.request_repaint();
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn take_sample(&mut self, sample: Result<Job, String>) {
        let loaded = sample.map(|job| Loaded {
            job,
            warnings: Vec::new(),
            material_note: None,
            choose_end: false,
        });
        self.show_loaded("Sample part", loaded);
    }

    /// Opens the part file that was read, or the sample the page fetched, since the last
    /// frame. A model is planned with the settings that hold now, not those from when its
    /// reading began.
    fn take_arrived(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            let fetched = self.fetching.borrow_mut().take();
            if let Some(solved) = fetched {
                self.take_sample(solved);
            }
        }
        let Some(read) = self.importing.as_ref().and_then(|i| i.reply.take()) else {
            return;
        };
        let Some(import) = self.importing.take() else {
            return;
        };
        let name = &import.name;
        #[cfg(target_arch = "wasm32")]
        let loaded = read.and_then(|m| match import.of {
            Source::Model(bytes) => Ok(load_model(&self.settings, name, m, bytes)),
            Source::Intui(opened) => load_opened(*opened, m),
        });
        #[cfg(not(target_arch = "wasm32"))]
        let loaded = read.map(|r| {
            let loaded = load_read(&self.settings, name, r);
            match import.sample {
                Some(sample) => apply_sample(loaded, sample),
                None => loaded,
            }
        });
        self.show_loaded(name, loaded);
    }

    /// Says which file is being read, once that takes long enough to notice, and lets the
    /// user give it up.
    fn reading_note(&mut self, ui: &mut Ui) {
        let Some(import) = &mut self.importing else {
            return;
        };
        let now = ui.input(|i| i.time);
        let wait = *import.since.get_or_insert(now) + NOTE_AFTER_S - now;
        if wait > 0.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
        // drawn from the right
        let cancel = ui
            .small_button("Cancel")
            .on_hover_text("Keep the part that is open")
            .clicked();
        ui.label(format!("Reading {}…", import.name));
        ui.spinner();
        if cancel {
            self.importing = None;
        }
    }

    fn open_dialog(&self, #[cfg(target_arch = "wasm32")] ctx: &egui::Context) {
        self.pick_file(
            #[cfg(target_arch = "wasm32")]
            ctx,
            "Parts and projects",
            &["step", "stp", "stl", EXTENSION],
        );
    }

    /// Asks for a measured profile (IntuiSCAN's `profile-v1.json`).
    fn open_scan_dialog(&self, #[cfg(target_arch = "wasm32")] ctx: &egui::Context) {
        self.pick_file(
            #[cfg(target_arch = "wasm32")]
            ctx,
            "Measured profiles",
            &["json"],
        );
    }

    /// Asks for a file, opened on a later frame.
    fn pick_file(
        &self,
        #[cfg(target_arch = "wasm32")] ctx: &egui::Context,
        filter: &'static str,
        extensions: &'static [&'static str],
    ) {
        if !self.safety_acknowledged {
            return;
        }
        let picked = self.picked.clone();
        #[cfg(target_arch = "wasm32")]
        let ctx = ctx.clone();
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(filter, extensions)
                .pick_file()
            {
                picked.lock().unwrap().push(path);
            }
        }
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter(filter, extensions)
                .pick_file()
                .await
            {
                let bytes = f.read().await;
                picked.lock().unwrap().push((f.file_name(), bytes));
                // the page sleeps until something happens on it
                ctx.request_repaint();
            }
        });
    }

    fn settings_panel(&mut self, ui: &mut Ui) {
        ui.heading("Job");
        ui.label(RichText::new(self.job.part_name()).strong());
        ui.horizontal(|ui| {
            if ui.button("Open…").clicked() {
                self.open_dialog(
                    #[cfg(target_arch = "wasm32")]
                    ui.ctx(),
                );
            }
            for sample in &SAMPLES {
                if ui
                    .button(sample.label)
                    .on_hover_text(sample.about)
                    .clicked()
                {
                    self.open_sample(ui.ctx(), sample);
                }
            }
        });
        ui.separator();

        let r = ui.label("Material");
        let name = r.id;
        self.tips.attach(r, TipId::Material);
        let s = &mut self.settings;
        let before = s.material.id.clone();
        let r = egui::ComboBox::from_id_salt("material")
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
            })
            .response
            .labelled_by(name);
        self.tips.attach(r, TipId::Material);
        let s = &mut self.settings;
        if s.material.id != before {
            self.material_note = None;
        }
        if let Some((note, check)) = &self.material_note {
            if *check {
                let warn = th(ui).ui.warning.c();
                ui.colored_label(warn, note);
            } else {
                ui.weak(note);
            }
        }
        quality_choice(ui, &mut s.quality);
        ui.separator();
        self.threads_section(ui);
        ui.separator();
        // open or closed as it was left, also after a restart (egui keeps it)
        egui::CollapsingHeader::new("Expert").show(ui, |ui| self.expert_settings(ui));
    }

    /// What has a good value by itself: the machine and its tools, exact roughness and
    /// tolerance, setups, edges, fits and the program's form (#674).
    fn expert_settings(&mut self, ui: &mut Ui) {
        let analysed = !self.job.is_pending();
        let length = self.job.analysis().ok().map(|a| a.profile.length);
        let s = &mut self.settings;
        let name = ui.label("Machine").id;
        egui::ComboBox::from_id_salt("machine")
            .selected_text(s.machine.name.clone())
            .width(200.0)
            .show_ui(ui, |ui| {
                for m in MachineProfile::builtin() {
                    let chosen = m.id == s.machine.id;
                    if ui.selectable_label(chosen, m.name.clone()).clicked() {
                        if !chosen {
                            s.part_off_separately = m.scanner;
                        }
                        s.choose_machine(m);
                    }
                }
            })
            .response
            .labelled_by(name);
        tool_changer_ui(ui, &mut s.machine.tool_changer);
        let name = ui.label("Tools").id;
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
            })
            .response
            .labelled_by(name);
        if s.machine.tool_changer.is_turret() {
            turret_ui(ui, &s.tools);
        }
        ui.separator();
        let r = ui.label("Surface roughness Ra (µm, ISO 21920-2)");
        let name = r.id;
        self.tips.attach(r, TipId::SurfaceRoughness);
        let r = ui
            .add(egui::Slider::new(&mut s.quality.roughness_ra_um, 0.4..=12.5).logarithmic(true))
            .labelled_by(name);
        self.tips.attach(r, TipId::SurfaceRoughness);
        let r = ui.label("General tolerance (ISO 2768-1)");
        let name = r.id;
        self.tips.attach(r, TipId::GeneralTolerance);
        let r = egui::ComboBox::from_id_salt("tolerance")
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
            })
            .response
            .labelled_by(name);
        self.tips.attach(r, TipId::GeneralTolerance);
        ui.separator();
        ui.label("Setup");
        // back turning only where the tools can do it (#691)
        let turns_back = self.settings.tools.turns_back();
        let strategy_label = |st: SetupStrategy| match st {
            SetupStrategy::Auto => "Auto (two setups if needed)",
            SetupStrategy::SingleSetup if turns_back => "One setup (back turning)",
            SetupStrategy::SingleSetup => "One setup (no left-hand tool)",
            SetupStrategy::TwoSetup => "Two setups (G54 + G55)",
        };
        let r = ui.label("Setup strategy");
        let name = r.id;
        self.tips.attach(r, TipId::SetupStrategy);
        let s = &mut self.settings;
        let r = egui::ComboBox::from_id_salt("setup_strategy")
            .selected_text(strategy_label(s.setup_strategy))
            .width(220.0)
            .show_ui(ui, |ui| {
                for st in [
                    SetupStrategy::Auto,
                    SetupStrategy::SingleSetup,
                    SetupStrategy::TwoSetup,
                ] {
                    ui.selectable_value(&mut s.setup_strategy, st, strategy_label(st));
                }
            })
            .response
            .labelled_by(name);
        self.tips.attach(r, TipId::SetupStrategy);
        let s = &mut self.settings;
        // not before the part's length is known: its chamfers are mirrored with it
        let r = ui.add_enabled(
            analysed,
            egui::Checkbox::new(&mut s.analysis.flip, "Turn the part end for end"),
        );
        if self.tips.attach(r, TipId::TurnEndForEnd).changed() {
            // the chamfers stay on their edges
            if let Some(l) = length {
                s.edges.mirror(l);
            }
            self.selection = None;
            self.hovered = None;
        }
        let s = &mut self.settings;
        let r = ui.checkbox(
            &mut s.analysis.stock.finished_outside,
            "Bar already has the finished diameter",
        );
        self.tips.attach(r, TipId::FinishedBar);
        let s = &mut self.settings;
        let mut fixed = s.analysis.stock.diameter.is_some();
        let tips = &mut self.tips;
        ui.add_enabled_ui(!s.analysis.stock.finished_outside, |ui| {
            ui.horizontal(|ui| {
                let r = ui.checkbox(&mut fixed, "Bar Ø");
                let name = r.id;
                tips.attach(r, TipId::BarDiameter);
                let mut d = s.analysis.stock.diameter.unwrap_or(0.0);
                if fixed {
                    ui.add(
                        egui::DragValue::new(&mut d)
                            .range(1.0..=500.0)
                            .suffix(" mm"),
                    )
                    .labelled_by(name);
                    s.analysis.stock.diameter = Some(if d > 0.0 { d } else { 40.0 });
                } else {
                    s.analysis.stock.diameter = None;
                    ui.label("next EN 10060 size");
                }
            });
        });
        let mut wanted = s.tailstock.wanted();
        // without a centre drill it would do nothing (#697); a tick can still be taken off
        let r = ui.add_enabled(
            wanted || s.tools.drills_centres(),
            egui::Checkbox::new(&mut wanted, "Tailstock centre for slender parts"),
        );
        let r = r.on_disabled_hover_text("These tools have no centre drill (DIN 333) for it");
        self.tips.attach(r, TipId::Tailstock);
        let s = &mut self.settings;
        if wanted != s.tailstock.wanted() {
            s.tailstock = if wanted {
                TailstockUse::Auto
            } else {
                TailstockUse::Off
            };
        }
        if s.machine.bar_stop.is_some() {
            ui.checkbox(&mut s.bar_stop, "Pull the bar out against a stop")
                .on_hover_text(
                    "The program begins with the turret bringing its bar stop to where the \
                     bar's front has to be, and waits. You pull the bar out until it touches \
                     the stop and clamp the chuck, so it stands out exactly as planned",
                );
        }
        // where it stands, on a machine whose tailstock is known
        if let Some(t) = s.machine.tailstock.as_ref().filter(|_| wanted) {
            let [near, far] = t.travel;
            ui.horizontal(|ui| {
                let mut fixed = matches!(s.tailstock, TailstockUse::At(_));
                let name = ui
                    .checkbox(&mut fixed, "It stands at")
                    .on_hover_text(
                        "The front of the tailstock's head on the scale of its rail. Without it \
                         the program says where to put it",
                    )
                    .id;
                let mut at = match s.tailstock {
                    TailstockUse::At(mm) => mm,
                    _ => t.parked,
                };
                ui.add_enabled(
                    fixed,
                    egui::DragValue::new(&mut at)
                        .speed(1.0)
                        .range(near..=far)
                        .max_decimals(1)
                        .suffix(" mm"),
                )
                .labelled_by(name);
                s.tailstock = if fixed {
                    TailstockUse::At(at)
                } else {
                    TailstockUse::Auto
                };
            });
        }
        let hover = if s.machine.scanner {
            "The export writes two programs: the first ends with the part still on its bar, \
             where the scanner measures it, the second cuts it off. For parts made in one \
             setup. The G-code tab shows the whole job"
        } else {
            "The export writes two programs: the first ends with the part still on its bar, \
             so that you can measure it there, the second cuts it off. For parts made in one \
             setup. The G-code tab shows the whole job"
        };
        ui.checkbox(&mut s.part_off_separately, "Measure, then part off")
            .on_hover_text(hover);
        ui.separator();
        self.edges_section(ui);
        ui.separator();
        self.fits_section(ui);
        let s = &mut self.settings;
        ui.separator();
        let name = ui.label("G-code").id;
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
            })
            .response
            .labelled_by(name);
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
        ui.checkbox(
            &mut s.partial_parting,
            "Partial parting off when the blade is too short (cut the rest by hand)",
        )
        .on_hover_text(
            "When no parting blade reaches the centre, plunge as deep as the longest one \
             reaches and leave a web; the plan names it as incomplete",
        );
    }

    /// Threads to cut: those chosen, and the ISO 261 threads that fit the part's
    /// cylinders to add (`intuicam_cam::thread::suggest`).
    fn threads_section(&mut self, ui: &mut Ui) {
        ui.label("Threads")
            .on_hover_text("ISO metric threads, designated as in ISO 965-1");
        let offers = self
            .job
            .analysis()
            .map(|a| intuicam_cam::thread::suggest(&a.features))
            .unwrap_or_default();
        let likely = self
            .job
            .analysis()
            .map(|a| intuicam_cam::thread::likely(&a.features))
            .unwrap_or_default();
        self.ask_for_threads(ui, &likely);
        let threads = &mut self.settings.threads;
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
        if threads.is_empty() {
            ui.label(RichText::new("or click a cylinder in the Part view").weak());
        }
        let mut open: Vec<_> = offers
            .into_iter()
            .filter(|(t, _)| threads.iter().all(|r| r.thread != *t))
            .collect();
        // the one it probably is first, the others as they were
        open.sort_by_key(|(t, _)| likely.iter().all(|(l, _, _)| l != t));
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
                        "{}  {place}{}{}",
                        t.designation(),
                        if p.undercut.is_some() {
                            ", into the groove"
                        } else {
                            ""
                        },
                        thread_remark(&t)
                    );
                    if ui.selectable_label(false, label).clicked() {
                        threads.push(ThreadRequest {
                            thread: t,
                            length: None,
                        });
                    }
                }
            })
            .response
            .accessible_name("Add a thread");
    }

    /// Asks once about each thread the part probably has (#675): a STEP file seldom says.
    fn ask_for_threads(
        &mut self,
        ui: &mut Ui,
        likely: &[(
            intuicam_tooling::MetricThread,
            intuicam_cam::thread::Placement,
            intuicam_cam::thread::Sign,
        )],
    ) {
        use intuicam_cam::thread::{place, Sign};
        if !self.ask_threads {
            return;
        }
        let Ok(features) = self.job.analysis().map(|a| a.features.clone()) else {
            return;
        };
        for (t, p, sign) in likely {
            // answered already: no thread wanted, or one is on this cylinder
            let here = |q: &intuicam_cam::thread::Placement| {
                (q.model_radius - p.model_radius).abs() < 1e-3 && (q.back - p.back).abs() < 1e-3
            };
            let threads = &mut self.settings.threads;
            let carried = threads.iter().any(|r| {
                r.thread.internal == t.internal && place(r, &features).is_ok_and(|q| here(&q))
            });
            if carried || self.no_thread.contains(&(t.internal, p.model_radius)) {
                continue;
            }
            let d = 2.0 * p.model_radius;
            let what = match (sign, t.internal) {
                (Sign::RunOutGroove, false) => format!("Ø{d:.1} with a run-out groove"),
                (Sign::RunOutGroove, true) => format!("Ø{d:.1} bore with a run-out groove"),
                (Sign::TapDrill, _) => format!("Ø{d:.1} bore, a tap drill size"),
            };
            let name = t.designation();
            ui.colored_label(th(ui).ui.warning.c(), format!("{what}: thread {name}?"));
            ui.horizontal(|ui| {
                if ui
                    .button("Yes")
                    .on_hover_text(format!("Cut {name}"))
                    .clicked()
                {
                    threads.push(ThreadRequest {
                        thread: *t,
                        length: None,
                    });
                }
                if ui
                    .button("No")
                    .on_hover_text("Leave it plain. For another thread pick it from the list")
                    .clicked()
                {
                    self.no_thread.push((t.internal, p.model_radius));
                }
            });
        }
    }

    /// The edge finish: the ISO 13715 break on every sharp edge (on by default, with
    /// its size), and the chamfers and roundovers picked on single edges.
    fn edges_section(&mut self, ui: &mut Ui) {
        ui.label("Edges (ISO 13715)");
        let e = &mut self.settings.edges;
        ui.horizontal(|ui| {
            let name = ui
                .checkbox(&mut e.deburr, "Break sharp edges")
                .on_hover_text(
                    "Every sharp outside or bore edge without a chamfer or roundover gets a \
                     45° break; \
                     edges of the back face are left to parting off",
                )
                .id;
            if e.deburr {
                ui.add(
                    egui::DragValue::new(&mut e.break_size)
                        .range(0.02..=2.0)
                        .speed(0.01)
                        .suffix(" mm"),
                )
                .labelled_by(name);
            }
        });
        if e.deburr {
            ui.label(RichText::new(format!("edge note {}", e.edge_note())).weak());
        }
        let mut remove = None;
        for (i, c) in e.chamfers.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(c.designation()).monospace());
                ui.label(format!(
                    "Ø{:.2} at z {:.2}",
                    c.corner.diameter(),
                    c.corner.z
                ));
                if ui.small_button("remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            e.chamfers.remove(i);
        }
        let mut remove = None;
        for (i, c) in e.rounds.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(c.designation()).monospace());
                ui.label(format!(
                    "Ø{:.2} at z {:.2}",
                    c.corner.diameter(),
                    c.corner.z
                ));
                if ui.small_button("remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            e.rounds.remove(i);
        }
        if e.chamfers.is_empty() && e.rounds.is_empty() {
            ui.label(
                RichText::new("click an edge in the Part view to chamfer or round it over").weak(),
            );
        }
    }

    /// Tolerance classes on the part's cylinders (ISO 286): one picker per diameter,
    /// the framed first choice of ISO 286-1 Figures 10 and 11 above the rest.
    fn fits_section(&mut self, ui: &mut Ui) {
        ui.label("Fits (ISO 286)");
        let mut cylinders: Vec<(Side, f64)> = Vec::new();
        if let Ok(a) = self.job.analysis() {
            for f in &a.all_features() {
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
        let fits = &mut self.settings.fits;
        // callouts from a project that no cylinder of this part has
        let mut remove = None;
        for (i, f) in fits.iter().enumerate() {
            let used = cylinders.iter().any(|&(s, d)| {
                f.side().is_none_or(|fs| fs == s)
                    && (d - f.diameter()).abs() <= intuicam_cam::fit::MATCH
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
                    f.side().is_none_or(|s| s == side)
                        && (d - f.diameter()).abs() <= intuicam_cam::fit::MATCH
                });
                let name = ui
                    .label(match side {
                        Side::Outer => format!("Ø{d:.3}"),
                        Side::Inner => format!("Ø{d:.3} bore"),
                    })
                    .id;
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
                    |i| match &fits[i].class {
                        Some(c) => zone(&c.to_string()).map_or_else(|| c.to_string(), |z| z.1),
                        // explicit limits from the drawing (PMI)
                        None => fits[i]
                            .limits()
                            .map_or_else(String::new, |(lo, hi)| format!("lim  {lo:+.3}/{hi:+.3}")),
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
                        let on = at.is_some_and(|i| fits[i].class.as_ref() == Some(&class));
                        if ui
                            .selectable_label(on, RichText::new(label).monospace())
                            .clicked()
                        {
                            choice = Some(Some(class));
                        }
                    }
                })
                .response
                .labelled_by(name);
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

    /// Why the part needs a second setup (`G55`, flipped), if it does: a step facing the
    /// chuck that the first setup cannot turn
    /// ([`intuicam_cam::multi_setup::needs_second_setup`]).
    fn second_setup_reason(&mut self) -> Option<String> {
        let a = self.job.analysis().ok()?;
        intuicam_cam::multi_setup::needs_second_setup(&a.profile, &a.features)
    }

    /// Setup 1 / Setup 2 switch, shown when the job has a second setup.
    fn setup_switch(&mut self, ui: &mut Ui) {
        if !self.job.has_second_setup() {
            self.setup2 = false;
            return;
        }
        let reason = self.second_setup_reason();
        let hover_op2 = match reason {
            Some(reason) => {
                format!("The parted part turned end for end in bored soft jaws: {reason}")
            }
            None => "The parted part turned end for end in bored soft jaws (two setups selected)"
                .to_string(),
        };
        let before = self.setup2;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.setup2, false, "Setup 1 (G54)")
                .on_hover_text("The part as it stands in the bar, parted off at the end");
            ui.selectable_value(&mut self.setup2, true, "Setup 2 (G55, flipped)")
                .on_hover_text(hover_op2);
        });
        if self.setup2 != before {
            self.selected = None;
            self.view2.fitted = false;
            self.machine3d = None;
        }
        if self.setup2 {
            if let Ok(Some(note)) = self
                .job
                .setups()
                .map(|m| m.op2.as_ref().map(|s| s.note.clone()))
            {
                ui.weak(note);
            }
        }
    }

    /// The plan the panels show: the job's plan for a part made in one setup; for a
    /// part made in two, the selected setup of [`Job::setups`] (setup 1 is the one
    /// setup 2 starts from, issue #249).
    fn shown_plan(&mut self) -> Result<intuicam_cam::Plan, String> {
        if self.setup2 || self.job.has_second_setup() {
            let setups = self.job.setups().map_err(|e| e.to_string())?;
            let setup = if self.setup2 {
                setups.op2.as_ref()
            } else {
                Some(&setups.op1)
            };
            return setup
                .map(|s| s.plan.clone())
                .ok_or_else(|| "the part needs no second setup".to_string());
        }
        self.job.plan().cloned().map_err(|e| e.to_string())
    }

    /// The programs to export, file suffix first: the job's program, or both setups'
    /// for a part made in two (named as the CLI names them, `<name>` and
    /// `<name>_op2`). Each was read back and simulated; one that is not released
    /// stops the export.
    fn export_programs(&mut self) -> Result<Vec<(&'static str, Program)>, String> {
        if self.job.has_second_setup() {
            let p1 = self
                .job
                .setup_program(1)
                .map_err(|e| format!("setup 1: {e}"))?;
            let p1 = p1.clone();
            let p2 = self
                .job
                .setup_program(2)
                .map_err(|e| format!("setup 2: {e}"))?;
            return Ok(vec![("", p1), ("_op2", p2.clone())]);
        }
        let p = self.job.program().map_err(|e| e.to_string())?;
        Ok(vec![("", p.clone())])
    }

    /// The program the G-code tab shows, with what reading it back found: the
    /// selected setup's for a part made in two setups (issue #248).
    fn shown_program(
        &mut self,
    ) -> (
        Result<Program, String>,
        Option<intuicam_project::CheckReport>,
    ) {
        if self.job.has_second_setup() {
            let n = if self.setup2 { 2 } else { 1 };
            let program = self
                .job
                .setup_program(n)
                .cloned()
                .map_err(|e| e.to_string());
            let readback = self.job.setup_readback(n).ok().cloned();
            return (program, readback);
        }
        let program = self.job.program().cloned().map_err(|e| e.to_string());
        let readback = self.job.readback().ok().cloned();
        (program, readback)
    }

    fn operations_panel(&mut self, ui: &mut Ui) {
        ui.heading("Operations");
        // what the analysis found about the part: details left out, units, an open surface
        let mut part_warnings: Vec<String> = self
            .job
            .analysis()
            .map(|a| a.warnings.clone())
            .unwrap_or_default();
        let warn = th(ui).ui.warning.c();
        if self.job.is_pending() {
            ui.weak(if self.job.part().is_none() && self.importing.is_none() {
                "The steps of the program show here."
            } else {
                "Being planned…"
            });
            // the panel keeps its width for the plan to come
            ui.take_available_width();
            return;
        }
        self.setup_switch(ui);
        if let Ok(m) = self.job.setups() {
            part_warnings = intuicam_project::setup_notes(m, &part_warnings);
        }
        let plan = match self.shown_plan() {
            Ok(p) => p,
            Err(e) => {
                ui.colored_label(th(ui).ui.error.c(), format!("No plan: {e}"));
                for w in &part_warnings {
                    ui.colored_label(warn, w);
                }
                ui.take_available_width();
                return;
            }
        };
        let readiness = self.job.readiness().ok();
        if let Some(r) = &readiness {
            self.verdict(ui, r, &plan);
        }
        // setup 2 starts from the part of setup 1, not from the bar (issue #273)
        let stock_label = if self.setup2 {
            self.job
                .setups()
                .map(intuicam_project::setup2_blank)
                .unwrap_or_else(|_| "Blank".to_string())
        } else {
            "Bar stock".to_string()
        };
        egui::ScrollArea::vertical().show(ui, |ui| {
            if ui
                .selectable_label(self.selected.is_none(), stock_label)
                .clicked()
            {
                self.selected = None;
            }
            if let Some(b) = &plan.bar_stop {
                ui.label(format!(
                    "Pull the bar out to the stop\n   T{}  ·  {:.1} mm out of the jaws",
                    b.stop.tool, b.stick_out
                ));
            }
            for (i, op) in plan.operations.iter().enumerate() {
                let text = format!(
                    "{}. {}{}\n   T{} {}  ·  {:.0} s",
                    i + 1,
                    op.kind.label(),
                    if op.edited { " (edited)" } else { "" },
                    op.tool_number,
                    self.settings
                        .tools
                        .tools
                        .iter()
                        .find(|t| t.id == op.tool_id)
                        .map_or_else(|| op.tool_name.clone(), plain_tool),
                    op.time_s
                );
                let r = ui.selectable_label(self.selected == Some(i), text);
                if r.clicked() {
                    self.selected = Some(i);
                    self.scrub = 0.5;
                    self.tab = Tab::Plan;
                    if let Some(pb) = &mut self.playback {
                        if let Some(&t) = pb.op_starts.get(i) {
                            pb.transport.t = t;
                        }
                    }
                }
                r.on_hover_text(format!(
                    "{}\n{}\nvc {:.0} m/min · f {:.3} mm/rev · ap {:.2} mm\nISO 14649: {}",
                    op.tool_name,
                    op.reason,
                    op.cutting.cutting_speed,
                    op.cutting.feed_per_rev,
                    op.cutting.depth_of_cut,
                    op.kind.iso_14649_name()
                ));
            }
            ui.separator();
            self.edit_section(ui, &plan);
            ui.separator();
            // one time everywhere: the program's, as on the time bar (#677)
            match self.program_time() {
                Some(t) => ui
                    .label(format!("Cycle time {}", playback_view::minutes(t)))
                    .on_hover_text(
                        "The whole program, tool changes and waiting for the spindle included",
                    ),
                None => ui
                    .label(format!(
                        "Cycle time about {}",
                        playback_view::minutes(plan.cycle_time_s)
                    ))
                    .on_hover_text(
                        "Estimated from the plan. Open Toolpaths for the time of the program",
                    ),
            };
            let v = &plan.verification;
            ui.label(format!(
                "Simulation: {}, material left {:.3} mm²",
                intuicam_cam::plan::gouge_summary(v),
                v.leftover_area
            ));
            details(ui, readiness.as_ref(), &plan);
        });
    }

    /// Whether the part can be made, what is left to look at, and the buttons that help
    /// (#671). Always in view, above the steps: a part that is not cut off is said here.
    fn verdict(
        &mut self,
        ui: &mut Ui,
        readiness: &intuicam_project::verdict::Readiness,
        plan: &intuicam_cam::Plan,
    ) {
        use intuicam_cam::Severity;
        let colour = match readiness.severity {
            None => th(ui).ui.ok.c(),
            Some(Severity::Critical) => th(ui).ui.error.c(),
            Some(_) => th(ui).ui.warning.c(),
        };
        // the time of one program says how long the part takes only when there is one program
        let time = self.program_time().unwrap_or(plan.cycle_time_s);
        let headline = match readiness.severity {
            None if !self.job.has_second_setup() => format!(
                "{}, about {}",
                readiness.headline,
                playback_view::minutes(time)
            ),
            _ => readiness.headline.clone(),
        };
        ui.label(RichText::new(headline).color(colour).strong().size(18.0));
        for p in &readiness.points {
            ui.label(format!("• {}", p.text))
                .on_hover_text(p.details.join("\n\n"));
        }
        let set = ToolLibrary::for_machine(&self.settings.machine);
        if set.id != self.settings.tools.id
            && plan
                .warnings
                .iter()
                .any(|f| f.severity == Severity::Incomplete)
            && ui
                .button(format!("Use the tools of this machine: {}", set.name))
                .on_hover_text("Something stays unfinished with the tools chosen now.")
                .clicked()
        {
            self.settings.tools = set;
        }
        if let Some(t) = plan.missing_tool {
            if ui
                .button(format!("Add a {t} to this job"))
                .on_hover_text(
                    "The plan then cuts what is left out. Get this tool before you run the program.",
                )
                .clicked()
            {
                self.settings.tools = self.settings.tools.with_missing(t);
            }
        }
        ui.separator();
    }

    /// Edit section of the selected operation: writes `settings.overrides` (or
    /// `settings.op2_overrides` for the second setup), planned like any other settings
    /// edit.
    fn edit_section(&mut self, ui: &mut Ui, plan: &intuicam_cam::Plan) {
        egui::CollapsingHeader::new("Edit").show(ui, |ui| {
            // plan-wide: radial allowance roughing leaves for the finishing cut
            let ov = if self.setup2 {
                &mut self.settings.op2_overrides
            } else {
                &mut self.settings.overrides
            };
            let r = ui
                .horizontal(|ui| {
                    let name = ui.label("Finishing allowance").id;
                    opt_drag(
                        ui,
                        name,
                        &mut ov.finish_allowance,
                        0.2,
                        0.0..=3.0,
                        0.01,
                        " mm",
                    );
                })
                .response;
            self.tips.attach(r, TipId::FinishingAllowance);
            let Some(op) = self.selected.and_then(|i| plan.operations.get(i)) else {
                ui.weak("Select an operation to edit it.");
                return;
            };
            let kind = op.kind;
            ui.label(RichText::new(kind.label()).strong());
            if kind == OperationKind::BackTurning {
                ui.weak(format!(
                    "T{} {} (left-hand automatic tool · vc {:.0} m/min · fn {:.3} mm/rev)",
                    op.tool_number, op.tool_name, op.cutting.cutting_speed, op.cutting.feed_per_rev,
                ));
                ui.weak(
                    "Back turning is planned automatically; tool and cutting-data overrides \
                         are not yet supported.",
                );
                return;
            }
            let tools = &self.settings.tools;
            let fits_kind = |t: &intuicam_tooling::Tool| match kind {
                OperationKind::Facing
                | OperationKind::FinishFacing
                | OperationKind::RoughTurning
                | OperationKind::FinishTurning => !t.is_internal() && t.category() == "turning",
                OperationKind::Grooving => !t.is_internal() && t.category() == "grooving",
                OperationKind::FaceGrooving => t.category() == "face grooving",
                OperationKind::Threading => !t.is_internal() && t.category() == "threading",
                OperationKind::PartingOff => t.category() == "parting",
                OperationKind::Drilling => t.category() == "drill",
                OperationKind::CentreDrilling => t.category() == "centre drill",
                OperationKind::RoughBoring | OperationKind::FinishBoring => {
                    t.category() == "boring"
                }
                OperationKind::RestBoring | OperationKind::BackTurning => false,
            };
            let edits = if self.setup2 {
                &self.settings.op2_overrides
            } else {
                &self.settings.overrides
            };
            let current = edits.for_kind(kind).cloned().unwrap_or(OperationOverride {
                kind,
                ..OperationOverride::default()
            });
            let mut o = current.clone();
            ui.checkbox(&mut o.enabled, "Enabled")
                .on_hover_text("Off leaves the operation out; the simulation reports what stays");
            ui.add_enabled_ui(o.enabled, |ui| {
                ui.horizontal(|ui| {
                    let name = ui.label("Tool").id;
                    let shown = o.tool_id.clone().unwrap_or_else(|| op.tool_id.clone());
                    let tool = tools
                        .tools
                        .iter()
                        .find(|t| t.id == shown)
                        .map_or(shown.to_string(), |t| format!("T{} {}", t.number, t.name));
                    egui::ComboBox::from_id_salt("op_tool")
                        .selected_text(tool)
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            for t in tools.tools.iter().filter(|t| fits_kind(t)) {
                                let chosen = shown == t.id;
                                if ui
                                    .selectable_label(chosen, format!("T{} {}", t.number, t.name))
                                    .clicked()
                                {
                                    o.tool_id = Some(t.id.clone());
                                }
                            }
                        })
                        .response
                        .labelled_by(name);
                    if ui
                        .add_enabled(o.tool_id.is_some(), egui::Button::new("reset"))
                        .clicked()
                    {
                        o.tool_id = None;
                    }
                });
                let c = &op.cutting;
                ui.horizontal(|ui| {
                    let name = ui.label("Cutting speed").on_hover_text("vc").id;
                    opt_drag(
                        ui,
                        name,
                        &mut o.cutting_speed,
                        c.cutting_speed,
                        1.0..=600.0,
                        1.0,
                        " m/min",
                    );
                });
                if kind != OperationKind::Threading {
                    ui.horizontal(|ui| {
                        let name = ui.label("Feed").on_hover_text("fn").id;
                        opt_drag(
                            ui,
                            name,
                            &mut o.feed_per_rev,
                            c.feed_per_rev,
                            0.01..=1.5,
                            0.005,
                            " mm/rev",
                        );
                    });
                }
                if matches!(
                    kind,
                    OperationKind::Facing
                        | OperationKind::RoughTurning
                        | OperationKind::RoughBoring
                ) {
                    ui.horizontal(|ui| {
                        let name = ui.label("Depth of cut").on_hover_text("ap").id;
                        opt_drag(
                            ui,
                            name,
                            &mut o.depth_of_cut,
                            c.depth_of_cut,
                            0.05..=10.0,
                            0.05,
                            " mm",
                        );
                    });
                }
            });
            if kind == OperationKind::RoughTurning && op.roughing.is_some() {
                // plan-wide: the direction the passes of the main roughing run in
                let roughing = if self.setup2 {
                    &mut self.settings.op2_overrides.roughing
                } else {
                    &mut self.settings.overrides.roughing
                };
                let shown = roughing.or(op.roughing).unwrap_or_default();
                let tips = &mut self.tips;
                ui.add_enabled_ui(o.enabled, |ui| {
                    let r = ui
                        .horizontal(|ui| {
                            let name = ui.label("Strategy").id;
                            egui::ComboBox::from_id_salt("rough_strategy")
                                .selected_text(shown.label())
                                .width(170.0)
                                .show_ui(ui, |ui| {
                                    for s in RoughingStrategy::ALL {
                                        if ui.selectable_label(shown == s, s.label()).clicked() {
                                            *roughing =
                                                (s != RoughingStrategy::default()).then_some(s);
                                        }
                                    }
                                })
                                .response
                                .labelled_by(name);
                        })
                        .response;
                    tips.attach(r, TipId::RoughingStrategy);
                });
            }
            if o != current {
                let list = if self.setup2 {
                    &mut self.settings.op2_overrides.operations
                } else {
                    &mut self.settings.overrides.operations
                };
                let blank = OperationOverride {
                    kind,
                    ..OperationOverride::default()
                };
                list.retain(|x| x.kind != kind);
                if o != blank {
                    list.push(o);
                }
            }
        });
    }

    fn request_export(&mut self) {
        if !self.safety_acknowledged || self.outdated() {
            return;
        }
        if let Err(e) = self.export_programs() {
            // a program the simulation found unsafe is not written
            self.message = Some((format!("Not exported: {e}"), true));
            return;
        }
        self.pending_export = true;
        self.export_checkbox = false;
    }

    /// Writes what the machine needs: the program of each setup and the job file
    /// (`.intuijob`) that names them, which the machine screen checks before a start
    /// (issue #353). The files are named after the name the user picks for the first
    /// program and written beside it, so the job file names them as written.
    fn perform_export(&mut self) {
        if self.outdated() {
            self.message = Some((
                "Not exported: the change is still being planned".into(),
                true,
            ));
            return;
        }
        let name = self.job.part_name().to_string();
        let ext = match self.job.settings.dialect() {
            Dialect::Fanuc => "nc",
            Dialect::LinuxCnc => "ngc",
        };
        let Some(target) = pick_export_target(&format!("{name}.{ext}")) else {
            return;
        };
        let files = match self.job.machine_files(&target.stem) {
            Ok(f) => f,
            Err(e) => {
                // a program the simulation found unsafe is not written
                self.message = Some((format!("Not exported: {e}"), true));
                return;
            }
        };
        match target.write(&files) {
            Ok(()) => {
                let names: Vec<&str> = files.iter().map(|(f, _)| f.as_str()).collect();
                let what = match files.len() {
                    0..=2 => "the program and the job for the machine screen",
                    _ if self.job.has_second_setup() => {
                        "one program per setup and the job for the machine screen"
                    }
                    _ => "turning, parting off and the job for the machine screen",
                };
                self.message = Some((format!("Exported {what}: {}", names.join(", ")), false));
            }
            Err(e) => self.message = Some((format!("Not exported: {e}"), true)),
        }
    }

    fn save_project(&mut self) {
        // on a copy: the plan on the screen stays while new settings are planned
        let mut job = self.job.clone();
        job.settings = self.settings.clone();
        match job.save() {
            Ok(saved) => {
                self.job.keep_record_of(&job);
                let file = format!("{}.{EXTENSION}", self.job.part_name());
                self.message = match save_file(&file, &saved.bytes) {
                    Err(e) => Some((format!("Not saved: {e}"), true)),
                    Ok(()) if saved.notes.is_empty() => None,
                    Ok(()) => Some((saved.notes.join("\n"), false)),
                };
            }
            Err(e) => self.message = Some((format!("Not saved: {e}"), true)),
        }
    }

    /// What the window shows before a part is open: how to open one, and the samples (#682).
    fn invitation(&mut self, ui: &mut Ui) {
        let height = ui.available_height();
        ui.vertical_centered(|ui| {
            ui.add_space((0.5 * height - 160.0).max(8.0));
            ui.heading("Drop a part here");
            ui.label("STEP or STL");
            ui.add_space(8.0);
            let choose = egui::Button::new(RichText::new("Choose a file…").strong());
            if ui.add(choose).clicked() {
                self.open_dialog(
                    #[cfg(target_arch = "wasm32")]
                    ui.ctx(),
                );
            }
            ui.add_space(32.0);
            ui.weak("Or try it with a sample");
            ui.add_space(4.0);
            let size = Vec2::new(170.0, 110.0);
            #[allow(clippy::cast_precision_loss)]
            let count = SAMPLES.len() as f32;
            let row = count * size.x + (count - 1.0) * ui.spacing().item_spacing.x;
            ui.allocate_ui(Vec2::new(row, size.y), |ui| {
                ui.horizontal(|ui| {
                    for sample in &SAMPLES {
                        if sample_card(ui, sample, size).clicked() {
                            self.open_sample(ui.ctx(), sample);
                        }
                    }
                });
            });
        });
    }

    fn central(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Part, "Part");
            ui.selectable_value(&mut self.tab, Tab::Plan, "Toolpaths");
            if ui
                .selectable_value(&mut self.tab, Tab::GCode, "G-code")
                .clicked()
            {
                self.gcode_line = None;
            }
            ui.selectable_value(&mut self.tab, Tab::Scan, "Scan")
                .on_hover_text("The measured part beside the planned one");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let part = self.job.part().is_some();
                if (ui.add_enabled(part, egui::Button::new("Save project"))).clicked() {
                    self.save_project();
                }
                let export = egui::Button::new(RichText::new("Export G-code").strong());
                if ui
                    .add_enabled(!self.outdated(), export)
                    .on_disabled_hover_text("The change is still being planned")
                    .clicked()
                {
                    self.request_export();
                }
                self.reading_note(ui);
                self.planning_note(ui);
            });
        });
        ui.separator();
        if self.job.is_pending() {
            if self.job.part().is_none() && self.importing.is_none() {
                self.invitation(ui);
            } else {
                ui.weak("The part shows here as soon as it is planned.");
            }
            return;
        }
        if matches!(self.tab, Tab::Plan | Tab::GCode) {
            self.playback_clock(ui);
        }
        match self.tab {
            Tab::Part => self.part_tab(ui),
            Tab::Plan => self.plan_tab(ui),
            Tab::Scan => self.scan_tab(ui),
            Tab::GCode => {
                ui.label(
                    RichText::new(
                        "Experimental G-code — verify in a simulator and dry-run in single-block \
                         mode before cutting. Operator assumes all risk.",
                    )
                    .strong()
                    .color(th(ui).ui.warning.c()),
                );
                if self.outdated() {
                    ui.colored_label(
                        th(ui).ui.warning.c(),
                        "This is the program from before the last change.",
                    );
                }
                ui.separator();
                let (program, readback) = self.shown_program();
                let text = match program {
                    Ok(p) => p.text,
                    Err(e) => e,
                };
                if let Some(r) = readback {
                    if r.findings.is_empty() {
                        ui.colored_label(
                            th(ui).ui.ok.c(),
                            format!(
                                "Read back and simulated: {} motions, no problems",
                                r.motions
                            ),
                        );
                    }
                    for f in &r.findings {
                        let colour = if f.is_critical() {
                            th(ui).ui.error.c()
                        } else {
                            th(ui).ui.warning.c()
                        };
                        ui.colored_label(colour, format!("{}: {f}", f.severity.label()));
                    }
                    ui.separator();
                }
                // the line playback stands on, highlighted and scrolled to
                let current = self
                    .playback
                    .as_ref()
                    .filter(|pb| pb.key.0 == self.setup2 && pb.key.1 == text)
                    .map(|pb| pb.timeline.pose_at(pb.transport.t).line);
                match current {
                    Some(line) if line > 0 => {
                        ui.label(format!("Playback is at line {line}"));
                        // scroll on the frame the line changes and the next (the
                        // first frame after switching tabs lays out before it scrolls)
                        if self.gcode_line != Some(line) {
                            self.gcode_follow = 2;
                            ui.ctx().request_repaint();
                        }
                        self.gcode_line = Some(line);
                        let changed = self.gcode_follow > 0;
                        self.gcode_follow = self.gcode_follow.saturating_sub(1);
                        let hl = th(ui).view.feed.c().gamma_multiply(0.35);
                        egui::ScrollArea::both().show(ui, |ui| {
                            for (i, l) in text.lines().enumerate() {
                                let mut rt =
                                    RichText::new(format!("{:>4}  {l}", i + 1)).monospace();
                                if i + 1 == line {
                                    rt = rt.background_color(hl).strong();
                                }
                                let r = ui.add(egui::Label::new(rt).selectable(true));
                                if i + 1 == line && changed {
                                    r.scroll_to_me(Some(egui::Align::Center));
                                }
                            }
                        });
                    }
                    _ => {
                        egui::ScrollArea::both().show(ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(text).monospace()).selectable(true),
                            );
                        });
                    }
                }
            }
        }
    }

    /// Whether what is shown is not yet of the settings.
    fn outdated(&self) -> bool {
        planning::outdated(&self.job, &self.settings)
    }

    /// Whether the part will stand differently once the settings are planned: its faces
    /// and edges cannot be picked until then.
    fn part_changes(&self) -> bool {
        let (shown, next) = (&self.job.settings, &self.settings);
        shown.analysis != next.analysis || shown.machine.chuck != next.machine.chuck
    }

    /// Says that the part is being planned, once that takes long enough to notice.
    fn planning_note(&mut self, ui: &mut Ui) {
        if !self.outdated() || self.job.part().is_none() {
            self.outdated_since = None;
            return;
        }
        let now = ui.input(|i| i.time);
        let wait = *self.outdated_since.get_or_insert(now) + NOTE_AFTER_S - now;
        if wait > 0.0 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
        ui.spinner();
        if self.job.is_pending() {
            ui.label("Planning the part…");
        } else {
            ui.label("Planning the change…")
                .on_hover_text("What is shown is from before the change");
        }
    }

    /// Shows the results that arrived since the last frame.
    fn take_results(&mut self) {
        let before = self.job.settings.setup_strategy;
        let flip = self.settings.analysis.flip;
        let taken = self.planning.take(&mut self.job, &mut self.settings);
        if self.settings.analysis.flip != flip {
            let note = "Turned the part end for end: less is left to do this way. \
                        \"Turn the part end for end\" in the settings turns it back.";
            let said = self.message.take().filter(|(_, error)| !error);
            let said = said.map_or(String::new(), |(m, _)| m + "\n");
            self.message = Some((said + note, false));
        }
        if taken && self.job.settings.setup_strategy != before {
            self.selected = None;
            self.view2.fitted = false;
            self.machine3d = None;
        }
    }

    fn part_tab(&mut self, ui: &mut Ui) {
        let analysis = match self.job.analysis() {
            Ok(a) => a.clone(),
            Err(e) => {
                ui.colored_label(th(ui).ui.error.c(), e.to_string());
                return;
            }
        };
        let finished = self.job.finished().ok();
        ui.label(format!(
            "Ø{:.3} × {:.3} mm · bar Ø{:.1} × {:.1} mm · {}",
            2.0 * analysis.profile.max_radius,
            analysis.profile.length,
            analysis.stock.diameter,
            analysis.stock.length,
            analysis.setup.reason
        ));
        self.selection_bar(ui, &analysis);
        ui.separator();
        if self.part_setup.as_ref() != Some(&analysis.setup) {
            self.part_view = None;
        }
        if self.part_view.is_none() {
            if let Some(m) = self.job.part() {
                let local = m.to_local(&analysis.setup.frame);
                self.part_view = Some(MeshView::new(&local, th(ui).view.part.c()));
                self.part_setup = Some(analysis.setup.clone());
            }
        }
        let st = &analysis.stock;
        let front = st.front_allowance;
        let back = st.z_back();
        let r = st.radius();
        let grey = th(ui).view.stock_ring.c();
        let orange = th(ui).view.grip.c();
        let mut overlays = vec![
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
                color: th(ui).view.spindle_axis.c(),
                width: 1.0,
            },
        ];
        // the finished edges: chamfers asked for, and the default breaks
        for c in finished.iter().flat_map(|f| &f.changes) {
            let (color, width) = match c.action {
                EdgeAction::Chamfered => (th(ui).view.chamfered.c(), 2.5),
                EdgeAction::Rounded => (th(ui).view.rounded.c(), 2.5),
                EdgeAction::Broken => (th(ui).view.broken.c(), 1.0),
            };
            overlays.push(Overlay {
                points: view3d::ring(c.corner.z, c.corner.r),
                color,
                width,
            });
        }
        for (pick, color) in [
            (self.hovered, th(ui).view.hovered.c()),
            (self.selection, th(ui).view.picked.c()),
        ] {
            if let Some(Pick::Edge(c)) = pick {
                overlays.push(Overlay {
                    points: view3d::ring(c.at.z, c.at.r),
                    color,
                    width: 3.0,
                });
            }
        }
        // the threaded cylinders, the picked face and the one under the pointer
        let threaded: Vec<Pick> = self
            .settings
            .threads
            .iter()
            .filter_map(|t| {
                let p = intuicam_cam::thread::place(t, &analysis.features).ok()?;
                Some(Pick::Face {
                    side: if t.thread.internal {
                        Side::Inner
                    } else {
                        Side::Outer
                    },
                    a: Zr::new(p.front, p.model_radius),
                    b: Zr::new(p.back, p.model_radius),
                })
            })
            .collect();
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{threaded:?}{:?}{:?}", self.selection, self.hovered).hash(&mut h);
            h.finish()
        };
        let (selection, hovered) = (self.selection, self.hovered);
        let Some(v) = &mut self.part_view else {
            return;
        };
        v.set_tints(key, |c, n| {
            if selection.is_some_and(|p| p.owns(c, n)) {
                Some(th(ui).view.picked.c())
            } else if hovered.is_some_and(|p| p.owns(c, n)) {
                Some(th(ui).view.hovered.c())
            } else if threaded.iter().any(|p| p.owns(c, n)) {
                Some(th(ui).view.threaded.c())
            } else {
                None
            }
        });
        #[cfg(not(target_arch = "wasm32"))]
        self.spacemouse
            .steer(ui.ctx(), &mut self.orbit, Orbit::default());
        let resp = view3d::show(ui, v, &mut self.orbit, &overlays);
        if self.part_changes() {
            return;
        }
        let tol = EDGE_PICK_PX / resp.scale.max(1e-9);
        let hovered = resp
            .hover
            .and_then(|h| select::pick(&analysis.profile, &h, tol));
        if hovered != self.hovered {
            self.hovered = hovered;
            ui.ctx().request_repaint();
        }
        if let Some(h) = resp.clicked {
            self.selection = select::pick(&analysis.profile, &h, tol);
            self.thread_choice = None;
        } else if resp.clicked_empty {
            self.selection = None;
        }
    }

    /// What can be done with the picked face or edge: a thread on a cylinder, a chamfer
    /// or roundover on an edge or in place of a conical face.
    fn selection_bar(&mut self, ui: &mut Ui, analysis: &PartAnalysis) {
        ui.horizontal_wrapped(|ui| {
            let Some(pick) = self.selection else {
                ui.label(
                    RichText::new(
                        "Click a cylinder to thread it, an edge or a conical face to chamfer \
                         or round it over. Drag to turn the view, scroll to zoom.",
                    )
                    .weak(),
                );
                return;
            };
            ui.label(RichText::new(pick.describe()).strong());
            match pick {
                Pick::Face { side, a, b } => match pick.face_kind() {
                    Some(FaceKind::Cylinder) => self.thread_tools(ui, analysis, side, a, b),
                    Some(FaceKind::Cone) => match cone_corner(&analysis.profile, a, b) {
                        Some(corner) => self.edge_tools(ui, corner, " instead"),
                        None => {
                            ui.label(RichText::new("not between two faces").weak());
                        }
                    },
                    _ => {
                        ui.label(
                            RichText::new("click one of its edges to chamfer or round it over")
                                .weak(),
                        );
                    }
                },
                Pick::Edge(c) if !c.is_convex() => {
                    ui.label(
                        RichText::new(
                            "an inside corner: a chamfer or roundover would add material",
                        )
                        .weak(),
                    );
                }
                Pick::Edge(c) if c.parted && !self.job.has_second_setup() => {
                    ui.label(RichText::new("faces the chuck: finish it in a second setup").weak());
                }
                Pick::Edge(c) => {
                    let broken = self.job.finished().ok().and_then(|f| {
                        f.changes
                            .iter()
                            .find(|x| {
                                x.action == EdgeAction::Broken
                                    && x.corner.distance(c.at)
                                        <= intuicam_analysis::edges::MATCH_TOL
                            })
                            .map(|x| x.size)
                    });
                    if let Some(b) = broken {
                        ui.label(RichText::new(format!("broken {b} mm by default")).weak());
                    }
                    self.edge_tools(ui, c.at, "");
                }
            }
            if ui
                .small_button("clear")
                .on_hover_text("clear the selection")
                .clicked()
            {
                self.selection = None;
            }
        });
    }

    /// The ISO 261 threads that go on the picked cylinder, coarse pitch first: pick one
    /// and add it, or remove the one it carries.
    fn thread_tools(&mut self, ui: &mut Ui, analysis: &PartAnalysis, side: Side, a: Zr, b: Zr) {
        let mid = (a.z + b.z) / 2.0;
        let on_this = |p: &intuicam_cam::thread::Placement| {
            (p.model_radius - a.r).abs() < 1e-3 && p.back <= mid && p.front >= mid
        };
        let internal = side == Side::Inner;
        let threads = &mut self.settings.threads;
        let carried = threads.iter().position(|t| {
            t.thread.internal == internal
                && intuicam_cam::thread::place(t, &analysis.features).is_ok_and(|p| on_this(&p))
        });
        if let Some(i) = carried {
            ui.label(
                RichText::new(threads[i].thread.designation())
                    .monospace()
                    .color(th(ui).view.threaded.c()),
            );
            if ui.button("Remove thread").clicked() {
                threads.remove(i);
            }
            return;
        }
        let offers: Vec<intuicam_tooling::MetricThread> =
            intuicam_cam::thread::suggest(&analysis.features)
                .into_iter()
                .filter(|(t, p)| t.internal == internal && on_this(p))
                .map(|(t, _)| t)
                .collect();
        let Some(&first) = offers.first() else {
            ui.label(
                RichText::new(format!(
                    "no ISO 261 thread has this {}diameter",
                    if internal { "minor " } else { "" }
                ))
                .weak(),
            );
            return;
        };
        let mut choice = self
            .thread_choice
            .filter(|t| offers.contains(t))
            .unwrap_or(first);
        egui::ComboBox::from_id_salt("picked_thread")
            .selected_text(RichText::new(choice.designation()).monospace())
            .show_ui(ui, |ui| {
                for t in &offers {
                    let pitch = if intuicam_tooling::thread::coarse_pitch(t.diameter)
                        .is_some_and(|p| (p - t.pitch).abs() < 1e-9)
                    {
                        "coarse"
                    } else {
                        "fine"
                    };
                    let label = format!("{}  {pitch}{}", t.designation(), thread_remark(t));
                    ui.selectable_value(&mut choice, *t, RichText::new(label).monospace());
                }
            })
            .response
            .accessible_name("Thread");
        self.thread_choice = Some(choice);
        if ui.button(RichText::new("Add thread").strong()).clicked() {
            threads.push(ThreadRequest {
                thread: choice,
                length: None,
            });
        }
    }

    /// A chamfer or a roundover on the edge at `corner`: the one it carries, to change
    /// or remove, or both offered side by side. `suffix` follows the buttons' verbs
    /// (`" instead"` on a conical face).
    fn edge_tools(&mut self, ui: &mut Ui, corner: Zr, suffix: &str) {
        let tol = intuicam_analysis::edges::MATCH_TOL;
        let e = &self.settings.edges;
        let chamfered = e.chamfers.iter().any(|c| c.corner.distance(corner) <= tol);
        let rounded = e.rounds.iter().any(|c| c.corner.distance(corner) <= tol);
        if chamfered || !rounded {
            self.chamfer_tools(ui, corner, &format!("Chamfer{suffix}"));
        }
        if rounded || !chamfered {
            if !rounded {
                ui.separator();
            }
            self.round_tools(ui, corner, &format!("Round over{suffix}"));
        }
    }

    /// A roundover on the edge at `corner`: its radius, and add, change or remove it.
    fn round_tools(&mut self, ui: &mut Ui, corner: Zr, verb: &str) {
        let rounds = &mut self.settings.edges.rounds;
        let at = rounds
            .iter()
            .position(|c| c.corner.distance(corner) <= intuicam_analysis::edges::MATCH_TOL);
        if let Some(i) = at {
            ui.label(
                RichText::new(rounds[i].designation())
                    .monospace()
                    .color(th(ui).view.rounded.c()),
            );
            let mut radius = rounds[i].radius;
            if ui
                .add(
                    egui::DragValue::new(&mut radius)
                        .range(0.05..=10.0)
                        .speed(0.05)
                        .prefix("R"),
                )
                .accessible_name("Roundover radius (mm)")
                .changed()
            {
                rounds[i].radius = radius;
                self.round_radius = radius;
            }
            if ui.button("Remove roundover").clicked() {
                rounds.remove(i);
            }
            return;
        }
        ui.add(
            egui::DragValue::new(&mut self.round_radius)
                .range(0.05..=10.0)
                .speed(0.05)
                .prefix("R"),
        )
        .accessible_name("Roundover radius (mm)")
        .on_hover_text("radius (mm) of an arc tangent to both faces (ISO 129-1 R0.5)");
        if ui.button(RichText::new(verb).strong()).clicked() {
            rounds.push(RoundRequest {
                corner,
                radius: self.round_radius,
            });
        }
    }

    /// A chamfer on the edge at `corner`: its size, and add, change or remove it.
    fn chamfer_tools(&mut self, ui: &mut Ui, corner: Zr, verb: &str) {
        let chamfers = &mut self.settings.edges.chamfers;
        let at = chamfers
            .iter()
            .position(|c| c.corner.distance(corner) <= intuicam_analysis::edges::MATCH_TOL);
        if let Some(i) = at {
            ui.label(
                RichText::new(chamfers[i].designation())
                    .monospace()
                    .color(th(ui).view.chamfered.c()),
            );
            let mut size = chamfers[i].size;
            if ui
                .add(
                    egui::DragValue::new(&mut size)
                        .range(0.05..=10.0)
                        .speed(0.05)
                        .prefix("C"),
                )
                .accessible_name("Chamfer size (mm)")
                .changed()
            {
                chamfers[i].size = size;
                self.chamfer_size = size;
            }
            if ui.button("Remove chamfer").clicked() {
                chamfers.remove(i);
            }
            return;
        }
        ui.add(
            egui::DragValue::new(&mut self.chamfer_size)
                .range(0.05..=10.0)
                .speed(0.05)
                .prefix("C"),
        )
        .accessible_name("Chamfer size (mm)")
        .on_hover_text("legs along both faces (mm): C0.5 is 0.5 × 45° on a square edge");
        if ui.button(RichText::new(verb).strong()).clicked() {
            chamfers.push(ChamferRequest {
                corner,
                size: self.chamfer_size,
            });
        }
    }

    fn plan_tab(&mut self, ui: &mut Ui) {
        let plan = match self.shown_plan() {
            Ok(p) => p,
            Err(e) => {
                ui.colored_label(th(ui).ui.error.c(), e);
                return;
            }
        };
        let key = (
            self.setup2,
            plan.operations.len(),
            plan.cycle_time_s.to_bits(),
        );
        if self.plan_key != Some(key) {
            self.material.clear();
            self.plan_key = Some(key);
            if self.selected.is_some_and(|k| k >= plan.operations.len()) {
                self.selected = None;
            }
        }
        self.take_picked_run(&plan);
        self.refresh_playback(&plan, &th(ui));
        ui.horizontal(|ui| match &self.recorded {
            Some(r) => {
                ui.label(format!("Playing the LinuxCNC run {}", r.name))
                    .on_hover_text(format!(
                        "Recorded servo samples, work offset G54 Z{:.3} X{:.3} (radius)",
                        r.g54.z, r.g54.r
                    ));
                if ui.button("Back to plan").clicked() {
                    self.recorded = None;
                }
            }
            None => {
                if ui
                    .button("Play a LinuxCNC run…")
                    .on_hover_text(
                        "Play a trace recorded by run_sim.py --trace (.csv or .csv.gz) \
                             instead of the planned run",
                    )
                    .clicked()
                {
                    self.open_run_dialog(
                        #[cfg(target_arch = "wasm32")]
                        ui.ctx(),
                    );
                }
            }
        });
        let frame = match &mut self.playback {
            Some(pb) => {
                ui.horizontal(|ui| {
                    let problems = pb.problem.iter().filter(|p| **p).count();
                    ui.checkbox(&mut self.stop_at_problems, "Stop at problems")
                        .on_hover_text(
                            "Pause where the checks found a problem (red marks on the time bar)",
                        );
                    let marked = pb.markers.iter().zip(&pb.problem);
                    let first = marked.filter(|(_, p)| **p).map(|(m, _)| m);
                    if let Some(m) = first.min_by(|a, b| a.t_s.total_cmp(&b.t_s)) {
                        // in the colour of the first; its words, and the others' number
                        let more = match problems {
                            1 => String::new(),
                            n => format!(" (+{} on the time bar)", n - 1),
                        };
                        let words = egui::RichText::new(format!("{}{more}", m.label));
                        ui.add(egui::Label::new(words.color(m.color)).truncate());
                    }
                    if pb.timeline.operator_s > 0.0 {
                        ui.label(format!(
                            "+ {} hand tool changes",
                            playback_view::clock(pb.timeline.operator_s)
                        ))
                        .on_hover_text(
                            "The operator changes the tool by hand while the program stands at \
                             its M0 (blue marks). That time is in the cycle time, not on the \
                             playback clock.",
                        );
                    }
                });
                if let Some(Action::ToggleView) = playback_view::transport_bar(
                    ui,
                    &mut pb.transport,
                    &pb.timeline,
                    &pb.op_starts,
                    &pb.markers,
                    self.view_3d,
                )
                .inspect(|&a| {
                    if a != Action::ToggleView {
                        pb.transport.apply(a, &pb.timeline, &pb.op_starts);
                    }
                }) {
                    self.view_3d = !self.view_3d;
                }
                let frame = pb.frame(ui.ctx(), self.view_3d.then(|| th(ui).view.stock.c()));
                self.selected = frame.operation;
                Some(frame)
            }
            None => {
                if let Some(e) = &self.playback_error {
                    ui.colored_label(th(ui).ui.warning.c(), format!("No playback: {e}"));
                }
                if self.selected.is_some() {
                    ui.add(
                        egui::Slider::new(&mut self.scrub, 0.0..=1.0)
                            .text("tool position")
                            .show_value(false),
                    );
                }
                None
            }
        };
        if let (true, Some(f)) = (self.view_3d, &frame) {
            self.machine_view(ui, &plan, f);
            return;
        }
        lathe_view::show(
            ui,
            &mut self.view2,
            &mut self.material,
            &Scene {
                language: intuicam_words::Language::English,
                plan: &plan,
                selected: self.selected,
                scrub: self.scrub,
                playback: frame,
            },
        );
    }

    /// The measured profile beside the planned part.
    fn scan_tab(&mut self, ui: &mut Ui) {
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            let open = if let Some(s) = &self.scan {
                ui.label(format!("Measured profile {}", s.name));
                close = ui.button("Close").clicked();
                "Open another…"
            } else {
                "Open a measured profile…"
            };
            if ui.button(open).clicked() {
                self.open_scan_dialog(
                    #[cfg(target_arch = "wasm32")]
                    ui.ctx(),
                );
            }
        });
        if close {
            self.scan = None;
        }
        let Some(scan) = &mut self.scan else {
            ui.label(
                "Open the profile-v1.json that IntuiSCAN measured on this part, or drop it on \
                 the window. The samples are shown on the planned contour, and each outside \
                 diameter is compared with its tolerance.",
            );
            return;
        };
        match scan.compared(&mut self.job) {
            Ok(c) => crate::scan::show(ui, c),
            Err(e) => {
                ui.colored_label(
                    th(ui).ui.error.c(),
                    format!("No planned part to compare with: {e}"),
                );
            }
        }
    }

    /// The machine in 3D at the playback's time.
    fn machine_view(
        &mut self,
        ui: &mut Ui,
        plan: &intuicam_cam::Plan,
        frame: &intuicam_view::lathe::PlaybackFrame,
    ) {
        let machine = self.job.settings.machine.clone();
        let key = (machine.id.clone(), plan.workpiece.stock_radius.to_bits());
        if self.machine3d.as_ref().is_none_or(|m| m.key != key) {
            let (program, _) = self.shown_program();
            let made = program.and_then(|p| {
                crate::playback::Machine3d::new(
                    &machine,
                    plan,
                    &p,
                    &self.job.settings.tools,
                    &th(ui),
                    #[cfg(target_arch = "wasm32")]
                    ui.ctx(),
                )
            });
            match made {
                Ok(m) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    let mut m = m;
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(sim) = &self.sim_dir {
                        m.load_real(sim, plan.workpiece.stock_radius);
                    }
                    self.machine3d = Some(m);
                }
                Err(e) => {
                    ui.colored_label(th(ui).ui.error.c(), format!("No machine model: {e}"));
                    return;
                }
            }
        }
        let (Some(pb), Some(m)) = (&self.playback, &mut self.machine3d) else {
            return;
        };
        m.set_tailstock(&machine, plan);
        if m.poll(&th(ui)) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        }
        #[cfg(target_arch = "wasm32")]
        if m.preparing() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Preparing the machine…");
            });
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let mut pick = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(&m.source).small());
            #[cfg(not(target_arch = "wasm32"))]
            if m.simplified {
                pick = ui
                    .small_button("Real machine from a sim checkout…")
                    .on_hover_text(
                        "Pick a linuxcnc-lathe-sim checkout: the machine and its chuck are \
                         read from its models",
                    )
                    .clicked();
            }
        });
        #[cfg(not(target_arch = "wasm32"))]
        if pick {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                m.load_real(&dir, plan.workpiece.stock_radius);
                self.sim_dir = Some(dir);
            }
        }
        let op = plan.operations.get(frame.operation.unwrap_or(usize::MAX));
        let caption = op
            .map(|op| format!("{}: {}", op.kind.label(), op.tool_name))
            .unwrap_or_default();
        ui.label(RichText::new(caption).strong());
        ui.label(RichText::new(frame.readout.join("   ")).monospace());
        let (tool, revs) = pb.tool_and_revs();
        let (centre, radius, upright) = (m.centre, m.radius, m.upright);
        let parts = m.placed(
            tool,
            frame.tool_at,
            revs,
            op.is_some_and(|o| !o.centre.is_empty()),
            pb.solid(),
        );
        #[cfg(not(target_arch = "wasm32"))]
        self.spacemouse
            .steer(ui.ctx(), &mut self.machine_orbit, Orbit::MACHINE);
        view3d::show_scene(
            ui,
            &mut self.machine_orbit,
            upright,
            centre,
            radius,
            &parts,
            &[],
        );
    }

    /// Runs the playback clock and its keyboard shortcuts (Toolpaths and G-code tabs).
    fn playback_clock(&mut self, ui: &Ui) {
        let Some(pb) = &mut self.playback else {
            return;
        };
        for action in playback_view::keyboard(ui.ctx()) {
            if action == Action::ToggleView {
                self.view_3d = !self.view_3d;
            } else {
                pb.transport.apply(action, &pb.timeline, &pb.op_starts);
            }
        }
        pb.tick(ui.input(|i| i.time), self.stop_at_problems);
        if pb.transport.playing {
            ui.ctx().request_repaint();
        }
    }

    /// Asks for a recorded LinuxCNC run (`run_sim.py --trace`).
    fn open_run_dialog(&self, #[cfg(target_arch = "wasm32")] ctx: &egui::Context) {
        let picked = self.picked_run.clone();
        #[cfg(target_arch = "wasm32")]
        let ctx = ctx.clone();
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("LinuxCNC runs", &["csv", "gz"])
                .pick_file()
            {
                match std::fs::read(&path) {
                    Ok(b) => picked
                        .lock()
                        .unwrap()
                        .push((path.to_string_lossy().to_string(), b)),
                    Err(e) => log::error!("{}: {e}", path.display()),
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            if let Some(f) = rfd::AsyncFileDialog::new()
                .add_filter("LinuxCNC runs", &["csv", "gz"])
                .pick_file()
                .await
            {
                let bytes = f.read().await;
                picked.lock().unwrap().push((f.file_name(), bytes));
                // the page sleeps until something happens on it
                ctx.request_repaint();
            }
        });
    }

    /// Takes a picked run file over: its work offset comes from a `<run>.g54` file next to
    /// it (`Z X`, X as a radius) where there is one, else the twin's work zero (the chuck
    /// face on the jaw face, as `intuicam verify` uses).
    fn take_picked_run(&mut self, plan: &intuicam_cam::Plan) {
        let Some((name, bytes)) = self.picked_run.lock().unwrap().pop() else {
            return;
        };
        let g54 = run_offset(&name).unwrap_or_else(|| {
            intuicam_project::verify::twin_work_zero(
                &intuicam_nc::MachineKinematics::for_machine(&self.settings.machine.id),
                plan.workpiece.chuck_face,
            )
        });
        match crate::playback::Recorded::parse(&name, &bytes, g54) {
            Ok(r) => {
                self.recorded = Some(r);
                if let Some(pb) = &mut self.playback {
                    pb.key.2 = None;
                }
            }
            Err(e) => self.message = Some((format!("Could not read the run: {e}"), true)),
        }
    }

    /// Whether the playback is that of the program shown now, planned or recorded.
    fn playback_is_current(&mut self) -> bool {
        let Some(pb) = &self.playback else {
            return false;
        };
        let current = if self.job.has_second_setup() {
            self.job.setup_program(if self.setup2 { 2 } else { 1 })
        } else {
            self.job.program()
        };
        pb.key.0 == self.setup2
            && pb.key.2.as_deref() == self.recorded.as_ref().map(|r| r.name.as_str())
            && current.is_ok_and(|p| p.text == pb.key.1)
    }

    /// The running time (s) of the shown program, once its playback is made.
    fn program_time(&mut self) -> Option<f64> {
        let planned = self.recorded.is_none() && self.playback_is_current();
        let pb = self.playback.as_ref().filter(|_| planned)?;
        Some(pb.timeline.total_s())
    }

    /// Makes the playback of the shown program anew when the program changed.
    fn refresh_playback(&mut self, plan: &intuicam_cam::Plan, theme: &intuicam_theme::Theme) {
        // A running frame needs neither an owned program nor a copy of every finding.
        if self.playback_is_current() {
            return;
        }
        let (program, readback) = self.shown_program();
        match program {
            Ok(p) => {
                let machine = self.job.settings.machine.clone();
                match crate::playback::Playback::new(
                    &p,
                    plan,
                    &machine,
                    &self.job.settings.tools,
                    self.setup2,
                    readback.as_ref(),
                    self.job.settings.post.deviation(),
                    theme,
                    self.recorded.as_ref(),
                ) {
                    Ok(pb) => {
                        self.machine3d = None;
                        self.playback = Some(pb);
                        self.playback_error = None;
                    }
                    Err(e) => {
                        self.playback = None;
                        self.playback_error = Some(e);
                    }
                }
            }
            Err(e) => {
                self.playback = None;
                self.playback_error = Some(e);
            }
        }
    }

    fn show_safety_modals(&mut self, ui: &Ui) {
        // the web page asks before the app is there (index.html)
        if cfg!(target_arch = "wasm32") && !self.safety_acknowledged {
            return;
        }
        if !self.safety_acknowledged {
            egui::Modal::new(egui::Id::unique("safety_gate"))
                .backdrop_color(Color32::from_black_alpha(160))
                .show(ui.ctx(), |ui| {
                    ui.set_max_width(540.0);
                    ui.heading("Experimental Software — Safety & Liability Notice");
                    ui.separator();
                    let max_h = (ui.ctx().content_rect().height() * 0.5).max(180.0);
                    egui::ScrollArea::vertical()
                        .max_height(max_h)
                        .show(ui, safety_notice_body);
                    ui.separator();
                    ui.checkbox(
                        &mut self.safety_checkbox,
                        SAFETY_NOTICE
                            .lines()
                            .find_map(|l| l.strip_prefix("? "))
                            .unwrap_or_default(),
                    );
                    ui.add_space(6.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                self.safety_checkbox,
                                egui::Button::new(RichText::new("Continue to IntuiCAM").strong()),
                            )
                            .clicked()
                        {
                            self.safety_acknowledged = true;
                        }
                    });
                });
        } else if self.show_safety_dialog {
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::unique("safety_info"))
                .backdrop_color(Color32::from_black_alpha(140))
                .show(ui.ctx(), |ui| {
                    ui.set_max_width(540.0);
                    ui.heading("Safety & Liability Notice");
                    ui.separator();
                    let max_h = (ui.ctx().content_rect().height() * 0.5).max(180.0);
                    egui::ScrollArea::vertical()
                        .max_height(max_h)
                        .show(ui, safety_notice_body);
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Source (proprietary licence, all rights reserved):");
                        ui.hyperlink_to(
                            "github.com/niklasdathe/IntuiCAM",
                            "https://github.com/niklasdathe/IntuiCAM",
                        );
                    });
                    ui.separator();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                });
            if close || modal.should_close() {
                self.show_safety_dialog = false;
            }
        } else if self.pending_export {
            let machine = self.job.settings.machine.name.clone();
            let dialect = self.job.settings.dialect();
            let mut do_export = false;
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::unique("export_confirm"))
                .backdrop_color(Color32::from_black_alpha(140))
                .show(ui.ctx(), |ui| {
                    ui.set_max_width(480.0);
                    ui.heading("Confirm G-code Export");
                    ui.separator();
                    ui.label(format!(
                        "Machine: {machine}  ·  Dialect: {dialect:?}  ·  Work zero: Z0 finished front face, X diameter"
                    ));
                    if dialect == Dialect::Fanuc {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Fanuc output has not yet been verified against a real Fanuc control.",
                            )
                            .strong()
                            .color(th(ui).ui.warning.c()),
                        );
                    }
                    ui.add_space(6.0);
                    ui.label(
                        "Writes the program of each setup and a job file (.intuijob) beside \
                         them. The machine screen checks the programs against it before a start.",
                    );
                    ui.add_space(6.0);
                    ui.label("Before running this program on a physical machine:");
                    ui.label("• Verify tool geometry, nose radii, orientations, and tool offsets.");
                    ui.label("• Verify chuck, jaw, tailstock, turret-index clearances, and spindle speed limits.");
                    ui.label("• Simulate externally and dry-run / air-cut in single-block mode with E-stop ready.");
                    ui.label("• Provided AS IS with no warranty; operator assumes all risk.");
                    ui.separator();
                    ui.checkbox(
                        &mut self.export_checkbox,
                        "I understand this is experimental software provided AS IS and I will \
                         independently verify the G-code before machining.",
                    );
                    ui.add_space(6.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                self.export_checkbox,
                                egui::Button::new(RichText::new("Export G-code").strong()),
                            )
                            .clicked()
                        {
                            do_export = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                });
            if do_export {
                self.pending_export = false;
                self.perform_export();
            } else if close || modal.should_close() {
                self.pending_export = false;
            }
        }
    }
}

/// The safety notice, also in the web page (`intuicam-web-build`): `!` marks the warning,
/// `#` a heading, `?` what the user confirms.
const SAFETY_NOTICE: &str = include_str!("../../../assets/safety_notice.txt");

fn safety_notice_body(ui: &mut Ui) {
    for line in SAFETY_NOTICE.lines() {
        match line.split_once(' ') {
            Some(("!", text)) => {
                ui.label(RichText::new(text).strong().color(th(ui).ui.warning.c()));
            }
            Some(("#", text)) => {
                ui.add_space(6.0);
                ui.label(RichText::new(text).strong());
            }
            Some(("?", _)) => {}
            _ => {
                ui.label(line);
            }
        }
    }
}

impl IntuiCamApp {
    /// Light, dark or like the system; saved to the theme file IntuiGUI reads too.
    fn theme_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("Theme", |ui| {
            ui.vertical(|ui| {
                let _changed = intuicam_theme::preference_selector(ui);
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if let Some(p) = _changed {
                        self.theme.save_preference(p);
                    }
                    if let Some(path) = intuicam_theme::file::path() {
                        ui.separator();
                        ui.label(RichText::new("Colours and font: edit").small());
                        ui.label(
                            RichText::new(path.display().to_string())
                                .small()
                                .monospace(),
                        );
                    }
                    if let Some(e) = &self.theme.error {
                        ui.colored_label(th(ui).ui.error.c(), e.to_string());
                    }
                }
            });
        });
    }
}

/// What ISO 261 says of a thread size it restricts, to follow its name in a list.
fn thread_remark(t: &intuicam_tooling::MetricThread) -> String {
    t.restriction().map_or(String::new(), |r| format!(", {r}"))
}

impl eframe::App for IntuiCamApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.take_arrived();
        while let Some(file) = self.next_picked() {
            self.open(ui.ctx(), file);
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.safety_acknowledged = crate::web::notice_accepted();
            // the first frame only measures some of the widgets: the second is shown
            if self.frames < 2 {
                self.frames += 1;
                if self.frames == 2 {
                    crate::web::started();
                }
                ui.ctx().request_repaint();
            }
        }
        self.take_dropped(ui.ctx());
        self.take_results();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.theme.poll(ui.ctx());
            self.spacemouse.poll(ui.ctx());
        }
        egui::Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(RichText::new("IntuiCAM").strong());
                ui.label("CNC turning, as simple as slicing");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Safety & Legal").clicked() {
                        self.show_safety_dialog = true;
                    }
                    self.theme_menu(ui);
                    #[cfg(not(target_arch = "wasm32"))]
                    self.spacemouse.note(ui);
                    ui.label(
                        RichText::new("EXPERIMENTAL — VERIFY BEFORE MACHINING")
                            .strong()
                            .color(th(ui).ui.warning.c()),
                    );
                });
            });
        });
        if let Some((text, error)) = self.message.clone() {
            egui::Panel::bottom("message").show(ui, |ui| {
                ui.horizontal(|ui| {
                    let col = if error {
                        th(ui).ui.error.c()
                    } else {
                        th(ui).ui.warning.c()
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
        self.tips.frame(ui.ctx(), &self.settings);
        self.show_safety_modals(ui);
        let dragging = ui.input(|i| i.pointer.any_down());
        if self.job.part().is_some() {
            self.planning
                .ask(ui.ctx(), &self.job, &self.settings, dragging);
        }
    }
}

/// Where an export goes: the folder and the file stem the user picked (desktop), or
/// downloads named after the part (web).
struct ExportTarget {
    #[cfg(not(target_arch = "wasm32"))]
    dir: std::path::PathBuf,
    stem: String,
}

/// Asks where the first program goes; `None` when the user cancels.
fn pick_export_target(first: &str) -> Option<ExportTarget> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = rfd::FileDialog::new().set_file_name(first).save_file()?;
        let stem = path.file_stem()?.to_str()?.to_string();
        let dir = path.parent()?.to_path_buf();
        Some(ExportTarget { dir, stem })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let stem = first.rsplit_once('.').map_or(first, |(s, _)| s).to_string();
        Some(ExportTarget { stem })
    }
}

impl ExportTarget {
    /// Writes each file into the folder (desktop) or downloads it (web).
    fn write(&self, files: &[(String, String)]) -> Result<(), String> {
        for (file, text) in files {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let path = self.dir.join(file);
                std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
            }
            #[cfg(target_arch = "wasm32")]
            crate::web::download(file, text.as_bytes());
        }
        Ok(())
    }
}

/// Saves a file where the user says, in the browser as a download.
fn save_file(file: &str, bytes: &[u8]) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = rfd::FileDialog::new().set_file_name(file).save_file() {
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    #[cfg(target_arch = "wasm32")]
    crate::web::download(file, bytes);
    Ok(())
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
    let name = ui.label("Tool changer").id;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("tool_changer")
            .selected_text(KINDS[kind])
            .show_ui(ui, |ui| {
                for (i, k) in KINDS.iter().enumerate() {
                    ui.selectable_value(&mut kind, i, *k);
                }
            })
            .response
            .labelled_by(name);
        ui.add(egui::DragValue::new(&mut n).range(1..=24).suffix(" tools"))
            .accessible_name("Number of tools");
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

/// The turret of a set made for one: each station with its tool and, below it, the parts
/// that swap into its place by hand.
fn turret_ui(ui: &mut Ui, tools: &ToolLibrary) {
    let Some(last) = tools.stations.iter().map(|a| a.pocket).max() else {
        return;
    };
    egui::CollapsingHeader::new("Turret stations")
        .id_salt("turret_stations")
        .show(ui, |ui| {
            for p in 1..=last {
                let mut at = tools.at_station(p);
                let Some(usual) = at.next() else {
                    ui.weak(format!("{p}  free"));
                    continue;
                };
                ui.label(format!("{p}  T{} {}", usual.number, usual.name));
                let swaps: Vec<&intuicam_tooling::Tool> = at.collect();
                if !swaps.is_empty() {
                    ui.indent(("swap", p), |ui| {
                        ui.weak("swapped in by hand:");
                        for t in swaps {
                            ui.weak(format!("T{} {}", t.number, t.name));
                        }
                    });
                }
            }
        });
}

/// What a file is, by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    /// A part or a project.
    Part,
    /// A recorded LinuxCNC run.
    Run,
    /// A measured profile.
    Scan,
}

impl FileKind {
    fn of(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        if name.ends_with(".csv") || name.ends_with(".csv.gz") {
            Self::Run
        } else if name.ends_with(".json") {
            Self::Scan
        } else {
            Self::Part
        }
    }
}

/// A part opened from a file, and what to tell the user about it.
pub(crate) struct Loaded {
    pub(crate) job: Job,
    warnings: Vec<String>,
    /// As [`IntuiCamApp::material_note`].
    material_note: Option<(String, bool)>,
    /// A new part: the planner chooses which end is turned first.
    choose_end: bool,
}

/// What a part file holds.
#[cfg(not(target_arch = "wasm32"))]
enum Read {
    /// With the file it is from.
    Model(Box<intuicam_io::Model>, Vec<u8>),
    Intui(Box<Loaded>),
}

/// Reads a STEP/STL model or a saved `.intui` file.
#[cfg(not(target_arch = "wasm32"))]
fn read_part(name: &str, bytes: Vec<u8>) -> Result<Read, String> {
    let read =
        |name: &str, bytes: &[u8]| intuicam_io::read_model(name, bytes).map_err(|e| e.to_string());
    if is_intui(name) {
        let opened = Opened::read(&bytes).map_err(|e| e.to_string())?;
        let (drawing, bytes) = opened.drawing();
        let model = read(drawing, bytes)?;
        return load_opened(opened, model).map(|l| Read::Intui(Box::new(l)));
    }
    Ok(Read::Model(Box::new(read(name, &bytes)?), bytes))
}

/// The job of a file that was read, to be planned with `settings`.
///
/// A new CAD part clears what was chosen for the part before (chamfers, threads, how it
/// stands, its bar, edits of its operations) and adopts any
/// semantic PMI fits from the file; an `.intui` file restores everything it saved.
#[cfg(not(target_arch = "wasm32"))]
fn load_read(settings: &Settings, name: &str, read: Read) -> Loaded {
    match read {
        Read::Model(m, bytes) => load_model(settings, name, *m, bytes),
        Read::Intui(loaded) => *loaded,
    }
}

/// [`read_part`] and [`load_read`] in one.
#[cfg(test)]
pub(crate) fn load_bytes(settings: &Settings, name: &str, bytes: &[u8]) -> Result<Loaded, String> {
    read_part(name, bytes.to_vec()).map(|r| load_read(settings, name, r))
}

fn is_intui(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    ending.eq_ignore_ascii_case(EXTENSION)
}

/// The last part of a path, of whichever system it is.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The job of an `.intui` file whose drawing was read.
fn load_opened(opened: Opened, m: intuicam_io::Model) -> Result<Loaded, String> {
    let mut warnings = m.warnings.clone();
    let model = Model {
        mesh: m.merged(),
        faces: m.faces,
        labels: m.labels,
        callouts: m.callouts,
        gdt: m.gdt,
    };
    let Reopened { mut job, notes } = opened.into_job(model).map_err(|e| e.to_string())?;
    job.set_pending();
    warnings.extend(notes);
    Ok(Loaded {
        job,
        warnings,
        material_note: None,
        choose_end: false,
    })
}

/// A job of the model read from the file `name`, with `settings`.
fn load_model(settings: &Settings, name: &str, m: intuicam_io::Model, bytes: Vec<u8>) -> Loaded {
    let file = file_name(name);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s).to_string();
    let mut job = Job::new(settings.clone());
    let model = Model {
        mesh: m.merged(),
        faces: m.faces.clone(),
        labels: m.labels,
        callouts: m.callouts.clone(),
        gdt: m.gdt,
    };
    job.set_model(stem, model);
    job.set_drawing(file, bytes);
    // chamfers and threads are picked on one part's edges/cylinders: a new part has none
    job.settings.edges.chamfers.clear();
    job.settings.edges.rounds.clear();
    job.settings.threads.clear();
    // nor does it stand, or is cut, as the other was told to (issue #434)
    job.settings.analysis.axis_direction = None;
    job.settings.analysis.flip = false;
    job.settings.analysis.stock.diameter = None;
    job.settings.analysis.stock.length = None;
    job.settings.overrides = Default::default();
    job.settings.op2_overrides = Default::default();
    // the part's own ISO 286 classes (STEP semantic PMI)
    let (fits, left_out, notes) = FitRequest::from_linked_callouts(&m.callouts, &m.faces);
    job.settings.fits = fits;
    // and its material, where the file names one of ours
    let stated = intuicam_tooling::material_from_file(&m.materials, &job.settings.material);
    let material_note = stated.map(|found| {
        if let Some(material) = found.material {
            job.settings.material = material;
        }
        (found.note, found.check)
    });
    job.set_pending();
    let mut warnings = m.warnings;
    warnings.extend(notes);
    warnings.extend(
        left_out
            .into_iter()
            .map(|w| format!("tolerance class in the file not used: {w}")),
    );
    Loaded {
        job,
        warnings,
        material_note,
        choose_end: true,
    }
}

/// A button with a sample's silhouette and name.
fn sample_card(ui: &mut Ui, sample: &Sample, size: Vec2) -> egui::Response {
    let card = ui
        .add_sized(size, egui::Button::new(""))
        .on_hover_text(sample.about);
    card.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), sample.label)
    });
    let painter = ui.painter();
    painter.text(
        card.rect.center_bottom() - Vec2::new(0.0, 8.0),
        egui::Align2::CENTER_BOTTOM,
        sample.label,
        egui::TextStyle::Button.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    // each step as a block on the spindle axis
    let length = sample.outline.last().map_or(1.0, |p| -p.0);
    let scale = (size.x - 36.0) / length.max(74.0);
    let middle = card.rect.center_top() + Vec2::new(0.0, 0.5 * (size.y - 26.0));
    let at = |z: f32, r: f32| middle + scale * Vec2::new(z + 0.5 * length, r);
    let fill = th(ui).view.part.c();
    for w in sample.outline.windows(2) {
        let ((z0, r0), (z1, r1)) = (w[0], w[1]);
        let block = vec![at(z1, -r1), at(z0, -r0), at(z0, r0), at(z1, r1)];
        painter.add(egui::Shape::convex_polygon(block, fill, Stroke::NONE));
    }
    card
}

/// The part of a sample's STEP file with the sample's setup: everything but the ISO 286
/// classes, which the file's PMI gave.
#[cfg(not(target_arch = "wasm32"))]
fn apply_sample(mut loaded: Loaded, sample: &Sample) -> Loaded {
    let job = &mut loaded.job;
    let fits = std::mem::take(&mut job.settings.fits);
    job.settings = Settings {
        fits,
        ..(sample.settings)()
    };
    loaded.material_note = None;
    loaded.choose_end = false;
    job.set_pending();
    loaded
}

/// A drag value for an optional override: shows `default` (the planner's value) while
/// unset, sets `Some` when changed, and "reset" clears it back to `None`.
/// `name` is the text beside it that names it.
fn opt_drag(
    ui: &mut Ui,
    name: egui::Id,
    value: &mut Option<f64>,
    default: f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
    suffix: &str,
) {
    let mut v = value.unwrap_or(default);
    let decimals = if speed < 0.1 { 3 } else { 1 };
    if ui
        .add(
            egui::DragValue::new(&mut v)
                .range(range)
                .speed(speed)
                .max_decimals(decimals)
                .suffix(suffix),
        )
        .labelled_by(name)
        .changed()
    {
        *value = Some(v);
    }
    if ui
        .add_enabled(value.is_some(), egui::Button::new("reset"))
        .clicked()
    {
        *value = None;
    }
}

/// The work offset saved next to a recorded run: `<stem>.g54` beside `<stem>.csv[.gz]`,
/// holding machine `Z` of the work zero and `X` as a radius.
#[cfg(not(target_arch = "wasm32"))]
fn run_offset(path: &str) -> Option<intuicam_geom::lathe::Zr> {
    let stem = path.strip_suffix(".gz").unwrap_or(path);
    let stem = stem.strip_suffix(".csv").unwrap_or(stem);
    let text = std::fs::read_to_string(format!("{stem}.g54")).ok()?;
    let mut v = text.split_whitespace().map(str::parse::<f64>);
    Some(intuicam_geom::lathe::Zr::new(
        v.next()?.ok()?,
        v.next()?.ok()?,
    ))
}

/// No neighbouring files on the web: the run plays with the twin's work zero.
#[cfg(target_arch = "wasm32")]
fn run_offset(_path: &str) -> Option<intuicam_geom::lathe::Zr> {
    None
}

/// How finely the part is finished: roughness and general tolerance in one step (#674).
/// Normal is what most drawings ask, Ra 1.6 and ISO 2768-m; the other two are one class of
/// ISO 2768-1 and one roughness grade (N8, N6 of ISO 1302:2002) away.
fn quality_choice(ui: &mut Ui, quality: &mut intuicam_tooling::Quality) {
    const CHOICES: [(&str, f64, GeneralTolerance); 3] = [
        ("Fast", 3.2, GeneralTolerance::Coarse),
        ("Normal", 1.6, GeneralTolerance::Medium),
        ("Fine", 0.8, GeneralTolerance::Fine),
    ];
    ui.label("Quality");
    ui.horizontal(|ui| {
        let mut own = true;
        for (name, ra, class) in CHOICES {
            let chosen = (quality.roughness_ra_um - ra).abs() < 1e-9
                && quality.general_tolerance == class
                && quality.tolerance_mm.is_none();
            own &= !chosen;
            let about = format!("Roughness Ra {ra} µm, general tolerance {class:?} (ISO 2768-1)");
            if ui
                .selectable_label(chosen, name)
                .on_hover_text(about)
                .clicked()
            {
                quality.roughness_ra_um = ra;
                quality.general_tolerance = class;
                quality.tolerance_mm = None;
            }
        }
        if own {
            ui.weak("own values, see Expert");
        }
    });
}

/// A tool named by what it does; its holder's code is in the tip.
fn plain_tool(tool: &intuicam_tooling::Tool) -> String {
    let name = match tool.category() {
        "turning" => "Turning tool",
        "boring" => "Boring bar",
        "grooving" => "Grooving tool",
        "face grooving" => "Face grooving tool",
        "parting" => "Parting tool",
        "threading" => "Threading tool",
        "centre drill" => "Centre drill",
        _ if tool.kind.is_spotting_drill() => "Spotting drill",
        _ => {
            return match tool.kind.hole_diameter() {
                Some(d) => format!("Drill {d} mm"),
                None => tool.name.clone(),
            }
        }
    };
    name.to_string()
}

/// The findings as the planner words them, with standard, clause and numbers.
fn details(
    ui: &mut Ui,
    readiness: Option<&intuicam_project::verdict::Readiness>,
    plan: &intuicam_cam::Plan,
) {
    use intuicam_cam::Severity;
    let notes = plan
        .warnings
        .iter()
        .filter(|f| f.severity == Severity::Info)
        .map(|f| (f.severity, &f.message));
    let points = readiness.iter().flat_map(|r| &r.points);
    let all: Vec<(Severity, &String)> = points
        .flat_map(|p| p.details.iter().map(|d| (p.severity, d)))
        .chain(notes)
        .collect();
    if all.is_empty() {
        return;
    }
    egui::CollapsingHeader::new("Details")
        .id_salt("finding details")
        .show(ui, |ui| {
            for (severity, text) in all {
                let colour = match severity {
                    Severity::Critical => th(ui).ui.error.c(),
                    Severity::Info => ui.visuals().text_color(),
                    _ => th(ui).ui.warning.c(),
                };
                ui.colored_label(colour, format!("{}: {text}", severity.label()));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_tooling::MetricThread;

    // No outside reference: which view a file goes to is this app's own choice.
    #[test]
    fn a_file_is_opened_by_what_its_name_says() {
        for (name, kind) in [
            ("C:\\parts\\Shaft.STEP", FileKind::Part),
            ("job.intui", FileKind::Part),
            ("run.csv", FileKind::Run),
            ("run.csv.gz", FileKind::Run),
            ("Profile.JSON", FileKind::Scan),
        ] {
            assert_eq!(FileKind::of(name), kind, "{name}");
        }
    }

    // Reference: the material Open CASCADE wrote into the file (C45; see
    // tests/reference/SOURCE.md) and the one SolidCraft wrote ("Steel", no grade).
    #[test]
    fn a_part_brings_its_material() {
        let c45 = include_bytes!("../../../tests/reference/step/collar_shaft_material_occt.step");
        let steel =
            include_bytes!("../../../tests/reference/step/cylinder_material_solidcraft.step");
        let settings = Settings {
            material: intuicam_tooling::builtin_material("en-aw-6082").unwrap(),
            ..Settings::default()
        };

        let loaded = load_bytes(&settings, "shaft.step", c45).unwrap();
        assert_eq!(loaded.job.settings.material.id, "c45");
        let (note, check) = loaded.material_note.unwrap();
        assert!(note.contains("C45") && !check, "{note}");

        // no grade: the material stays, and the user is asked
        let loaded = load_bytes(&settings, "cylinder.step", steel).unwrap();
        assert_eq!(loaded.job.settings.material.id, "en-aw-6082");
        let (note, check) = loaded.material_note.unwrap();
        assert!(note.contains("Steel") && check, "{note}");
    }

    // Reference: GitHub issue #185 — threads are picked on one part's cylinders, so
    // loading a new STEP/STL part must clear them just as it clears chamfers, while
    // loading an .intui file restores the threads saved in it. Issue #434: the
    // same for the turn end for end, the bar and the edits of operations; the material stays.
    #[test]
    fn loading_new_part_clears_previous_threads_and_project_restores_them() {
        let shaft = include_bytes!("../../../assets/models/collar_shaft.step");
        let sleeve = include_bytes!("../../../assets/models/threaded_sleeve.step");
        let loaded = load_bytes(&Settings::default(), "collar_shaft.step", shaft).unwrap();
        let mut job = loaded.job;
        job.settings.threads.push(ThreadRequest {
            thread: MetricThread::parse("M30x1.5-6g", false).unwrap(),
            length: None,
        });
        job.settings.edges.chamfers.push(ChamferRequest {
            corner: Zr::new(-30.0, 15.0),
            size: 0.5,
        });
        job.settings.analysis.flip = true;
        job.settings.analysis.stock.diameter = Some(45.0);
        job.settings.overrides.finish_allowance = Some(0.5);
        job.settings.op2_overrides.finish_allowance = Some(0.5);
        job.settings.material = intuicam_tooling::builtin_material("42crmo4").unwrap();

        let loaded = load_bytes(&job.settings, "threaded_sleeve.step", sleeve).unwrap();
        let mut job = loaded.job;
        assert!(job.settings.threads.is_empty());
        assert!(job.settings.edges.chamfers.is_empty());
        assert!(job.settings.edges.rounds.is_empty());
        assert_eq!(job.settings.analysis, Settings::default().analysis);
        assert_eq!(job.settings.overrides, Settings::default().overrides);
        assert_eq!(
            job.settings.op2_overrides,
            Settings::default().op2_overrides
        );
        assert_eq!(job.settings.material.id, "42crmo4");
        // as the planner's thread plans it
        let mut planned = Job::from_project(job.to_project());
        let plan = planned.plan().unwrap();
        assert!(
            plan.warnings
                .iter()
                .all(|w| !w.message.contains("M30x1.5-6g")),
            "{:?}",
            plan.warnings
        );

        job.settings.threads.push(ThreadRequest {
            thread: MetricThread::parse("M24x1.5-6H", true).unwrap(),
            length: None,
        });
        job.settings.analysis.flip = true;
        let saved = job.save().unwrap().bytes;
        let loaded = load_bytes(&Settings::default(), "sleeve.intui", &saved);
        let job = loaded.unwrap().job;
        assert_eq!(job.settings.threads.len(), 1);
        assert!(job.settings.analysis.flip);
        assert_eq!(job.settings.threads[0].thread.designation(), "M24x1.5-6H");
    }

    // Reference: the plan of the same file read and planned in one go, without the window
    // (differential). The rest is this app's own choice and has no outside reference: the
    // file is read off the window's thread, so frames are drawn meanwhile; another part
    // takes the place of the one being read; a scan waits for its part; a file that cannot
    // be read keeps the part that is open.
    #[test]
    fn a_part_is_read_while_the_window_goes_on() {
        let models =
            std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/models"));
        let mut app = egui_kittest::Harness::builder()
            .with_size([1400.0, 900.0])
            .build_eframe(|cc| IntuiCamApp::new(cc));
        open_first_sample(&mut app);
        assert_eq!(app.state().job.part_name(), "showcase_shaft");

        // the frame that opens the file has not read it, and shows the part before
        app.state_mut().open_path(&models.join("collar_shaft.step"));
        app.step();
        assert!(app.state().importing.is_some());
        assert_eq!(app.state().job.part_name(), "showcase_shaft");
        // a setting changed while it is read holds for the new part too
        let c45 = intuicam_tooling::builtin_material("c45").unwrap();
        app.state_mut().settings.material = c45.clone();
        app.state_mut()
            .open_path(&models.join("threaded_sleeve.step"));
        app.step();
        assert_eq!(
            app.state().importing.as_ref().unwrap().name,
            "threaded_sleeve.step"
        );
        settle(&mut app);
        let bytes = std::fs::read(models.join("threaded_sleeve.step")).unwrap();
        let state = app.state_mut();
        assert_eq!(state.job.part_name(), "threaded_sleeve");
        assert_eq!(state.settings.material, c45);
        let mut before = (SAMPLES[0].settings)();
        before.material = c45;
        let direct = load_bytes(&before, "threaded_sleeve.step", &bytes).unwrap();
        let mut direct = Job::from_project(direct.job.to_project());
        assert_eq!(state.job.plan().unwrap(), direct.plan().unwrap());

        // a scan opened with a part is shown beside that part
        let folder = std::env::temp_dir().join(format!("intuicam-reading-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let scan = folder.join("profile.json");
        std::fs::write(&scan, "{}").unwrap();
        state.open_path(&models.join("collar_shaft.step"));
        state.open_path(&scan);
        app.step();
        assert!(app.state().message.is_none());
        assert_eq!(app.state().picked.lock().unwrap().len(), 1);
        settle(&mut app);
        assert_eq!(app.state().job.part_name(), "collar_shaft");
        let (text, error) = app.state().message.clone().unwrap();
        assert!(text.contains("profile.json") && error, "{text}");

        // no STEP file, and no file at all: the part stays, and the user is told
        let broken = folder.join("broken.step");
        std::fs::write(&broken, "ISO-10303-21; nothing").unwrap();
        for path in [broken, folder.join("missing.step")] {
            app.state_mut().open_path(&path);
            settle(&mut app);
            let file = path.file_name().unwrap().to_str().unwrap();
            let (text, error) = app.state().message.clone().unwrap();
            assert!(text.contains(file) && error, "{text}");
            assert_eq!(app.state().job.part_name(), "collar_shaft");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// The window opens without a part and asks for one; a click on the first sample opens it.
    fn open_first_sample(app: &mut egui_kittest::Harness<'_, IntuiCamApp>) {
        use egui_kittest::kittest::Queryable;
        app.state_mut().safety_acknowledged = true;
        app.run_steps(3);
        assert!(app.state().job.part().is_none());
        app.get_by_label("Drop a part here");
        app.check_accessibility();
        // the button beside "Open…" and the card in the middle
        let cards: Vec<_> = app.get_all_by_label(SAMPLES[0].label).collect();
        assert_eq!(cards.len(), 2);
        cards[1].click();
        settle(app);
    }

    /// Draws frames until the file asked for is open and its plan is made (at most a
    /// minute).
    fn settle(app: &mut egui_kittest::Harness<'_, IntuiCamApp>) {
        for _ in 0..1200 {
            app.step();
            let state = app.state_mut();
            let open = state.importing.is_none()
                && state.picked.lock().unwrap().is_empty()
                && state.job.part().is_some();
            if open && !state.outdated() && state.job.plan().is_ok() {
                app.run_steps(3);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("the part was not planned in time");
    }

    // Reference: WCAG 2.2, success criterion 4.1.2 (Name, Role, Value): every control has a
    // name a screen reader can say. What has none is found by egui's own check
    // (`egui_kittest::Harness::unnamed_widgets`) in the tree the app gives the reader; the
    // names asked for are the texts a sighted user reads beside the controls (#518).
    #[test]
    fn every_control_has_a_name_for_screen_readers() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::Queryable;

        let mut app = egui_kittest::Harness::builder()
            .with_size([1400.0, 2400.0])
            .build_eframe(|cc| IntuiCamApp::new(cc));
        open_first_sample(&mut app);
        app.check_accessibility();
        // closed at first: a part needs none of it
        assert!(app
            .query_by_role_and_label(Role::ComboBox, "Machine")
            .is_none());
        for closed in ["Expert", "Edit"] {
            app.get_by_label(closed).click();
            app.run_steps(20);
        }
        for (role, name) in [
            (Role::ComboBox, "Material"),
            (Role::ComboBox, "Machine"),
            (Role::ComboBox, "Tool changer"),
            (Role::ComboBox, "Tools"),
            (Role::ComboBox, "General tolerance (ISO 2768-1)"),
            (Role::ComboBox, "Setup strategy"),
            (Role::ComboBox, "G-code"),
        ] {
            app.get_by_role_and_label(role, name);
        }
        // the slider of the roughness and the number beside it
        let ra = "Surface roughness Ra (µm, ISO 21920-2)";
        app.get_by_role_and_label(Role::Slider, ra);

        // the numbers that show once their box is ticked, and the tailstock's place
        let s = &mut app.state_mut().settings;
        s.analysis.stock.diameter = Some(45.0);
        s.machine = intuicam_tooling::MachineProfile::builtin()
            .into_iter()
            .find(|m| m.tailstock.is_some())
            .expect("a machine with a tailstock");
        s.tailstock = TailstockUse::At(s.machine.tailstock.as_ref().unwrap().parked);
        app.run_steps(3);
        app.get_by_role_and_label(Role::SpinButton, "Bar Ø");
        app.get_by_role_and_label(Role::SpinButton, "It stands at");
        app.check_accessibility();
        settle(&mut app);

        // the editor of every operation
        let count = app.state_mut().shown_plan().unwrap().operations.len();
        assert!(count > 3);
        for i in 0..count {
            app.state_mut().selected = Some(i);
            app.run_steps(3);
            app.get_by_role_and_label(Role::ComboBox, "Tool");
            app.get_by_role_and_label(Role::SpinButton, "Cutting speed");
            app.check_accessibility();
        }
        app.state_mut().selected = None;

        // every page
        for tab in [Tab::GCode, Tab::Scan, Tab::Part] {
            app.state_mut().tab = tab;
            app.run_steps(3);
            app.check_accessibility();
        }

        // the tools for a picked edge and a picked cylinder: to add, then to change
        let profile = app.state_mut().job.analysis().unwrap().profile.clone();
        let edge = intuicam_analysis::edges::corners(&profile)
            .into_iter()
            .find(|c| c.is_sharp() && !c.parted)
            .expect("a sharp edge");
        let (a, b) = profile
            .outer
            .windows(2)
            .map(|w| (w[0], w[1]))
            .find(|(a, b)| a.r == b.r && (2.0 * a.r - 24.0).abs() < 1e-6)
            .expect("the shaft's Ø24 thread");
        app.state_mut().selection = Some(Pick::Edge(edge));
        app.run_steps(3);
        app.check_accessibility();
        let names = ["Chamfer size (mm)", "Roundover radius (mm)"];
        for name in names {
            app.get_by_role_and_label(Role::SpinButton, name);
        }
        let edges = &mut app.state_mut().settings.edges;
        edges.chamfers.push(ChamferRequest {
            corner: edge.at,
            size: 0.5,
        });
        edges.rounds.push(RoundRequest {
            corner: edge.at,
            radius: 0.5,
        });
        app.run_steps(3);
        app.check_accessibility();
        for name in names {
            app.get_by_role_and_label(Role::SpinButton, name);
        }
        app.state_mut().settings.threads.clear();
        app.state_mut().selection = Some(Pick::Face {
            side: Side::Outer,
            a,
            b,
        });
        app.run_steps(3);
        app.get_by_role_and_label(Role::ComboBox, "Thread");
        app.check_accessibility();
    }
}
