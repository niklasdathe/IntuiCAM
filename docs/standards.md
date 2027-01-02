# Standards map

Which standard governs which part of IntuiCAM. ✔ = followed in code, ○ = planned.

| Topic | Standard | Where | |
|---|---|---|---|
| Machine axes and directions | ISO 841:2001 / DIN 66217 | lathe frame, `intuicam-geom` | ✔ |
| Tool angles (κr, εr, κr', rε) | ISO 3002-1 | `intuicam-tooling::tool` | ✔ |
| Cutting-tool data symbols (`KAPR`, `EPSR`, `RE`, `L`, `CW`) | ISO 13399 | tool library fields | ✔ names; ○ full ISO 13399 / GTC exchange |
| Indexable insert designation | ISO 1832 | `iso.rs` | ✔ |
| Toolholder designation | ISO 5608 | `iso.rs` | ✔ |
| Boring bar designation | ISO 6261 | `iso.rs` | ○ |
| Morse taper toolholders & arbors | DIN 228-1 / ISO 296 | `drill_holder.rs` | ✔ MT0–MT6 dimensions & taper ratios |
| ER collet chucks & Form D clamping nuts | ISO 15488:2003 / DIN 6499 | `drill_holder.rs`, `library.rs` | ✔ ER11–ER40 collets & nut ODs; ○ nut axial lengths unverified |
| Workpiece material groups | ISO 513 (main groups), VDI 3323 (groups 1–41) | `material.rs` | ✔ |
| Material names / numbers | EN 10027-1/-2, EN 573-3 (Al), EN 1982/12164 (Cu) | `material.rs` | ✔ |
| Bar stock sizes | EN 10060 (hot rolled), EN 10278 (bright), tubes | `stock.rs`, `workholding.rs` | ✔ partly verified; ✔ hex swept/inscribed & tube ID geometry |
| Workholding & centrifugal clamping | DIN EN 1550 / ISO 16156, VDI 3106 | `workholding.rs`, `plan.rs`, `multi_setup.rs` | ✔ EN 1550 residual floor; ✔ VDI 3106:2004-04 clause 2 friction, slip, tipping and safety factors; ○ collet friction unverified |
| General tolerances | ISO 2768-1:1989 (draft successor ISO/DIS 2768:2025) | `tolerance.rs`, `Quality` | ✔ verified |
| Limits and fits, IT grades | ISO 286-1/-2 | `tolerance.rs`, `fits.rs` | ✔ IT1–IT18 verified; ✔ fundamental deviations a–h, js, k–u and A–H, JS, K–U up to 500 mm (ISO 286-1 Tables 2–5, 4.3.2.5), verified against ISO 286-2; ✔ classes for general use (4.4, Figures 10, 11) offered in the app; ✔ toleranced cylinders finished to the middle of the zone; ○ cd, ef, fg, j, v–zc |
| Surface texture | ISO 21920-1/-2 (Ra), ISO 1302 N-grades | `tolerance.rs`, `Quality` | ✔ |
| Turning features, workingsteps | ISO 14649-12:2005(E) (STEP-NC) | `intuicam-analysis::features`, `plan.rs`, `stepnc.rs` | ✔ verified against Annex A EXPRESS schema, Annex D/E examples |
| Turning tools in STEP-NC | ISO 14649-121:2005(E) | `stepnc.rs` | ✔ verified against Annex A EXPRESS schema |
| Edges of undefined shape (edge breaks) | ISO 13715:2019 | `intuicam-analysis::edges`, default `−0.1 / −0.3` (0.2 mm break) on every sharp edge; chamfers (`0.5 × 45°`) and roundovers (`R0.5`) in ISO 129-1 notation as defined edges | ✔ applied; ○ values unverified against the standard's text |
| Chamfer dimensioning (`0.5 × 45°`) | ISO 129-1 | `ChamferRequest::designation`; `C0.5` input as in JIS B 0001 | ✔ notation |
| Undercuts | DIN 509 (forms E, F) | feature recognition | ○ |
| Thread run-outs / undercuts | DIN 76-1 | feature recognition, threading | ○ |
| Metric threads | ISO 68-1 (profile), DIN 13-1 (h3, d3), ISO 261 (pitches), ISO 965-1 (designation, g/G/h/H deviations, tolerance grades) | `intuicam-tooling::thread` | ✔ profile; ✔ ISO 261 pitches up to 100 mm (DIN ISO 261:1999-11 Table 2); ✔ ISO 965-1 g/G deviations (DIN ISO 965-1:2026-09 Table 1); ✔ tolerance grades 3 to 9 (Td, TD1, Td2, TD2), cut to the middle; ○ their values are from ISO 965-1:1998 (IS 14962-1:2001), unverified against DIN ISO 965-1:2026-09 |
| Centre holes | ISO 6411 / DIN 332 | form A: `intuicam-tooling::centre`, centre drilling for a tailstock centre (`intuicam-cam::centre`) | ✔ designation and form A applied; ○ sizes from IS 2473:1975, unverified against ISO 6411; ○ forms B, R |
| G-code | ISO 6983-1 / DIN 66025 | `intuicam-post` | ○ |
| File of a part (`.intui`, draft) | ISO/IEC 21320-1:2015 (ZIP), RFC 8785 (JSON), RFC 9562 (UUID), JSON Schema 2020-12; words of ISO 14649, ISO 10303, ISO 23952 | `docs/format/`, `intui-model` | ✔ record and job file; ○ ZIP (#757); words **unverified** |
| CAD exchange | ISO 10303-21 (Part 21), AP203/AP214/AP242 | `intuicam-io` via solidcore-step | ○; ✔ AP242 semantic PMI: ISO 286 classes on diameters (`limits_and_fits`, CAx-IF PMI practice 5.2.5) |
| Which face is which after a change | ISO 10303-242 UUIDs, as in MBx-IF *Recommended Practices for Persistent IDs* 1.7, 4.3.2; comparison of shapes: no standard, rules are ours | `intuicam-analysis::identity`, `intuicam-io::pmi` | ✔ names of SolidCraft, UUIDs, shapes; ○ `UUID_RELATIONSHIP` (splits) |
| 3D mouse: axes and their directions | USB HID Usage Tables 1.1, §4.2 | `intuicam-app::spacemouse`, `intuicam-view::view3d::Cap` | ✔ |
| Technical drawings: principles, lines, views and sections | ISO 128-1:2020, ISO 128-2:2022, ISO 128-3:2022 | `intuicam-drawing` | ✔ lines (128-2 clauses 4 to 6 checked); ✔ view and half section, ○ 128-3 **unverified** |
| Dimensioning and tolerance indication on drawings | ISO 129-1:2018, ISO 14405-1, ISO 8015 | drawing export | ○ |
| Geometrical tolerancing, datums | ISO 1101:2017, ISO 5459:2024, ISO 7083 | AP242 PMI (`intuicam-io::pmi`), `intuicam-project::gdt`, `intuicam-report` | ✔ read from PMI (compared with NIST's drawings); ○ evaluation and frames **unverified** against the texts, drawing export |
| Roundness, cylindricity | ISO 12181-1/-2, ISO 12180-1/-2 | `intuicam-project::gdt` | ○ **unverified**; unfiltered, peak to valley about the least-squares circle |
| Surface texture indication | ISO 21920-1:2021 (replaces ISO 1302:2002) | drawing export | ○ |
| Title block, sheets, scales, lettering, projection | ISO 7200:2004, ISO 5457:1999 + Amd 1:2010, ISO 5455:1979, ISO 3098, ISO 5456-2:1996 | `intuicam-drawing` | ✔ checked against the publisher's previews; ○ proportions of the projection symbol (5456-2 Annex A) **unverified** |
| Thread representation on drawings | ISO 6410-1:1993 §3.2 | `intuicam-drawing` | ✔ checked against the publisher's preview; ○ ISO 6410-3 |
| Measurement report: contents | ISO/IEC 17025:2017 §7.8.2, §7.8.3, §7.8.6 (read from public summaries) | `intuicam-report` | ✔ contents; not an accreditation |
| Measurement report: decisions | ISO 14253-1:2017 §5.2–5.4 | `ToleranceZone::evaluate`, `intuicam-project::scan`, `intuicam-report` | ✔ rule; ○ the scanner's uncertainty is incomplete (IntuiSCAN#83) |
| Meaning of a size (two-point size by default) | ISO 14405-1:2025 §6.2, ISO 8015 | `intuicam-project::scan` | ✔ bounded from the radii; from the form where the scanner gives it |
| Measurement report: drawing, sheet, title block | ISO 128-2:2022, ISO 128-3:2022 and ISO 129-1:2018 (checked), ISO 5455, ISO 5457, ISO 6410-1 (unverified against the texts), ISO 7200:2004 Tables 1–3, §6; lettering ISO 3098-1:1974 Table 2 and ISO 3098-2:2000 clause 4 (type B, vertical; checked) | `intuicam-report` | ✔ applied |
