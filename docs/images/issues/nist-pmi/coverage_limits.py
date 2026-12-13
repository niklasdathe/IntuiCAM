"""What IntuiCAM reads of NIST's 17 AP242 MBE PMI files once sizes with explicit limits
are read (#355).

python3 coverage_limits.py NIST-PMI-STEP-Files callouts_dir out.png, where callouts_dir
holds <file>.c.json from the pmi_callouts_json example ('REFUSED' when the file is
refused). Counts the PLUS_MINUS_TOLERANCEs on sizes in each file for comparison.
"""
import json, os, re, sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

src, cdir, out = sys.argv[1:4]
SIZES = ("DIMENSIONAL_SIZE(", "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE(")
rows = []
for f in sorted(os.listdir(src)):
    if not f.endswith(".stp"):
        continue
    text = open(os.path.join(src, f), errors="replace").read()
    ents = dict(re.findall(r"#(\d+)\s*=\s*([^;]*);", text))
    pmt = 0
    for body in ents.values():
        m = re.match(r"\s*PLUS_MINUS_TOLERANCE\(#\d+,#(\d+)\)", body)
        if m and ents.get(m.group(1), "").lstrip().startswith(SIZES):
            pmt += 1
    raw = open(os.path.join(cdir, f[:-4] + ".c.json")).read()
    if raw.startswith("REFUSED"):
        rows.append((f, pmt, None))
    else:
        rows.append((f, pmt, json.loads(raw)))

names = [r[0].replace("nist_", "").replace("_asme1_ap242", "").replace(".stp", "") for r in rows]
x = list(range(len(rows)))
w = 0.2
cls = [sum(1 for c in r[2] if c["letter"]) if r[2] else 0 for r in rows]
lim = [sum(1 for c in r[2] if not c["letter"]) if r[2] else 0 for r in rows]
linked = [sum(1 for c in r[2] if c["face_indices"]) if r[2] else 0 for r in rows]
fig, ax = plt.subplots(figsize=(12, 5), dpi=140)
ax.bar([i - 1.5 * w for i in x], [r[1] for r in rows], w, color="#9aa0a6",
       label="sizes with a PLUS_MINUS_TOLERANCE in the file")
ax.bar([i - 0.5 * w for i in x], cls, w, color="#1f6fb4", label="read: ISO 286 class")
ax.bar([i - 0.5 * w for i in x], lim, w, bottom=cls, color="#2e933c",
       label="read: explicit limits (± or limit dimension)")
ax.bar([i + 0.5 * w for i in x], linked, w, color="#e8a33d",
       label="read and linked to faces of the read solid")
for i, r in enumerate(rows):
    if r[2] is None:
        why = "tessellated\nonly, no\nB-rep" if r[0].endswith("-tg.stp") else "file\nrefused\n(#356)"
        ax.text(i, r[1] + 0.8, why, ha="center", fontsize=7, color="#d1495b")
    elif r[2] and not linked[i]:
        ax.text(i + 0.5 * w, 0.6, "solid\nlost", ha="center", fontsize=6, color="#d1495b")
ax.set_xticks(x)
ax.set_xticklabels(names, rotation=45, ha="right", fontsize=8)
ax.set_ylabel("sizes")
tot_p = sum(r[1] for r in rows)
ax.set_title(f"NIST MBE PMI AP242 files: {sum(cls)} classes and {sum(lim)} explicit-limit sizes read "
             f"({tot_p} PLUS_MINUS_TOLERANCEs on sizes in the files)", fontsize=10)
ax.legend(fontsize=8, loc="upper left")
fig.tight_layout()
fig.savefig(out)
