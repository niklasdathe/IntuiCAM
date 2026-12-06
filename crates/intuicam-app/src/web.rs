//! Browser glue: start the app on the page's canvas, download files.

use wasm_bindgen::JsCast;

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
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| Ok(Box::new(crate::app::IntuiCamApp::new(cc)))),
            )
            .await;
        match result {
            Ok(()) => {
                if let Some(el) = document.get_element_by_id("loading") {
                    el.remove();
                }
            }
            Err(e) => {
                log::error!("IntuiCAM failed to start: {e:?}");
                if let Some(el) = document.get_element_by_id("loading") {
                    el.set_text_content(Some(&format!(
                        "IntuiCAM failed to start (WebGPU or WebGL2 is required): {e:?}"
                    )));
                }
            }
        }
    });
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
