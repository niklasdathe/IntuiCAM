# Plan: illustrated tips on every setting

Status: plan, 2026-12-13. Nothing here is implemented yet. Tracks Niklas's ask: every
setting in IntuiCAM gets a tip that says what it does, in plain words, with a simple
drawing that shows the effect, so that someone new to turning or to CAM can work out what
a control does without leaving the window. This is a large part of making IntuiCAM
approachable. IntuiGUI uses the same system on its operator screen (its roadmap, backlog).

Commercial CAM programs show tips like this. We take only the idea from them: the text,
the drawings, the layout and the code are our own (clean room, all rights reserved; see
`CLAUDE.md`). No picture or sentence from another program is copied, traced or used as a
template.

![Mockup](../images/tips/mockup.png)

*Mockup. The roughing and finishing paths are the real planner's output on the collar
shaft sample (`cargo run -p intuicam-project --example tip_mockup`), the cusps the
closed form `Ra = f²/(32·rε)`; the card around them is HTML styled with the shared light
theme. The real cards are drawn by egui in the app.*

## What a tip is

A card that opens when the pointer rests on a setting's label (about 0.5 s) or when the
setting has keyboard focus, and holds:

1. **Title**: the setting's name as the panel shows it.
2. **One or two sentences**: what the setting changes in the part or the program, and
   when to choose more or less. Plain words first; the standard's term and symbol in a
   small line beside the title (`ISO 21920-2`, `ISO 2768-1`, `ISO 13715`).
3. **A drawing** of the effect, usually two small panels side by side ("low" and
   "high", or the two choices of a switch), with the setting's current value marked
   when it sits between them.
4. **A footer**: what the drawing is made from ("your part" or "example part"), and
   `F1` for the longer page.

`F1` (or the `?` beside the setting) pins the card and opens the long form below it: a
paragraph on the trade-offs, the formula where there is one, the planner's own choice
and why, and the clause of the standard.

The card follows WCAG 2.2 success criterion 1.4.13 *Content on Hover or Focus*:
dismissible with `Esc` without moving the pointer, the pointer can move onto the card
without it closing, and it stays until the pointer or focus leaves. Self-descriptive
dialogues are one of ISO 9241-110:2020's interaction principles (clause **unverified**).

## How the drawings are made

The drawings are computed, not painted. They come from the same code that plans the
part, so they cannot drift from what the setting really does:

- **Planner drawings**: the tip plans a small built-in example part (a stepped shaft with
  a collar, a groove, a bore and a thread; fixed, so the drawing stays the same) with
  `intuicam-cam`, once with each value it shows, and draws the material, the section and
  the toolpaths of the operations the setting changes. With a part open, the drawing
  can use **your part** instead, zoomed onto the place the setting acts on (the
  shoulder for the finishing allowance, the thread for `G76`). The example part stays
  the fallback when your part has nothing the setting touches.
- **Closed-form drawings**: where the setting is a formula, the drawing is the formula:
  the cusp left by a nose radius at a feed (`Rt = f²/(8·rε)`, `Ra ≈ f²/(32·rε)`), an
  ISO 13715 edge break, a chamfer `C`, a roundover `R`, an ISO 286 tolerance zone
  against the nominal size.
- **Program drawings**: settings of the post (dialect, line numbers, arcs, `G76`) show
  the same few lines of G-code posted both ways, next to the path they draw.

### Crates

| Part | Where | Host |
|---|---|---|
| Tip texts, the list of tips, and the drawing as a vector scene (`Illustration`: regions, polylines, toolpaths, dimension arrows and labels in model coordinates, coloured by role, not by colour) | new crate `intuicam-tips` | host-independent, builds for `wasm32` |
| Building an illustration from the planner or a closed form | `intuicam-tips`, using `intuicam-cam`, `intuicam-analysis`, `intuicam-post` | host-independent |
| Drawing an illustration in the card, in the current theme | `intuicam-view::tips` (egui painter, like the lathe view) | app, web app, IntuiGUI |
| Writing an illustration as SVG, for the gallery and the tests | `intuicam-tips::svg` (beside `intuicam-cam::render`) | everywhere |

Colours come from the theme's view roles (`stock`, `part`, `feed`, `rapid`, `holder`,
`insert`) and one new role for "left for the next cut", so a tip looks right in light
and dark and follows the theme file. Sizes are in points, so the card is crisp at any
scale. No bitmaps ship with the app.

Cost: planning the example part takes milliseconds, but a tip must not stall a frame.
Illustrations are built once per (tip, shown values, part) and cached; the first hover
builds them off the UI thread natively and in idle time on the web, showing the text
first. Budget: the card's drawing ready within 100 ms of the card opening (backlog 8
records it).

### Every setting gets one

A setting is added to a panel through one helper, `setting(ui, TipId::…, widget)`, that
draws the widget and attaches its tip. A test lists every `TipId` against the
registry (each has text, a reference and an illustration that builds), and a CI check
fails on a bare `on_hover_text` in the app's panels, so a new setting cannot ship
without its tip.

## The settings and their drawings

From the app as of `0f33d80` (`crates/intuicam-app/src/app.rs`): 31 settings.

**Job panel**

