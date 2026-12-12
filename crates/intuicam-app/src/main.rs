//! IntuiCAM: the desktop app (`cargo run -p intuicam-app [part.step]`) and the web app (`trunk serve`
//! in `crates/intuicam-app`).

mod app;
mod lathe_view;
mod select;
mod view3d;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    env_logger::init();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("IntuiCAM")
            .with_inner_size([1400.0, 860.0]),
        ..Default::default()
    };
    eframe::run_native(
        "IntuiCAM",
        options,
        Box::new(|cc| {
            let mut app = app::IntuiCamApp::new(cc);
            // `intuicam-app part.step` (or .stl, .intuicam) opens that file
            if let Some(path) = std::env::args_os().nth(1) {
                app.open_path(std::path::Path::new(&path));
            }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}
