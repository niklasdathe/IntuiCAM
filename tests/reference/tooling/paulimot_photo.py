"""Plan-view silhouettes of the Paulimot 2133 holders, measured on the seller's photo of
the set (not in this repository), as z extents per radial depth about each insert's nose
centre, in mm. Usage: paulimot_photo.py PHOTO.jpg > paulimot_holders_photo.json

Segmentation: saturated (brown holder, gold insert) or very dark (screw) pixels, opened,
closed, holes filled. Scale across: 6.75 px/mm from the 12 mm shanks; along: the photo's
lengths times 100/105.6, so that SSSCR1215H09 measures l1 = 100 mm (ISO 5608:2012 Table 6,
letter H). Reference point: the top pixel row is the nose bottom (r = -RE); for the 95/93
degree right- and left-hand tools the foremost pixel within 4 mm of the top is the corner
(z = -RE resp. +RE about the nose centre: with the cutting edge angle at 90 degrees or more
nothing of the insert stands ahead of it); the 45 degree and either-hand tools are
symmetric about the nose centre (z = 0) near the nose: the silhouette's mean midpoint
over the first 6 mm. Each tool lies a little askew on the photo: the z of
every row is corrected by the slope of the shank's midline, fitted over 25-85 mm."""
import sys, json
import numpy as np
from PIL import Image
from scipy import ndimage as nd

a = np.asarray(Image.open(sys.argv[1]).convert('RGB')).astype(int)
m = ((a.max(2) - a.min(2)) > 28) | (a.max(2) < 40)
m = nd.binary_fill_holes(nd.binary_closing(nd.binary_opening(m, iterations=2), iterations=3))
SX, SY = 6.75, 6.75 * 105.6 / 100.0
RE = 0.4
# tool: (column window in px, kind)
tools = {
    'sdjcr-1212': ((860, 990), 'right'),
    'sclcl-1212': ((1030, 1175), 'left'),
    'ssscr-1215': ((1190, 1320), 'centre'),
    'sclcr-1212': ((1345, 1485), 'right'),
    'sdncn-1212': ((1520, 1640), 'centre'),
}
out = {}
for tid, ((x0, x1), kind) in tools.items():
    rows = {}
    for y in range(380, 1180):
        xs = np.nonzero(m[y, x0:x1])[0]
        if len(xs):
            rows[y] = (x0 + xs[0], x0 + xs[-1])
    top = min(rows)
    near = [rows[y] for y in range(top, top + int(4 * SY)) if y in rows]
    if kind == 'right':
        xc = min(l for l, r in near) + RE * SX
    elif kind == 'left':
        xc = max(r for l, r in near) - RE * SX
    else:
        # symmetric about the nose centre: the silhouette's midpoint near the nose
        xc = float(np.mean([(rows[y][0] + rows[y][1]) / 2
                            for y in range(top, top + int(6 * SY)) if y in rows]))
    yc = top + RE * SY
    # the shank's midline: z(r) = z0 + k·r, fitted over the plain shank
    ys = [y for y in rows if 25 <= (y - yc) / SY <= 85]
    k = np.polyfit([(y - yc) / SY for y in ys], [(rows[y][0] + rows[y][1]) / 2 / SX for y in ys], 1)[0]
    prof = []
    for rmm in [1, 2, 3, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 25, 30, 40, 50, 60, 70, 80]:
        y = int(round(yc + rmm * SY))
        band = [rows[q] for q in range(y - 3, y + 4) if q in rows]
        if len(band) == 7:
            # the median of seven rows (1 mm) against stray dark or bright pixels
            l, r = np.median([b[0] for b in band]), np.median([b[1] for b in band])
            sk = k * rmm
            prof.append([rmm, round((l - xc) / SX - sk, 2), round((r - xc) / SX - sk, 2)])
    bottom = max(rows)
    out[tid] = {'nose_centre_px': [round(xc, 1), round(yc, 1)], 'skew_mm_per_mm': round(k, 4), 'profile': prof, 'length_from_nose_bottom': round((bottom - top) / SY, 1)}
json.dump({'source': "seller's photo of Paulimot set 2133, plan view; see SOURCE.md",
           'units': 'mm; profile rows [r, z_min, z_max] about the nose centre',
           'scale_px_per_mm': [SX, round(SY, 4)],
           'tools': out}, sys.stdout, indent=1)
