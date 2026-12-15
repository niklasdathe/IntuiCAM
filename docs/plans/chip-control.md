# Plan: chip formation, evacuation and process reliability

Status: proposed, 2026-12-15. Extends M8 in [cutting physics](cutting-physics.md);
consumes P0 engagement and P1 forces. No machining capability is implemented by this document.

![Chip-control view concept: risk timeline, insert window and predicted chip shapes](../images/physics/chip-control-concept.svg)

*Illustrative UI mockup, not an actual application screenshot or measured prediction.*

## Owner requirements and vision

- Predict beforehand whether a turning operation produces long/stringy ribbon
  chips, spirals, short broken chips or other chip forms.
- Include ideal chip formation in IntuiCAM's simulation and digital twin;
  avoid bird's nests around the part and improve process reliability.
- Make the CAM actively choose better cutting conditions, not just warn.
  This is the recommended interpretation of the reliability goal.
- Retain the established project requirement for immediate interactive updates:
  high-performance optimised Rust, native and browser, no perceived loading
  while adjusting cutting parameters; use cached reduced-order models.
- Investigate scientifically demonstrated methods and other software before
  choosing implementation; cite independent verification references.
- Show visual evidence for engineering milestones (actual application
  screenshots when implemented; clearly labelled concepts until then).

The goal is short, controllably broken and evacuating chips, not necessarily
the smallest possible chips. Segmented chips are not necessarily separated;
short chips can still obstruct bores. Predictive chip control is not a safety guarantee.

## Commercial and academic software survey (checked 2026-12-15)

