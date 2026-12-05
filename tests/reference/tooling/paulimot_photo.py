"""Plan views of the nine Paulimot 2133 tools, measured on the seller's photo of the set
(not in this repository). Usage: paulimot_photo.py PHOTO.jpg > paulimot_holders_photo.json

Frame: photo rows run along each shank (tips up), so every tool is measured as rows
`[s, c_lo, c_hi]`: `s` along the shank from the nose centre (down the photo), `c` across it
(to the right on the photo), both in mm. An external tool lies in the lathe half-plane
with z = c and r = s (its top face is the plane through the axis, ISO 5608:2012 §3.6.1);
a boring bar along the axis with z = s and r = -c.

Scale across: 6.75 px/mm from the 12 mm shanks; along: the photo's lengths times
100/105.6, so that SSSCR1215H09 measures l1 = 100 mm (ISO 5608:2012 Table 6, letter H).

Tools 5-9 (the brown turning holders): segmented automatically (saturated brown and gold,
or very dark pixels; opened, closed, holes filled). Nose centre: the top pixel row is the
nose bottom (s = -RE); for the 95/93 degree right- and left-hand tools the foremost pixel
within 4 mm of the top is the corner (c = -RE resp. +RE about the nose centre); the 45
degree and either-hand tools are symmetric about the nose centre near the nose (the
silhouette's mean midpoint over the first 6 mm). Each tool lies a little askew: the c of
every row is corrected by the slope of the shank's midline, fitted over s = 25-85 mm.

Tools 1-4 (black heads on the textured case, which the colour threshold cannot separate):
traced by eye on 3-4x enlargements with a 10 px grid, to about 2 px (0.3 mm). These four
lie left of the camera, which sees their right side faces as a dark strip: the traces
follow the top face, the strip's left edge. Their inserts are traced apart from the
holders.

Output per tool: `profile`, the whole silhouette (insert included) at sparse s, for the
model test; `plan`, the holder's silhouette as rows from s = 0 (the nose centre's height:
ahead of it only the insert stands), sampled at 0.25 mm and drawn as straight edges
(see fit_chain), then the plain shank, exactly b wide; `length_from_nose_bottom`."""
import sys, json
import numpy as np
from PIL import Image, ImageDraw
from scipy import ndimage as nd

a = np.asarray(Image.open(sys.argv[1]).convert('RGB')).astype(int)
H, W = a.shape[:2]
m = ((a.max(2) - a.min(2)) > 28) | (a.max(2) < 40)
m = nd.binary_fill_holes(nd.binary_closing(nd.binary_opening(m, iterations=2), iterations=3))
SX, SY = 6.75, 6.75 * 105.6 / 100.0
STEP, TOL, HEAD_MAX = 0.25, 0.2, 30.0
# the head's straight edges: fitted to within FIT; within SNAP degrees of the shank's
# direction made parallel to it; steeper than 3:1 and shorter than STEP_MAX made steps
FIT, SNAP, STEP_MAX, MERGE = 0.4, 5.0, 1.0, 0.1
CAMERA_X = 960
B = {'ssscr-1215': 15.0}

