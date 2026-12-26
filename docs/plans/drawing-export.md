# Plan: technical drawings conforming to ISO / DIN

Status, 2026-12-26: D0 and D1 are built (`intuicam-drawing`, issue #592); not yet in the
app or the CLI (D5). Open in them: the texts of ISO 128-3, of ISO 128-2 Annexes A and D and of
ISO 5456-2 Annex A were not read; FreeCAD TechDraw was not compared (its hidden lines come from
Open CASCADE, which was); the NIST models are not turned parts, so 130 generated bench parts
took their place. Plan of 2026-12-11. Tracks Niklas's ask: export
a technical drawing of the turned part that fully conforms to ISO and DIN (the DIN EN
ISO adoptions are identical texts), with every dimension, radius (roundover), chamfer,
thread, tolerance, datum, surface texture and edge condition on it, ready to hand to
a machinist or inspector, and generated from the same exact model the CAM plans from.

## Why IntuiCAM can do this, and what it builds on

A turned part is almost the ideal case for an automatic drawing: one main view with the
axis horizontal (half section for bores), diameters and lengths along one axis, and a
small set of standard features. Everything a drawing needs is already, or soon, in the
core:

| Exists | Where | Used for |
|---|---|---|
| Exact section of the part: lines and true arcs, with their B-rep face indices | `intuicam-geom::exact` (`SectionShape::Line`/`Arc`), `PartAnalysis.exact` (roadmap step 6, PR 195) | the outline, exact dimension values, radii |
| AP242 semantic PMI linked to faces (`ToleranceCallout`, ISO 286 classes on diameters) | `intuicam-io::pmi`, `Project` format 2 `callouts` | tolerances that come with the model |
| Fit requests, ISO 286-1/-2, ISO 2768-1, ISO 14253-1 decisions | `intuicam-tooling::tolerance`, `intuicam-cam::fit`, `intuicam-cam::dimension` | tolerance indications, general tolerance note |
| Chamfers (`ChamferRequest::designation`, ISO 129-1 `0.5 × 45°`), edge breaks (ISO 13715 `−0.1 / −0.3`) | `intuicam-analysis::edges` | chamfer dimensions, edge symbol and general note |
| Roundovers (fillets) picked in the viewer | branch `feature/roundover`, in progress beside this plan | radius dimensions `R…` |
| Threads (ISO 261 / ISO 965-1 designation), DIN 76-1 undercuts | `intuicam-tooling::thread`, feature recognition | thread representation and designation |
| Surface quality (`Quality`: ISO 21920 Ra, ISO 1302 N-grades) and kinematic `Ra = f²/(32·rε)` | `tolerance.rs`, `cutting.rs` | surface texture symbols |
| SVG section drawings of the bench cases and the collar shaft | `intuicam-bench::svg`, `intuicam-cam::render` | starting point for the renderer (not conformant: no lines per ISO 128-2, no dimensions) |

What is missing is the drawing itself: a sheet, a title block, conformant lines and
lettering, a dimensioning scheme, the annotation symbols, a layout that never overlaps,
and the export formats.

## Governing standards

Every element of the drawing follows a standard; the code cites standard and clause
(CLAUDE.md rule 2). The texts are paywalled: values are checked against the owner's
licensed copies and never committed as text or tables; until checked they are marked
**unverified**. Editions are the current ones as far as could be checked on
2026-12-11 (ISO and ANSI webstore listings); confirm each before citing a clause.

| Element | Standard | Notes |
|---|---|---|
| General principles of representation | ISO 128-1:2020 | replaces ISO 128-20/-21 etc. |
| Lines (types, widths `0.13 … 2 mm` in a `√2` series, line groups) | ISO 128-2:2022 | replaces ISO 128-20, -24, -25 and others (six parts became one) |
| Views, sections and cuts, hatching, half sections, details | ISO 128-3:2022 | replaces ISO 128-30, -34, -40, -44, -50; first-angle projection (ISO 5456-2) is the DIN/ISO default |
| Dimensioning: dimension lines, terminators, `Ø`, `R`, `SR`, `□`, chamfers `C`/`a × 45°`, chained / parallel / coordinate dimensioning, no double dimensions | ISO 129-1:2018 | replaces DIN 406-10/-11/-12 |
| Linear and angular size, size modifiers (`LP`, `GG`, `E`…), independence principle | ISO 14405-1:2016, ISO 14405-2, ISO 8015:2011 | drawing note `ISO 8015` where required |
| Limits and fits on drawings (`Ø20 h7`, `Ø20 −0.021/0`) | ISO 286-1:2010, ISO 129-1 | already used for values |
| General tolerances note (`ISO 2768-mK`), and its successor | ISO 2768-1:1989 / -2, ISO 22081:2021 (general GPS specifications) | which one to use is a decision for Niklas: ISO 2768-2 is withdrawn in favour of ISO 22081 |
| Geometrical tolerancing: frames, symbols (runout `↗`, total runout, cylindricity, coaxiality, perpendicularity, position) | ISO 1101:2017 (check for a newer edition), symbol proportions ISO 7083 | from AP242 PMI and from the fits (e.g. runout of bearing seats) |
| Datums and datum systems, datum triangles and targets | ISO 5459:2024 | common datum `A-B` on a shaft's bearing seats |
| Edges of undefined shape: symbol, `±` values, general note | ISO 13715:2019 | already applied to the profile; the drawing shows it |
| Surface texture indication: symbol, Ra / Rz, lay, process | ISO 21920-1:2021 (replaces ISO 1302:2002) | general symbol in the title block area plus specific ones |
| Threads: simplified representation, designation | ISO 6410-1/-3, designation per ISO 965-1 | `M10×1.25-6g` |
| Undercuts, thread run-outs, centre holes | DIN 509 (forms E, F), DIN 76-1, ISO 6411 | simplified representation with a detail or a designation |
| Cones and tapers | ISO 3040:2016, ISO 1119 | dimension cones by angle and diameter or by taper ratio |
| Lettering | ISO 3098-0/-2/-5 (type B, vertical) | heights `2.5, 3.5, 5, 7 mm` |
| Title block and its data fields | ISO 7200:2004 | identification and descriptive zone, required fields |
| Sheet sizes, frame, grid reference, centring marks, trimming marks | ISO 5457:1999 + Amd 1:2010, sizes ISO 216 | A4 portrait to A0 |
| Scales | ISO 5455:1979 | preferred `1:1, 2:1, 5:1, 1:2, 1:5 …` |
| Projection symbol | ISO 5456-2:1996 | first angle |
| Model-based definition (drawing and model agree) | ISO 16792:2021, AP242 (ISO 10303-242) | the drawing is derived from the same PMI the model carries |
| PDF archive format | ISO 19005 (PDF/A), ISO 32000 | for release |
| CAD layers (optional, DXF) | ISO 13567-1/-2 | layer names for the DXF export |

Where no standard governs a choice (layout algorithm, which surface is the functional
datum when the model carries no PMI, balloon numbering), the plan says so and keeps the
choice explicit and overridable.

## Outside references for the tests (CLAUDE.md rule 1)

1. **Closed forms and the model itself.** Every dimension value on the drawing equals the
   exact value from the B-rep section (lines and arcs, not the mesh), to the stated
   rounding. A **rebuild test**: the profile reconstructed from the drawing's dimensions
   alone (and its general notes) matches the exact section within 1 µm and has no free
   and no doubly fixed degree of freedom. That is the computable form of ISO 129-1's
   "complete, and each feature dimensioned once".
2. **Standards' own figures and tables**, checked by value: sheet sizes (ISO 216 /
   ISO 5457), preferred scales (ISO 5455), line widths and groups (ISO 128-2), lettering
   heights (ISO 3098), symbol proportions (ISO 7083, ISO 21920-1, ISO 13715, ISO 5459),
   title block fields (ISO 7200). Values from the owner's licensed copies, clause cited.
