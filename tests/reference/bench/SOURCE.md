# Bench corpus

`corpus.json` is a **generated, seed-deterministic corpus**: it holds no parts and
no third-party data, only how to make them. A profile names a tool library, a seed
range, a tilt flag and the generator options; the generator
(`crates/intuicam-bench/src/generate.rs`, SplitMix64 seeds) builds the same part from
the same seed on every platform. Licence: same as the repository (proprietary, see `LICENSE`).

Run it with `intuicam-bench corpus [--profile NAME] [--ci] [--out results.json]`, or
`cargo test -p intuicam-bench --test bench` (the profiles marked `"ci": true`).

## Known failures

`known_failures` lists `(seed, check)` pairs that fail today, each with an honest
`reason` and the roadmap item (`waits_on`, see `docs/roadmap.md`) that fixes it. The
test is a ratchet: a failure that is not listed fails the test, and a listed failure
that now passes fails it too, so the list only ever shrinks.

## References per check

Each check is anchored to an outside authority (CLAUDE.md, rule 1); the exact wording
is in the `reference` field of every check result.

| check | reference |
| --- | --- |
| `step-write`, `step-read` | ISO 10303-21 file written and read by solidcore |
| `axis`, `orientation` | the revolution axis the part was built about; ISO 3002-1 κr ≤ 95° tool reach of shoulders |
| `section` | the constructed (z, r) section, Hausdorff distance (ISO 841 setup coordinates) |
| `volume` | Pappus's second theorem on the constructed section |
| `features` | the constructed ISO 14649-12 features (thread undercut: see below) |
| `stock` | EN 10060 bar no smaller than the part |
| `gouge`, `rapid-collision` | the constructed section and the material standing at each rapid |
| `leftover` | closed form `r²(cot(β/2) − (π − β)/2)` per concave corner |
| `program` | ISO 6983-1 program structure, released only when the simulation is clean |
| `thread` | ISO 261 coarse pitch equals the lead of the threading moves (ISO 6983-1 `G33 K`, Fanuc `G32 F`) read back from the posted program; the thread reaches the requested length and stays inside the undercut (DIN 76-1) |
| `refusal` | construction: the part breaks a limit of the machine profile or tool library, or a shop rule; the job must refuse it with a message and release no program |

## Threads

- Pitches: ISO 261 coarse series (`intuicam-tooling::thread::COARSE`), the cylinder drawn
  at the nominal diameter (ISO 724).
- Thread undercut: DIN 76-1 form A, external thread. DIN 76-1 is paywalled and no copy
  was at hand: the table in `crates/intuicam-bench/src/threads.rs` (`DIN_76_1_A`,
  undercut diameter `dg = d − x(P)`, width about `3·P`, at least the 3 mm of the
  narrowest grooving blade) is **unverified**, and the undercut is drawn rectangular (the
  standard's 30° flank and root radius are left out).
- Thread pin length: the cylinders in front of the undercut and the thread's own stand
  at most three times the thread's nominal diameter in front of the undercut, so the
  pin can be cut without a tailstock centre (US Army TC 9-524, *Fundamentals of Machine
  Tools* (1996), ch. 7, p. 7-30, the rule the planner's slenderness guard uses for the
  whole work; applying it to the pin is the generator's own reading). Where the minimum
  cylinder lengths add up to more, they keep their minima. Only threaded parts are
  shortened (issue #326).
- The feature recogniser reads the undercut together with the shoulder it opens into as
  one `Groove` (its outward wall runs up to the next cylinder), so that is what the
  ground truth records.

## Unmakeable parts

Five kinds (`crates/intuicam-bench/src/unmakeable.rs`): `oversize` (above the generic
machine's Ø200 chuck or Ø300 swing), `overlong` (above its 500 mm turning length),
`narrow-groove` (narrower than every blade in the library), `thin-wall` (a bore leaving
under 1 mm of wall) and `slender` (L/D above 10). No standard defines these limits; they
are limits of the machine profile and tool library, or shop rules marked **unverified**
in the code. Kinds the workflow does not refuse today are known failures, not fixed
here.
