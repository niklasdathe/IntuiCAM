# Template parts, measured by Open CASCADE

`occ.json`: volume, validity and every face of the six parts of
`crates/intui-model/tests/common/parts.rs`, as Open CASCADE 8.0.1 (`cadquery-ocp`, LGPL-2.1 with exception,
used offline only) reads them from the STEP files that `intuicam_io::profile_step` writes.
Made on 2027-01-02 with `scripts/profile_occ.py`, which says how to make it again. Own data; no
third-party model in it.

The sizes of the parts: pin ISO 2338 - 6 m6 × 30 (c = 1.2), washer ISO 7089 - 8 (8.4 × 16 × 1.6),
circlip groove for a shaft of 25 DIN 471 (23.9 × 1.3). They were given from memory and are
**unverified** against the texts; no test depends on their being the standard's.
