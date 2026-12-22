// The planner off the page's thread: the app's own module (crates/intuicam-app), run a
// second time without a page. The first message is {script, module}, the app's script and
// its compiled WebAssembly, so nothing is downloaded or compiled again. After that a message
// is [id, request JSON]; the answer {id, ok} or {id, error}. {lost} says that this worker is
// of no more use: the page (src/worker.rs) then starts a new one.
let app;

onmessage = async ({ data }) => {
  if (data.script) {
    app = import(data.script).then(async (m) => {
      await m.default({ module_or_path: data.module });
      return m;
    });
    app.catch((e) => postMessage({ lost: `its code could not be loaded: ${e}` }));
    return;
  }
  const [id, request] = data;
  const { plan } = await app;
  try {
    postMessage({ id, ok: plan(request) });
  } catch (e) {
    // a refusal is a string; anything else is a trap, after which the module must not be used
    if (typeof e === 'string') postMessage({ id, error: e });
    else postMessage({ lost: e.message });
  }
};
