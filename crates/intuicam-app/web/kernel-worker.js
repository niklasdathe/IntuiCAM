// The CAD kernel (crates/intuicam-kernel-web) off the page's thread. A message is
// [id, request JSON, file bytes]; the answer {id, ok} or {id, error}. {lost} says that this
// worker is of no more use: the page (src/kernel.rs) then starts a new one.
const version = self.location.search;
importScripts('intuicam-kernel.js' + version);
const ready = wasm_bindgen({ module_or_path: 'intuicam-kernel_bg.wasm' + version });
ready.catch((e) => postMessage({ lost: `the CAD kernel could not be loaded: ${e}` }));

onmessage = async ({ data: [id, request, bytes] }) => {
  await ready;
  try {
    postMessage({ id, ok: wasm_bindgen.run(request, bytes) });
  } catch (e) {
    // a refusal is a string; anything else is a trap, after which the module must not be used
    if (typeof e === 'string') postMessage({ id, error: e });
    else postMessage({ lost: `the CAD kernel stopped on this file (${e.message})` });
  }
};
