"""What IntuiCAM reads of NIST's 17 AP242 MBE PMI files.

Input: a TSV of file, PLUS_MINUS_TOLERANCE count, LIMITS_AND_FITS count, callouts read
(-1 when the file is refused), made with the pmi_callouts_json example; output: PNG.
"""
import sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

rows = [l.rstrip("\n").split("\t") for l in open(sys.argv[1]) if l.strip()]
names = [r[0].replace("nist_", "").replace("_asme1_ap242", "") for r in rows]
pmt = [int(r[1]) for r in rows]
laf = [int(r[2]) for r in rows]
got = [int(r[3]) for r in rows]
fig, ax = plt.subplots(figsize=(11, 4.8), dpi=140)
x = range(len(rows))
ax.bar([i - 0.27 for i in x], pmt, 0.27, color="#9aa0a6", label="toleranced sizes in the file (PLUS_MINUS_TOLERANCE)")
ax.bar(x, laf, 0.27, color="#1f6fb4", label="of them ISO 286 classes (LIMITS_AND_FITS)")
ax.bar([i + 0.27 for i in x], [max(g, 0) for g in got], 0.27, color="#2e933c", label="callouts IntuiCAM reads")
for i, g in enumerate(got):
    if g < 0:
        ax.text(i, max(pmt[i], 1) + 0.6, "file\nrefused", ha="center", fontsize=7, color="#d1495b")
ax.set_xticks(list(x)); ax.set_xticklabels(names, rotation=45, ha="right", fontsize=8)
ax.set_ylabel("count")
ax.set_title("NIST MBE PMI AP242 files: sizes with ± limits only are not read; 3 files are refused")
ax.legend(fontsize=8)
fig.tight_layout(); fig.savefig(sys.argv[2])
