//! Browser glue: start the app on the page's canvas, download files.

use intuicam_project::SolvedJob;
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
        // the page asks for it before this module is there (index.html, preload)
        let sample = solved_sample(crate::app::FIRST_SAMPLE).await;
        let mut options = eframe::WebOptions::default();
        intuicam_view::gpu::ask_for(&mut options.wgpu_options);
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                options,
                Box::new(|cc| Ok(Box::new(crate::app::IntuiCamApp::new(cc, sample)))),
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

/// The sample part `name`, solved when the page was built (`intuicam-web-build`).
pub async fn solved_sample(name: &str) -> Result<SolvedJob, String> {
    let read = async {
        let url = versioned(&format!("samples/{name}.json"));
        let window = web_sys::window().ok_or("no window")?;
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str(&url))
            .await?
            .dyn_into()?;
        if !response.ok() {
            return Err(format!("HTTP status {}", response.status()).into());
        }
        Ok::<_, JsValue>(JsFuture::from(response.text()?).await?.as_string())
    };
    let text = read
        .await
        .map_err(|e| format!("could not load the sample part: {e:?}"))?
        .unwrap_or_default();
    serde_json::from_str(&text).map_err(|e| format!("could not read the sample part: {e}"))
}

/// Offers `text` as a download named `file`.
pub fn download(file: &str, text: &str) {
    let run = || -> Option<()> {
        let document = web_sys::window()?.document()?;
        let parts = js_sys_array(text);
        let props = web_sys::BlobPropertyBag::new();
        props.set_type("text/plain");
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &props).ok()?;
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

fn js_sys_array(text: &str) -> wasm_bindgen::JsValue {
    let array = js_sys::Array::new();
    array.push(&wasm_bindgen::JsValue::from_str(text));
    array.into()
}
