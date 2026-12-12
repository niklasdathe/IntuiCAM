# Performance results

First measurement by the protocol of [`methodology.md`](methodology.md) (roadmap
backlog 8, step 2; issue #242). Raw samples:
[`data/2026-12-12-cloud-vm.json`](data/2026-12-12-cloud-vm.json); every table of the
run: [`data/2026-12-12-cloud-vm.md`](data/2026-12-12-cloud-vm.md); charts made with
`scripts/perf_charts.py`. Reproduce:

```sh
cargo build --release -p intuicam-perf
taskset -c 1 target/release/intuicam-perf run --out run.json
target/release/intuicam-perf report run.json
python3 scripts/perf_charts.py run.json docs/perf/img
```

**Machine.** Shared cloud VM, Intel Xeon @ 2.30 GHz, pinned to one CPU (`taskset -c 1`),
Linux 6.18, no frequency governor exposed; rustc 1.97.0, release profile (thin LTO),
commit `23301a66` plus the instrumentation of this change. 3 warm-up passes, 30
measured passes per case (22, 14 and 10 for the three slowest cases, capped at 90 s
per case), rounds interleaved in shuffled order. Noise was low: `IQR / median`
1.2–4.8 % across all 19 cases. Absolute numbers are indicative for this VM only;
ratios and exponents are the results to rely on (see threats to validity).

![Where one pass spends its time](img/stages.png)

![Time against size, per scale set](img/scaling.png)

## The samples

| case | pass | analysis | plan | (its simulation) | post | readback |
|---|---:|---:|---:|---:|---:|---:|
| collar shaft (mesh) | 87.6 ms [86.8–88.2] | 21.4 (24 %) | 21.2 (24 %) | 8.9 | 18.0 (21 %) | 26.7 (30 %) |
| threaded sleeve (mesh) | 57.2 ms [56.3–57.6] | 33.9 (59 %) | 12.6 (22 %) | 2.2 | 3.8 (7 %) | 6.5 (11 %) |
| collar shaft (STEP, OCCT file) | 255 ms [253–256] | 37.7 | 21.5 | 9.3 | 18.2 | 27.3 |

For the STEP collar shaft, reading the file is 59 % of the pass: B-rep construction
(`step.brep`) 106 ms, tessellation 42 ms, parsing 0.4 ms.

## Hypotheses

| | Hypothesis (pre-registered) | Verdict | Evidence |
|---|---|---|---|
| H1 | STEP read > analysis; tessellation the largest part of reading | **half confirmed** | Reading (149 ms) > analysis (38 ms) for the collar STEP, and on every STEP case. But B-rep construction, not tessellation, is the largest part: 106 vs 42 ms (collar), 53 vs 46 (fillet head), 2.31 s vs 0.77 s (64 grooves). |
| H2 | `plan` is the largest stage for the samples, and its simulation more than half of it | **refuted** | Collar shaft: readback 30 % > plan 24 % ≈ analysis 24 %; threaded sleeve: analysis 59 %. Plan's simulation is 42 % and 18 % of plan. (At scale it holds for the simulation share: 77 % of plan at 64 grooves.) |
| H3 | `readback` costs the same order as `plan/simulate` | **confirmed, and larger than expected** | Readback re-simulates twice and costs 3.0× plan's simulation on the collar shaft (26.3 vs 8.9 ms) and 2.2× at 64 grooves (2.19 vs 1.01 s). It is the largest stage of the collar shaft and of every groove case from n = 4 up (44–56 %). |
| H4 | `post` < 5 % of a pass | **refuted** | 21 % (18.0 ms) on the collar shaft, 7 % on the threaded sleeve; it only falls below 5 % at scale. Writing ≈ 100 lines of G-code should take well under 1 ms: something in the post is expensive. |
| H5 | `analysis` ∝ triangles, *b* ∈ [0.8, 1.2] on the mesh set | **confirmed** | *b* = 0.99 [0.98–0.99]; plan, post, readback flat (*b* = 0.00–0.01): the mesh size only costs analysis. |
| H6 | `plan` superlinear in profile complexity on the profile set | **not testable as designed; supported on the groove set** | The analysis simplifies the wave to 100, 432 and 447 points for *m* = 10², 10³, 10⁴, so the profile set saturated and mostly grew the mesh (1.28 M triangles at *m* = 10⁴). On the groove set, where operations' geometry grows with *n*: plan *b* = 1.16 [1.15–1.16], its simulation 1.34 [1.33–1.34], readback 1.13 [1.13–1.14]. |
| H7 | spans cost < 1 % | **consistent** | Recorder on vs off, interleaved: +0.18, +0.96, +0.72, +0.74 % on the four cases, every pair of 95 % intervals overlapping; no difference resolved at this run's ~±1 % resolution. With no subscriber (shipped builds) the cost is lower still. |

## Other findings

- **Analysis on a large mesh is the slowest single thing measured**: 8.5 s for the
  1.28 M-triangle wave shaft (93 % of its pass), *b* = 1.16 [1.15–1.17] against the
  profile set's size, which is ∝ triangles. Opening a dense STL is the case that
  misses its target by the widest margin.
- **The two simulations of `readback`** (span counts: `readback/simulate ×2`,
  `readback/nc.read ×2`) re-run work the plan has just done; reading the G-code
  itself is negligible (0.1–0.5 ms). The read-back check is the main cost of an edit.
- **Mesh and STEP input plan the same grooved shaft differently**: at 64 grooves the
  mesh profile takes 1.32 s to plan (two simulations) against 0.60 s from the exact
  STEP section (one): the counts are deterministic, so this is different work, not
  noise. Worth a look for correctness as much as for speed.
- Parsing STEP text is never more than 0.3 % of a pass; `step.faces` is negligible.

## Candidates for step 4 (profile, then fix), largest measured cost first

1. Analysis of large meshes (8.5 s at 1.28 M triangles; linear, so a constant factor
   or a coarser slice is what helps).
2. The read-back check's double re-simulation (largest stage of the edit path, 2.2 s
   at 64 grooves, 27 ms on the collar shaft).
3. B-rep construction in the STEP reader (`step.brep`, 42–51 % of STEP passes).
4. The post, 18 ms for a five-operation program.
5. Plan's simulation, superlinear in the number of grooves (*b* = 1.34).

## Changes measured since

### #258: arc fitting in the post (golden-section centre search)

Same protocol and machine, nine cases (`--only samples,step/,grooves/n16,profile/m100,profile/m1000,step-grooves/n16`),
before ([`data/2026-12-12-issue-258-before.json`](data/2026-12-12-issue-258-before.json))
and after ([`data/2026-12-12-issue-258-after.json`](data/2026-12-12-issue-258-after.json)).
`post` is 5.6–8.0× faster on every case, every pair of 95 % intervals apart; on the
collar shaft 18.7 ms → 2.35 ms, 2.5 % of the pass. Every program of the 19-case
corpus is byte-identical before and after (`intuicam-perf programs`, `diff -r`), and the
recorded LinuxCNC runs, which compare programs byte for byte, pass.

![Post before and after](img/issues/post-before-after.png)
