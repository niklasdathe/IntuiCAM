# How the web app starts

The page (`crates/intuicam-app`, built by Trunk) shows the safety notice at once and the
app, which asks for a part, about a second later; a sample opens planned. Four things make that so; keep them when changing
the start (issue #423).

1. **The notice is part of the page**, not of the app: it can be read and accepted while the
   app loads. Text: `assets/safety_notice.txt`, the same for the desktop app.
2. **The sample parts arrive solved.** `intuicam-web-build samples` plans, posts and reads
   them back when the page is built (`Job::solve`), and the app opens the result
   (`Job::from_solved`). They are of the same build as the app, so they cannot go stale.
3. **The CAD kernel is a module of its own**, run in a web worker
   (`crates/intuicam-kernel-web`, `web/kernel-worker.js`) and loaded after the first frame. It
   reads model files and makes the solids of the 3D machine. Code of the app that is
   compiled for the browser must not call `intuicam_io::read_*` or
   `intuicam_io::machine_model::assembly_for`: that would link the kernel into the page again
   (9 MB of WebAssembly without it, 35 MB with it).
4. **A service worker keeps the app** (`web/sw.js`, release builds only): the next visit
   starts from the browser's storage, also without a network. A new version is fetched
   during a visit and shown from the next one on.

Measured 2026-12-22, headless Chromium with software rendering on a 4-core cloud VM, one run
each (a PC with a graphics card is faster):

| | before | after |
|---|---|---|
| Download before the app starts (gzip) | 12.5 MB | 4.0 MB |
| First screen of use | 41–57 s | 0.06 s (notice) |
| App ready, first visit | 41–57 s (local network) | 1.5 s (50 Mbit/s) |
| App ready, repeat visit | 51 s | 0.8 s |

## Planning while the page stays live

An edit is planned off the thread that draws (issue #428, `crates/intuicam-app/src/planning.rs`),
in a web worker on the page and on a thread of its own on the desktop:

- The user edits a copy of the settings. The shown `Job` is never edited, so no stage runs on
  the window's thread; it takes the results when they arrive (`Job::results`,
  `Job::set_results`). Code of the window that changes `job.settings` would bring the freeze
  back.
- One plan is under way at a time. Edits made meanwhile are planned next, as one; results of
  settings that no longer hold are dropped, and the page stops a worker that has been at
  such a plan for more than a second. A value is planned when the pointer lets go of it.
- Until the results are there the window shows the plan from before the change and says so,
  and nothing can be exported.
- The worker (`web/plan-worker.js`) runs the app's own WebAssembly module a second time, so
  there is nothing more to download. It keeps its job: only the stages an edit affects run.
- If the planner stops on some settings, the window says so and goes on with the next edit.

Measured 2026-12-22, headless Chromium with software rendering on a 4-core cloud VM, "Break
sharp edges" switched three times on the first sample (the plan itself still takes 3 to 5 s
there):

| | before | after |
|---|---|---|
| Longest time the page does not answer | 3.1–3.2 s | 0.06–0.07 s (one frame, software-drawn) |
