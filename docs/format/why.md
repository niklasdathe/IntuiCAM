# Why the `.intui` format is as it is

## Other formats

| Format | Has | Lacks for this | What we take |
|---|---|---|---|
| STEP AP242 (ISO 10303-242) | exact shape, tolerances on faces, UUIDs for faces | steps, programs, runs, pieces; needs a CAD kernel to read one diameter | kept as the drawing, untouched; its face UUIDs are evidence |
| STEP-NC (ISO 14649, ISO 10303-238) | features, workingsteps, setups, tools | which line of a G-code program cuts a surface; results of a scan with uncertainty. Both are being revised | its words for operations; written on request (#763) |
| QIF (ISO 23952) | characteristics, measured values, pieces, UUIDs | steps and programs; an XML schema set much larger than what we need | wanted and measured apart, one record of many pieces |
| 3MF | ZIP with parts, required and recommended extensions | everything but the shape for printing | a container in one file |
| glTF 2.0 | `extensionsUsed`, `extensionsRequired` | everything but the picture | how it grows |

None leads from a drawing over a line of a program to a measured size, which is the point of the whole
plan. AP238 comes closest, and its next edition is a draft (ISO/DIS 10303-238:2026).

## What we do ourselves, and why

| Ours | Why not something that exists |
|---|---|
| The outline as pieces that name only their own size | AP242 stores the finished faces, so a changed diameter means rewriting its neighbours. Construction history of CAD programs is not portable |
| One table of links | the standards put each relation into an entity of its own. Six kinds are enough here, and one check finds every broken one |
| Lines to surfaces | no standard found |
| `made_from` | no standard found; build tools do it this way |
| State `check` | none of them has a place for "not sure" |
| JSON | STEP and QIF need their own readers; every language reads JSON |

## Words

What each of our words matches. AP238 names are from the public clause 4 of ISO/DIS
10303-238:2026 and the EXPRESS listing of STEP Tools, QIF names from its public schema browser. The AP242
column was written without a source at hand except for the UUIDs. The published standards were not read for
this table, so all of it is **unverified** against them.

| Ours | ISO 14649 / ISO 10303-238 | ISO 10303-242 | ISO 23952 (QIF) |
|---|---|---|---|
| record | `manufacturing_project`, `workpiece` | `product` | product |
| design | shape of the `workpiece` | `product_definition_formation` | |
| surface | `manufacturing_feature`, near | `advanced_face`, `shape_aspect` | `FeatureItem` |
| `seen.evidence.uuid` | | `uuid_attribute` | `QPId` |
| requirement: size | `geometric_dimension`, `value_with_tolerances` | `dimensional_size` | `CharacteristicItem` |
| requirement: geometric, datum | `geometric_tolerance`, `datum` | the same | `CharacteristicItem`, datum |
| setup | `setup`, `workpiece_setup` | | |
| `part_frame` | `workpiece_setup.its_origin`, the other way round | `axis2_placement_3d` | |
| step | `turning_workingstep` | | |
| step: operation | `turning_machining_operation` and its subtypes | | |
| `lines` | none | none | none |
| piece | | | `ActualComponent` |
| inspection, measurement | | | `Results`, `CharacteristicMeasurement` types |
| run, choice, `made_from` | none | none | none |

One difference on purpose: a `machining_workingstep` has one feature, a `turning_workingstep` at least two. Our
step can have any number, because one finishing cut runs over many surfaces.

## What the six examples changed

Written down before, found wrong while filling in the parts:

1. **The same bytes cannot be promised for the ZIP.** Two programs may pack the same content
   differently. So the fingerprint is made over the contents.
2. **A program nobody ran is a result.** The plan put all jobs among the facts. Then each new plan would have
   changed the facts.
3. **There is no separate file for the plan or for expected sizes.** The job has both already; a
   second copy could disagree.
4. **Requirements need a beginning and an end.** When drawing B of the inch part arrived, the old tolerance
   had to stay readable for the part already made.
5. **A split surface must not copy its tolerance.** It holds through `replaces`, or there would be two
   facts to change.
6. **The faces beside a changed seat are still "kept".** Their plane is the same though they reach further down, so the rule
   looks at the piece and not at the ends.
7. **A seat in the chuck cannot be measured.** The outline needs a piece that says *unseen*; leaving it out
   would have made the part shorter.
8. **Not every line has a surface.** Breaking a sharp edge makes one the drawing does not have.
9. **One record, many pieces.** The plan had no place for the second part cut from the same drawing.
10. **A new requirement has to make a step out of date too.** Comparing only the fingerprints in the list would miss it, so
    the list itself is made again.

## Where IntuiCAM's settings go

Everything in `Job` and `Settings` of `intuicam-project`. `record.rs` names every setting, so that a new one
cannot be forgotten: it does not compile.

| In IntuiCAM | In `.intui` |
|---|---|
| `part` (mesh), `exact_faces` | the original file in `design/`; the mesh is made again |
| `part_name` | `name`, `original_name` |
| `callouts`, `gdt`, `fits`, `threads` | requirements on surfaces |
| `edges`: break | requirement `edge` for the whole part |
| `edges`: chamfers, rounds | requirements `turning:chamfer` and `turning:round` on the two surfaces that meet; in a profile, pieces |
| `quality` | requirements `finish`, `general_tolerance`, `size` without a link |
| `material` | `material`; cutting data of the material: `resources/` |
| `machine`, `tools` | `making.machine`, `making.tools`; all else: `resources/` |
| `analysis`: axis, flip | `part_frame` of the design |
| `analysis`: stock | `making.stock` if a person gave its size; the rules for choosing a bar: `resources/` |
| `overrides`, `op2_overrides` | choice `operation`, with `clamping` and a link to the surface |
| `setup_strategy`, `tailstock`, `bar_stop` | choices `clampings`, `tailstock`, `bar_stop` |
| `partial_parting`, `part_off_separately` | choice `part_off` |
| `dialect`, `post` | choice `program` |
| `release_unverified` | `released_unverified` of the program in the job; asked again after opening |
| `part.changes.json` (IntuiGUI) | a profile that replaces the scanned one |

## Not settled

- **Arcs that do not touch their neighbours**, such as a ball end, have no piece yet.
- **The same results without `results/`** need `resources/intuicam/library.json`, whose format belongs to
  IntuiCAM and can change. The facts stay readable either way, and IntuiCAM says that machine and tools have
  to be chosen again.
- **The words** have to be checked against the texts of the standards.

## Sources

- [glTF 2.0, 3.12 Specifying Extensions](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html)
- [3MF Core Specification](https://github.com/3MFConsortium/spec_core)
- [ISO/IEC 21320-1, summary by the Library of Congress](https://www.loc.gov/preservation/digital/formats/fdd/fdd000361.shtml)
- [ISO/DIS 10303-238:2026, clause 4](https://stepmfg.github.io/ap238/data/clause4.htm)
- [AP238 `turning_workingstep`](https://steptools.com/stds/stepnc/tech_resources/stepnc_arm_html/t_turning_workingstep.html), [`machining_workingstep`](https://steptools.com/stds/stepnc/tech_resources/stepnc_arm_html/t_machining_workingstep.html), [`workpiece_setup`](https://steptools.com/stds/stepnc/tech_resources/stepnc_arm_html/t_workpiece_setup.html)
- [New entities of AP242 edition 4](https://steptools.com/docs/stp_aim/notes_ap242e4.html)
- [QIF 3.0 schema browser](https://qualityinformationframework.github.io/qif3-browser/Characteristics_xsd_Complex_Type_CharacteristicItemBaseType.html), [changes from 2.1](https://qualityinformationframework.github.io/QIF3.0ChangesFrom2.1.pdf)
- [RFC 8785](https://www.rfc-editor.org/rfc/rfc8785), [RFC 9562](https://www.rfc-editor.org/rfc/rfc9562)