# Tools 5-9: (column window in px, nose radius, reference kind)
AUTO = {
    'sdjcr-1212': ((860, 990), 0.4, 'right'),
    'sclcl-1212': ((1030, 1175), 0.4, 'left'),
    'ssscr-1215': ((1190, 1320), 0.4, 'centre'),
    'sclcr-1212': ((1345, 1485), 0.4, 'right'),
    'sdncn-1212': ((1520, 1640), 0.4, 'centre'),
}
# Tools 1-4: traced polygons (px), holder and insert; the nose centre (px)
TRACED = {
    # LN12R-04, internal threading bar: insert tip pointing left (-c: towards the bore
    # wall); a neck 11 mm wide steps out to 12 mm at about 50 mm
    'ln-12': {
        'frame': 'internal',
        'insert': [(226, 414), (240, 401), (270, 401), (268, 428), (242, 428)],
        'holder': [(268, 400), (371, 400), (373, 455), (340, 462), (340, 1163),
                   (258, 1163), (258, 760), (266, 700), (266, 462), (258, 455),
                   (258, 430), (268, 428)],
        'nose': (226 + 0.05 * SX, 414),
    },
    # SWUCR1012J06, boring bar: trigon tip top left (nose radius 0.4)
    'swucr-1012': {
        'frame': 'internal',
        'insert': [(396, 400), (473, 413), (421, 479)],
        'holder': [(473, 414), (498, 417), (502, 425), (502, 1157), (421, 1157),
                   (423, 540), (425, 480), (421, 479)],
        'nose': (396 + 0.4 * SX, 400 + 0.4 * SY),
    },
    # QA1212R-03, parting: insert 3 mm wide on a narrow blade, the head widening at a
    # slant from s = 9.5 mm; nose centre at the leading (left) corner, radius 0.1
    'qa-1212': {
        'frame': 'external',
        'insert': [(582, 452), (604, 452), (604, 487), (582, 487)],
        'holder': [(580, 487), (602, 487), (602, 520), (612, 530), (635, 560),
                   (652, 580), (664, 592), (664, 1162), (585, 1162), (585, 690),
                   (577, 680), (577, 540), (580, 490)],
        'nose': (582 + 0.1 * SX, 452 + 0.1 * SY),
        # reach 9.5 mm (where the head starts to widen); width 3 mm about the corner
        'blade': (9.5, -0.1, 2.9),
    },
    # LW1212R-04, external threading: 60 degree insert, tip centred (radius 0.05);
    # the clamp's top slants back to the right; a block stands out on the left
    'lw-1212': {
        'frame': 'external',
        'insert': [(732, 462), (745, 490), (720, 490)],
        'holder': [(720, 490), (750, 491), (775, 510), (805, 525), (826, 536),
                   (826, 1168), (742, 1168), (742, 630), (738, 615), (715, 612),
                   (715, 588), (719, 580), (719, 492)],
        'nose': (732, 462 + 0.05 * SY),
    },
}


def rows_of(mask):
    """Leftmost and rightmost pixel of every non-empty row."""
    out = {}
    for y in np.nonzero(mask.any(1))[0]:
        xs = np.nonzero(mask[y])[0]
        out[int(y)] = (int(xs[0]), int(xs[-1]))
    return out


def sample(rows, xc, yc, k, s, half=3):
    """[c_lo, c_hi] at s (mm): the median of up to 2·half+1 rows, de-skewed; None if
    fewer than half+1 of them hold any pixel."""
    y = int(round(yc + s * SY))
    band = [rows[q] for q in range(y - half, y + half + 1) if q in rows]
    if len(band) < half + 1:
        return None
    lo, hi = np.median([b[0] for b in band]), np.median([b[1] for b in band])
    return [round((lo - xc) / SX - k * s, 3), round((hi - xc) / SX - k * s, 3)]


