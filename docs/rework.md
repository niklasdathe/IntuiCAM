# Changing a part that exists

IntuiCAM can start from a part instead of a drawing: IntuiSCAN measures its outside in the
chuck, IntuiCAM reads the scan as features, and an edit of a feature becomes a program that
cuts only the difference (roadmap backlog 15, issue #411). No model is needed.

**Everything here was tried on a simulated scan and the virtual LinuxCNC lathe. Neither the
scanner nor the lathe has been built.**

## 1. Read the part

```
intuicam scan-features profile.json --svg features.svg
```

![The features read from a simulated scan](images/rework/features.png)

- **Measured** (blue): fitted to samples the scanner did not flag. A run of samples is split
  where it leaves a straight line by more than the scan's own uncertainty. Each surface has
  its mean diameter, expanded uncertainty (k = 2) and run-out.
- **Estimated** (brown): chamfers, radii and shoulders. The scanner flags every sample on a steep
  slope, so their shape comes from flagged samples and has no uncertainty. They cannot be
  edited themselves.
- **Not seen**: more than 1 mm without usable samples. It is listed and never filled in, and
  an edit there is refused.
- **Not round** (violet): over one turn the radius swings by more than run-out and slope
  explain (20 µm, the scanner's own threshold), as on a flat, a hexagon or a keyway. It is no
  feature, and an edit there is refused. The surfaces beside it can still be changed.

![A shaft with a hexagon: the hexagon is marked and cannot be changed](images/rework/not-round.png)

*Drawn from a calculated profile, not from a scan.*

The scanner sees the silhouette. A keyway looks like a flat as wide as the key, so the two
cannot be told apart, and the depth of a keyway is not seen. A part turned by exactly the
same steps in every sample can hide a flat between two angles or a hexagon altogether: scan
at a speed that gives other angles every turn.

The simulated part was made with Ø20.012, Ø16.970, Ø19.993 and Ø30.000; the scan's features
agree within their uncertainty.

![A rounded front edge and a fillet, read as radii](images/rework/radii.png)

*Also drawn from a calculated profile.*

## 2. Change it

```
intuicam rework profile.json --chuck-face -50 --gripped 25 --bore d10 \
  --set 2=19.6 --set "4=Ø19 h6" --groove z-8:z-12:d16 \
  --shoulder 5=0.1 --chamfer 5=1 \
  -o part.ngc --job part.intuijob --svg rework.svg
```

![Two smaller diameters, a groove, a cleaned shoulder and a chamfer over a bore](images/rework/rework.png)

| Option | What it does |
|---|---|
| `--chuck-face Z --gripped MM` | where the part is held: the scan cannot see the jaws |
| `--solid` or `--bore d10` or `--bore z0:z-20:d10` | whether the part is hollow. One of them is needed |
| `--set N=SIZE` | turns feature N to a diameter, or to the middle of an ISO 286 zone |
| `--thread N=M20x1.5`, `--thread N=M20x1.5-6g:12` | turns feature N to a thread's crest and cuts the thread, over 12 mm if given |
| `--groove z-8:z-12:d16` | cuts a new groove |
| `--chamfer N=W`, `--chamfer N:back=W` | 45° chamfer on the front edge of diameter N, or on the one towards the chuck |
| `--round N=R`, `--round N:back=R` | radius on the same edges |
| `--shoulder N=T` | takes T off the shoulder in front of diameter N: cleans its face, or moves it |
| `--fillet N=R` | leaves a fillet in the corner behind diameter N |
| `--face T` | takes T off the front face: the part gets shorter |
| `--edge-break W` | breaks new edges by W (default 0.2 mm, ISO 13715), 0 for none |

- **The stock is the part**: the largest radius seen at each place, uncertainty included,
  less the bore as stated.
- **The wanted part is that stock with the edited stretches turned down.** Whatever else a
  tool touched would be a gouge in the simulation, which does not release such a program.
- **An edit needs material.** A part put back in a chuck runs out, and the new surface is
  true to the spindle. So a diameter has to lie under the lowest spot of the old surface;
  the list shows the largest one possible, and anything larger is refused with the reason.
- **A bore is asked for, never assumed.** A cut that reaches it is refused. A wall that would
  yield under the cut (the model of `intuicam-tooling::wall`, which is unverified) is not
  released, and neither is one the jaws would crush. The thinnest wall left is printed, and
  the program's header says which bore was stated. It is worked out for a bore that runs
  true, which nobody has measured.

![A groove over a bore that leaves 0.30 mm of wall: not released](images/rework/thin-wall.png)

- **A new diameter stops 0.1 mm before a shoulder that stays**, because the scan gives
  shoulder positions without an uncertainty. The program says so. Where another part has to
  seat, `--shoulder N=0.1` takes the step away together with 0.1 mm of the face.
- **Facing moves the program's zero** to the new face, as in any other program. The scan's
  zero is the old face, so the work offset has to be set that much further towards the chuck:
  the program's header, its notes and the picture say by how much. Feature numbers, grooves
  and bores keep counting from the scanned face.

![A part shortened by 2 mm, with a radius on two edges](images/rework/shortened.png)

- **A fillet needs material.** It can only be left standing where the same program turns the
  diameter smaller, and mostly where it moves the shoulder too. Otherwise it is refused.

![A smaller diameter with a fillet at a moved shoulder](images/rework/fillet.png)

- **A thread starts on a chamfer** down to its root, which takes an older, smaller chamfer
  away. Everything in front of it has to be narrower than its root, so that the insert can
  run in. Over a bore the wall is judged at the root. Without a groove behind it the full
  thread ends a little before its cylinder does, and the program says how much.

![A shortened part with an M20×1.5 thread and a new groove](images/rework/thread.png)

- **New edges are broken** where a turning tool reaches them, old edges stay as they are. An
  edge towards the chuck needs a slim insert: the 55° insert of the 12 mm set trails at 32°
  and cannot cut a 45° slope there, a 35° one can. The program names the edges that stay
  sharp; a chamfer that was asked for and cannot be cut is refused.
- **An edit no tool can make** (a groove narrower than every blade) is refused too.

From code: `intuicam-project::scan_part`, `intuicam-project::rework` and
`intuicam-project::hollow`.

## 3. Run it

The program passes the same simulation, read-back and release gate as any other, and
`--job` writes the manifest IntuiGUI checks. This is an earlier program (two diameters and a
groove) on LinuxCNC (virtual ModuLathe v2), the part cut from LinuxCNC's own servo-rate
positions:

![The part before and after the LinuxCNC run](images/rework/linuxcnc.png)

## What it does not do yet

- Only outside threads can be added, because the scanner does not see a bore. A radius the
  part already has is changed by cutting its edge or its shoulder anew, not directly.
- Sizes hold only as well as the tool offsets agree with the scanner. The program says so:
  turn a test cut, scan it, correct the offset, then take the last pass.
