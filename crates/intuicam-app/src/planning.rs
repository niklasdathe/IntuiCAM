//! Planning off the thread that draws (issue #428): the user edits a copy of the settings,
//! a worker computes the job's stages for it, and the shown job takes the results when they
//! are there. The window never waits, and never runs a stage itself.
//!
//! One request is under way at a time. An edit made meanwhile is planned next (a web worker
//! that has long been at it is stopped for it), and results of settings that no longer hold
//! are dropped.

use intuicam_project::{Job, JobError, Project, Results, Settings};

/// What the planner is asked.
#[derive(serde::Serialize, serde::Deserialize)]
struct Request {
    /// The part, when it is another than that of the last request.
    part: Option<Project>,
    settings: Settings,
    /// Take the end that leaves less open ([`Job::turn_to_better_end`]).
    #[serde(default)]
    choose_end: bool,
}

/// What it gives.
#[derive(serde::Serialize, serde::Deserialize)]
struct Answer {
    results: Results,
    /// The part was turned end for end for it.
    turned: bool,
}

/// The planner's side: keeps its job between requests, so that only the stages an edit
/// affects run again.
#[derive(Default)]
struct Planner(Job);

impl Planner {
    fn run(&mut self, request: Request) -> Answer {
        if let Some(part) = request.part {
            self.0 = Job::from_project(part);
        }
        self.0.settings = request.settings;
        let turned = request.choose_end && self.0.turn_to_better_end();
        Answer {
            results: self.0.results(),
            turned,
        }
    }
}

/// Asks for a frame when dropped, also by a panic of the thread that holds it.
#[cfg(not(target_arch = "wasm32"))]
pub struct Repaint(pub egui::Context);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Repaint {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod engine {
    use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

    use super::{Answer, Planner, Repaint, Request};

    /// A thread cannot be stopped: it would go on beside the next one.
    pub const CAN_STOP: bool = false;

    /// The planner on a thread of its own.
    #[derive(Default)]
    pub struct Engine(Option<Running>);

    struct Running {
        requests: Sender<(Request, egui::Context)>,
        results: Receiver<Answer>,
    }

    impl Engine {
        /// Whether it still has the part of the last request.
        pub fn running(&self) -> bool {
            self.0.is_some()
        }

        /// Leaves the planner to finish on its own; the next request starts a new one.
        pub fn stop(&mut self) {
            self.0 = None;
        }

        pub fn ask(&mut self, ctx: &egui::Context, request: Request) {
            let running = self.0.get_or_insert_with(|| {
                let (requests, asked) = channel::<(Request, egui::Context)>();
                let (tx, results) = channel();
                std::thread::spawn(move || {
                    let mut planner = Planner::default();
                    while let Ok((request, ctx)) = asked.recv() {
                        // repaints also when the planner panics: `take` then finds it gone
                        let _repaint = Repaint(ctx);
                        if tx.send(planner.run(request)).is_err() {
                            break;
                        }
                    }
                });
                Running { requests, results }
            });
            // a thread that is gone shows when the result is taken
            let _ = running.requests.send((request, ctx.clone()));
        }