def fit_chain(pts, outer):
    """One side of the head as few straight edges: Douglas-Peucker to within FIT of the
    dense samples `pts` [(s, c)]; edges within SNAP degrees of the shank's direction
    made parallel to it, at their outermost sample (`outer` = -1 for the c_lo side, +1
    for c_hi); short steep edges made steps, placed where they keep the outer side.
    Returns the vertices [(s, c)], a step being two vertices at the same s."""
    def dp(i, j):
        s0, c0 = pts[i]
        s1, c1 = pts[j]
        worst, at = 0.0, None
        for q in range(i + 1, j):
            t = (pts[q][0] - s0) / (s1 - s0)
            d = abs(c0 + t * (c1 - c0) - pts[q][1])
            if d > worst:
                worst, at = d, q
        return [i, j] if worst <= FIT else dp(i, at)[:-1] + dp(at, j)
    keep = dp(0, len(pts) - 1)
    out = [list(pts[keep[0]])]
    for i, j in zip(keep, keep[1:]):
        (s0, c0), (s1, c1) = pts[i], pts[j]
        if abs(c1 - c0) <= np.tan(np.radians(SNAP)) * (s1 - s0):
            cover = (min if outer < 0 else max)(c for _, c in pts[i:j + 1])
            if abs(out[-1][1] - cover) > MERGE:
                out.append([s0, cover])
            else:
                out[-1][1] = (min if outer < 0 else max)(out[-1][1], cover)
            out.append([s1, cover])
        elif s1 - s0 < STEP_MAX and abs(c1 - c0) > 3 * (s1 - s0):
            if (c1 - c0) * outer > 0:
                out.append([s0, c1])  # outwards: at once
            else:
                out.append([s1, out[-1][1]])  # inwards: as late as the samples allow
            out.append([s1, c1])
        else:
            out.append([s1, c1])
    # merge vertices that coincide, and steps too small to matter, to the outer value
    merged = [out[0]]
    for q in out[1:]:
        last = merged[-1]
        if abs(q[0] - last[0]) < 1e-9 and abs(q[1] - last[1]) <= MERGE:
            last[1] = (min if outer < 0 else max)(last[1], q[1])
        else:
            merged.append(q)
    return merged


def chain_at(chain, s, side):
    """c of a chain at s, coming from below (side -1) or from above (+1) where it steps."""
    at = [c for sq, c in chain if abs(sq - s) < 1e-6]
    if at:
        return at[0] if side < 0 else at[-1]
    for (sa, ca), (sb, cb) in zip(chain, chain[1:]):
        if sa < s < sb:
            return ca + (s - sa) / (sb - sa) * (cb - ca)
    return chain[0][1] if s < chain[0][0] else chain[-1][1]


def clean_rows(head):
    """Rows [s, c_lo, c_hi] from both fitted sides: one per corner of either side, two
    where a side steps (its value just before and just after)."""
    lo = fit_chain([(r[0], r[1]) for r in head], -1)
    hi = fit_chain([(r[0], r[2]) for r in head], +1)
    out = []
    for s in sorted({round(p[0], 6) for p in lo + hi}):
        before = [round(chain_at(lo, s, -1), 2), round(chain_at(hi, s, -1), 2)]
        after = [round(chain_at(lo, s, +1), 2), round(chain_at(hi, s, +1), 2)]
        out.append([round(s, 2)] + before)
        if after != before:
            out.append([round(s, 2)] + after)
    return out


def plan_rows(rows, xc, yc, k, top_px, bottom_px, head_max, b):
    """The plan's rows: the head in straight edges from s = 0 to the plain shank, then
    the shank, exactly b wide from its face the camera sees square on, to its end."""
    s_end = (bottom_px - yc) / SY
    dense = []
    s = 0.0
    while s < s_end - 1.0:
        # 11 rows (1.5 mm): specks and notches of the segmentation shorter than that go
        v = sample(rows, xc, yc, k, s, half=5)
        if v:
            dense.append([round(s, 3)] + v)
        s += STEP
    # the plain shank: the median extents over s = 40-85 mm; the head ends at the last
    # row within head_max that stands more than 2·TOL off them (further down, the
    # segmentation's stray notches and specks on the long shanks are not shape; the
    # traced outlines have none and are taken whole)
    shank = [r for r in dense if 40 <= r[0] <= 85]
    lo, hi = np.median([r[1] for r in shank]), np.median([r[2] for r in shank])
    # (a deviation counts when it lasts 2 mm: shorter ones are specks of shading)
    dev = [r[0] <= head_max and (abs(r[1] - lo) > 2 * TOL or abs(r[2] - hi) > 2 * TOL)
           for r in dense]
    run, end = 0, 0
    for i, d in enumerate(dev):
        run = run + 1 if d else 0
        if run * STEP >= 2.0 or (d and i < 8):
            end = i
    head = dense[:end + 2]
    plan = clean_rows(head) if len(head) > 1 else [list(r) for r in head]
    # The camera stands above the middle of the photo (x = CAMERA_X px) and sees each
    # shank's side face beyond the top face's edge away from it: the near edge is the
    # top face's own, the shank is b wide from there.
    if xc + (lo + hi) / 2 * SX < CAMERA_X:
        hi = lo + b
    else:
        lo = hi - b
    lo, hi = round(float(lo), 2), round(float(hi), 2)
    # then a step to the plain shank (two rows at the same s), and the shank to its end
    plan += [[plan[-1][0], lo, hi], [round(s_end, 2), lo, hi]]
    return plan


