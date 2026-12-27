# Measured profiles from IntuiSCAN

IntuiSCAN, the optical profile scanner of the toolchain, measures the outside of a turned
part and writes `profile-v1.json`
([format](https://github.com/niklasdathe/IntuiSCAN/blob/main/docs/formats/edges-v1.md)).
IntuiCAM reads that file and compares it with the planned part:

```
intuicam compare-scan part.step --profile profile.json --fit "Ø20 h6" --svg scan.svg
```

![Simulated scan of the collar shaft beside the plan](images/scan/collar_shaft.png)

*Simulated scan, no scanner has been built: the Ø20 in front of the groove was made 12 µm
too large on purpose.*

In the app, open the file in the **Scan** tab or drop it on the window: the same comparison,
with every sample readable under the pointer. It follows the settings, so changing a fit
judges the scan again.

![The Scan tab with the simulated scan](images/scan/app_scan_tab.png)

It takes the options of `plan` that shape the part, and `--report` writes every sample as
JSON. From code: `Job::compare_scan` (`intuicam-project::scan`).

## What is compared

- **The contour.** Each sample's measured diameter, minus the planned one at the same `z`.
  The planned contour is the drawing with its edges finished, in the frame of the first
  setup: work zero on the finished front face, `z` per ISO 841.
- **The outside diameters and grooves.** Each against its ISO 286 class or drawing limits,
  else the general tolerance (ISO 2768-1), by the decision rules of ISO 14253-1:2017 with
  the sample's own expanded uncertainty: *in tolerance*, *not proved*, *out of tolerance* or
  *not measured*. The worst sample decides. The report says how much of the length was
  measured, because the decision covers only that.

A size on a drawing means every local (two-point) diameter, unless a modifier says otherwise
(ISO 14405-1). The profile has only the mean, smallest and largest radius of each section.
So a diameter is *out of tolerance* when a section's mean is proved outside, and *in
tolerance* only when twice the smallest and twice the largest radius are proved inside.
Where a section was seen from enough angles, the file gives its form, and the local diameters are bounded
without the run-out in the chuck. Elsewhere the radii include it, so a good diameter with a
tight tolerance can stay *not proved*.

- **Geometrical tolerances.** Those of the imported model, see below.

For a printable report of the whole part, see [measurement-report.md](measurement-report.md).

Exit status: 0 when every outside diameter and geometrical tolerance is in tolerance, 3 when
one is not proved or not measured, 4 when one is out of tolerance, 1 on an error.

## Geometrical tolerances

They come with the part: a STEP AP242 file carries tolerance frames and datums as semantic
PMI, linked to the faces they are on. In SolidCraft they are annotations, exported with
`file.export_step` and `pmi: true`. They are kept in the project file. There is no other way
to enter them yet.

![A part with geometrical tolerances, judged on a simulated scan](images/report/gdt-1.png)

*Simulated scan. The front Ø20 was put 5 µm off the axis of datum A and given three lobes of
2 µm on purpose.*

| Tolerance on an outside cylinder | What the scan says |
|---|---|
| coaxiality, concentricity | twice the largest distance of a section's centre from the datum axis |
| roundness | upper bound: the height of the form; lower bound: that height without its noise, over 1 + 4/π |
| circular run-out | upper bound: twice the distance from the datum axis plus the form; lower bound: π/2 times the distance |
| total run-out | the same over all sections together, with their sizes |
| cylindricity | as total run-out, about the cylinder's own axis |

It conforms when the upper bound plus its uncertainty is inside, and does not when the lower
bound less its own is outside. The derivation is in `intuicam-project::gdt`.

- **Stop for form.** While the carriage moves, a section is seen from about a dozen angles.
  Roundness, run-out and cylindricity conform only with at least two sections seen from 105
  angles (15 waves per turn, 7 points each; ISO 12181-2, **unverified**), so the carriage has
  to stop there for some turns. The centre of a section needs no stop. `intuicam scan-stops`
  plans these stops, see below.
- **The Z slide.** Total run-out and cylindricity compare radii along the part. They stay
  *not proved* while the scanner's uncertainty leaves out the straightness of the slide.
- **The datum axis** is the least-squares line through the centres of the sections, not the
  axis of the associated cylinder of ISO 5459. Common datums (`A-B`) work; systems of several
  datums (`A | B`) are not evaluated.
- **The spindle's error motion** is part of every value, and nothing is filtered.
- **Not measured, with the reason:** tolerances on end faces, cones and bores, position,
  orientation and profile tolerances, and modifiers other than maximum and least material.
  With those two the scan can only prove that a tolerance is kept without them.
- **A tolerance over a tenth of the diameter** is not judged: Open CASCADE writes
  millimetre values with the unit metre, which makes them 1000 times too large.

## Where the scan has to stop

```
intuicam scan-stops part.step --back-limit -55 --report stops.json
```

lists the places for the part's roundness, cylindricity and run-out tolerances: three on each
of their outside cylinders and on their datums, as far apart as steps, threads and the chuck
(`--back-limit`) allow. The scan needs two; the third is there for one that the scanner flags.
A tolerance it cannot serve is named with the reason. From code: `Job::scan_stops`
(`intuicam-project::scan_stops`).

![The planned stops on the collar shaft, and what a simulated scan with them proves](images/scan/scan_stops.png)

*Simulated scan.*

It also gives the spindle speed and the number of frames. At most speeds the frames soon see
the same angles again: at 600 /min and 125 frames/s only 25 different ones, however long the
stop. The speed is chosen so that few frames see every angle, with ±0.03 % for the spindle.
No speed allows for much more than that. So the scan must not go on after a fixed time: it
has to stay until the spindle encoder shows no gap wider than `max_gap_rad`, and change the
speed a little when the gaps do not close. IntuiGUI will run the scan (its issue #75); nothing
does so yet.

## What is left out, and counted

| Left out | Why |
|---|---|
| flagged by the scanner | any flag bit, known or not, marks the sample unreliable |
| a value missing | the scanner writes `null` for what it could not compute |
| next to a step | the planned radius changes by more than 20 µm within one sample spacing |
| on a thread | its silhouette is not its size (ISO 965-1 gives the pitch diameter) |
| off the part | in front of the front face or behind the back face |

Bores are out of the scanner's sight and are never judged. Lengths and shoulder positions
are not judged either: the format gives no uncertainty for `z`.

## How far to trust a decision

The report, the picture and the JSON say whether the scan was simulated, came from the
scanner, or does not say (files before IntuiSCAN #84).

The decisions are only as good as the uncertainty in the file. The report lists what it
leaves out (the file's `u95_excludes`):

- the straightness of the Z slide, unless the profile was made with
  `intuiscan profile --guideway`, which adds a term that grows with the distance from the
  datum. Without it the simulated scan above was 3.8 µm off at 60 mm with 3.4 µm stated;
- drift since the datum was measured;
- the surface finish. The scanner reads the mean line of the feed marks, a micrometer their
  peaks: about 5.2·Ra more on the diameter, 8.3 µm at Ra 1.6 (IntuiSCAN's simulation). When
  the profile was made with `intuiscan profile --surface-ra`, IntuiCAM adds that offset to
  every diameter and its uncertainty to every sample, and says so.

A file that does not list them contains none of these. Nothing here has met a real scan yet.

## No corrections

A scan changes nothing: no offset, plan or program. The format forbids automatic machine
corrections from flagged samples and keeps them off altogether while the scanner prototype
is being validated.