| Setting | Drawing | Made from |
|---|---|---|
| Material | chip and recommended `vc`, `fn` for two materials (ISO 513 group colour) | cutting-data tables (`cutting::recommend`) |
| Machine | the machine's travel and chuck around the part, two machines | `MachineProfile`, machine assembly |
| Tool changer kind | turret, toolpost and gang plate seen from above, tool change position marked | tool changer model |
| Tool changer stations | a turret with 6 and 12 stations | tool changer model |
| Tool library | the library's tools in a row, outlines with holders | `ToolLibrary`, holder bodies |
| Surface roughness Ra | cusps at two Ra values, with the finishing feed each needs | closed form `Ra ≈ f²/(32·rε)` |
| General tolerance (ISO 2768-1) | tolerance band on one length and one diameter for f, m, c, v | ISO 2768-1 Table 1 values |
| Turn the part end for end | the part in the chuck both ways, front face at `Z0` | analysis with `flip` |
| Bar Ø (fixed / next standard size) | bar around the part: the chosen Ø and the next EN 10060 size | stock selection |
| Threads: add a thread | the cylinder before and after, with the thread designation and undercut | `thread::suggest`, ISO 261 |
| Break sharp edges | a corner unbroken and broken 45°, back face left to parting | `edges`, ISO 13715 |
| Break size | the break at two sizes, scaled | ISO 13715 |
| Fit class per cylinder (ISO 286) | the tolerance zone on the diameter for two classes, the planner's target in the middle | ISO 286-2 tables |
| G-code dialect | the same lines posted for Fanuc and LinuxCNC | `intuicam-post` |
| Line numbers | lines with and without `N10 …` | `intuicam-post` |
| Arcs (G02/G03) | an arc posted as one `G02` and as segments | `intuicam-post`, readback |
| Threads as G76 cycles | one `G76` line against its expanded passes, the passes drawn | `intuicam-post`, LinuxCNC's recorded `G76` |
| Partial parting off | parting to the centre, and to the blade's reach with the web left | planner (`partial_parting`) |
| Theme | the panel in light and dark | theme |

**Part view (picks)**

| Setting | Drawing | Made from |
|---|---|---|
| Thread on a picked cylinder | the offered threads on the cylinder, coarse first | `thread::suggest` |
| Chamfer `C` size | `C0.5` and `C1` on the picked edge | closed form, ISO 129-1 |
| Roundover `R` | `R0.5` and `R1` tangent to both faces, finishing pass `R + rε` | closed form |

**Operations panel (Edit)**

| Setting | Drawing | Made from |
|---|---|---|
| Setup 1 / Setup 2 | the part in `G54`, then flipped in `G55` with soft jaws | multi-setup plan |
| Finishing allowance | the material left for finishing at two values | planner (mockup above) |
| Enabled | the material that stays when the operation is off | simulation |
| Tool | the operation with two tools: reach, holder clearance | planner |
| `vc` cutting speed | the spindle speed it gives on two diameters (`n = 1000·vc/(π·D)`), the RPM cap | closed form, `SpindleEnvelope` |
| `fn` feed per revolution | the cusp and the chip at two feeds; the `0.8·rε` limit | closed form, ISO 3685 |
| `ap` depth of cut | the passes at two depths, their count | planner |
| Roughing strategy | longitudinal and transverse passes | planner (mockup above) |
| Overrides "reset" | the planner's value against yours | planner |

Settings added later (threads as B-rep, drawings, the phone app) get their tip in the
same PR as the setting.

## Verification (rule 1)

- **Drawings agree with their reference**, value by value, in tests: a planner drawing's
  gap between roughing and finishing equals the allowance (within the planner's
  tolerance), a cusp drawing's height equals `f²/(8·rε)`, an ISO 2768-1 band equals the
  table value, an ISO 286 zone equals ISO 286-2, a G-code drawing equals what
  `intuicam-post` writes and LinuxCNC reads back.
- **Text agrees with the code**: each tip names the function whose behaviour it
  describes, and a test checks the direction it claims ("more allowance leaves more
  material") on the example part.
- **Accessibility**: WCAG 2.2 SC 1.4.13 behaviour (hover, focus, `Esc`) tested with the
  egui test harness; text contrast 4.5:1 (SC 1.4.3) as for the theme.
- **Usability**: a small moderated test with first-time users (ISO 9241-11 measures:
  can they say what a setting does, and choose a value for a stated goal, with and
  without tips). Target set before the test. No outside oracle for the wording itself:
  this part is judged by the test, not by a reference.
- **Gallery**: `intuicam tips --svg <dir>` writes every tip's drawing; CI uploads the
  gallery as an artifact so a PR that changes a drawing shows it.

## Phases

| Phase | Content | Gate |
|---|---|---|
| T0 | `intuicam-tips` crate, `Illustration`, SVG writer, egui painter, card with hover/focus/`Esc`/`F1`; three tips: finishing allowance, roughing strategy, surface roughness Ra | the three drawings pass their reference tests; card behaviour per SC 1.4.13 |
| T1 | the `setting()` helper, registry test and CI check; every Job panel setting | coverage test passes with no exceptions for the Job panel |
| T2 | the Edit panel (`vc`, `fn`, `ap`, tool, enabled, setups) | reference tests as above |
| T3 | Part view picks and fits (chamfer, roundover, thread, ISO 286) | ISO 129-1, ISO 13715, ISO 286-2 values |
| T4 | the post settings, drawn from posted programs | equal to `intuicam-post` output and LinuxCNC readback |
| T5 | "your part" drawings, the cache, the 100 ms budget | backlog 8 measurement |
| T6 | gallery in CI, the long `F1` pages, German texts with the language switch | gallery artifact on every PR |
| T7 | usability test | ISO 9241-11 measures against the target |

About 6–8 sessions to T6. IntuiGUI takes the crate from T0 on (its roadmap, backlog).
