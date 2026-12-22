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
Those radii include the run-out in the chuck, so a good diameter with a tight tolerance can
stay *not proved* until the scanner gives two-point diameters
([IntuiSCAN#87](https://github.com/niklasdathe/IntuiSCAN/issues/87)).

For a printable report of the whole part, see [measurement-report.md](measurement-report.md).

Exit status: 0 when every outside diameter is in tolerance, 3 when one is not proved or not
measured, 4 when one is out of tolerance, 1 on an error.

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
