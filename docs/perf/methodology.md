# Performance measurement: method and hypotheses

Roadmap backlog 8, steps 1–3. This file was committed **before** the first measurement
so that the hypotheses below cannot be fitted to the results afterwards (a
pre-registration). Results are in [`results.md`](results.md), budgets in
[`budgets.md`](budgets.md).

## Question

Where does the time of one pass of the pipeline (part file in, checked program out)
go, how does it grow with the size of the part, and what limits can be written down
now so that every later speed-up is proven by a before/after number?

## What is measured

One **pass** is what `intuicam plan` does for a single setup, from the file's bytes in
memory to the checked program: no disk I/O inside the timed region.

| Span | What it covers | Where |
|---|---|---|
| `step.parse` | ISO 10303-21 text to the exchange structure | `intuicam-io` |
| `step.brep` | entities to B-rep solids, placements, PMI | `intuicam-io` |
| `step.tessellate` | B-rep to welded triangles (`solidcore-tess`) | `intuicam-io` |
| `step.faces` | exact analytic faces of the B-rep | `intuicam-io` |
| `analysis` | axis, turning profile, stock, features | `intuicam-project` |
| `plan` | operations, tools, cuts (`plan_setup`) | `intuicam-project` |
| `plan/simulate` | material simulation of the plan (geo booleans) | `intuicam-cam` |
| `post` | G-code text (`post_with_notes`) | `intuicam-project` |
| `readback` | independent reader, re-simulation, limit check | `intuicam-project` |

Spans are `tracing` spans: the core crates name the stages but read no clock, so they
stay host-independent (CLAUDE.md, architecture). The native front end
(`intuicam-perf`) installs a subscriber that reads `std::time::Instant`; a wasm front
end can install one that reads `performance.now()`. With no subscriber a span costs
one relaxed atomic load. Nested spans are reported inclusively under their path
(`plan/simulate` is part of `plan`).

## Corpus (pinned inputs)

All inputs are produced deterministically from code in `intuicam-perf::corpus` (no
random seeds, no files that can change), plus the reference STEP files already in
`tests/reference/step/`:

- **samples**: `collar_shaft`, `threaded_sleeve` (the app's samples, mesh input).
- **step**: `collar_shaft_fits_occt.step`, `fillet_head_occt.step` (real STEP input).
- **scale, features**: a Ø40 shaft with *n* = 1, 4, 16, 64 rectangular grooves
  (more operations and more boolean work at constant length).
- **scale, mesh**: the collar shaft revolved with *k* = 64 … 4096 angular segments
  (same profile, triangle count grows ∝ *k*: isolates the cost of mesh size).
- **scale, profile**: a shaft whose OD is a fine wave of *m* = 10² … 10⁴ segments
  (the profile, not the mesh, grows: stress case for planning and simulation).
- **scale, step**: the grooved shafts written as STEP by `intuicam-io` and read back
  (more B-rep faces).
- the Haas Desktop Lathe model when `INTUICAM_HAAS_STEP` is set (never committed).

## Protocol

1. Release profile (`cargo build --release`, thin LTO), the same binary for all cases.
2. Environment recorded with every result: CPU model, logical CPUs, OS, rustc,
   git commit, CPU affinity, and whether the frequency governor could be read.
3. Pinned to one CPU with `taskset -c 1` where available, to remove migration noise.
4. **Warm-up**: 3 passes per case, discarded (page cache, allocator, branch predictors).
5. **Repetition**: N = 30 measured passes per case (fewer for the largest scale cases,
   stated in the result), each on a fresh `Job` so no cache from a previous pass is hit.
6. **Interleaving**: the measured passes run in rounds; every round visits all cases in
   a fresh order (a fixed-seed shuffle), so a slow drift of the machine (thermal,
   neighbours on a shared host) spreads over all cases instead of biasing the last.
7. **Statistics**, per case and span:
   - median and the distribution-free 95 % confidence interval of the median from the
     order statistics (binomial; Conover, *Practical Nonparametric Statistics*, 3rd ed.,
     §3.2), so no normal distribution is assumed for skewed timing data;
   - interquartile range and minimum;
   - relative spread `IQR / median` as the noise figure of the run.
   - Scaling exponent *b* of `t ≈ a·nᵇ` from the case medians by the Theil–Sen slope
     of `log t` against `log n` (robust to one outlying case), with a bootstrap 95 %
     interval over the per-run samples (1000 resamples, fixed seed).
8. **Instrumentation overhead**: total pass time with the subscriber installed against
   no subscriber, same binary, same protocol; the difference of medians with its CI.
9. A result is called a difference only when the two 95 % intervals do not overlap.

Threats to validity, stated up front: the measuring machine is a shared cloud VM
(neighbours, no frequency control), so absolute numbers are indicative and only
ratios and exponents measured in one session are compared. A periodic run on a
fixed machine (roadmap backlog 8, step 5) is what makes absolute numbers trustworthy.

## Hypotheses (before measuring)

- **H1** For STEP input, reading the file costs more than the analysis, and
  tessellation is the largest part of reading.
- **H2** For the samples, `plan` is the largest stage of a pass, and within it the
  material simulation (`plan/simulate`) takes more than half.
- **H3** `readback` costs the same order of magnitude as `plan/simulate` (it
  simulates again, from the program text).
- **H4** `post` is below 5 % of a pass.
- **H5** `analysis` grows about linearly with the triangle count: exponent *b* ∈ [0.8, 1.2]
  on the mesh scale set.
- **H6** `plan` grows faster than linearly with profile complexity: *b* > 1 on the
  profile scale set.
- **H7** The spans cost less than 1 % of a pass.

## Budgets

Budgets are set from the measurements and from published response-time limits, in
[`budgets.md`](budgets.md): a human-factors **target** (what a person should not
notice) and a measured **guard** (what the current code does, plus a stated margin) so
a regression shows before the target is reached.

## Deviations from the pre-registered plan

Recorded after the first run, the text above left as committed:

- The groove set grows in length with *n* (8 + 4·*n* mm, Ø24), not at constant length:
  64 grooves do not fit a short shaft.
- Passes post the program even when the simulation finds something critical
  (`Settings::release_unverified`), so every stage runs on every case.
- The profile set did not vary what it was meant to: the analysis simplifies the wave
  to about 440 points from *m* = 10³ up, so it grew the mesh instead (see H6 in
  `results.md`). A future profile stress case should use features the analysis keeps.
- Mesh input's "open" composite times the analysis only (the STL is read before the
  pass).
