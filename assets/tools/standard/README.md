# The Intui lathe's standard tool set

`library.json` (tool library `intui-standard`) and `step/` (one solid model per tool) are generated from
IntuiLATHE's `mechanics/params/tools.yaml`; do not edit them here:

```sh
cd IntuiLATHE/mechanics
python -m tools.export library <this folder>/library.json
python -m tools.export step <this folder>/step
```

The models are our own, drawn from makers' published dimensions. Nothing is measured on a real tool.
