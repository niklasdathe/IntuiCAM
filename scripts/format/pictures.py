"""Draws docs/images/format/ from the example parts. Needs matplotlib.

    python3 scripts/format/pictures.py
"""
import json
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt

import intui_format as f

EXAMPLES = f.SCHEMAS / "examples"
OUT = f.SCHEMAS.parent / "images" / "format"
INK, SOFT, FILL, MARK = "#1f2933", "#7b8794", "#dfe5ea", "#c2410c"
plt.rcParams.update({"font.family": "DejaVu Sans", "font.size": 10, "text.color": INK})


def ends(s):
    """A surface as a line in (z, r)."""
    if s["kind"] == "face":
        return [(s["z_mm"], s["inner_diameter_mm"] / 2), (s["z_mm"], s["outer_diameter_mm"] / 2)]
    if s["kind"] == "cylinder":
        return [(s["z_front_mm"], s["diameter_mm"] / 2), (s["z_back_mm"], s["diameter_mm"] / 2)]
    return [(s[k]["z_mm"], s[k]["diameter_mm"] / 2) for k in ("front", "back")]


def region(shapes, unseen):
    """The turned outline put together again from the single surfaces."""
    left = [ends(s) for s in shapes.values() if ":" not in s["kind"]] + unseen
    path = list(left.pop(0))
    while left:
        near = min(range(len(left)), key=lambda i: min(dist(path[-1], p) for p in left[i]))
        a, b = left.pop(near)
        path += [a, b] if dist(path[-1], a) <= dist(path[-1], b) else [b, a]
    return path


def dist(a, b):
    return abs(a[0] - b[0]) + abs(a[1] - b[1])


def draw(ax, folder, mark=()):
    p = f.Part(f.read_entries(folder))
    shapes = p.now()
    ds = p.designs()
    gaps = [q for q in p.maps["designs"][ds[-1]].get("pieces", []) if q["kind"] == "unseen"] if ds else []
    unseen = [[(q[k]["z_mm"], q[k]["diameter_mm"] / 2) for k in ("front", "back")] for q in gaps]
    pts = region(shapes, unseen)
    for side in (1, -1):
        ax.fill([z for z, _ in pts], [side * r for _, r in pts], color=FILL, lw=0)
        for i, s in shapes.items():
            name = p.maps["surfaces"][i].get("name")
            if s["kind"] == "milling:flat" and s["normal"][0] and side == 1:
                r = s["point_mm"][0]
                over = max(x["diameter_mm"] for x in shapes.values() if x.get("z_front_mm") == 0
                           and "diameter_mm" in x) / 2
                ax.fill_between([s["z_back_mm"], s["z_front_mm"] + 1], r, over + 0.3, color="white", lw=0, zorder=3)
                ax.plot([s["z_back_mm"]] * 2, [r, over], color=MARK, lw=2, zorder=4)
                ax.plot([s["z_back_mm"], s["z_front_mm"]], [r, r], color=MARK, lw=2, zorder=4)
            elif s["kind"] == "milling:hole":
                ax.add_patch(plt.Circle((s["point_mm"][2], 0), s["diameter_mm"] / 2, fc="white", ec=MARK, lw=2, zorder=3))
            elif ":" not in s["kind"]:
                (z0, r0), (z1, r1) = ends(s)
                on = name in mark
                ax.plot([z0, z1], [side * r0, side * r1], color=MARK if on else INK,
                        lw=4 if on else 1.3, solid_capstyle="round", zorder=4 if on else 2)
    for (z0, r0), (z1, r1) in unseen:
        for side in (1, -1):
            ax.plot([z0, z1], [side * r0, side * r1], color=SOFT, lw=1.3, ls=(0, (3, 3)))
        ax.fill_between([z0, z1], -r0, r0, facecolor="white", hatch="///", edgecolor=SOFT, lw=0, zorder=1)
    zs = [z for z, _ in pts]
    ax.plot([min(zs) - 3, max(zs) + 3], [0, 0], color=SOFT, lw=0.8, ls=(0, (10, 3, 2, 3)))
    ax.set_aspect("equal")
    ax.axis("off")
    return p


def one_surface():
    folder = EXAMPLES / "1-collar-shaft"
    fig, (top, low) = plt.subplots(2, 1, figsize=(9, 7.2), height_ratios=[1, 1.15])
    p = draw(top, folder, ("rear seat",))
    top.annotate("rear seat", (-27, 10), (-22, 17.5), color=MARK, fontsize=12, weight="bold",
                 arrowprops={"arrowstyle": "-", "color": MARK})
    top.text(-10, -17.5, "front seat, also Ø20 h6", color=SOFT, ha="center")
    top.set_ylim(-20, 20)
    a = f.ask(f.read_entries(folder))["rear seat"]
    by = [m.replace("collar-shaft.ngc ", "program ") for m in a["made_by"]]
    path, job = next(iter(p.jobs.values()))
    seat = next(s for s in job["surfaces"].values() if s["name"] == "rear seat")["wanted"][0]
    rows = [("Shape", [a["is"]]),
            ("Wanted", [f"{seat['text']}: {seat['lower_mm']} to {seat['upper_mm']} mm, from the drawing",
                        "carries the bearing, typed by a person"]),
            ("Made by", by), ("Expected", a["expected"]), ("Measured", a["measured"])]
    low.axis("off")
    low.set_xlim(0, 1)
    y = 0.97
    for k, vs in rows:
        low.plot([0, 1], [y + 0.055] * 2, color=FILL, lw=1)
        low.text(0.01, y, k, weight="bold", va="center")
        for v in vs:
            low.text(0.17, y, v, va="center")
            y -= 0.1
        y -= 0.05
    low.set_ylim(y, 1.05)
    fig.tight_layout()
    fig.savefig(OUT / "one-surface.png", dpi=200, facecolor="white")


def six_parts():
    titles = ["1  Two equal diameters", "2  Cut from two sides", "3  Scanned, no drawing",
              "4  Somebody else's program", "5  Flat and cross hole", "6  Drawing changed"]
    marks = [("rear seat",), ("thread",), ("rear seat",), (), (),
             ("groove floor", "groove front wall", "groove back wall")]
    notes = ["only the marked Ø20 carries a bearing", "the marked thread is made in clamping 2",
             "marked: made smaller; hatched: never seen", "every size comes from the program",
             "marked: an extension, nobody makes it", "marked: the new groove splits the seat"]
    fig, axes = plt.subplots(2, 3, figsize=(12, 6.4))
    folders = sorted(q for q in EXAMPLES.iterdir() if q.is_dir())
    for ax, folder, t, m, n in zip(axes.flat, folders, titles, marks, notes):
        draw(ax, folder, m)
        ax.set_title(t, weight="bold", fontsize=12, loc="left")
        ax.text(0, -0.06, n, transform=ax.transAxes, color=SOFT, va="top")
    fig.tight_layout(h_pad=3)
    fig.savefig(OUT / "six-parts.png", dpi=170, facecolor="white")


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    one_surface()
    six_parts()
