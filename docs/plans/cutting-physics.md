# Plan: cutting physics that keeps up with the slider

Status: plan, 2026-12-14; chip-control extension 2026-12-15. Nothing here is implemented yet beyond what already exists
(Kienzle `kc1.1`/`mc` per material, the peak force used by the workholding, wall and
slenderness guards, the spindle torque–speed envelope). Tracks Niklas's ask: predict
what happens at the tool tip, not only where the tool goes, find out what other programs
do and how, and add only what keeps the instant feel: change a setting and see the effect
at once. Everything is written in Rust, in our own code (clean room, all rights reserved;
see `CLAUDE.md`), and optimised for speed.

![What the user would see](../images/physics/mockup.png)

*Mock-up computed with the closed forms named in this plan
(`python3 scripts/physics/plan_figures.py`): C45 with its VDI 3323 Kienzle values; the
spindle limit, the toolpost mode and the force ratio are example values (**unverified**)
until they are measured on the owner's lathe. The real charts are drawn by egui in the
app.*

## What it gives the user

A beginner on a small lathe does not know whether a cut is too heavy until the motor
bogs down, the part comes out tapered, the tool screams, or the insert breaks. The
simulation answers those questions before the first cut, and it answers them while the
user drags a slider:

| Question | What the app shows | Model |
|---|---|---|
| Can my spindle take this cut? | Power and torque along the program against the motor's envelope at that speed; the overload marked on the path | Kienzle force on the real chip section |
| Will the slides hold it? (stepper lathes lose steps) | Feed and passive force against the axis thrust | Same forces, three components |
| Will the part come out to size? | Diameter error along the part from deflection, against the ISO 286 zone the dimension check already uses; "add the tailstock" or "lighter last pass" | Beam on the in-process stock + holder + chuck compliance |
| Will it chatter? | Chatter map (depth against speed) with the cut as a dot; a stable speed suggested | Regenerative stability lobes |
| What finish will I get? | The surface profile the nose leaves, Ra/Rz, with deflection and minimum chip | Kinematic profile + corrections |
| How long does the insert last? | Edge use per insert | Taylor tool life |
| Will chips break and evacuate, or wrap around the part? | Per-move chip-control map, predicted chip form/length range, evacuation-risk findings, suggested alternatives and a live digital-twin preview | Insert-specific maps, calibrated curl/fracture models and optional motion modulation; [chip-control plan](chip-control.md) |

It also lets the planner choose better values itself: `cutting::recommend` picks depth
and feed inside the power, deflection and stability limits of the user's machine instead
of a generic table, and the posted feed can be scheduled so the load stays even where the
depth of cut changes. Chip control is an additional constrained planning objective, not simply a warning after planning; see the [chip-control plan](chip-control.md).

## What other programs do, and how

| Program | What it computes for turning | How (as published) |
|---|---|---|
| **VERICUT Force** (CGTech) | Chip thickness, force, torque, power, deflection, MRR per block; rewrites feeds for a constant ideal chip thickness under force and power limits | Physics-based force model from the material, tool and conditions; feed optimisation by splitting blocks. Vendor claims up to 25 % cycle time and 2× tool life ([vericut.com][vericut]) |
| **AdvantEdge / Production Module** (Third Wave Systems) | FEM chip formation (forces, temperatures, stresses) offline; Production Module: force along the toolpath, automated 2D turning optimisation | FEM-calibrated material models feeding a fast mechanistic toolpath model; the FEM is the slow, offline part ([Digital Engineering][tws], [NIST seminar][tws-nist]) |
| **CutPro** (MAL Inc., Altintas) | Turning/boring: static forces and deflection, analytical stability lobes, power and torque; coefficient identification from cutting tests | Seven force models incl. Kienzle, Sandvik, orthogonal-to-oblique and slip-line; rigid or modal (FRF) structure ([CutPro 11 manual][cutpro]) |
| **MetalMax / MillMax** (Manufacturing Laboratories; MSC) | Stability lobes from a tap test, mostly milling | Measured frequency response (hammer + accelerometer) and the regenerative model ([MSC][millmax]) |
| **G-Wizard, HSMAdvisor, FSWizard**; **Sandvik CoroPlus ToolGuide**, **WIDIA** calculators | Feeds and speeds, power, force, some deflection, per single cut | Closed forms (Kienzle / `kc`, Sandvik formula sheet), not along a toolpath ([G-Wizard][gw], [WIDIA][widia], [Sandvik formulas][sandvik]) |
| Mainstream CAM (Fusion, Mastercam, ...) | Feeds and speeds tables; no force or chatter model built into turning that we could find | — |
| **Open / academic** | `pymachining` (GPL-3.0, feeds/speeds/power, mostly drilling); Purdue and UNC Charlotte/UTK lab codes (not published as libraries); many papers | Not reusable (licence, or not released) and not needed: the models are published and short |

