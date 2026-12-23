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
| Threading, outside | shallow land | the land | the middle of the land |
| Grooving, parting | groove | its floor | its wall on the chuck side; its width gives the blade's |
| Drill, centre drill | rim on a nose turned thinner than the drill | not found | the rim, less the length of the point |
| Boring bar, inside threading bar | the front end of a cone (below) | the cone's radius at its new front end | the front end after facing it |

**Bars.** The scanner cannot look into a bore, so the bore is made to show outside. A drill
makes a hole and the first tool turns a 15° cone around it. Where the bar's bore meets the cone
the wall is gone, so the bar now ends where the cone's radius is the radius of the bore. That
gives X. Then the bar faces the front from the hole outwards, which gives Z; a threading tooth
does that with its flank. The spindle turns the normal way and the slide stays on its own side
of the axis. By hand, measure the bore and the distance of the front end.

With the offset `o` in use, a tool sent to `c` that stood at `t` needs `o + c − t`.

## Steps

1. The first outside turning tool finds the bar. Its Z offset stays as it is and is the
   reference for all others.
2. It turns the bar to size, and the other tools take their first cut.
3. The bars come last, one at a time, with one reading for X and one for Z.
4. Measure, store, repeat until every tool has cut. Each tool cuts in passes no deeper than it
   may, and the last one cuts even if the tool stands back as far as was stated.

The seven tools of the Intui set took seven rounds, preset to ±0.5 mm (drills ±1 mm in Z, bars
±0.2 mm in X, because they stand in a bore of the turret). A scan per round is enough.

## What limits it

- **Z:** one sample spacing of the scan, 0.05 mm in the example. Scan with a smaller spacing for better.
- **Bars:** the end of the cone is known to one spacing, which is 0.013 mm of radius in X and
  0.075 mm in Z at a spacing of 0.05 mm. At 0.01 mm it is 0.003 and 0.015 mm.
- **Inside threading, Z:** the flank is taken as that of a sharp tooth. A rounded tip of radius r
  adds up to 0.6 r.
- **X:** the scan's uncertainty. The scanner reads turned marks at their mean line and a
  micrometer on their peaks: 8.6 µm of diameter apart at Ra 1.6 (IntuiSCAN's simulation). The
  scan file's surface term corrects it when it is given.
- **Bending:** the offset contains what bends under the light cut. A heavier or lighter cut
  differs, so check the first part.
- **Drills:** X is not found.
- **The thin edge** that a bore leaves on the cone may bend or carry a burr. It has to be tried
  on metal first.
- **Shape of the tool:** the corner radius and the drill's point angle are taken from the tool
  library. An error in them goes into Z.

`SettingTool::of` takes all of this from a tool of the library. Tools it cannot set are left
out: inside grooving, left-hand and neutral turning tools, and entering angles below 90°.

Offsets are proposals. IntuiSCAN's format keeps automatic corrections off until the scanner is
proven, so the operator confirms them before `G10 L1` stores them.

# With a touch switch in the chuck

An extra for about €25 in parts, faster than test cuts and with X of drills
([IntuiLATHE issue 107](https://github.com/niklasdathe/IntuiLATHE/issues/107)): a wired touch
switch in the chuck that carries a turned cup. **It is not built.** Code:
`intuicam-project::touch_setter`.

![Where each tool touches the cup, for X and for Z](images/tool-setting/cup.png)

1. Clamp the switch, set the program's zero to its rim (within 0.5 mm) and run the program. Every
   tool touches the side of the cup: outside tools and drills from outside, bars in the bore.
2. The program stops. Turn the chuck half round by hand and go on. Every tool touches the side
   again, then the rim.
3. The middle of the two X touches does not depend on how far the cup sits beside the axis.
   Z counts from the first outside turning tool, which keeps its Z offset.

The spindle never starts. A cable hangs on the switch, so the machine has to keep the spindle
from starting while it is plugged in.

- **Drills:** the lips have to lie along X, or a ground pin takes the drill's place once. X of
  centre drills is not found.
- **Threading tools:** a rounded tip of radius r adds up to 0.6 r to Z, as above.
- **Bending** is not in the offset. Test cuts have it.

On the virtual lathe with a simulated switch, the seven tools of the Intui set came out within
0.005 mm of their true offsets. The cup stood 0.12 mm beside the axis and its rim 0.3 mm off.
