# Published orders of work

`jobs.json` holds **facts** about turned parts that other people programmed: the dimensions a
program or drawing gives and the order its operations run in. No program, text or drawing is
copied. Milling and off-axis drilling are left out.

| job | published by | read |
| --- | --- | --- |
| `cimco-sleeve` | CIMCO, *Basic ISO Programming*, Exercise 3 Turning, pp. 10–41 | program text |
| `siemens-shaft` | Siemens SCE 700-010 (DIN/ISO) and 700-020 (ShopTurn), example 1 | program text and step list |
| `makina-bolt`, `makina-bushing`, `makina-pin` | Makina Eğitimi, CNC lathe examples | program text |
| `ihk-ball-1`, `ihk-ball-2` | IHK/PAL, Zerspanungsmechaniker Teil 2, example 3, set-up sheets | order only |
| `pal-2`, `pal-8-2`, `pal-9-1` | LS-Software, *Aufgabensammlung CNC-Drehen nach PAL2012* | order only |
| `wisc-bore` | University of Wisconsin-Madison, TEAM Lab, part C | order only |

Page and address are in each job. The sources were read as extracted text on 2026-12-23;
their **drawings were not seen**, so dimensions a program does not give are assumptions, named
in the job's `assumed`. They change the part a little, not the order of its work.

## What is compared

- Every published order is held against the rules of `intuicam_bench::order`. None breaks one;
  a rule a published program broke would be no rule.
- For the five jobs with dimensions IntuiCAM plans the same part with the generic lathe and
  tool set. The two orders are compared by **Kendall's τ** (M. G. Kendall, *A New Measure of
  Rank Correlation*, Biometrika 30 (1938) 81–93) over the operations both have: 1 is the same
  order, −1 the reverse. An operation's place is that of its first cut.
- Pairs IntuiCAM has the other way round are listed under `differs` with the reason. The test
  fails on a new one, and on a listed one that has gone.

Run `cargo run --release -p intuicam-bench -- order` for the table. Programs by experienced
turners at the machine are still missing here: all of these are teaching material.
