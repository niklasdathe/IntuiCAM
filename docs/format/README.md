# The `.intui` file

One file holds a turned part with everything that belongs to it: the drawing, what each surface
has to be, how it is made, what was run and what was measured.

**State: draft 2 of version 1.** The crate `intui-model` reads and writes the record and the job;
the file as a whole follows with #757. It was written down first because
code can be changed later and saved files cannot (issue #767). Files are marked `"draft": 2`, and
a reader takes only the draft it was written for, until version 1 is fixed
([when](#when-version-1-is-fixed)). From then on it is always readable.

The authority is this text with the schemas beside it (JSON Schema 2020-12), not the code:

| File | Describes |
|---|---|
| [`manifest.schema.json`](manifest.schema.json) | `manifest.json`: what is in the file |
| [`record.schema.json`](record.schema.json) | `record.json`: the facts |
| [`job.schema.json`](job.schema.json) | `.intuijob`, version 3: programs and what each line cuts |
| [`common.schema.json`](common.schema.json) | what they share |
| [`extensions/`](extensions/) | extensions described with the format |
| [`examples/`](examples/) | six parts, unpacked, with the answers read from them |

Why it is made this way, and how it compares with AP242, STEP-NC, QIF and 3MF: [why.md](why.md).

![What the file says about one surface](../images/format/one-surface.png)

*Read from the first example. Program and expected size are calculated, the scan is simulated.*

## Facts and results

- **Facts** cannot be worked out again: the original drawing, names of surfaces, what is wanted, a
  person's decisions, what was run, what was measured. They are in `record.json`, `design/`,
  `scans/`, `jobs/` and `resources/`.
- **Results** can be made again: recognised features, the plan, a program nobody ran yet. They are
  in `results/`. A reader may drop that folder, and a writer may leave it out. Nothing among the
  facts points into it.

A job moves from `results/` to `jobs/` when it is run for the first time: what was run is a fact.

## The ZIP

An `.intui` file is a ZIP file within ISO/IEC 21320-1:2015: entries stored or deflated, not
encrypted, in one volume.

| Entry | Holds | |
|---|---|---|
| `manifest.json` | version, writer, extensions, and name, size, type and SHA-256 of every other entry | always, first, stored |
| `record.json` | the facts | always |
| `design/` | drawings, untouched | |
| `scans/` | measured data as the instrument wrote it | |
| `jobs/` | jobs that were run or came from elsewhere: `.intuijob` and the programs beside it | |
| `resources/` | machine and tool data of the writing program, in that program's own format | |
| `results/` | what can be made again | |
| `preview.png` | picture for file lists | |

- Names use `A-Z a-z 0-9 . _ -` and `/`, and no part of a name begins with a dot. Anything else is
  refused, `../x` too.
- A reader refuses an entry that is missing, not listed, of another size or SHA-256, twice there,
  or larger than it is ready to take, and says which.
- JSON that belongs to this format is written in the form of RFC 8785 (fixed order of keys, one
  way to write a number, UTF-8). Files that came from elsewhere are never rewritten.
- **The same content gives the same fingerprint, not always the same ZIP.** Two programs may deflate
  the same bytes differently. So the fingerprint of a part is the SHA-256 of the RFC 8785 form of
  `{entry name: its sha256}`, over all entries but `manifest.json`, `preview.png` and `results/`.
  One program packing twice also gives the same ZIP: entries after the manifest in order of their
  names, dated 1980-01-01 00:00.

## How things are written

- **Units:** mm and degrees, roughness in µm. The key says the unit, and whether a number is a
  diameter or a radius: `diameter_mm`, `radius_mm`, `max_um`. An inch drawing is converted
  (1 in = 25.4 mm); the original file stays, and `as_written` keeps the text for people.
- **Axes:** ISO 841. Every part has one frame: z along its axis, positive away from the chuck of the
  first clamping; z = 0 at the finished front face; x marks the angle 0. Everything in
  the record is in this frame.
- **Other frames** (a drawing, a scan, a clamping) carry `part_frame`: where the frame of the part lies in
  *their* coordinates, as origin and two unit vectors. `y = z × x`, and a point `(x, y, z)` of the
  part is `origin + x·x_axis + y·y_axis + z·z_axis` there. It is always this way round.
- **Nothing is not written.** No `null`, no empty list, no empty text, no default. What is missing
  is unknown or not wanted, as the schema says for each key.
- **Time:** RFC 3339 in UTC, whole seconds, `Z`.
- **Words** are those of ISO 14649, ISO 10303, ISO 1101, ISO 13399 and ISO 23952 where they have one
  ([table](why.md#words)).

## IDs

Surfaces, requirements, designs, tools, decisions, steps, jobs, pieces, runs, inspections and
measurements have an ID: a UUID (RFC 9562) in lower case. It is the key under which the thing is
stored, so nothing can be there twice, and no two things in a file share one.

An ID is given once. It means nothing and is never calculated again. A program may make the first
IDs out of the file it imports (UUID version 5), so that a test repeats; a reader must
not count on it.

## Designs

`designs` holds the states of the wanted shape, oldest to newest joined by `replaces`. Exactly one is
replaced by no other, and that is the one that counts. There are two kinds.

**`file`**: a drawing as it came, in `design/`. It is never changed. Its surfaces are found in it
and remembered in `surfaces` (next section).

**`profile`**: an outline that can be edited, from a template, a scan or an imported part. It is one
closed loop of pieces: from the front face over the outside to the back face, then
through the bores back to the front.

| Piece | Says |
|---|---|
| `face` | `z_mm` |
| `cylinder` | `diameter_mm` |
| `cone` | two places it goes through |
| `chamfer` | `width_mm` along the cylinder, `angle_deg` against the axis; between a cylinder and a face |
| `round` | `radius_mm`; touches both neighbours |
| `axis` | the loop runs along the axis: behind a solid end, in front of the bottom of a blind bore |
| `unseen` | the two places between which nobody knows the shape |

**A piece says only what it is itself. Where it ends follows from its neighbours:** two of them
end where their lines cross, and a chamfer or radius takes its share from that corner. To make a seat
smaller, one number changes; the shoulder beside it grows and the chamfer stays. An `unseen` piece
reaches its neighbours with its two places. Refused:
neighbours that never cross or reach each other, a chamfer or radius that does not fit, an outline beyond the axis, a loop
that runs the wrong way round (its volume is negative).

Each piece names its surface and where its size comes from (`drawing`, `typed`, `template`,
`measured`). A groove is three pieces. That they are a groove is recognised, so it is a
result.

## Surfaces

A surface has an ID, a name for people, and no size of its own. In a profile the piece *is* the
surface. In a drawing, a scan or a program it has to be found, and `seen` says for each of them:

| Key | Says |
|---|---|
| `state` | `certain`; `check`: two fit equally well, or none fits well, and no program is released until a person has said which; `gone` |
| `shape` | what it looked like there, in the frame of the part |
| `evidence` | why it was taken for this surface: `face_name` or `uuid` in the drawing, `shape`, or `person` |

So recognising can get better without touching a saved file: the ID stays and only evidence is
added. Where there is no drawing, a surface is as it was last seen: in the latest scan or run by its
time, and where no time is known in a scan rather than a job. A surface that is split or
merged gets new IDs, joined to the old ones by `replaces`.

## Requirements

What is wanted: `size`, `thread`, `finish`, `edge`, `geometric`, `datum`, `purpose`, `keep` and
`general_tolerance`.

- `constrains` ties it to one surface or several (a length has two). Without a link it is for the
  whole part, and gives way on a surface that has one of the same kind itself.
- It also holds for surfaces that replaced the one it was given to: a groove cut into an h6 seat
  leaves two surfaces with h6.
- The nominal size is the one the design has. `nominal_mm` is there only if the drawing names
  another size than it draws.
- `since` and `until` name designs: it holds from the first and no longer for the second. A changed
  tolerance is a new requirement beside the old one.
- **On a part that exists** (`making.stock.kind` is `part`), every surface whose piece or shape is the
  same as before is to be kept as it is, without being written.

## Making

`making` has what a person decided, and only that: the stock, the machine, tools, and `choices`
such as another feed for one operation on one surface (linked by `steers`). What a program chose
itself is a result.

Tools are described by their ISO 1832 and ISO 5608 codes and by values under their ISO 13399
symbols (`RE`, `KAPR`). Whatever else a program knows of its machine and tools goes into
`resources/` in its own format. Who cannot read that chooses machine and tools again; the part is
not lost.

## Pieces, runs, inspections, measurements

- A **piece** is one part of metal. One record can have many.
- A **run** is one program of a job on one piece: `origin` `machine` or `simulated`, how it ended,
  the last step finished.
- An **inspection** is one occasion of measuring: on which piece, after which run, with what, what it
  wrote, and the stretches where nothing was seen.
- A **measurement** is one result of it, tied by `measures` to a surface (to two for a length) or to a
  geometrical tolerance. It has a value with its expanded uncertainty and coverage factor (JCGM
  100:2008), or `passed` for a gauge, or why there is none. All are kept, and none replaces a
  wanted size.

Only an inspection whose `origin` is `measured` proves anything.

What is required, expected and measured is in three places that cannot be mixed up: requirements,
jobs (`expected`), measurements. Whether a part is good is worked out from them
(ISO 14253-1) and not stored.

## Links

A fact is stored once. Where a thing belongs to exactly one other for good, it names it in a field
(a run its piece). Every other relation is in `links`, in one direction, from the later thing to
the earlier, so adding something never changes what is there. The list is closed:

| Kind | From | To |
|---|---|---|
| `constrains` | requirement | surface |
| `refers_to` | geometrical tolerance | datum, with its `order` |
| `steers` | choice | surface |
| `replaces` | design, surface | design, surface |
| `comes_from` | design | inspection, job |
| `measures` | measurement | surface, geometrical tolerance |

They are sorted by kind, from, to.

## The job file, version 3

`.intuijob` is the checked program for one run, and the screen of the machine reads it without an
`.intui` file. How IntuiCAM writes it and what the machine screen does with it: [job-handoff.md](../job-handoff.md).

| New in version 3 | Why |
|---|---|
| `steps`, each with its tool and `made_from` | says what made a surface, and when it is out of date |
| `lines`: from, to, step, `finishes`, `roughs` | the program line leads to the surface. Counted from 1 in the file, as LinuxCNC's `motion_line` does |
| `surfaces`: shape, `wanted` with limits, `expected` | what the screen shows; a copy as it was when the job was made |
| `setups` hold `programs` | a clamping with two programs was written twice |
| `part_frame` in place of a number for "turned round" | one rule for every clamping |
| `programmed_point` in place of LinuxCNC's tool orientation 0 to 9 | the same for every controller |
| `origin`: `planned` or `foreign` | programs that came from elsewhere |

A line can serve no surface: one that breaks a sharp edge makes none that the drawing has. `finishes`
means that the line passes over the final shape, `roughs` that it only comes near it.

`dialect` and `work_offset` are the only words of a controller, and they describe the program.
Since jobs that were run are facts, version 3 of the job file is fixed together with version 1 of `.intui`.

## Out of date

A step lists under `made_from` every fact it was made from, with a fingerprint. To find out
whether it still holds, a reader makes the same list again and compares. **A fingerprint that differs, one
that is gone and one that is new all make the step out of date.** The list of a step is:

1. the surfaces its lines finish or rough,
2. the requirements that hold for those, those for the whole part among them, and the datums they refer to,
3. the choices on those surfaces or on none, for its operation or for none,
4. `material`, `stock` and `machine`, where the record has them.

The fingerprint is `sha256:` and the SHA-256 of the RFC 8785 form of

- a surface: its shape in the design that counts. For a profile that is worked out in the
  words of `shape`, rounded to 10⁻⁶;
- a requirement or a choice: `{"fact": it, "links": [those that start at it]}`, without
  `name`, `as_written` and `until`;
- `material`, `stock`, `machine`: the value.

This says which steps to plan again. The program is always checked as a whole.

## Room to grow

- `kind` and `operation` are open. A kind this format does not have is written `extension:kind`, such as
  `milling:flat`. Any object can also carry `extensions`, by extension name.
- The manifest lists extensions as glTF 2.0 does: `extensions_used` names all of them,
  `extensions_required` those without which the file must not be worked with.
- A reader that does not know a used extension **keeps it when it saves, and says so where it matters**:
  a surface of an unknown kind is listed as one it cannot make, never left out.
- It refuses a file that requires an extension it does not know.
- A key that is in neither the schema nor `extensions` is an error, so that a slip of the
  pen cannot turn into a second dialect.
- The version changes only when something that is there changes its meaning.

**`milling`** ([schema](extensions/milling.schema.json)) is the first one: a flat (`milling:flat`) and a
hole beside the axis or across it (`milling:hole`).

**`turning`** ([schema](extensions/turning.schema.json)) has what turning needs and the standards have no
word for:

- operations without an entity in ISO 14649-12: `turning:back_turning` (towards the tailstock),
  `turning:rest_boring` (what the nose of the first bar left) and `turning:face_grooving`, which a choice for
  all surfaces has to tell from `grooving_finish`;
- on a choice for `contouring_rough`, `"extensions": {"turning": {"roughing": "transverse"}}`: passes across the
  axis;
- the requirements `turning:chamfer` and `turning:round`: an edge to cut that the drawing does not show, tied
  by `constrains` to the two surfaces that meet there. In a profile it is a piece instead.

What an extension described here adds is checked like the rest: its kinds against its schema, its operations
and what stands under `extensions` against `$defs/operation` and `$defs/extension` in it.

## Check a file

```
pip install jsonschema rfc8785
python3 scripts/format/intui_format.py check docs/format/examples/1-collar-shaft
python3 scripts/format/intui_format.py ask   docs/format/examples/1-collar-shaft
python3 scripts/format/intui_format.py pack  docs/format/examples/1-collar-shaft collar.intui
```

`check` also tests what a schema cannot say: that every link leads somewhere it may, that each outline
closes, that programs are the ones that were checked.

## The six examples

![The six example parts](../images/format/six-parts.png)

| | Part | Tries |
|---|---|---|
| 1 | collar shaft, STEP with tolerances | two equal diameters, only one of them for the bearing; a run and a scan |
| 2 | bearing shaft, cut from two sides | two clampings, a thread, a datum, a job not run yet |
| 3 | scanned shaft without a drawing | an outline from a scan, a stretch nobody saw, one seat made smaller |
| 4 | somebody else's program without a drawing | surfaces known only from what the program cuts |
| 5 | shaft with a flat and a cross hole | an extension the reader does not know |
| 6 | part drawn in inches, made, scanned, then changed | a seat split by a new groove, one tolerance narrowed, old results |

The programs of 1, 2, 3, 5 and 6 are IntuiCAM's own output; the one of 4 was written by hand to look like an old one.
The maps from lines to surfaces were calculated by a throw-away script from the tool outline and the shape, before `intuicam-nc::surface_map` did it (#755), which is stricter in corners and at the tip of a drill.
No part has been cut. The scans are simulated (1, 3) or calculated from known sizes (6), and the
micrometer reading in 4 is made up.

## When version 1 is fixed

When all of this holds (#767):

- the 14 steps of #764 run,
- the 45 real test parts are saved, opened and saved again without a change,
- a second reader, written from this description alone in another language, gives the same answers,
- one real part has been cut and measured (IntuiDATHE #46).

`intui_format.py` is not that second reader: it was written together with the format.