        pub fn take(&mut self) -> Option<Result<Answer, String>> {
            match self.0.as_ref()?.results.try_recv() {
                Ok(r) => Some(Ok(r)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    self.0 = None;
                    Some(Err("it could not plan these settings".into()))
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod engine {
    use std::cell::RefCell;

    use wasm_bindgen::prelude::*;

    use super::{Answer, Planner, Request};
    use crate::worker::{self, Remote, Slot};

    #[wasm_bindgen]
    extern "C" {
        /// The address of the app's own script.
        #[wasm_bindgen(thread_local_v2, js_namespace = ["import", "meta"], js_name = url)]
        static SCRIPT: String;
    }

    thread_local! {
        static REMOTE: RefCell<Remote> = RefCell::new(Remote::new(spawn));
        /// In the worker: its planner.
        static PLANNER: RefCell<Planner> = RefCell::default();
    }

    fn spawn() -> Result<web_sys::Worker, JsValue> {
        let options = web_sys::WorkerOptions::new();
        options.set_type(web_sys::WorkerType::Module);
        let worker =
            web_sys::Worker::new_with_options(&crate::web::versioned("plan-worker.js"), &options)?;
        let own = js_sys::Object::new();
        js_sys::Reflect::set(&own, &"script".into(), &SCRIPT.with(Clone::clone).into())?;
        js_sys::Reflect::set(&own, &"module".into(), &wasm_bindgen::module())?;
        worker.post_message(&own)?;
        Ok(worker)
    }

    /// Called in the worker (`web/plan-worker.js`): a [`Request`] as JSON gives its
    /// [`Answer`] as JSON.
    #[wasm_bindgen]
    pub fn plan(request: &str) -> Result<String, String> {
        let request = serde_json::from_str(request).map_err(|e| e.to_string())?;
        let answer = PLANNER.with_borrow_mut(|p| p.run(request));
        serde_json::to_string(&answer).map_err(|e| e.to_string())
    }

    /// Starts the planner, so it is there for the first edit.
    pub fn warm_up() {
        worker::warm_up(&REMOTE);
    }

    pub const CAN_STOP: bool = true;

    /// The planner in a web worker.
    #[derive(Default)]
    pub struct Engine(Option<Slot>);

    impl Engine {
        /// Whether it still has the part of the last request.
        pub fn running(&self) -> bool {
            worker::running(&REMOTE)
        }

        /// Stops what it is doing; the next request starts a new one.
        pub fn stop(&mut self) {
            self.0 = None;
            worker::stop(&REMOTE);
        }

        pub fn ask(&mut self, ctx: &egui::Context, request: Request) {
            let json = serde_json::to_string(&request).expect("a request serialises");
            self.0 = Some(worker::ask(&REMOTE, ctx, &json, &[]));
        }

        pub fn take(&mut self) -> Option<Result<Answer, String>> {
            let answer = self.0.as_ref()?.borrow_mut().take()?;
            self.0 = None;
            Some(answer.and_then(|json| serde_json::from_str(&json).map_err(|e| e.to_string())))
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use engine::warm_up;

/// Whether `job` shows something else than `settings` give.
pub fn outdated(job: &Job, settings: &Settings) -> bool {
    job.is_pending() || job.settings != *settings
}

/// A plan of settings that no longer hold is given up when it has run this long (s), where
/// that can be done: for a shorter one, starting the planner anew is not worth it.
const RESTART_AFTER_S: f64 = 1.0;

/// Keeps a job up to date with the settings the user edits.
#[derive(Default)]
pub struct Planning {
    engine: engine::Engine,
    /// The settings of the request under way.
    asked: Option<Settings>,
    /// When it was made (egui's time, s).
    asked_at: f64,
    /// The planner has the shown part.
    has_part: bool,
    /// The shown part was just opened from a model: the end to turn first is still open.
    choose_end: bool,
}

impl Planning {
    /// The job has another part: what is under way is of no more use.
    pub fn new_part(&mut self, from_model: bool) {
        if self.asked.take().is_some() {
            self.engine.stop();
        }
        self.has_part = false;
        self.choose_end = from_model;
    }

    /// Puts results that arrived into `job`, if they are of the `settings` that hold now
    /// (or the first of its part). Returns whether the job changed. A new part the planner
    /// turned end for end is turned in `settings` too.
    pub fn take(&mut self, job: &mut Job, settings: &mut Settings) -> bool {
        if self.asked.is_none() {
            return false;
        }
        let Some(answer) = self.engine.take() else {
            return false;
        };
        let Some(mut asked) = self.asked.take() else {
            return false;
        };
        if asked != *settings && !job.is_pending() {
            return false;
        }
        let answer = answer.unwrap_or_else(|why| Answer {
            results: Results::refused(JobError::Stopped(why)),
            turned: false,
        });
        if answer.turned {
            asked.analysis.flip ^= true;
            settings.analysis.flip ^= true;
        }
        self.choose_end = false;
        job.set_results(asked, answer.results);
        true
    }

    /// Asks for the results of `settings` unless `job` shows them or a request is under
    /// way. `hold` while the user still drags a value: only where it ends is planned.
    pub fn ask(&mut self, ctx: &egui::Context, job: &Job, settings: &Settings, hold: bool) {
        if !outdated(job, settings) || (hold && !job.is_pending()) {
            return;
        }
        let now = ctx.input(|i| i.time);
        if let Some(asked) = &self.asked {
            let late = now - self.asked_at > RESTART_AFTER_S && asked != settings;
            if !(engine::CAN_STOP && late) {
                return;
            }
            self.engine.stop();
        }
        let part = (!self.has_part || !self.engine.running()).then(|| job.to_project());
        self.engine.ask(
            ctx,
            Request {
                part,
                settings: settings.clone(),
                choose_end: self.choose_end,
            },
        );
        self.has_part = true;
        self.asked = Some(settings.clone());
        self.asked_at = now;
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use intuicam_project::Runs;
    use intuicam_tooling::builtin_material;

    use super::*;

    fn part() -> Job {
        let step = include_bytes!("../../../assets/models/collar_shaft.step");
        let model = intuicam_io::read_model("collar_shaft.step", step).unwrap();
        let mut job = Job::new(Settings::default());
        job.set_part_with_faces("collar_shaft", model.merged(), model.faces.clone());
        job
    }

    /// Frames of the window until `job` shows `settings`; returns how many took results.
    fn frames(planning: &mut Planning, job: &mut Job, settings: &Settings) -> u32 {
        let ctx = egui::Context::default();
        let start = Instant::now();
        let mut taken = 0;
        loop {
            taken += u32::from(planning.take(job, &mut settings.clone()));
            planning.ask(&ctx, job, settings, false);
            if !outdated(job, settings) {
                return taken;
            }
            assert!(start.elapsed() < Duration::from_secs(300), "no results");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    // Reference: a job that plans the same settings itself. Three edits, the later two while
    // the planner is busy: the one in between is never planned, the last one is shown.
    #[test]
    fn the_last_edit_is_shown_and_the_window_computes_nothing() {
        let ctx = egui::Context::default();
        let (mut planning, mut job) = (Planning::default(), part());
        job.set_pending();
        let mut settings = job.settings.clone();
        assert_eq!(frames(&mut planning, &mut job, &settings), 1);

        for id in ["x5crni18-10", "c45", "42crmo4"] {
            settings.material = builtin_material(id).unwrap();
            settings.edges.deburr = false;
            planning.ask(&ctx, &job, &settings, false);
        }
        assert_eq!(frames(&mut planning, &mut job, &settings), 1);

        let mut direct = part();
        direct.settings = settings;
        assert_eq!(job.plan(), direct.plan());
        assert_eq!(job.program(), direct.program());
        assert_eq!(job.runs(), Runs::default());
    }

    // Reference: geometry. The bore is Ø22 behind a mouth of Ø17: a boring bar comes in from
    // the front, so it reaches all of it only with the wide end in front.
    #[test]
    fn a_new_part_is_shown_with_the_end_that_leaves_less_open() {
        let ctx = egui::Context::default();
        let mut job = Job::new(Settings {
            machine: intuicam_tooling::MachineProfile::builtin()
                .into_iter()
                .find(|m| m.id == "intui-lathe")
                .unwrap(),
            tools: intuicam_tooling::ToolLibrary::builtin_by_id("intui-standard").unwrap(),
            ..Settings::for_new_part()
        });
        job.set_part("carrier", intuicam_cam::samples::stepped_ring_mesh());
        job.set_pending();
        let mut settings = job.settings.clone();
        let mut planning = Planning::default();
        planning.new_part(true);
        let start = Instant::now();
        while outdated(&job, &settings) {
            planning.take(&mut job, &mut settings);
            planning.ask(&ctx, &job, &settings, false);
            assert!(start.elapsed() < Duration::from_secs(300), "no results");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(settings.analysis.flip);
        let inner = &job.analysis().unwrap().profile.inner;
        assert!((inner[0].r - 11.0).abs() < 0.02, "{inner:?}");
    }

    // No outside reference: while a value is dragged nothing is planned, and results of the
    // part before never reach the next one.
    #[test]
    fn a_drag_is_held_and_another_part_drops_what_is_under_way() {
        let ctx = egui::Context::default();
        let (mut planning, mut job) = (Planning::default(), part());
        job.set_pending();
        let mut settings = job.settings.clone();
        frames(&mut planning, &mut job, &settings);
        settings.quality.roughness_ra_um = 3.2;
        planning.ask(&ctx, &job, &settings, true);
        assert!(planning.asked.is_none());
        planning.ask(&ctx, &job, &settings, false);
        assert!(planning.asked.is_some());

        let step = include_bytes!("../../../assets/models/threaded_sleeve.step");
        let model = intuicam_io::read_model("threaded_sleeve.step", step).unwrap();
        let mut sleeve = Job::new(Settings::default());
        sleeve.set_part_with_faces("threaded_sleeve", model.merged(), model.faces.clone());
        let expected = sleeve.analysis().unwrap().clone();
        sleeve.set_pending();
        planning.new_part(false);
        let settings = sleeve.settings.clone();
        assert_eq!(frames(&mut planning, &mut sleeve, &settings), 1);
        assert_eq!(sleeve.analysis().unwrap(), &expected);
    }
}
