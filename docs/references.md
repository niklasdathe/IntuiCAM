# Test references

Each algorithm and data table and the authority its tests are checked against.

| Area | Reference | Status |
|---|---|---|
| Insert codes (`iso.rs`) | ISO 1832:2017 designation examples, manufacturer catalogue codes | in tests |
| Holder codes (`iso.rs`) | ISO 5608:2012 style letters and approach angles | in tests |
| Material groups / `kc1.1`, `mc` | ISO 513:2012; Kienzle law per Sandvik formula sheet | law in tests; **table values unverified**: check against Sandvik CMC, ISCAR "Materials group" table or König–Klocke |
| Theoretical roughness | `Ra ≈ f²/(32·rε)` (Sandvik formula sheet; Shaw, *Metal Cutting Principles*; Ra per ISO 21920-2) | in tests |
| Cutting power, chip thickness, spindle speed | Sandvik turning formulas: `Pc = vc·ap·fn·kc/60000`, `hm = fn·sin κr`, `n = 1000·vc/(π·D)` | in tests |
| Revolved meshes, volumes | Pappus–Guldinus theorem, closed form | in tests |
| Tool angles (`tool.rs`) | ISO 3002-1 κr, εr, κr' with ISO 5608 / ISO 1832 letter values | in tests |
| General tolerances | DIN ISO 2768-1:1991-06 Tables 1–3 (checked against the standard); ISO/DIS 2768:2025 Tables 1–2 (same values, no chamfer table) | **verified** |
| IT grades | DIN EN ISO 286-1:2019-09 Table 1, IT01–IT18 up to 3150 mm, generated from the standard's text; checked with its Note 2 (×10 every fifth grade) | **verified** |
| Roughness grades | ISO 1302 N1–N12 | in tests |
| Bar diameters (`stock.rs`) | EN 10060:2003 Table 1 | 10–19 and 110–165 mm checked against an excerpt; **rest unverified** |
| Feature recognition | ISO 14649-12 entity names; analytic construction drawings | in tests |
| Profile extraction | analytic sections revolved to meshes; later: STEP files from NIST CAx-IF / ISO 10303 test suites | partial |
| Axis detection | analytic solids of revolution; boxes as negatives | in tests |
| Configuration space | Minkowski sum of rectangles; Steiner formula for the area of `M ⊕ disc` | in tests |
| Roughing levels | G71 semantics (LinuxCNC G71, Fanuc G71 type I): equal steps ≤ D | in tests |
| Finishing contour | offset of a cylinder by rε is exact | in tests |
| Material left by every operation | closed form for a radius `r` in an inside corner of angle α: `A = r²·(cot(α/2) − (π−α)/2)` (`tests/operations.rs`, `tests/plan.rs`) | in tests |
| Drilling depth | drill point length `r / tan(σ/2)` (ISO 5419 point angle) | in tests |
| Parting off | kerf = blade width; part separates (Sandvik parting and grooving guide) | in tests |
| Operation order | common turning practice (Sandvik Coromant, *Metal Cutting Technology*) | in tests |
| Operation names | ISO 14649-121 / -11 entity names (`contouring_rough`, `cutting_in`, ...) | **unverified**: names as best known, check against the standard's text |
| Peck drilling | "no pecking up to 3×D, then every 1.5×D" | **rule of thumb, unverified**: find a manufacturer recommendation |
| Roughing / finishing toolpaths | LinuxCNC G71/G70 output on the same profile (differential) | to do |
| G-code syntax | ISO 6983-1, LinuxCNC and Fanuc manuals; parse back with LinuxCNC `rs274` | to do |