3. **Trusted published drawings.** The NIST MBE PMI validation and conformance test
   cases (CTC/FTC/STC) come as AP242 models with their 2D drawings: the drawing of every
   test model is compared annotation by annotation with NIST's. nist.gov is not
   reachable from the cloud container, so these files are fetched on Niklas's computer
   and read offline (they stay out of the repository unless their licence allows it;
   `tests/reference/drawing/SOURCE.md`).
4. **Known working implementations, by output only.** FreeCAD TechDraw (LGPL) and
   Open CASCADE's hidden-line removal (offline, as for step 6) on the same model:
   projected outline and hidden lines must agree; dimension values must agree.
   Licences respected, no code copied.
5. **Format validators.** The PDF passes veraPDF (PDF/A); the DXF re-reads in an
   independent reader (ezdxf or LibreCAD) with identical entities; the SVG is valid.
6. **A person.** Every phase ends with rendered drawings reviewed visually (Niklas wants
   renders for every change); a machinist's reading of a sample drawing is the final
   acceptance in D7.

## Phases and gates

Each phase is merged on its own, only when its gate passes; failures found go into
issues with a render and their root cause.

**D0. Drawing model and sheet.** A host-independent `intuicam-drawing` crate (no I/O,
builds for wasm): a drawing as typed primitives in sheet millimetres (lines with an
ISO 128-2 line type and width, arcs, text in ISO 3098 type B, hatching, symbols), the
ISO 5457 sheet with frame, grid references and centring marks, the ISO 7200 title block
(fields from the project: part name, number, material per EN 10027, scale, projection
symbol, general tolerance, edge note, date, revision), and an SVG writer.
*Gate:* sheet A4–A0 sizes and frame margins, line widths, lettering heights and title
block fields equal the standards' values (licensed copy, clause cited); SVG validates;
render reviewed.