What this tells us:

1. **Nothing in the hobby space** does force, deflection and chatter along the actual
   toolpath. The commercial tools that do cost thousands per seat and need material
   tests or tap tests to be accurate.
2. **The fast products are mechanistic.** Even Third Wave keeps FEM offline and runs a
   mechanistic model along the path. FEM chip formation is a calibration tool, not
   something that can follow a slider.
3. **The value is in tying the models to the toolpath and the in-process stock**, which
   IntuiCAM already has exactly (2D swept simulation, readback, dimension check). A
   calculator only knows one nominal cut; we know the true chip at every move.
4. There is no open library to depend on, and with our licence we would not copy one
   anyway. The models are textbook material: we write them ourselves and test them
   against published reference results (rule 1).

## The models we choose, and what each costs

| # | Model | Reference (rule 1) | Cost per job |
|---|---|---|---|
| M1 | **Chip section per move** from the in-process stock: the uncut area between the insert at this revolution and the last, clipped to the standing material | Closed forms: `A = ap·f` for a straight cut; nose-radius chip area; Σ removed area = the simulation's removed area (Pappus for volume) | ~µs per move with a height-field fast path (below) |
| M2 | **Forces** `Fc`, `Ff`, `Fp`: edge split into ~24 elements along the nose and straight edge, local chip thickness `hᵢ = f·sin κᵢ`, Kienzle `kc = kc1.1·h^−mc` per element, directions from the local κ | Kienzle (1952) with VDI 3323 / handbook tables already in `material.rs`; Sandvik formula sheet for `Pc = vc·ap·f·kc/60 000`; WIDIA/Sandvik online calculators compared on the same inputs; Budak & Özlü's measured turning forces with nose radius | ~1 µs per move |
| M3 | **Spindle and axis load**: power, torque against the existing `SpindleEnvelope`; feed/passive force against axis thrust (stepper torque, screw pitch, efficiency) | `P = 2π·n·M` (ISO 80000-4); ISO 3002-4 / DIN 6584 terms (clauses **unverified**); screw thrust closed form | trivial |
| M4 | **Static deflection**: in-process workpiece as a stepped Euler–Bernoulli beam (chuck = clamped with a compliance, tailstock = pinned with a compliance), holder as a cantilever on its overhang, combined with the passive force into a diameter error map | Roark/Euler–Bernoulli closed forms (cantilever, propped cantilever, stepped beams); an independent Mohr-integral script as oracle; the existing slenderness guard (US Army TC 9-524) stays as the rule of thumb | O(1) per query after one prefix-sum pass per stock state |
| M5 | **Surface finish**: kinematic profile from the real insert outline (nose, wiper flats), minimum chip thickness (Brammertz), deflection and forced vibration amplitude added; Ra/Rz evaluated per ISO 21920-2 with the ISO 16610-21 Gaussian filter | `Ra = f²/(32·rε)`, `Rt = f²/(8·rε)` closed forms; Brammertz (1961) correction; published measured Ra for given f/rε (handbooks, papers) | ~10 µs per finishing pass |
| M6 | **Chatter**: regenerative model with the oriented frequency response of three modal sources (workpiece from its current section, holder from its overhang, machine/toolpost from parameters or a tap test); Tier 0 answers "is this cut stable" at its speed, Tier 1 draws the full lobes | Tlusty / Altintas closed form `a_lim = −1/(2·Ks·Re G)` with lobe phase; Özlü & Budak's turning/boring stability model and experiments; an independent semi-discretisation (Insperger & Stépán) implementation as oracle in tests | Tier 0 ~µs per op (bisection per lobe); Tier 1 ~1 ms per op for 1000 speeds |
| M7 | **Tool life**: extended Taylor `T = C/(vc^p·f^q·ap^r)`, edge use summed per insert along the program | ISO 3685 (test method); published Taylor constants with source and page | trivial |
| M8 | **Chip control**: actual engagement against insert-specific chip-breaker maps; calibrated curl/fracture and length ranges, entanglement/evacuation risk, constrained cutting-parameter optimisation and optional controlled interruption. See [chip-control plan](chip-control.md). | Manufacturer charts, ISO 3685 chip-form classification (edition/clause to verify), Nakayama, Jawahir, modulated-turning experiments and machine-specific tests | map lookup in Tier 0; calibrated morphology in Tier 0 within budget, optimisation in Tier 1, detailed research offline |
| M9 | **Time-domain regeneration**: the cut integrated revolution by revolution with the modal structure, giving the real vibration marks and finish | Oracle: M6 at the stability boundary; published time-domain results | 0.1–10 s, background only |

