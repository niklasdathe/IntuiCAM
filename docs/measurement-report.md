# Measurement report

`intuicam measurement-report` writes a PDF report of a turned part from the profile IntuiSCAN
measured on it ([scan-profile.md](scan-profile.md)):

```
intuicam measurement-report part.step --profile part-0001.json --fit "Ø20 h6" --header report.toml
```

![First page of a report](images/report/page-1.png)

*Simulated scan: no scanner has been built. The front Ø20 was made 12 µm too large on
purpose, and the 30 mm length "measured by hand" is made up.*

Page 1 shows the part with its numbered sizes and their results. The pages after it list
every characteristic with limits, result, uncertainty and decision, then how it was measured
and what limits the report.

## One for every part

```
intuicam measurement-report part.step --watch scans/ --header report.toml
```

This writes a report beside every profile that arrives in `scans/`, until stopped. The
profile's file name becomes the serial number. `--once` stops when all have their report.

## Geometrical tolerances

Tolerance frames and datums of the imported STEP AP242 file are in the drawing and in the
list, each with its result ([scan-profile.md](scan-profile.md#geometrical-tolerances)):

![Report of a part with geometrical tolerances](images/report/gdt-1.png)

*Simulated scan.* `≤` marks an upper bound; the list gives the lower one too. Those on faces
the scanner does not see are listed as not measured, and `--hand` can fill them in.

## Who, when and where

`--header` is a TOML file. Everything in it is optional; what is left out reads "not given",
and the report lists what the standards would require.

```toml
owner = "Workshop, Street 1, 12345 Town"   # who issues the report
customer = "Name, contact"
creator = "Name"
approved_by = "Name"
drawing = "INT-0001"
revision = "A"
order = "4711"
place = "Workshop"
scanner = "IntuiSCAN no. 1"
measured_on = "2026-12-21"
temperature_c = 20.5
remarks = ""
```

`number` and `issued` are filled in when missing (from the time and the profile's name).

## What the scanner cannot see

Bores, threads and roughness stay *not measured*; so do lengths unless the scan states its
uncertainty along the axis and shows both faces. With them the part is never
declared conforming. `--hand` adds what was measured by hand:

```json
[
  {"characteristic": 9, "nominal": 30, "readings": [30.02, 30.03], "uncertainty": 0.03, "instrument": "caliper 7"},
  {"characteristic": 12, "nominal": 24, "gauge_passed": true, "instrument": "gauge M24x1.5-6H"}
]
```

The numbers are those of the report; they depend on the drawing only. `nominal` is checked,
so a result cannot land on the wrong size after the drawing changed.

## Standards

No single standard fixes a measurement report. These govern its parts:

| Part | Standard | State |
|---|---|---|
| contents | ISO/IEC 17025:2017 §7.8 | followed; this is not an accreditation |
| decision rule | ISO 14253-1:2017 §5.2–5.4 | followed, but the scanner's uncertainty is not complete; the report lists what it leaves out ([scan-profile.md](scan-profile.md)) |
| meaning of a size | ISO 14405-1, ISO 8015 | two-point sizes, bounded from the measured radii |
| geometrical tolerances, datums | ISO 1101:2017, ISO 5459, ISO 7083 | frames and symbols applied, **unverified** against the texts; the datum axis is a least-squares line |
| limits | ISO 286-1/-2, ISO 2768-1 | followed |
| title block | ISO 7200:2004 | all mandatory fields, 180 mm wide |
| drawing | ISO 128-2:2022, 128-3:2022, 129-1:2018 | applied and checked against the texts (DIN EN ISO editions of 2022 to 2024) |
| lettering of drawing and title block | ISO 3098-1:1974 Table 2, ISO 3098-2:2000 clause 4 | type B, vertical, 2.5 and 1.8 mm high; checked against the publisher's previews. Characters the standard does not show are drawn on the same grid; a word with a letter that is missing is in Roboto, like text and tables |
| sheet, scale, threads | ISO 5457, 5455, 6410-1 | applied, **unverified** against the texts |

Not listed and not checked: chamfers, radii, cones, edge breaks, and geometrical tolerances
the imported model does not have. The report is not an inspection certificate to EN 10204.

## German

`Report::to_pdf_in(Language::German)` prints the report in German: its texts, the material and
the methods. What somebody wrote (header, part name, remarks, the scanner's warnings) stays as
written, and the title block names the language (ISO 7200 Table 3).

The German of this and of every other sentence IntuiCAM says (findings, errors, names of
surfaces and materials) stands in `crates/intuicam-words/po/de.po`. An app shows a sentence
with `Language::German.say(text)`; program headers and job files stay English. A new text in
the source needs its German there: the test `sources` names what is missing.

![The report of a simulated scan in German](images/measurement-report-german.png)
