# SolidCraft models of the Paulimot tools

Parametric [SolidCraft](https://github.com/tangency-labs/solidcraft) models of eight
tools of the Paulimot 12 mm set (library `paulimot-12mm`): holder, insert pocket and
insert (the ninth tool, `ln-12`, is maintained directly as an owner model under `owner/`). Every parameter is a length you can take off the tool's **outside** with a
caliper or its depth rod. What a standard fixes (the insert's shape, size, thickness,
corner radius and clearance from its ISO 1832 code, its angle in the holder from the
ISO 5608 style letter, the 60° thread form of ISO 68-1) is written into the model as
numbers and is not a parameter.

![Top views](../../../docs/images/tools/solidcraft-models-top.png)

![The models in SolidCraft](../../../docs/images/tools/solidcraft-models-iso.png)

The defaults are today's estimates from the seller's photo (±0.5 mm,
`tests/reference/tooling/`). Replace them with your measurements.

## Files

| | |
|---|---|
| `<tool>.json` | the SolidCraft command script: parameters, then the features that use them. Generated, do not edit. |
| `measurements/<tool>.json` | your measurements, `{"name": "value mm"}`. Edit these. |
| `owner/<model>.sc` | owner-built SolidCraft assemblies that replace generated scripts (e.g. `owner/ln12r-04.sc` for `ln-12`). |
| `step/<tool>.step` | the model as SolidCraft's CLI writes it (exact B-rep, STEP AP242), drawn by the app's 3D playback. Generated: rebuild it with the command below and `--out step/<tool>.step` after changing a measurement; CI checks it is current. |

## Feeding in measurements

Either edit `measurements/<tool>.json` and build:

```sh
solidcraft-cli run assets/tools/solidcraft/sclcl-1212.json \
  --params-file assets/tools/solidcraft/measurements/sclcl-1212.json \
  --save sclcl-1212.sc --out sclcl-1212.step
```

or open a built `.sc` in the SolidCraft app and type the values into the parameter table
(the measured parameters are listed as favourites, each with a note on how to measure
it). CI builds the eight generated scripts from the measurement files and keeps the `.sc`, `.step` and a
render as the `solidcraft-tool-models` artifact. `solidcraft-cli` 0.72 is the release the
scripts are checked against.

## How to measure

Lay the tool on the table insert up, tip pointing away from you (the model shows it the same way from above, its shank towards −y). **Right** is then the
lathe's +Z side (towards the tailstock) for an external tool.

- The **cutting corner** is the reference: across, the nose's outermost point on the
  corner side; along, the tip (the nose's foremost point). On tools without a corner
  side (45° and either-hand holders, threading tools) "across from the corner" means
  from the nose centre's line, the middle of the nose.
- Distances **across** are signed: positive to the right of the corner, negative to the
  left. Distances **along** (`*_s`, `*_at`, `*_to`, `l1`, `l2`) run from the tip back
  towards the shank's end; use the depth rod against the tip.

| Parameter | Measure |
|---|---|
| `h` | shank height, caliper over top and underside |
| `b` | shank width, caliper across the shank |
| `h1` | corner height: from the shank's underside over the insert's top (ISO 5608 sets h1 = h) |
| `l1` | overall length, tip to shank end |
| `l2` | tip back to the shoulder where the head steps into the plain shank |
| `f` | across from the corner to the far side of the shank (ISO 5610-1 `f`) |
| `head_s` | tip back to the head's front face (often a few tenths: only the insert is ahead) |
| `left_front`, `right_front` | across from the corner to the head's left / right edge at its front |
| `left_max`, `right_max` | across from the corner to the head's leftmost / rightmost point |
| `left_full_at`, `right_full_at` | tip back to where that side reaches its `*_max` |
| `left_straight_to`, `right_straight_to` | (parting blade, some heads) tip back to where that side starts to widen |
| `w`, `ins_l`, `s` | (parting and threading tools) insert width, length seen from above, height |

Optional features, turned on by adding their names to a measurement file:

| Parameter | Measure |
|---|---|
| `head_h`, `head_step` | the top steps down: `head_h` is the height over the underside ahead of the step, `head_step` the distance from the shank's end to the step |
| `right_step_r`, `left_step_r` | radius in the inside corner where the head steps into the shank on that side |
| `seat_inset` | how far the insert's front edge stands proud of the body: the body's front face then follows that edge's angle, this far behind it |
| `right_shoulder_c`, `right_neck_r` | (parting blade) across from the corner to where the shoulder behind the blade meets the chamfer; the inside radius between blade and shoulder |
| `head_d` | (parting blade) the deep front section's height, its underside up to the shank's top; it runs back to `l2`, where the underside steps up with a radius |
| `clamp_in`, `clamp_nose_w`, `clamp_w` | (parting blade, top clamp) across: the head's left side in to the clamp's left side; the nose width over the insert; the wide block's width |
| `clamp_gap`, `clamp_c` | (top clamp) the gap between the head's top and the clamp's underside; the chamfer on the clamp's back top edge |
| `v_at` (`v_d`) | (parting blade) tip back to the bottom of the locating V groove across the head's top (its depth, default 0.5 mm, unverified) |
| `ins_low` | (parting blade) the insert leans front up: height of its lowest point (back bottom edge) above the shank's underside; the tilt `ins_tilt` follows from it, `h1`, `s` and `ins_l` |
| `ins_step_at` (`ins_step_h`) | (parting insert) tip back to where the cutting land, a small step below the rest of the insert's top, ends (the step's height, default 0.3 mm, unverified) |
| `clamp_h`, `nose_h` | (top clamp) the clamp's top and its nose's front top edge above the shank's underside |
| `clamp_to`, `slope_to`, `nose_to` | (top clamp) tip back to the clamp's back end, to where its top starts to slope down, to the nose's front |
| `h_screw` (`screw_d`) | the clamp screw head's top above the shank's underside (its diameter, default 4 mm) |

Measured against the body rather than the insert? Add the insert's overhang: depths
(`l1`, `l2`, `*_at`) gain it, and across values move by it, as in
`measurements/sclcl-1212.json` (insert 0.35 mm proud of the body).

Every head is an envelope: a side that narrows again behind its widest point is
modelled straight back to the shoulder, which keeps the collision check on the safe
side. Depths along a side must increase (`head_s` < `*_straight_to` < `*_full_at` < `l2`).

For the SCLCL1212-06 measuring sketch of issue #199: A = `b`, B = `f`, C = `left_max`
(negative: the head lies left of the corner), D = `left_full_at`, E = `l2`, G = `l1`,
H = `h`, I = `h1`; F1 and F2 (the chuck-side edge 2 and 5 mm behind the tip) give the
slope from `left_front` to `left_max`.

## Parameters per tool

| T | Tool | Holder + insert | Parameters |
|---|---|---|---|
| T1 | `sclcr-1212` | SCLCR1212-06 + CCMT060204 | `h`, `b`, `h1`, `l1`, `l2`, `f`, `head_s`, `left_front`, `left_straight_to`, `left_max`, `left_full_at`, `right_front`, `right_max`, `right_full_at` |
| T2 | `sdjcr-1212` | SDJCR1212-07 + DCMT070204 | `h`, `b`, `h1`, `l1`, `l2`, `f`, `head_s`, `left_front`, `left_max`, `left_full_at`, `right_front`, `right_max`, `right_full_at` |
| T3 | `sdncn-1212` | SDNCN1212-07 + DCMT070204 | `h`, `b`, `h1`, `l1`, `l2`, `f`, `head_s`, `left_front`, `left_max`, `left_full_at`, `right_front`, `right_max`, `right_full_at` |
| T4 | `ssscr-1215` | SSSCR1215H09 + SCMT09T304 | `h`, `b`, `h1`, `l1`, `l2`, `f`, `head_s`, `left_front`, `left_max`, `left_full_at`, `right_front`, `right_max`, `right_full_at` |
| T5 | `sclcl-1212` | SCLCL1212-06 + CCMT060204 | `h`, `b`, `h1`, `l1`, `l2`, `f`, `head_s`, `left_front`, `left_max`, `left_full_at`, `right_front`, `right_max`, `right_full_at` |
| T6 | `swucr-1012` | SWUCR1012J06 + WCMT06T304 (boring bar) | `h`, `b`, `h1`, `l1`, `l2`, `f`, `head_s`, `left_front`, `left_max`, `left_full_at`, `right_front`, `right_max`, `right_full_at` |
| T7 | `qa-1212` | QA1212R-03 parting blade | `h`, `b`, `h1`, `l1`, `l2`, `f`, `head_s`, `left_front`, `left_straight_to`, `left_max`, `left_full_at`, `right_front`, `right_straight_to`, `right_max`, `right_full_at`, `w`, `ins_l`, `s` |
| T8 | `lw-1212` | LW1212R-04 external threading | `h`, `b`, `h1`, `l1`, `l2`, `f`, `head_s`, `left_front`, `left_straight_to`, `left_max`, `left_full_at`, `right_front`, `right_max`, `right_full_at`, `ins_l`, `s` |
| T9 | `ln-12` | LN12R-04 internal threading | Owner model: `owner/ln12r-04.sc` (not generated) |

## Not yet modelled

- Insert screw holes use typical catalogue diameters (2.8 mm for IC 6.35, 4.4 mm for
  IC 9.525), **unverified**; the countersink, chip breaker and clamp screw are left out.
- The parting and threading inserts are the seller's own codes: their sizes are
  placeholders until measured.
- The measured values do not yet flow back into the CAM library's holder bodies
  (`library.rs`); that is the next step once the first caliper values are in.

## Regenerating

`cargo run -p intuicam-tooling --example solidcraft_models -- assets/tools/solidcraft`
rewrites the generated scripts (from `intuicam_tooling::solidcraft`, skipping tools in
`OWNER_MODELS`) and keeps measurement files that already exist. Tests:
`cargo test -p intuicam-tooling --test solidcraft_models`
(with `SOLIDCRAFT_CLI` set it builds every generated and owner model and checks the inserts against
ISO 1832 and closed-form volumes).

## Owner-made models (`owner/`)

`owner/ln12r-04.sc` is the owner's own SolidCraft assembly of the LN12R-04 threading
bar (holder, JCL15-120E insert, clamp, M4 screw), modelled from caliper measurements
(2026-12-13). It supersedes the old generated `ln-12.json` and `measurements/ln-12.json`
(removed; the generator skips tools listed in `OWNER_MODELS`), which could not draw
the bar's round neck. It was moved into the frame of the generated models (insert
tip at x 0, insert front at y 0, insert top at z 0, shank towards −y) by translating its
STEP export, then renamed and coloured like them with `owner/ln12r-04.harmonise.json`
(`solidcraft-cli run ln12r-04.harmonise.json --in moved.step --save ln12r-04.sc`). The
library's `ln-12` holder body is the plan traced from this model.
