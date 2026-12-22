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
- **Estimated** (brown): chamfers and shoulders. The scanner flags every sample on a steep
  slope, so their shape comes from flagged samples and has no uncertainty. They cannot be
  edited themselves.
- **Not seen**: more than 1 mm without usable samples. It is listed and never filled in, and
  an edit there is refused.

The simulated part was made with Ø20.012, Ø16.970, Ø19.993 and Ø30.000; the scan's features
agree within their uncertainty.

## 2. Change it

```
intuicam rework profile.json --chuck-face -50 --gripped 25 \
  --set 2=19.6 --set "4=Ø19 h6" --groove z-8:z-12:d16 \
  -o part.ngc --job part.intuijob --svg rework.svg
```

![Two diameters made smaller and a groove added](images/rework/rework.png)

`--set N=SIZE` turns feature N to a diameter, or to the middle of an ISO 286 zone.
`--groove` cuts a new one. The scan cannot see the jaws: `--chuck-face` and `--gripped` say
where the part is held.

- **The stock is the part**: the largest radius seen at each place, uncertainty included.
- **The wanted part is that stock with the edited stretches turned down.** Whatever else a
  tool touched would be a gouge in the simulation, which does not release such a program.
- **A cut stops 0.1 mm before a shoulder that stays**, because the scan gives shoulder
  positions without an uncertainty. That small step remains on the part.
- **An edit needs material.** A part put back in a chuck runs out, and the new surface is
  true to the spindle. So a diameter has to lie under the lowest spot of the old surface;
  the list shows the largest one possible, and anything larger is refused with the reason.
- **An edit no tool can make** (a groove narrower than every blade) is refused too.

From code: `intuicam-project::scan_part` and `intuicam-project::rework`.

## 3. Run it

The program passes the same simulation, read-back and release gate as any other, and
`--job` writes the manifest IntuiGUI checks. This is the program above on LinuxCNC (virtual
ModuLathe v2), the part cut from LinuxCNC's own servo-rate positions:

![The part before and after the LinuxCNC run](images/rework/linuxcnc.png)

## What it does not do yet

- Arcs are read as short tapers. New chamfers, radii and threads cannot be added, and new
  edges stay sharp.
- Only round parts: a flat or a keyway is not recognised. Do not use it on such a part.
- Bores are not seen by the scanner and are taken as solid.
- Sizes hold only as well as the tool offsets agree with the scanner. The program says so:
  turn a test cut, scan it, correct the offset, then take the last pass.