| System | Publicly documented approach | Lesson for IntuiCAM |
|---|---|---|
| [Third Wave AdvantEdge](https://thirdwavesys.com/machining-modeling/advantedge/) / [Production Module](https://thirdwavesys.com/machining-simulation/) | Thermomechanical FE simulation of chip formation, temperature, forces and stress; separate turning toolpath optimisation product | Offline physics reference; separate the fast production model from the expensive solver |
| [VERICUT Force](https://vericut.com/products/force-optimization) / [FAQ](https://archive.vericut.com/force-faq/) | Cut-by-cut engagement, chip thickness, force, power and feed optimisation, including turning | Use real engagement and constrained scheduling; published features do not establish prediction of chip entanglement |
| [DEFORM-2D/3D](https://www2.deform.com/products/systems/deform-3d/) | FE large-deformation material flow, thermomechanical machining simulation; 2D plane strain or 3D | Reference for deformation, not an interactive whole-job solver |
| [Sandvik turning](https://www.sandvik.coromant.com/en-gb/tools/silent-tools/what-is-silent-tools/application-guide-silent-tools/turning-appl-guide) / [boring](https://www.sandvik.coromant.com/en-gb/tools/silent-tools/what-is-silent-tools/application-guide-silent-tools/boring-appl-guide) | Insert geometry and feed/depth advice, chip control, ramping, coolant and boring-specific guidance | Insert-specific maps and operation-specific rules first |
| [Citizen LFV](https://cmj.citizen.co.jp/english/product/lfv/index.html) | Commercial low-frequency vibration cutting, controlled interruption via machine servo/control | Industrial precedent for active chip breaking; do not assume controller support or copy proprietary logic |
| [CAMWorks 2026 release documentation](https://camworks.s3.amazonaws.com/Releases/CW/CW2026/SP0/cw_whats_new.pdf) | Candidate reference for chip-breaking toolpath feature; verify exact parameters, operation support and release before implementing | Investigate deliberate interruption as a CAM option; documentation details not yet independently checked |
| [ETH iMFREE](https://advanced-manufacturing.ethz.ch/research/data-driven---computational-manufacturing/high-performance-computing.html) / [3D GPU code](https://github.com/iwf-inspire/iwf_mfree_gpu_3d) | GPU-accelerated Lagrangian particle/meshfree cutting simulation | Offline reference for severe plastic flow and chip morphology; verify licences, compare outputs only, no incompatible code in proprietary Rust core |

This is a targeted survey, not a claim of market uniqueness or proof of the
absence of a capability in other products. Vendor claims are not independent
benchmarks.

## Scientifically demonstrated methods

| Reference | Demonstration | Application / boundary |
|---|---|---|
| Nakayama (1962), [A Study on Chip-breaker](https://doi.org/10.1299/jsme1958.5.142) | Experiments and limiting chip-break conditions depending on curvature, material, thickness | Cheap mechanistic fracture criterion; requires real inputs |
| [Assessment of chip-breaking characteristics using new chip-breaking index](https://www.sciencedirect.com/science/article/pii/S0924013605009441) | Analytical/experimental turning chip-breakability, bending strain criterion | Candidate quantitative risk feature; no universal fracture threshold |
| Jawahir et al., [Predictive modeling and optimization of turning with complex grooved cutting tools](https://scholars.uky.edu/en/publications/predictive-modeling-and-optimization-of-turning-operations-with-c/) and [Part 2: Assessment of Chip Forms/Chip Breakability](https://www.sciencedirect.com/science/article/abs/pii/S1526612506800095) | Equivalent Toolface (ET), 3D side/up curl, cyclic chip formation and chip-breakability process planning | Most directly relevant analytical direction for real inserts |
| [A Hybrid Finite Element—Machine Learning Backward Training Approach](https://doi.org/10.3390/ma14216717) (2021) | AdvantEdge orthogonal cutting coupled with ML-based condition optimisation | Demonstrates hybrid workflow, not a general chip-length predictor |
| [iMFREE: A versatile software tool for modelling machining processes with particle methods](https://www.sciencedirect.com/science/article/pii/S2212827123001361) (2023) | GPU particle simulation applications in chip formation, MRR and inverse material/friction identification | Offline calibration and reference, not demonstrated full-program real-time performance |
| [Application of machine drive oscillations for chip breaking in heavy duty turning](https://www.sciencedirect.com/science/article/pii/S2212827121006685) (2021) | MAM chip breakage using ordinary machine drives | Candidate controlled interruption without live tooling |
| Robles et al. (2024), [Comparison of MAM strategies on 17-4 PH](https://doi.org/10.3390/jmmp8040167) | Feed and depth modulation both improved chip breaking/evacuation; depth modulation performed better on roughness and wear in this experiment | Evaluate both approaches on own machine; do not generalise one material's outcome |
| [An analytical force model for modulation-assisted turning](https://www.sciencedirect.com/science/article/abs/pii/S1526612517303894) | Geometric chip-breaking condition and time-varying feed in face turning | Reference for engagement and force checks during oscillations |
| [Automated evaluation of continuous and segmented chip geometries](https://www.research-collection.ethz.ch/items/fcd873a1-57bb-4e6f-a66f-0804c9f788e3) | Image processing + CNN on experimental chip cross-sections to measure thickness, curl and segmentation | Experimental ground-truth extraction, not online prediction |
| [Embedded TensorFlow Lite classification of chip morphology](https://doi.org/10.1007/s10845-023-02320-z) | Application-specific classification of chip images under varying feeds | Camera calibration/monitoring, not a universal forward predictor |
| [Image-based chip detection during turning](https://doi.org/10.1007/s00170-024-14637-x) | Segmentation/tracking of long and short chips; overlapping and contrast limitations | Optional IntuiGUI camera feedback |
| Filep et al. (2026), [Statistical separability of image-based chip metrics](https://www.sciencedirect.com/science/article/pii/S0263224126009863) | Controlled CNC turning tests; chip-count metric AUC 0.97, TPR 0.95 and TNR 1.00 in their test setup | Promising monitoring metric; validate independently on own machine and materials |
| [Automatic Chip-Breaking Detection in Turning by Frequency Analysis of Cutting Force](https://www.sciencedirect.com/science/article/abs/pii/S0007850607623889) | Dynamic feed-force spectra distinguish continuous, broken chips and chatter in experiments | Investigate force/vibration sensing; spindle current alone not sufficient evidence |

## Model ladder and feasibility

| Level | Model | Validation / limitation |
|---|---|---|
| L0 | Per-insert catalog operating map, local feed/depth/speed and material | Immediate qualitative risk; outside map is unknown/risk, not certain long chips |
| L1 | Mechanistic compression, chip flow and up/side curl, Nakayama-type bending fracture | Fit thickness, curvature, length and form from test cuts; no universal parameters |
| L2 | Compact fitted table/spline or small tree surrogate for morphology and length quantiles | Hold out alloy lots, inserts and cutting regimes; reject out-of-domain inputs |
| L3 | Procedural ribbon/helix, approximate contact envelope and retained-chip accumulation | Interactive digital-twin preview; not a validated entanglement or particle prediction |
| L4 | External offline FEM/meshfree and experimental video | Can refine L1/L2; no heavy runtime solver dependency |

A Nakayama-type criterion uses chip thickness tc and curvature change:
`delta_epsilon = tc/2 * (1/R0 - 1/Rb)`. Use a consistent signed curvature
convention, compare tensile strain with a fitted fracture criterion; model
compression, flow, contact and material fracture separately. This does not by
itself predict break time, post-fracture flight or 3D entanglement.

Predicting likely classes and relative risk in real time is feasible. Quantitative
length distributions need calibration. Exact bird's-nest trajectories and universal
reliable predictions across unmeasured tools/materials are not demonstrated.
Geometry, chuck rotation, coolant, gravity, wear and chip-chip contact complicate
evacuation. Treat boring and blind bores separately; drilling, grooving, parting
and threading need dedicated models; mark unsupported operations unknown.

## Data and architecture

- **Tooling:** exact insert SKU/grade/chip-breaker, rake, edge preparation,
  groove geometry when known, operating polygons by material/speed/coolant,
  provenance and validity. ISO outline alone is insufficient; generic Paulimot
  inserts may need measured maps. Respect chart copyright.
- **Material:** exact alloy/condition/hardness, chip compression and fitted
  curl/fracture parameters, uncertainty, coolant and wear dependencies.
  ISO 513 and Kienzle data alone do not determine fracture.
- **Engagement:** reuse P0's stock-aware local chip section, width, thickness
  distribution, active nose/edge and speed. Straight-turning checks h=f sin(kappa_r)
  and A=ap f; account for facing and shoulder entry/exit.
- **Rust:** proposed `intuicam-physics::chip` deterministic assessment and bounded
  optimisation, no I/O/threads/GPU dependencies in core; integrate tooling, cam,
  job, view, post/readback and shared IntuiGUI telemetry. Cache by path/stock,
  actual tool, material, coolant, wear state and model version.
- **Outputs:** form or unknown, compressed thickness/width, curl radii, flow
  direction/pitch, length range or censored continuous length, window margin,
  evacuation-risk category and reasons, evidence level (unknown/catalog/
  analytical/measured), validity domain and model version. Only publish numerical
  probabilities after calibration; no fabricated precision.

## Planner and digital twin

Evaluate per-move risk; generate bounded candidates for feed, speed, depth/pass
redistribution, compatible insert and coolant. Filter against existing geometry,
clearance, power/torque, thrust, finish/tolerance, deflection, stability and
tool-life constraints. Rank feasible candidates by robust chip-control margin,
cycle time and wear. Unknown necessary constraints produce conditional
suggestions, not silent acceptance. Explain trade-offs and respect user overrides.

If passive chip breaking fails, investigate controlled retraction and
spindle-synchronised feed/depth modulation. Compute actual current and prior
revolution surfaces (including multiple previous rotations when needed), verify
periodic disengagement and estimate chip length from integrated chip flow.
Check axis travel, velocity, acceleration, jerk, spindle encoder phase and tracking,
controller interpolation/bandwidth, surface and chatter limits. Gate on explicit
machine/controller/post capability; do not assume LinuxCNC or generic G-code
supports this. Begin with guarded rough-turning trials; separately validate
finishing and boring. Preserve threading lead. Never auto-enable unvalidated
motion. Replan, post, read back and independently verify applied changes.

Show an insert-window plot, risk-coloured path/timeline, plain-language warning,
compare/apply alternatives and evidence/unknown state. Optional WGPU instanced
ribbons/arcs in the machine viewport: bounded particle/ribbon count, pooled
buffers, deterministic replay, scrub/reset, LOD independent of volume/mass
conservation. Approximate contact/accumulation only within validated domain.
Clearly separate visualization from measurements.

## Performance and acceptance

Targets, not measured: map lookup <10 us/query; total Tier 0 physics including
chip control within existing 5 ms sample / 50 ms scale budget; physics-only
sliders at 60 fps where feasible, 60 fps WGPU on reference hardware;
Tier 1 bounded optimisation <=300 ms. Reuse engagement and allocation-free
kernels, coalesce edits, invalidate downstream only as needed, cancel obsolete
work, label stale results. Detailed offline runs never block UI. Benchmark native
and WASM via intuicam-perf, include long programs and internal cuts.

| Stage | Dependency | Deliverable / verification |
|---|---|---|
| C0 Data/classification | P0 underway | Cited insert-specific maps, ISO 3685 chip taxonomy (edition/clause verify), unknown-data and boundary tests |
| C1 Risk overlay | P0/P1 | Stock-aware per-move map, operation findings, explicit missing data, interactive budget |
| C2 Chip-aware planning | C1; applicable P1–P4 constraints | Bounded candidate search, explain/compare/apply, independent post/readback; no constraint regression |
| C3 Calibrated morphology | C1, measured cuts | Clean-room curl/fracture model, measured thickness, form and length uncertainty; held-out trials |
| C4 Digital-twin preview | C1, playback/3D | Deterministic instanced ribbons, risk/unknown styling; mass/volume checks and screenshots |
| C5 Active chip interruption | C2, machine capability | Prior-revolution engagement oracle, trajectory/phase limits, simulated readback and controlled machine trials |
| C6 Empirical closed loop | Starts with first cuts; P7/Phase 5 | Camera/force/vibration experiments, evidence-tagged telemetry, calibration/versioning and safe monitoring |

Test straight OD/ID roughing and finishing, shoulders and blind bores, several
actual alloys/conditions, inserts and coolant regimes; repeat and randomise cuts,
record chip length distributions (including censored long chips), morphology,
curl, entanglement/blockage/recutting incidents, cycle time, Ra, dimensional
error and wear. Split training/test by lot and regime; report confusion matrix,
long-chip false-negative rate, coverage of length intervals and uncertainty.
Compare optimized vs baseline at equal quality constraints. Derive acceptance
thresholds from measured data and owner-approved risk targets, not guessed
percentages. Document exact source, edition/page, raw provenance and licence.
Measure runtime and render FPS; attach actual screenshots for completed UI work.
Until machine-specific validation, all chip findings remain quality/advisory,
never replace the existing critical geometric release gate, guard or operator.
