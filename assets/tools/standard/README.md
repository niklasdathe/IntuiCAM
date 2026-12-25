# The Intui lathe's standard tool set

`library.json` (tool library `intui-standard`) and `step/` (one solid model per tool) are generated from
IntuiLATHE's `mechanics/params/tools.yaml` 0.3.1; do not edit them here:

```sh
cd IntuiLATHE/mechanics                                  # SOLIDCRAFT_CLI = solidcraft-cli 0.69
python -m tools.export library <this folder>/library.json
python -m tools.export step <this folder>/step
```

Seven tools stay in the turret. `stations` gives each tool its place; the ones that share a place are swap
parts, changed by hand (drills and the spotting drill in station 6, inside thread bars and the inside grooving bar in 8, the inserts for M2 and M2.5
in 7, the small centre drill for shafts from 6 mm in 4). The neutral holder T2 stands in station 5, which is otherwise free. The first tool
listed for a place is the one that normally stands there.

The models are our own, drawn from makers' published dimensions. Nothing is measured on a real tool.
