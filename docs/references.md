# Test references

Each algorithm and data table and the authority its tests are checked against.

| Area | Reference | Status |
|---|---|---|
| Insert codes (`iso.rs`) | ISO 1832:2017 designation examples, manufacturer catalogue codes | in tests |
| Holder codes (`iso.rs`) | ISO 5608:2012 style letters and approach angles | in tests |
| Material groups / `kc1.1`, `mc` | ISO 513:2012; Kienzle law per Sandvik formula sheet | law in tests; **table values unverified**: check against Sandvik CMC, ISCAR "Materials group" table or König–Klocke |
| Theoretical roughness | `Ra ≈ f²/(32·rε)` (Shaw, *Metal Cutting Principles*; ISO 4287 Ra definition) | in tests |
| Cutting power, chip thickness, spindle speed | Sandvik turning formulas: `Pc = vc·ap·fn·kc/60000`, `hm = fn·sin κr`, `n = 1000·vc/(π·D)` | in tests |
| Revolved meshes, volumes | Pappus–Guldinus theorem, closed form | in tests |
| Bar diameters (`stock.rs`) | EN 10060:2003 Table 1 | 10–19 and 110–165 mm checked against an excerpt; **rest unverified** |
| Feature recognition | ISO 14649-12 entity names; analytic construction drawings | in tests |
| Profile extraction | analytic sections revolved to meshes; later: STEP files from NIST CAx-IF / ISO 10303 test suites | partial |
| Axis detection | analytic solids of revolution; boxes as negatives | in tests |
| Roughing / finishing toolpaths | LinuxCNC G71/G70 output on the same profile (differential) | to do |
| G-code syntax | ISO 6983-1, LinuxCNC and Fanuc manuals; parse back with LinuxCNC `rs274` | to do |
