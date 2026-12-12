# Performance budgets

Roadmap backlog 8, step 3. Two numbers per quantity, both in
[`crates/intuicam-perf/budgets.json`](../../crates/intuicam-perf/budgets.json):

- a **target**: what a person should not notice, from published response-time limits;
- a **guard**: what the code does today plus a stated margin, so a regression shows
  long before the target is reached.

## Targets (human factors)

Nielsen's three response-time limits: about 0.1 s for a response to feel
instantaneous, about 1 s for the user's flow of thought to stay uninterrupted, about
10 s to keep the user's attention (Nielsen Norman Group, *Response Times: The 3
Important Limits*, https://www.nngroup.com/articles/response-times-3-important-limits/,
checked 2026-12-12; the article is an excerpt of chapter 5 of J. Nielsen, *Usability
Engineering*, Academic Press, 1993, and rests on Miller 1968, Card, Robertson & Mackinlay
1991 and Myers 1985; the book's page numbers are **unverified**). There is no ISO or DIN standard for
application latency. A frame of the viewport at 60 Hz is 1/60 s ≈ 16.7 ms.

| What a person waits for | Spans | Samples | Scale set |
|---|---|---:|---:|
| **edit**: change an operation, see the checked program | `plan` + `post` + `readback` (the analysis is cached) | 0.1 s | 1 s |
| **open**: a file to its analysed part | `step.*` + `analysis` (mesh input: `analysis`) | 1 s | 1 s |
| anything longer | | progress shown above 1 s, never more than 10 s | |
| viewport frame | (not yet instrumented) | 16.7 ms | 16.7 ms |

## Guards (measured)

`guard = 1.5 × upper end of the 95 % interval of the median`, rounded up to two
significant figures, derived from the run in [`results.md`](results.md) by
`intuicam-perf budgets` for every case, for the whole pass, every top-level stage and
the two composites above. The factor 1.5 is wide on purpose: the run's own noise was
1–5 % (`IQR / median`), but a different machine or a busy shared CI runner moves wall
time by tens of percent, so the guard is meant for one machine and the deterministic
counts (operations, program lines, span calls) carry the cross-machine signal
(backlog 8, step 5). Re-derive the guards on the reference machine when it exists, and
after every accepted speed-up, so the guard ratchets down.

```sh
target/release/intuicam-perf check run.json            # exits 1 above a guard
target/release/intuicam-perf budgets run.json > crates/intuicam-perf/budgets.json
```

## Where the targets stand today (median, this VM)

| Case | open | edit | |
|---|---:|---:|---|
| collar shaft, mesh | 21 ms | 66 ms | both met |
| threaded sleeve, mesh | 34 ms | 23 ms | both met |
| collar shaft, STEP | 186 ms | 67 ms | both met |
| fillet head, STEP | 174 ms | 79 ms | both met |
| grooves n = 16, mesh / STEP | 37 / 869 ms | 587 / 445 ms | both met |
| grooves n = 64, mesh / STEP | 227 / 3440 ms | **3758 / 3089 ms** | edit misses 1 s; STEP open misses 1 s |
| wave m = 10⁴ (1.28 M triangles) | **8516 ms** | 675 ms | open misses 1 s |
| collar shaft k = 4096 (90 k triangles) | 535 ms | 67 ms | both met |

**Known breaches** (listed, not hidden): edit at 64 grooves (3.8 s and 3.1 s), open of
the 64-groove STEP (3.4 s) and of the 1.28 M-triangle mesh (8.5 s). All stay under
the 10 s attention limit only if progress is shown; the app does not show it yet.
