"""Where the planner now slows a contour pass for the spindle, and how the heaviest cuts
push the part (#484, #485). Arguments: plan.json (`intuicam plan
assets/models/showcase_shaft.intuicam --machine intui-lathe --json plan.json`), out.png."""
import json, sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

plan = json.load(open(sys.argv[1]))
sec = plan["workpiece"]["section"]
fig, ax = plt.subplots(figsize=(10, 5), dpi=200)
ax.fill([p["z"] for p in sec], [p["r"] for p in sec], color="#d5dbe1", ec="#6b7680", lw=1)
STYLE = {"RoughTurning": ("#f4712f", "rough contour pass"), "BackTurning": ("#8a4fd0", "back turning")}
seen = set()
for op in plan["operations"]:
    if op["kind"] not in STYLE:
        continue
    colour, name = STYLE[op["kind"]]
    at = op["path"]["start"]
    for m in op["path"]["moves"]:
        f = m["kind"]["Feed"]["feed"] if isinstance(m["kind"], dict) and "Feed" in m["kind"] else None
        if f is not None and f < op["cutting"]["feed_per_rev"] - 1e-6:
            ax.plot([at["z"], m["to"]["z"]], [at["r"], m["to"]["r"]], color=colour, lw=6, solid_capstyle="round",
                    label=None if name in seen else f"{name}: feed now lowered here")
            seen.add(name)
        at = m["to"]
for op in plan["operations"]:
    if op["kind"] in ("FinishTurning", "BackTurning"):
        c = max(op["peak_cuts"], key=lambda c: c["force_n"])
        z, r, p = c["at"]["z"], c["at"]["r"], c["push_n"]
        k = 0.011
        ax.annotate("", (z, r), (z - k * p["z"], r - k * p["r"]), arrowprops=dict(arrowstyle="-|>", lw=2, color="#1f2a33"))
        name = "finish turning" if op["kind"] == "FinishTurning" else "back turning"
        ax.annotate(f"{name}, heaviest cut:\n{c['force_n']:.0f} N cutting force", (z - k * p["z"], r - k * p["r"]),
                    (-30, 21) if op["kind"] == "FinishTurning" else (-9, 19.5), fontsize=9.5, ha="center",
                    arrowprops=dict(arrowstyle="-", lw=0.6, color="#888"))
ax.legend(loc="upper left", frameon=False, fontsize=9.5)
ax.set_xlim(-77, 6); ax.set_ylim(-1, 24); ax.set_aspect("equal")
ax.set_xlabel("Z (mm)"); ax.set_ylabel("Radius (mm)")
ax.set_title("Showcase shaft: every contour pass is now held to the spindle's power,\n"
             "and the bend under the heaviest finishing cuts is checked", loc="left", fontsize=12)
for s in ("top", "right"): ax.spines[s].set_visible(False)
fig.savefig(sys.argv[2], bbox_inches="tight", facecolor="white")