**D1. Views of a turned part.** From the exact section: the main view with the axis
horizontal (ISO 128-3), outline in wide continuous lines, axis in long-dashed dotted
narrow lines, half section when the part has bores (hatching per ISO 128-3, threads per
ISO 6410), hidden lines where needed, end view only if a non-axisymmetric feature
needs it (flats, cross holes; later). Scale chosen from the ISO 5455 series to fit the
sheet.
*Gate:* every exact section piece appears exactly once; outline and hidden lines agree
with Open CASCADE HLR and FreeCAD TechDraw on the samples, the bench corpus and the NIST
models within 1 µm; render reviewed.

**D2. Dimensioning (ISO 129-1).** An automatic scheme for turned parts: diameters `Ø` on
every cylinder (bores too), lengths from the functional datum face (parallel or
coordinate dimensioning, chosen per part, never a closed chain), radii `R` on every
roundover (`feature/roundover`) and arc, chamfers as `C0.5` or `0.5 × 45°` (setting,
from `ChamferRequest::designation`), cones by angle and diameter (ISO 3040), thread
designations, DIN 509 undercuts as designation or detail view, ISO 6411 centre holes by
designation. Each dimension can be moved, hidden or replaced by the user, and the
choice is stored in the project.
*Gate:* the rebuild test (reference 1) passes on the samples, the whole bench corpus
and the NIST models; every value equals the exact B-rep value; no dimension or text
overlaps another element (geometric check, not eyeballing); render reviewed.

**D3. Tolerances, datums and geometric tolerances.** Size tolerances from AP242 PMI and
fit requests (`Ø20 h7`, or limit deviations, or both, a setting), the general tolerance
note (`ISO 2768-mK` or ISO 22081, Niklas's choice), ISO 14405-1 modifiers where the PMI
carries them, datums (ISO 5459) and geometric tolerance frames (ISO 1101) from AP242
PMI, and suggested frames for fits that need them (runout of a bearing seat to the
common datum `A-B`), shown as suggestions until accepted.
*Gate:* every AP242 PMI callout of every test model appears on the drawing with an
identical value, datum and modifier (the NIST drawings as reference); nothing appears
that the model and the user did not specify; symbol proportions per ISO 7083 / ISO 5459;
render reviewed.

**D4. Surfaces and edges.** Surface texture symbols per ISO 21920-1 (general symbol
near the title block with exceptions in brackets, specific symbols on toleranced
surfaces), from `Quality` and the per-face requests; the edge symbol and general note
per ISO 13715 for the default `−0.1 / −0.3` break, and explicit edge symbols where the
user chose otherwise.
*Gate:* symbol geometry per ISO 21920-1 and ISO 13715 figures; every requested Ra and
edge condition present once; the drawn Ra agrees with what the plan can reach
(`Ra = f²/(32·rε)` of the finishing pass, a warning where it cannot); render reviewed.

**D5. Export and front ends.** PDF (vector, PDF/A for release), DXF (ISO 13567 layer
names) and SVG; CLI `intuicam drawing part.step --sheet A3 --pdf out.pdf`; an app
Drawing tab beside Part and Operations, with live update as features and tolerances
change; the drawing stored with the project (format bump, old formats still open).
*Gate:* veraPDF passes; DXF re-read by an independent reader with identical entities;
wasm and native produce the same SVG byte for byte; CLI and app renders reviewed.

**D6. Bench and CI.** `drawing-rebuild`, `drawing-overlap`, `drawing-pmi` checks for
every corpus case, known failures listed in every report (never hidden); the fast CI
subset renders a few drawings and checks them.
*Gate:* the full corpus passes or every failure has an issue; CI green.

**D7. Inspection and operation drawings (later).** A ballooned inspection drawing whose
balloons link to the dimensional verification (`intuicam-cam::dimension`) and, later,
to the closed-loop comparison (backlog 9, C4) and measured values; setup sheets per
operation with the clamping (`G54`/`G55`, chuck, grip length). No standard governs
balloon numbering (AS9102 is aerospace practice, not ISO); say so in the code.
*Gate:* a machinist reads a sample drawing and can make and inspect the part without
questions; every balloon maps to exactly one measured characteristic.

**Order.** D0 → D1 → D2 → D3 → D4 → D5 → D6; D7 after backlog 9 C4. D2 waits for
`feature/roundover` to merge so radii come from one model. About 10–12 sessions to D6.

## Decisions for Niklas

1. General tolerances: ISO 2768-1/-2 (familiar, DIN ISO 2768) or ISO 22081 (current
   successor)? Proposal: ISO 2768-mK by default, ISO 22081 as an option.
2. Chamfer notation default: `0.5 × 45°` (ISO 129-1 classic) or `C0.5`? Proposal:
   `0.5 × 45°`.
3. Standards to buy or lend for checking values: ISO 128-2/-3, ISO 129-1, ISO 7200,
   ISO 5457, ISO 1101, ISO 5459, ISO 21920-1, ISO 13715, ISO 3098.
