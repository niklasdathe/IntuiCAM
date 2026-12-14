# Model files

| File | Source | Licence |
|---|---|---|
| `collar_shaft.step` | Generated: the collar shaft of `intuicam_cam::samples::collar_shaft_section` (its drawing) revolved in the solidcore kernel and written as AP242 by solidcore-step. Regenerate with `cargo run -p intuicam-io --example write_sample`. | same as this repository |
| `threaded_sleeve.step` | Generated in the same way from `intuicam_cam::samples::threaded_sleeve_section`: a Ø36 × 30 sleeve with a Ø22.376 bore (D1 of M24×1.5, ISO 724) and a 3 mm undercut. Its volume matches Pappus's value within the mesh bound (`intuicam-io/tests/step.rs`). | same as this repository |
| `three_jaw_chuck.step` | Already in the repository before the Rust rewrite; exported by Autodesk Translation Framework v14.10 through ST-Developer v20.1 (AP214), per its header. | as the repository; origin of the model not recorded |
| `showcase_shaft.step` | Generated: `intuicam_cam::samples::showcase_shaft_section` revolved in the solidcore kernel (`cargo run -p intuicam-project --example write_showcase -- step <dir>`), then `Ø20 h6` added as AP242 semantic PMI by Open CASCADE's XDE GD&T writer (`tests/reference/step/write_fits.py`, offline). All of it: `scripts/samples/build_samples.sh`. | same as this repository |
| `showcase_sleeve.step` | Generated in the same way from `showcase_sleeve_section`, with `Ø30 g6` as PMI. | same as this repository |
| `showcase_shaft.intuicam`, `showcase_sleeve.intuicam` | Generated: each STEP file read as the app reads it, with the setups of `intuicam_project::samples`, saved as a project (`write_showcase -- project`, run by the same script). | same as this repository |

