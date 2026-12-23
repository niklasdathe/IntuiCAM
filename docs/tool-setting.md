# Setting tools without a tool setter

Every tool takes a light cut on a piece of scrap bar. The cut is measured, by IntuiSCAN or with
a caliper or micrometer, and the tool's offset follows from where the cut should have been.
No hardware is added. Code: `intuicam-project::tool_setting`.

**Nothing here was tried on metal.** The programs ran on the virtual Intui lathe in LinuxCNC;
the bar and its scan are computed from the recorded slide positions.

![Seven tools, their marks on the bar and what is left of their offset errors](images/tool-setting/marks.png)

## The marks

| Tool | Mark | X from | Z from |
|---|---|---|---|
| Outside turning | land that ends in a shoulder | the land | the shoulder |
| Boring bar | the same, on the far side of the axis with `M4` | the land | the shoulder |
| Threading, outside and inside | shallow land, the inside bar on the far side | the land | the middle of the land |
| Grooving, parting | groove | its floor | its wall on the chuck side; its width gives the blade's |
| Drill, centre drill | rim on a nose turned thinner than the drill | not found | the rim, less the length of the point |

With the offset `o` in use, a tool sent to `c` that stood at `t` needs `o + c − t`.

## Steps

1. The first outside turning tool finds the bar. Its Z offset stays as it is and is the
   reference for all others.
2. It turns the bar to size, and the other tools take their first cut.
3. Measure, store, repeat until every tool has cut. A tool that did not reach the bar goes
   deeper the next time, never by more than its largest depth of cut.

The seven tools of the Intui set, preset to ±0.5 mm (drills ±1 mm in Z), took six rounds.
Presetting them closer saves rounds. Only one drill and one boring bar can be read per round.

## What limits it

- **Z:** one sample spacing of the scan, 0.05 mm in the example. Scan with a smaller spacing for better.
- **X:** the scan's uncertainty. The scanner reads turned marks at their mean line and a
  micrometer on their peaks: 8.6 µm of diameter apart at Ra 1.6 (IntuiSCAN's simulation). The
  scan file's surface term corrects it when it is given.
- **Bending:** the offset contains what bends under the light cut. A heavier or lighter cut
  differs, so check the first part.
- **Drills:** X is not found.
- **The reversed cut** with a boring bar on the outside of the bar has no source and has to be
  tried on metal first.
- **Shape of the tool:** the corner radius and the drill's point angle are taken from the tool
  library. An error in them goes into Z.

Offsets are proposals. IntuiSCAN's format keeps automatic corrections off until the scanner is
proven, so the operator confirms them before `G10 L1` stores them.
