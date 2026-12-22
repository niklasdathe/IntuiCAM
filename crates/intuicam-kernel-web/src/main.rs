//! The worker's module: `wasm_bindgen.run(request, bytes)` ([`intuicam_kernel_web::run`]).

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn run(request: &str, bytes: &[u8]) -> Result<String, String> {
    intuicam_kernel_web::run(request, bytes)
}

fn main() {}