Left out on purpose: **FEM chip formation** (hours per cut; at most an offline reference,
never shipped; offline particle/FEM studies may inform reduced models without runtime or incompatible-licence dependencies), **thermal distortion of the part** (small parts, short cuts; revisit after
measurements), **built-up edge and wear progression physics** (no model good enough to be
worth the cost).

## Speed: how it stays instant

![Tiers against the response-time budget](../images/physics/tiers.png)

The budget is the one backlog 8 set: an edit is plan + post + readback in 0.1 s on the
samples (today 57–88 ms) and 1 s on the scale corpus (Nielsen, *Usability Engineering*
ch. 5). Physics gets a slice of what is left and never delays the toolpath:

- **Tier 0, inside the edit (target ≤ 5 ms on the samples):** M1–M5, M7, M8 and the
  stability verdict of M6. Findings and the coloured path appear in the same frame as the
  new toolpath.
- **Tier 1, right after the frame (target ≤ 300 ms):** full lobe charts for the visible
  operation, the feed schedule proposal and bounded chip-control optimisation. Shown when ready; the previous chart stays until
  then.
- **Tier 2, on demand (seconds):** time-domain simulation of one finishing pass, fitting
  model parameters to measurements. Started by the user, cancellable, never automatic.

How the code gets there:

1. **Physics-only edits skip the planner.** Cutting speed, material, machine values,
   damping and the tailstock switch do not move the toolpath. They re-run only the
   physics on the cached chip sections, well under a millisecond, so those sliders can
   update every frame while dragged (60 fps).
2. **Chip sections from a height field.** Outside a pocket the standing material seen
   from `+X` is a function `r(z)`; a longitudinal move's engagement is then a 1D interval
   scan over that piecewise-linear profile, not a polygon Boolean (the transposed field
   for facing moves). Pockets and undercuts fall back to the exact `GridOps` Boolean.
3. **One pass, cache-friendly data.** Per-move results stored struct-of-arrays (`f32` for
   display, `f64` inside), no allocation in the kernels, `h^−mc` from a precomputed table
   instead of `powf`.
4. **Incremental by operation.** Results cached per operation, keyed by a hash of its
   path, incoming stock, tool, material and machine; an edit recomputes the edited
   operation and those after it whose incoming stock changed.
5. **Closed forms before numerics.** Beam compliance from prefix sums over the current
   section (one pass per stock state, O(1) per query); stability by bisection on the
   lobe phase, not a sweep, in Tier 0.
6. **Host-independent.** New crate `intuicam-physics`: no threads, clocks or I/O, builds
   for `wasm32-unknown-unknown`, no dependencies outside the allowlist (own tiny complex
   type and 2×2 algebra). The app parallelises across operations natively; the web build
   runs Tier 1 on first view.
7. **Measured, not assumed.** `tracing` spans per model; `intuicam-perf` gets a physics
   stage, budgets in `budgets.json` (Tier 0 ≤ 5 ms samples, ≤ 50 ms scale), and the CI
   gate on deterministic counts from backlog 8 step 5.

## Honest about accuracy

Until a model has met a measurement on the owner's lathe, the app says so: values are
labelled *predicted, not yet checked on your machine*, physics findings are at most
`quality` (never `critical`, never blocking the release gate), and every unmeasured input
(chuck and toolpost compliance, damping, axis thrust) is a named machine parameter with
an example default marked **unverified**. This keeps the roadmap's rule that a model
which never met a measured value is an opinion, while still giving the user the trend and
the warning now.

