//! IntuiCAM: the desktop app (`cargo run -p intuicam-app [part.step] [run.csv.gz] [profile.json]`) and the web app (`trunk serve`
//! in `crates/intuicam-app`).

mod app;
#[cfg(target_arch = "wasm32")]
mod kernel;
#[cfg(not(target_arch = "wasm32"))]
mod machine_brep;
mod planning;
mod playback;
#[cfg(not(target_arch = "wasm32"))]
mod reader;
mod scan;
#[cfg(not(target_arch = "wasm32"))]
mod spacemouse;
mod tips;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
mod worker;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    env_logger::init();
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("IntuiCAM")
            .with_inner_size([1400.0, 860.0]),
        ..Default::default()
    };
    intuicam_view::gpu::ask_for(&mut options.wgpu_options);
    eframe::run_native(
        "IntuiCAM",
        options,
        Box::new(|cc| {
            let mut app = app::IntuiCamApp::new(cc);
            app.spacemouse.listen(&cc.egui_ctx);
            // `intuicam-app part.step` (or .stl, .intuicam) opens that file; a LinuxCNC run
            // after it (`run.csv.gz`) plays instead of the planned run, and a measured
            // profile (`profile.json`) is shown beside the part
            for path in std::env::args_os().skip(1) {
                app.open_path(std::path::Path::new(&path));
            }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    // the planner's worker runs this module too, without a page (planning.rs)
    if web_sys::window().is_some() {
        web::start();
    }
}
