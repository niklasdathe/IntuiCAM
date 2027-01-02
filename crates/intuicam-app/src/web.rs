//! Browser glue: start the app on the page's canvas, download files.

use intuicam_project::{Job, SolvedJob};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// Starts the app on the `<canvas id="intuicam">` of the page.
pub fn start() {
    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window()
            .and_then(|w| w.document())
            .expect("a document");
        let canvas = document
            .get_element_by_id("intuicam")
            .expect("a canvas with id 'intuicam'")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("a canvas");
        let mut options = eframe::WebOptions::default();
        intuicam_view::gpu::ask_for(&mut options.wgpu_options);
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                options,
                Box::new(|cc| Ok(Box::new(crate::app::IntuiCamApp::new(cc)))),
            )
            .await;
        if let Err(e) = result {
            log::error!("IntuiCAM failed to start: {e:?}");
            if let Some(el) = document.get_element_by_id("notice") {
                el.remove();
            }
            if let Some(el) = document.get_element_by_id("loading-status") {
                el.set_text_content(Some(&format!(
                    "IntuiCAM failed to start (WebGPU or WebGL2 is required): {e:?}"
                )));
            }
        }
    });
}

/// A value the page's script left on `window`.
fn global(name: &str) -> JsValue {
    js_sys::Reflect::get(&js_sys::global(), &name.into()).unwrap_or(JsValue::UNDEFINED)
}

/// `file` of this build: its address changes with the build, so that no cache mixes two.
pub fn versioned(file: &str) -> String {
    file.to_string() + &global("intuicamVersion").as_string().unwrap_or_default()
}

/// Whether the user has accepted the page's safety notice.
pub fn notice_accepted() -> bool {
    global("intuicamAccepted").is_truthy()
}

/// The app is on the canvas: the page's stand-in for it goes, and what was not needed to
/// start is loaded.
pub fn started() {
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("loading"))
    {
        el.remove();
    }
    if let Ok(f) = global("intuicamStarted").dyn_into::<js_sys::Function>() {
        f.call0(&JsValue::NULL).ok();
    }
    crate::planning::warm_up();
    crate::kernel::warm_up();
}

/// The sample part `name`, solved when the page was built (`intuicam-web-build`), with the
/// drawing it was read from.
pub async fn solved_sample(name: &str) -> Result<Job, String> {
    let solved = fetched(&format!("samples/{name}.json")).await?;
    let drawing = format!("{name}.step");
    let bytes = fetched(&format!("samples/{drawing}")).await?;
    let solved: SolvedJob = serde_json::from_slice(&solved)
        .map_err(|e| format!("could not read the sample part: {e}"))?;
    let mut job = Job::from_solved(solved);
    job.set_drawing(drawing, bytes);
    Ok(job)
}

/// A file of the sample parts.
async fn fetched(file: &str) -> Result<Vec<u8>, String> {
    let read = async {
        let window = web_sys::window().ok_or("no window")?;
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str(&versioned(file)))
            .await?
            .dyn_into()?;
        if !response.ok() {
            return Err(format!("HTTP status {}", response.status()).into());
        }
        let bytes = JsFuture::from(response.array_buffer()?).await?;
        Ok::<_, JsValue>(js_sys::Uint8Array::new(&bytes).to_vec())
    };
    read.await
        .map_err(|e| format!("could not load the sample part: {e:?}"))
}

/// Offers `bytes` as a download named `file`.
pub fn download(file: &str, bytes: &[u8]) {
    let run = || -> Option<()> {
        let document = web_sys::window()?.document()?;
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
        let props = web_sys::BlobPropertyBag::new();
        props.set_type("application/octet-stream");
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &props).ok()?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
        let a = document
            .create_element("a")
            .ok()?
            .dyn_into::<web_sys::HtmlAnchorElement>()
            .ok()?;
        a.set_href(&url);
        a.set_download(file);
        a.click();
        web_sys::Url::revoke_object_url(&url).ok()
    };
    if run().is_none() {
        log::error!("could not download {file}");
    }
}