The models themselves are checked against published references from the start (table
above). Calibration on the real machine comes in P7: spindle load read through IntuiGUI
(HAL), a tap test with a phone microphone or accelerometer (microphone-based chatter
detection and tap testing are published by Schmitz's group, [UTK MTRC][mic]), and test
cuts measured with a micrometer for the taper.

## Phases

| Phase | Delivers | Verified against |
|---|---|---|
| **P0** Chip sections | `intuicam-physics` crate; per-move chip area, engagement length, chip thickness distribution from the in-process stock; height-field fast path with Boolean fallback; perf stage | Closed-form chip areas; Σ chip area × path = the simulation's removed area; height field = Boolean on every sample |
| **P1** Forces and load | M2, M3; load strip under the program timeline and the path coloured by power; spindle overload and axis-thrust findings (quality); `recommend` respects the power envelope | Sandvik formula sheet; WIDIA calculator on the same inputs; Budak & Özlü measured forces |
| **P2** Deflection and size | M4; diameter error map against the ISO 286 zone in the dimension check; "use the tailstock" / "lighter finishing pass" suggestions; tip drawing for the tailstock and finishing allowance | Closed-form beams; independent Mohr-integral oracle |
| **P3** Surface finish | M5; finish view per finishing pass; the existing Ra tip uses it | Closed forms; Brammertz; published measured Ra |
| **P4** Chatter | M6; stability verdict per operation (Tier 0), lobe chart with the cut as a dot and a suggested speed (Tier 1); machine modal parameters in the machine profile | Tlusty/Altintas closed form; semi-discretisation oracle; Özlü & Budak experiments |
| **P5** Feed scheduling | Constant chip thickness / load per move (Vericut-style) as an option; the scheduled program still goes through readback and the LinuxCNC check | Readback of the scheduled feeds; Kienzle load constant within tolerance; recorded LinuxCNC runs |
| **P6** Tool life and advanced chip prediction | M7; advanced M8 curl/fracture, digital-twin visualization and controlled chip interruption, staged as C3–C5 in [chip-control plan](chip-control.md) | ISO 3685, cited Taylor constants, analytical/experimental chip data, controller and machine validation |
| **P7** Time domain and calibration | M9 in the background; parameter fitting from IntuiGUI spindle load, tap tests and measured test cuts | M6 at the boundary; the owner's measurements |

P0–P2 come first: they answer the questions a beginner hits first (stall, taper) and
everything after builds on their chip sections. Start chip-control C0–C1 after P0/P1 (in parallel with P2), and C2 as soon as the relevant power, finish, deflection and stability constraints are available; do not wait until P6 to add the chip-breaker maps and risk overlay. C6 calibration begins with first cutting trials and continues through P7 and connected manufacturing.

## Chip control: implementation detail

The [chip-control roadmap](chip-control.md) defines data provenance, models, candidate search, digital-twin presentation, real-time budgets, controller compatibility and empirical acceptance tests. It includes a concept mockup, not an implemented screenshot.

## Sources

- Kienzle, O. (1952): *Die Bestimmung von Kräften und Leistungen an spanenden Werkzeugen
  und Werkzeugmaschinen*, VDI-Z 94.
- Altintas, Y. (2012): *Manufacturing Automation*, 2nd ed., Cambridge University Press
  (orthogonal-to-oblique forces, turning stability).
- Tlusty, J. (2000): *Manufacturing Processes and Equipment*, Prentice Hall (regenerative
  chatter).
- Özlü, E.; Budak, E. (2006): *Analytical stability models for turning and boring
  operations*, 2nd Int. Conf. High Speed Cutting, Vancouver ([Sabancı][ozlu]); and their
  2007 CIRP Annals work on turning stability with nose radius.
- Insperger, T.; Stépán, G. (2002): semi-discretisation for delayed systems, Int. J.
  Numer. Methods Eng.
- Brammertz, P. H. (1961): minimum chip thickness and roughness in fine turning,
  Industrie-Anzeiger 83.
- Taylor, F. W. (1907): *On the art of cutting metals*, Trans. ASME 28; ISO 3685:1993.
- ISO 3002-4 (forces, energy, power), DIN 6584, ISO 21920-2, ISO 16610-21, ISO 286-1,
  ISO 80000-4 (clauses **unverified** where not yet checked).
- [VERICUT Force][vericut]; [AdvantEdge Production Module][tws]; [CutPro 11 manual][cutpro];
  [MillMax][millmax]; [G-Wizard lathe calculator][gw]; [WIDIA turning force calculator][widia];
  [Sandvik turning formulas][sandvik]; [pymachining][pym].

[vericut]: https://vericut.com/products/force-optimization
[tws]: https://www.digitalengineering247.com/article/third-wave-systems-announces-advantedge-production-modules/engineering-computing
[tws-nist]: https://math.nist.gov/mcsd/Seminars/2002/2002-04-18-marusich.html
[cutpro]: https://www.malinc.com/wp-content/uploads/2016/02/CutPro-11-User-Manual.pdf
[millmax]: https://www.mscdirect.com/betterMRO/how-millmax-eliminates-guesswork-in-machining
[gw]: https://www.cnccookbook.com/cnc-lathe-turning-feeds-speeds-calculator
[widia]: https://www.widia.com/us/en/resources/engineering-calculators/turning/km-cutting-forces.html
[sandvik]: https://www.sandvik.coromant.com/en-us/knowledge/machining-formulas-definitions/general-turning-formulas-definitions
[ozlu]: https://research.sabanciuniv.edu/id/eprint/1126
[mic]: https://mtrc.utk.edu/wp-content/uploads/sites/45/2019/09/microphone_aspe.pdf
[pym]: https://github.com/kentavv/pymachining
