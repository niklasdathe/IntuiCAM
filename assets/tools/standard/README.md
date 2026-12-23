# The Intui lathe's standard tool set

`library.json` (tool library `intui-standard`) and `step/` (one solid model per tool) are generated from
IntuiLATHE's `mechanics/params/tools.yaml` 0.2.0; do not edit them here:

```sh
cd IntuiLATHE/mechanics                                  # SOLIDCRAFT_CLI = solidcraft-cli 0.69
python -m tools.export library <this folder>/library.json
python -m tools.export step <this folder>/step
```

Seven tools stay in the turret. `stations` gives each tool its place; the ones that share a place are swap
parts, changed by hand (drills in station 6, inside thread bars in 8, the M2 insert in 7). The first tool
listed for a place is the one that normally stands there.

The models are our own, drawn from makers' published dimensions. Nothing is measured on a real tool.
