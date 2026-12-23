"""80 convex corners (line, arc, line) on the virtual ModuLathe v2 under one path mode: how
far LinuxCNC's 1 ms positions leave the programmed path (IntuiCAM issue #467).

    corner_sweep.py LINUXCNC_DIR LATHE_SIM_DIR "G64 P0.0001" out.json

Each arc meets both lines a little off tangent, as arcs with rounded words do. Simulated on
LinuxCNC's own trajectory planner, not measured on a machine.
"""
import csv, json, math, os, subprocess, sys, tempfile

lcnc, sim, mode, out = sys.argv[1:5]


def at(c, r, deg):
    return c[0] + r * math.sin(math.radians(deg)), c[1] + r * math.cos(math.radians(deg))


def off_line(p, a, b):
    e = (b[0] - a[0], b[1] - a[1])
    t = ((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1]) / (e[0] ** 2 + e[1] ** 2)
    t = min(max(t, 0.0), 1.0)
    return math.hypot(p[0] - a[0] - t * e[0], p[1] - a[1] - t * e[1])


text = ["G7 G18 G21 G40 G80 G90 G94", mode, "G0 X42 Z2"]
corners = []
for r in (0.2, 0.4, 1, 3):
    for off in (-1, -0.3, 0.1, 0.3, 1):  # degrees the arc ends short of or past its tangent
        for feed in (200, 400, 800, 1500):  # mm/min
            c = (20 - r, -r)  # (radius, z)
            a, b = at(c, r, -off), at(c, r, 90 + off)
            p0, p3 = (a[0] - 0.6, a[1]), (b[0], b[1] - 1)
            corners.append((r, off, feed, len(text) + 1, p0, a, b, p3, c))
            text += [
                f"G0 X{2 * p0[0]:.5f}",
                f"G1 Z{p0[1]:.5f} F1500",
                f"G1 X{2 * a[0]:.5f} Z{a[1]:.5f} F{feed}",
                f"G3 X{2 * b[0]:.5f} Z{b[1]:.5f} I{c[0] - a[0]:.5f} K{c[1] - a[1]:.5f}",
                f"G1 X{2 * p3[0]:.5f} Z{p3[1]:.5f}",
                "G0 X42",
                "G0 Z1",
            ]
text.append("M2")

with tempfile.TemporaryDirectory() as tmp:
    ngc, trace = os.path.join(tmp, "c.ngc"), os.path.join(tmp, "c.csv")
    with open(ngc, "w") as f:
        f.write("\n".join(text) + "\n")
    run = subprocess.run(
        [sys.executable, f"{sim}/runner/run_sim.py", "--linuxcnc-dir", lcnc, "--ini",
         f"{sim}/configs/modulathe_v2/modulathe_v2_headless.ini", "--ngc", ngc, "--g54-z", "100",
         "--feed-override", "1", "--timeout", "150", "--trace", trace],
        capture_output=True, text=True, check=False)
    result = json.loads(run.stdout)
    if not result["ok"]:
        sys.exit(f"the run failed: {result['errors']}")
    with open(trace) as f:
        rows = [(int(s["line"]), float(s["x_mm"]), float(s["z_mm"]) - 100) for s in csv.DictReader(f)]

worst = []
for r, off, feed, line, p0, a, b, p3, c in corners:
    d = 0.0
    for n, x, z in rows:
        # the corner without the ends of its lines, where the approach and the retract blend
        if not (line + 2 <= n <= line + 4 and x > p0[0] + 0.2 and z > p3[1] + 0.2):
            continue
        e = min(off_line((x, z), p0, a), off_line((x, z), b, p3))
        if -off <= math.degrees(math.atan2(x - c[0], z - c[1])) <= 90 + off:
            e = min(e, abs(math.hypot(x - c[0], z - c[1]) - r))
        d = max(d, e)
    worst.append({"radius_mm": r, "off_tangent_deg": off, "feed_mm_min": feed, "off_path_um": round(d * 1e3, 3)})
with open(out, "w") as f:
    json.dump({"mode": mode, "seconds": round(result["program_elapsed_s"], 1), "corners": worst}, f, indent=1)
top = max(worst, key=lambda w: w["off_path_um"])
print(mode, f"{result['program_elapsed_s']:.1f} s, furthest", top)