out = {}
for tid, ((x0, x1), rn, kind) in AUTO.items():
    win = np.zeros_like(m)
    win[380:1180, x0:x1] = m[380:1180, x0:x1]
    rows = rows_of(win)
    top = min(rows)
    near = [rows[y] for y in range(top, top + int(4 * SY)) if y in rows]
    if kind == 'right':
        xc = min(l for l, r in near) + rn * SX
    elif kind == 'left':
        xc = max(r for l, r in near) - rn * SX
    else:
        xc = float(np.mean([(rows[y][0] + rows[y][1]) / 2
                            for y in range(top, top + int(6 * SY)) if y in rows]))
    yc = top + rn * SY
    ys = [y for y in rows if 25 <= (y - yc) / SY <= 85]
    k = np.polyfit([(y - yc) / SY for y in ys], [(rows[y][0] + rows[y][1]) / 2 / SX for y in ys], 1)[0]
    bottom = max(rows)
    out[tid] = {'frame': 'external', 'nose_centre_px': [round(xc, 1), round(yc, 1)],
                'skew_mm_per_mm': round(k, 4), 'rows': rows, 'xc': xc, 'yc': yc, 'k': k,
                'top': top, 'bottom': bottom, 'holder_rows': rows}

for tid, t in TRACED.items():
    def fill(poly):
        im = Image.new('1', (W, H), 0)
        ImageDraw.Draw(im).polygon(poly, fill=1, outline=1)
        return np.asarray(im)
    hm, im_ = fill(t['holder']), fill(t['insert'])
    xc, yc = t['nose']
    rows, hrows = rows_of(hm | im_), rows_of(hm)
    if 'blade' in t:
        # the blade under the insert is narrower than the insert (its side clearance),
        # finer than the photo resolves: held to the insert's width down to its reach
        reach, c_lo, c_hi = t['blade']
        for y in list(hrows):
            if (y - yc) / SY < reach:
                l, r = hrows[y]
                hrows[y] = (max(l, xc + c_lo * SX), min(r, xc + c_hi * SX))
    out[tid] = {'frame': t['frame'], 'nose_centre_px': [round(xc, 1), round(yc, 1)],
                'skew_mm_per_mm': 0.0, 'rows': rows, 'xc': xc, 'yc': yc, 'k': 0.0,
                'top': min(rows), 'bottom': max(rows), 'holder_rows': hrows}

tools = {}
for tid, t in out.items():
    prof = []
    for s in [1, 2, 3, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 25, 30, 40, 50, 60, 70, 80]:
        v = sample(t['rows'], t['xc'], t['yc'], t['k'], s, half=5)
        if v:
            prof.append([s, round(v[0], 2), round(v[1], 2)])
    tools[tid] = {
        'frame': t['frame'],
        'nose_centre_px': t['nose_centre_px'],
        'skew_mm_per_mm': t['skew_mm_per_mm'],
        'profile': prof,
        'plan': plan_rows(t['holder_rows'], t['xc'], t['yc'], t['k'], t['top'], t['bottom'],
                          HEAD_MAX if tid in AUTO else float('inf'), B.get(tid, 12.0)),
        'length_from_nose_bottom': round((t['bottom'] - t['top']) / SY, 1),
    }
json.dump({'source': "seller's photo of Paulimot set 2133, plan view; see SOURCE.md",
           'units': 'mm; rows [s, c_lo, c_hi] about the nose centre, s along the shank',
           'scale_px_per_mm': [SX, round(SY, 4)],
           'tools': tools}, sys.stdout, indent=1)
