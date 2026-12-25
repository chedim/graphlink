# SCRATCH (preview, not product): the face drawn from PARAMETERS at run time, cheap enough to run per frame.
# The head, hair, nose, cheeks and scanlines are computed ONCE per size (the same shading as gen2.face); a pose only repaints the
# small regions that move: the brows and eyes (upper box) and the mouth (lower box). Every number is a proposal, not approved.
import math, json, os
RAMP = " .'`:-~=+*oxX#%@"
def clamp(x, a=0.0, b=1.0): return max(a, min(b, x))
def smooth(e0, e1, x):
    t = clamp((x - e0) / (e1 - e0)); return t * t * (3 - 2 * t)

# ---- THE VULCAN LOOK (operator 2026-12-24: 'more like a Vulcan than a balloon'). Every number below is a PROPOSAL, not approved. The 2D face and the 3D head (headrender.py) both read them. ----
HEAD_A, HEAD_B, HEAD_CY = 0.46, 0.92, -0.02     # proposal: the head's half width and half height in the face box's units (u, v in -1..1), and its centre's v: narrower and longer than the old 0.50 / 0.93
JAW_TAPER, JAW_FROM, JAW_TO = 0.40, -0.03, 0.95  # proposal: the width falls linearly from 1 at v = JAW_FROM (cheekbones about at eye level) to 1 - JAW_TAPER at v = JAW_TO: a straight, angular taper to a narrow chin
HAIR_V, HAIR_SIDE_V, HAIR_SIDE_FRAC = -0.62, -0.46, 0.85
HAIR_ARCH = 0.06       # proposal: the fringe's lower edge rises by this (v) per unit of u squared toward the sides: a soft arch, not a ruled helmet line   # proposal: the flat bowl-cut fringe's lower edge (v), how far the hair comes down at the sides (v), and from what share of the head's half width at that row
EAR_V0, EAR_V1, EAR_W, EAR_LEAN, EAR_Z = -0.32, 0.07, 0.080, 0.035, -0.05   # proposal: the pointed ear: tip row, lobe row, base width (u), how far the tip leans outward (u), and its depth behind the head's centre (3D plate)
BROW_SLANT, BROW_ARCH, BROW_THICK, BROW_REACH = 0.16, 0.037, 0.031, 0.16     # proposal: the upswept brow: rise of the outer end per unit of u from the eye's centre, a small extra arch, its half thickness (v), and how far it reaches from the eye's centre (u)
MOUTH_W, LIP0 = 0.18, 0.013
MOUTH_SMILE = 0.10     # proposal: added to the pose's mouth curve (clamped to -1..1) so the resting face is warm; frowns of the moods stay frowns                      # proposal: the thin mouth line: half width (u) and half thickness when closed (v)
EDGE_FADE = (0.40, 0.65, 0.85)         # proposal: how much of its brightness the outermost, second and third ring of the silhouette keeps (the ramp steps lighter toward the outside)
EDGE_DROP = (0.45, 0.15, 0.0)          # proposal: the share of the cells of those rings left empty by the fixed dither (a space: the graph layer behind shows through it)
EDGE_BUCKET_DEG = 15.0                 # proposal: the dither pattern is the same inside a pose bucket of this many degrees (it re-rolls only when the head turns past one: no flicker)
FRINGE_JAG, FRINGE_FADE = 0.035, 0.045  # proposal: how far (v) the fringe's lower edge wanders per column (hair strands) and the width of its fade into the skin
# ---- CHARACTERS (operator 2026-12-24: tux and baby heads in the SAME shaded-ASCII style). The values above are the `vulcan` character; characters.json holds the others as overrides of them.
# A part a character does not have is switched off by a zero size / gain. Every number here is a PROPOSAL, not approved. ----
EYE_U, EYE_V, EYE_RX, EYE_RYK = 0.20, -0.14, 0.11, 0.055   # proposal: the eyes: |u| of the centre, v of the centre, half width (u), and half height per unit of the pose's eye opening (v)
EYE_PRX, EYE_PRY, EYE_WHITE = 0.035, 0.045, 0.95           # proposal: the pupil's half width and half height (u, v) and the brightness of the eye's white
EYE_SOCK, EYE_RING = 0.075, 0.0       # proposal: the shadow around the eye (its half height in v; 0 = none) and a thin dark outline (share of the eye's size; 0 = none)
GLINT = (0.0, 0.0, 0.0)               # proposal: the highlight in the pupil: its offset in pupil radii (x, y) and its radius (u); radius 0 = none
BROW_V = -0.27                        # proposal: the brow's centre line (v)
MOUTH_V, MOUTH_AMP = 0.46, 0.07       # proposal: the mouth's centre line (v) and how far a smile / an open mouth moves it (v)
BODY_B, BODY_SHADE = 0.55, 1.0        # proposal: the head's base brightness and how much of the baked shading shows (a dark head: a low base)
CHEEKBONE = 0.12                      # proposal: the cheekbone's light and the hollow under it (0 = none)
NOSE_BUMP = (-0.08, 0.22, 0.18, 0.014)    # proposal: the nose's bridge: from v, to v, how much lighter, half width (u); gain 0 = none
NOSTRIL = (0.24, 0.055, 0.016)            # proposal: the nostrils' line: v, half width (u), half thickness (v); width 0 = none
NOSE_BOX = (0.10, -0.08, 0.27)            # proposal: where a tap is a boop: half width (u), top and bottom (v)
CROWN_V, CROWN_DARK, CROWN_JAG = -9.0, 0.5, 0.05   # proposal: the darker tuft of feathers above this row (v; -9 = none), its brightness factor, how far its lower edge wanders per column (v)
PATCH, PATCH_B = [], 0.88             # proposal: light patches on the head, each (centre u, centre v, half width, half height), and their brightness
ACCENT = []                           # proposal: parts drawn in the accent colour (a beak, cheeks), each (centre u, centre v, half width, half height, brightness)
BEAK = ()                             # proposal: a wedge beak in the accent colour: (top v, tip v, half width at the top (u), seam v, brightness above the seam, brightness below it, how far the tip sticks out of the head (depth units)); () = none
BEAK_ACC, BEAK_CURVE = 1, 1.0   # proposal (dolphin, parrot): BEAK_ACC 1 = the beak is in the accent colour, 0 = in the head's own colour (a dolphin's snout); BEAK_CURVE = the exponent of the wedge's sides: 1 = straight, below 1 = a bulging arch (a parrot's beak)
TUFTS, TUFT_B = (), 0.9                # proposal: downy tufts on the head: each (base u, base v, length (v), lean (u per v, away from the base), half width at the base (u)), thinning to a point; they are painted light on the head, a chick's fluff; TUFT_B is their brightness
CURL = (0.0, 0.0, 0.0, 0.0)           # proposal: a single curl of hair: centre u, centre v, radius, thickness (u); radius 0 = none
EAR_ROUND = 0                         # proposal: 1 = a round ear (widest in the middle), 0 = the leaf; an ear needs EAR_W > 0
UP_BOX, LO_BOX = (0.04, 0.38, -0.50, -0.02), (0.00, 0.22, 0.34, 0.66)   # proposal: the boxes (|u| from, |u| to, v from, v to) in which brows and eyes, and the mouth, are repainted
# ---- THE COSSACK's hair (operator 2026-12-24: 'maybe it should grow into a cossack'): the oseledets (one long lock from the shaved crown) and a long drooping moustache, both in the accent colour.
# A hair part is a thick stroke along a smooth path; a path is control points (u, v, m): m = 0 lies on the head's surface, m = 1 hangs free beside it (m between: the lock leaves the head). An empty path = no part. All numbers are PROPOSALS, not approved. ----
HEAD_C = 0.46         # proposal: the head's depth semi-axis (the 3D head and the hair parts share it)
LOCK_PTS = ()         # proposal: the oseledets' path, from the crown down the temple and free beside the face, (u, v, m) each; () = none
LOCK_W = (0.022, 0.017)         # proposal: the lock's half width (u, v units) at its root and at its end
LOCK_TUFT = (0.12, 0.034)       # proposal: the share of the lock's length that swells into the tuft at its end, and its half width at the end
LOCK_B, LOCK_HANG_Z, LOCK_LIFT, LOCK_SWING = 0.80, 0.06, 0.025, 0.12   # proposal: its brightness, its depth beside the head, how far it lies above the surface, and how far (u) its end swings at full swing
MUS_PTS = ()          # proposal: the moustache's path on the head's right (u > 0), (u, v) each; the left lobe is the mirror; () = none
MUS_W, MUS_B, MUS_LIFT = (0.040, 0.016), 0.82, 0.04   # proposal: its half width at the root and at the tip, its brightness and how far it lies above the surface
HAIR_HIDE_Z = -0.02   # proposal: a hair point whose turned depth is below this, behind the head's cells, is hidden
# ---- THE OCTOPUS (operator 2026-12-24: 'dolphins, whales and octopi'). A tall rounded MANTLE (the head's own ellipse: tall, widest above the eyes, narrowing below them by the jaw taper), eyes with a horizontal SLIT pupil,
# a small siphon in the accent colour between the eyes, and ARMS: free strokes that hang below the head, each swinging with the head's turn with its own lag and a slow wave of its own. A part a character does not have is 0 / empty. All numbers are PROPOSALS, not approved. ----
SLIT_HALF = (0.0, 0.0)          # proposal: the pupil as a horizontal bar: half width (u) and half height (v); width 0 = the elliptical pupil (EYE_PRX, EYE_PRY)
ARMS = ()                       # proposal: the arms' paths, each a list of (u, v, m) like the lock's (m = 0 on the head's surface, 1 free); () = none
ARM_W = (0.026, 0.015)          # proposal: an arm's half width (u, v units) at its root and at its end (about 3 and 2 cells at 120 wide)
ARM_B, ARM_TIP, ARM_TIP_B = 0.74, 0.20, 0.95    # proposal: the arm's brightness, the share of its length at the end drawn in the accent colour (the curl), and the brightness there
ARM_HANG_Z, ARM_LIFT = 0.06, 0.02               # proposal: the depth of a free arm in front of the head's centre plane, how far its root lies above the surface
ARM_SWING, ARM_WAVE, ARM_PERIOD = 0.14, 0.045, 4.2   # proposal: how far (u) an arm's end swings at full head swing, the amplitude (u) of its own wave, the wave's period (s); each arm's phase differs
MANTLE_SPOTS = ()               # proposal: chromatophore spots on the mantle: each (u, v, radius, gain): a lighter (gain > 0) or darker (gain < 0) round spot with a soft edge
MANTLE_BOX = (0.0, 0.45, -0.92, -0.52)   # proposal: the box (|u| from, |u| to, v from, v to) in which the spots are painted
MANTLE_DRIFT, MANTLE_PERIOD = 0.025, 11.0   # proposal: how far (u, v) a spot wanders and the period (s) of its slow drift
# ---- THE SHEEP (operator 2026-12-24: 'the sheep from warcraft'; the poke easter egg, SHEEP.md). WOOL = a thick bumpy cap and ring round a small dark face: (face centre v, face half width u, face half height v, wool brightness, its clump spread, fade width into the face, how far the clumps bite into the outline, lobes round the head). () = none. EAR_K darkens the ears. All numbers are PROPOSALS, not approved. ----
WOOL = ()
EAR_K = 1.0
EYE_SLANT = 0.0       # proposal (cat): a permanent slant of the eye: the outer end sits higher by this share of the eye's width; 0 = none
MOUTH_DOUBLE = 0      # proposal (cat): 1 = the mouth is two small arcs, a 'w'; 0 = one arc
EAR_INNER = (0.0, 0.0)   # proposal (cat): the ear's inner triangle: its share of the ear's width and its brightness; (0, 0) = none
EYE_LID = 0.0         # proposal (Butters): the share of the open eye's height the upper lid covers in the neutral pose (a drowsy, content look); it lifts as the eye opens wider (0 at an opening of 1.0) and 0 = none
EAR_BLUNT = 0.0       # proposal (Butters): the share of a pointed ear's length cut off at the tip, so the tip is blunt, not sharp; 0 = sharp
MISSING_EYE = None     # proposal (Butters): 'left' | 'right' | None: the cat's own side that has no eye (his left = the viewer's right); that side is a gently closed, sunken lid (a soft curved line, no pupil) at every blink and angle
BEAK_X = ()          # proposal (crow): a sturdy beak: (tip width as a share of the top width, ridge half width (u), ridge gain, seam half thickness (v), seam brightness, hook length (v) below the tip, hook brightness); () = the plain wedge of BEAK
EAR_POINT = ()        # proposal (owl, cat): a pointed ear standing UP from the head's upper side, as a triangle: (base u, base v, tip u, tip v, half base width u); the ear is drawn on both sides; () = none (the leaf ear of EAR_W is used)
# ---- THE ROBOT HEAD (BIT) (operator 2026-12-24: the Bit -> Byte -> Mega line looks like robots). Prototype constants; every default below is today's look. All numbers are PROPOSALS, not approved. ----
SQUARENESS = 1.0      # proposal: the head's cross section is |x/a|^p + |y/b|^p = 1 with p = 2 * SQUARENESS: 1.0 = today's ellipse / ellipsoid, 2.5 = a rounded cube (headrender._map_sq)
BITE = ()          # proposal (the byteline): a round chunk taken out of the head's outline (an Apple-style bite, our own drawing): (centre u, centre v, radius) in the box's units; the cut goes through the whole depth of the head, so it stays a bite at every turn and roll; () = none
EYE_SHAPE = 2.0       # proposal: the eye outline's exponent: 2 = today's ellipse, 8 = nearly a square pixel
MOUTH_B = 0.08       # proposal: the mouth's brightness (today 0.08, a dark slit; the robot's dot is a lit cell: 0.95)
EYE_LINE = 0.012      # proposal: half thickness (v) of a closed eye's line (today's 0.012); a tiny head needs about half a cell
EYE_ARCH = 0.0        # proposal: a smiling mood (mouth curve above 0.3) bends the eye into an arch (a curved cell row); 0 = never
EYE_DROOP = 0.0       # proposal: the worried / angry brow tilt shears the eye so its outer end sinks (sad) or rises (angry); 0 = never
SCALE = 1.0           # proposal: the figure's size in its box: 1.0 = today's; below 1 the head is drawn on a grid of this share of the box and centred in it (scaled.py)
FACET_SEEDS = ()      # proposal (crystal, gem): the texture is cut into facets: each seed (u, v, gain) lights the cells nearest to it by `gain`; () = none
FACET_EDGE = 0.012    # proposal: a cell whose two nearest seeds are this near (u units) in distance is on a ridge between two facets
FACET_RIDGE = 0.22    # proposal: how much lighter a ridge is
GLOW = (0.0, 0.0, 1.0, 0)   # proposal (star, gem, gas cloud): a halo outside the head: (reach in u, peak brightness, falloff power, 1 = in the accent colour); peak 0 = none
RAYS = (0, 0.0, 0.0, 0.0, 0.0, 0.0)   # proposal (star): (rays, first radius as a share of the head's, length (u), half width (u), breathing share, turns per second); 0 rays = none
RAYS_B = 0.9          # proposal: the rays' brightness at the root (it fades to about 45% at the tip)
RAYS_ACC = 0          # proposal: 1 = the rays are in the accent colour
ORBITS = ()           # proposal (atom): each (rx, ry, tilt in degrees, electrons, seconds a turn, phase): a tilted ellipse round the head with electrons going round it; () = none
ORBIT_B = 0.4         # proposal: the orbits' dotted path brightness (the far half is 55% of it)
ORBIT_DEPTH = 0.55    # proposal: how far an orbit's near and far halves come out of and go behind the head's plane, as a share of its rx
ELECTRON_B = 0.98     # proposal: an electron's brightness (accent colour)
ELECTRON_R = 0.032    # proposal: an electron's half width (u)
PUFFS = ()            # proposal (gas cloud): drifting lobes of haze outside the head: each (u, v, radius, drift, phase); () = none
PUFF_B = 0.5          # proposal: the haze's brightness at its densest
RIM = (0.0, 0.0)      # proposal (amoeba): a lighter rim round the head, like a cell's membrane: (its width as a share of the radius, how much lighter); width 0 = none
LOBES = ()            # proposal (amoeba): the pseudopods: lobes of the body that grow, shrink and wander: each (u, v, radius, reach, phase); drawn behind the head in its own brightness; () = none
LOBE_B = 0.42         # proposal: the lobes' brightness (the body's own, a little lighter at the middle)
SPARKLE_PTS = ()      # proposal (gem): twinkles at these points (u, v, phase 0..1); () = none
SPARKLE_PERIOD_S = 2.4   # proposal: seconds a twinkle takes to come round again
CHAR_FILE = os.environ.get('FACE_CHARACTERS', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'characters.json'))   # (the env override is for test runs only)
_BASE = {k: v for k, v in dict(globals()).items() if k.isupper() and k not in ('RAMP', 'CHAR_FILE')}   # the vulcan: what every other character overrides
DATA_KEYS = ('cues', 'flip_lines', 'boops', 'roll_lines', 'battery', 'meow_lines', 'chomp_lines', 'done_line', 'rear', 'bored')    # the keys of a characters.json entry that are the player's data, not renderer constants (a character's poke lines, BOOPS.md; cues: docs/console-face.md 5j; flip_lines: Bit's bit-flip)
ACC0 = 0xE000    # an accent cell is the ramp character shifted into this private range: the player prints the ramp character in the accent colour
def ridx(ch): return ord(ch) - ACC0 if ord(ch) >= ACC0 else RAMP.index(ch)
def rch(i, acc): return chr(ACC0 + i) if acc else RAMP[i]
def _num(x): return isinstance(x, (int, float)) and not isinstance(x, bool)
def _lerp(a, b, w): return a + (b - a) * w
def _scaled(p, size, k): return tuple(x * k if n in size else x for n, x in enumerate(p))
def _kf(name, chars):
    """a keyframe: ALL the constants of the character `name` (the vulcan = the base)"""
    spec = {} if name == 'vulcan' else {k: v for k, v in chars[name].items() if k not in DATA_KEYS}
    bad = [k for k in spec if k not in _BASE]
    if bad: raise KeyError('unknown constant %s in character %s' % (bad, name))
    d = dict(_BASE); d.update(spec); return d
def _blend_const(key, A, B, w, rec):
    """one constant between two keyframes at weight w (0 < w < 1). A number is interpolated; a part one keyframe does not have grows in / shrinks away by its size, never pops; what has no such rule is the nearer keyframe's"""
    a, b = A[key], B[key]
    if a == b: return a
    if key in rec['sentinel']:                    # -9 = none: a part that grows in from the top of the head (a fringe lowering over the head)
        if a <= -5 and b <= -5: return a
        top = _lerp(A['HEAD_CY'] - A['HEAD_B'], B['HEAD_CY'] - B['HEAD_B'], w) - 0.02
        return _lerp(top if a <= -5 else a, top if b <= -5 else b, w)
    if key in rec['hold']:                        # a flag (a round ear) belongs to the keyframe that has the part (its size is what fades)
        part = rec['hold'][key]; pa, pb = A[part] > 0, B[part] > 0
        return a if (pa and not pb) else b if (pb and not pa) else (b if w >= 0.5 else a)
    if key in rec['union']:                       # the repaint boxes hold both keyframes' features: the union, so no feature is ever cut
        return (min(a[0], b[0]), max(a[1], b[1]), min(a[2], b[2]), max(a[3], b[3]))
    if key in rec['items']:                       # a list of parts: one only a keyframe has shrinks away / grows in by its size
        size = rec['items'][key]
        if len(a) == len(b): return [tuple(_lerp(x, y, w) for x, y in zip(p, q)) for p, q in zip(a, b)]
        out = [_scaled(p, size, 1.0 - w) for p in a] + [_scaled(p, size, w) for p in b]
        return [p for p in out if all(p[n] > 1e-3 for n in size)]
    if key in rec['single']:                      # one part (a curl, a glint, a beak): the keyframe without it has size 0 (or nothing): the part of the other one scales
        size = rec['single'][key]
        sa = len(a) > 0 and all(a[n] > 0 for n in size); sb = len(b) > 0 and all(b[n] > 0 for n in size)
        if sa and sb: return tuple(_lerp(x, y, w) for x, y in zip(a, b))
        if sa: return _scaled(a, size, 1.0 - w)
        if sb: return _scaled(b, size, w)
        return a
    if _num(a) and _num(b): return _lerp(a, b, w)
    if isinstance(a, (list, tuple)) and isinstance(b, (list, tuple)) and len(a) == len(b) and all(_num(x) for x in (*a, *b)):
        return tuple(_lerp(x, y, w) for x, y in zip(a, b))
    return b if w >= 0.5 else a
def aging_rec(): return json.load(open(CHAR_FILE))['aging']
def set_aging(age):
    """the constants of the `aging` character at `age` 0..1: the keyframes of characters.json['aging'] (baby, bubblehead, vulcan), blended; at a keyframe's own age the constants ARE that character's"""
    chars = json.load(open(CHAR_FILE)); rec = chars['aging']; kf = rec['keyframes']; age = clamp(age)
    for n in range(len(kf) - 1):
        if age <= kf[n + 1][0]: break
    (a0, n0), (a1, n1) = kf[n], kf[n + 1]; t = clamp((age - a0) / (a1 - a0))
    A, B = _kf(n0, chars), _kf(n1, chars)
    new = A if t <= 0.0 else B if t >= 1.0 else {k: _blend_const(k, A, B, t * t * (3 - 2 * t), rec) for k in A}      # smoothstep between two neighbours: it rests at each keyframe
    globals().update(_BASE); globals().update(new)
def set_character(name, age=0.0):
    """switch the constants to the character `name` of characters.json (the vulcan = the values above; `aging` = the blend at `age`); an unknown name or constant raises and changes nothing"""
    if name == 'aging': return set_aging(age)
    spec = {} if name == 'vulcan' else {k: v for k, v in json.load(open(CHAR_FILE))[name].items() if k not in DATA_KEYS}
    bad = [k for k in spec if k not in _BASE]
    if bad: raise KeyError('unknown constant %s in character %s' % (bad, name))
    globals().update(_BASE); globals().update(spec)
def rnd(i, j, bx=0, by=0):
    """a fixed pseudo-random number in 0..1 from the cell and the pose bucket: the same everywhere, never from the time"""
    h = (i * 73856093) ^ (j * 19349663) ^ (bx * 83492791) ^ (by * 2654435761) & 0xFFFFFFFF
    h = (h ^ (h >> 13)) * 1274126177 & 0xFFFFFFFF
    return ((h ^ (h >> 16)) & 0xFFFF) / 65536.0
def edge_rings(mask, W, H, thin=()):
    """[(j, i, ring)] with ring 1, 2, 3 = Chebyshev distance 1..3 from the outside (the grid's border counts as outside); `mask` is a list of H rows of W truthy/falsy"""
    R = [int(''.join('1' if m else '0' for m in reversed(row)), 2) for row in mask]
    def erode(R):
        out = []
        for j in range(H):
            x = (R[j - 1] if j > 0 else 0) & R[j] & (R[j + 1] if j + 1 < H else 0)
            out.append(x & (x << 1) & (x >> 1))
        return out
    cur = R; res = []
    for ring in (1, 2, 3):
        nxt = erode(cur)
        for j in range(H):
            x = cur[j] & ~nxt[j]
            while x:
                low = x & -x; i = low.bit_length() - 1; x ^= low
                if ring == 1 or (j, i) not in thin: res.append((j, i, ring))      # a thin part (an ear) fades only at its own outline, so it keeps a body
        cur = nxt
    return res
def soften(rows, rings, bx, by):
    """the silhouette is not a hard line: the outer rings step lighter on the ramp and a fixed dither leaves some of their cells empty. `rows` = list of lists of chars"""
    for j, i, ring in rings:
        ch = rows[j][i]
        if ch == ' ': continue
        if rnd(i, j, bx, by) < EDGE_DROP[ring - 1]: rows[j][i] = ' '
        else: rows[j][i] = rch(int(ridx(ch) * EDGE_FADE[ring - 1]), ord(ch) >= ACC0)
def bucket(yaw_deg, pitch_deg): return int(round(yaw_deg / EDGE_BUCKET_DEG)), int(round(pitch_deg / EDGE_BUCKET_DEG))
def jaw_w(v): return 1.0 - JAW_TAPER * smooth(0.0, 1.0, (v - JAW_FROM) / (JAW_TO - JAW_FROM))
def head_edge(v):
    """the head's half width (u) at row v: the tapered ellipse; 0 outside it"""
    hy = (v - HEAD_CY) / HEAD_B
    return 0.0 if abs(hy) >= 1.0 else HEAD_A * jaw_w(v) * math.sqrt(1.0 - hy * hy)
def ear_b(u, v):
    """brightness of the pointed ear at (u, v) outside the head, or None: a leaf from the lobe (width EAR_W) up to a tip that leans outward"""
    if EAR_POINT:
        bu, bv, tu, tv, hw = EAR_POINT
        if not (tv <= v <= bv): return None
        if EAR_BLUNT and (bv - v) / (bv - tv) > 1.0 - EAR_BLUNT: return None
        t = (bv - v) / (bv - tv); au = abs(u); c = bu + (tu - bu) * t; w = hw * (1.0 - t)
        if abs(au - c) > w: return None
        if EAR_INNER[0] > 0 and abs(au - c) < w * EAR_INNER[0] and 0.12 < t < 0.88: return EAR_INNER[1] * EAR_K
        return (0.22 if (abs(au - c) > w - 0.014 or t > 0.93) else 0.60 - 0.18 * t) * EAR_K
    if EAR_W <= 0 or not (EAR_V0 <= v <= EAR_V1): return None
    t = (EAR_V1 - v) / (EAR_V1 - EAR_V0)             # 0 at the lobe, 1 at the tip
    e = head_edge(v); au = abs(u); lo = e + EAR_LEAN * t ** 1.5; hi = lo + EAR_W * ((1.0 - (2 * t - 1) ** 2) ** 0.5 if EAR_ROUND else (1.0 - t) ** 0.7)
    if au <= e or not (lo <= au <= hi): return None
    return (0.28 if (au < lo + 0.012 or au > hi - 0.012) else 0.62 - 0.14 * t) * EAR_K
def brow_hit(u, v, s, browr, brows):
    """is (u, v) on the brow of the eye on side s? The Vulcan base (outer end up) plus the expression's raise (browr) and tilt (brows)"""
    bx = u - s * EYE_U; bs = bx * s
    line = BROW_V - 0.05 * browr + 0.45 * brows * bs - BROW_SLANT * bs - BROW_ARCH * (1.0 - min(1.0, (bs / BROW_REACH) ** 2))
    return abs(bx) < BROW_REACH and abs(v - line) < BROW_THICK

def paint_up(u, v, b, p, skip=0):
    """brightness at (u, v) in the upper box after the brows and the eyes (not the eye on side `skip`: the far eye of a turned head); p = (eyes, look, lookv, browr, brows, ew, cross). ONE function for the 2D face and the 3D head"""
    eyes, look, lookv, browr, brows, ew, cross = p[:7]; curve = p[7] if len(p) > 7 else 0.0
    for s in (-1, 1):
        if brow_hit(u, v, s, browr, brows): b = 0.12
    for s in (-1, 1):
        if s == skip: continue
        ex = (u - s * EYE_U) / EYE_RX; ey = (v - EYE_V) / ew
        if MISSING_EYE and s == (1 if MISSING_EYE == 'left' else -1):
            dip = 0.5 * (1.0 - min(1.0, ex * ex)) * 0.09 * EYE_RYK / 0.15      # the lid is a smile-shaped line, like a sleeping eye
            if abs(ex) < 1 and abs(v - EYE_V - dip + 0.03) < 0.028: b = 0.62
            elif ex * ex + ((v - EYE_V) / 0.075) ** 2 < 1.5: b = min(b, 0.12)      # the sunken ring round it
            continue
        ez = ey + EYE_SLANT * ex * s if EYE_SLANT else ey
        if EYE_ARCH or EYE_DROOP:                                  # the mood shapes the eye: a smile arches it, a worried tilt lowers its outer end, an angry one raises it
            w = clamp((curve - 0.3) / 0.4) if eyes > 0.25 else 0.0
            ez = (ez - EYE_ARCH * w * (ex * ex - 0.5) - EYE_DROOP * brows * (ex * s)) * (1.0 + 0.8 * w)
        if (ex * ex + ez * ez < 1) if EYE_SHAPE == 2.0 else (abs(ex) ** EYE_SHAPE + abs(ez) ** EYE_SHAPE < 1):
            b = EYE_WHITE if eyes > 0.25 else 0.15
            if eyes > 0.25:
                cx = u - s * EYE_U - look * 0.05 + s * cross * 0.07; cy = v - EYE_V - 0.02 * lookv      # from the pupil's centre
                if (abs(cx) < SLIT_HALF[0] and abs(cy) < SLIT_HALF[1]) if SLIT_HALF[0] > 0 else ((cx / EYE_PRX) ** 2 + (cy / EYE_PRY) ** 2 < 1):
                    b = 0.05
                    if GLINT[2] > 0 and ((cx - GLINT[0] * EYE_PRX) / GLINT[2]) ** 2 + ((cy - GLINT[1] * EYE_PRY) / GLINT[2]) ** 2 < 1: b = 0.98
                if EYE_LID and ez < -(1.0 - 2.0 * EYE_LID * clamp((1.0 - eyes) / 0.45)): b = 0.30
        elif eyes > 0.25 and EYE_SOCK > 0 and (ex * ex + ((v - EYE_V) / EYE_SOCK) ** 2) < 1.6: b = min(b, 0.18)
        elif eyes > 0.25 and EYE_RING > 0 and ex * ex + ey * ey < (1.0 + EYE_RING) ** 2: b = min(b, 0.15)
        if eyes <= 0.25 and abs(ex) < 1 and abs(v - EYE_V) < EYE_LINE: b = 0.1
    return b
def paint_lo(u, v, b, curve, mopen):
    """brightness at (u, v) in the lower box after the mouth"""
    if abs(u) < MOUTH_W:
        k = 1 - (u / MOUTH_W) ** 2 if not MOUTH_DOUBLE else 1 - ((abs(u) - MOUTH_W / 2) / (MOUTH_W / 2)) ** 2
        y = MOUTH_V + MOUTH_AMP * clamp(curve + MOUTH_SMILE, -1.0, 1.0) * k                       # the mouth's centre line: a smile sags in the middle, a frown lifts it
        if abs(v - y) < LIP0 + MOUTH_AMP * mopen * k: b = MOUTH_B
    return b
def blob(u, v, cu, cv, rx, ry): return ((u - cu) / rx) ** 2 + ((v - cv) / ry) ** 2
def paint_mantle(u, v, b, tm):
    """brightness at (u, v) on the mantle after the chromatophore spots at time tm (s): each spot wanders slowly (its own phase), a soft round edge"""
    for k, (su, sv, r, g) in enumerate(MANTLE_SPOTS):
        a = 6.2831853 * tm / MANTLE_PERIOD
        e = blob(u, v, su + MANTLE_DRIFT * math.sin(a + 1.7 * k), sv + MANTLE_DRIFT * math.cos(0.7 * a + 2.3 * k), r, r)
        if e < 1.0: b = clamp(b + g * (1.0 - e))
    return b

_HAIR = {}
def _spline(pts, n):
    """a Catmull-Rom path through the control points (tuples of floats), n samples; returns the sample tuples"""
    P = [pts[0]] + list(pts) + [pts[-1]]; out = []; seg = len(pts) - 1
    for k in range(n):
        x = k / (n - 1) * seg; s = min(int(x), seg - 1); t = x - s; a, b, c, d = P[s], P[s + 1], P[s + 2], P[s + 3]
        out.append(tuple(0.5 * ((2 * b[q]) + (-a[q] + c[q]) * t + (2 * a[q] - 5 * b[q] + 4 * c[q] - d[q]) * t * t + (-a[q] + 3 * b[q] - 3 * c[q] + d[q]) * t ** 3) for q in range(len(a))))
    return out
def hair_cells(W, H, yaw_deg, pitch_deg, swing=0.0, tm=0.0, roll_deg=0.0, scale=1.0):
    """the cossack's lock and moustache and the octopus's arms for a head turned by yaw and pitch: [(j, i, v, brightness, accent, depth)] one per cell (the nearest stroke point wins). ONE function for the 2D face (yaw = pitch = 0) and the 3D head.
    `swing` is the lock's (a number) and, for the arms, a number for all of them or a list with one per arm; `tm` is the time (s) of the arms' own waves"""
    if not (LOCK_PTS or MUS_PTS or ARMS): return []
    sws = list(swing) if isinstance(swing, (list, tuple)) else [swing] * max(1, len(ARMS))
    lock_sw = sws[0]; arm_sh = [int(round((sws[k % len(sws)] * ARM_SWING + ARM_WAVE * math.sin(6.2831853 * tm / ARM_PERIOD + 2.4 * k)) * 200)) for k in range(len(ARMS))]   # each arm's shift (u), quantised to 1/200
    key = (W, H, int(round(yaw_deg)), int(round(pitch_deg)), int(round(roll_deg)), int(round(scale * 100)), int(round(lock_sw * 20)), tuple(arm_sh), repr((LOCK_PTS, MUS_PTS, ARMS, LOCK_W, MUS_W, ARM_W, LOCK_TUFT, LOCK_B, MUS_B, ARM_B, ARM_TIP)))
    got = _HAIR.get(key)
    if got is not None: return got
    yaw = math.radians(int(round(yaw_deg))); pitch = math.radians(int(round(pitch_deg))); sw = int(round(lock_sw * 20)) / 20.0
    cy, sy, cp, sp = math.cos(yaw), math.sin(yaw), math.cos(pitch), math.sin(pitch); best = {}
    roll = math.radians(int(round(roll_deg))); cr, sr = math.cos(roll), math.sin(roll); sc = int(round(scale * 100)) / 100.0
    def stroke(samples, wfun, bright, lift, hang, shift=0.0, accf=None):
        n = len(samples)
        for k, smp in enumerate(samples):
            u, v, m = smp[0], smp[1], (smp[2] if len(smp) > 2 else 0.0); t = k / (n - 1); qy = v - HEAD_CY
            jw = jaw_w(v); a2, c2 = HEAD_A * jw, HEAD_C * jw; s = 1.0 - (u / a2) ** 2 - (qy / HEAD_B) ** 2
            zs = c2 * math.sqrt(s) + lift if s > 0 else 0.02
            z = (1.0 - m) * zs + m * hang; x = u + shift * m * t * t
            x1 = cy * x + sy * z; z1 = -sy * x + cy * z; y2 = cp * qy - sp * z1; z2 = sp * qy + cp * z1
            if roll_deg: x1, y2 = (cr * x1 - sr * y2) * sc, (sr * x1 + cr * y2) * sc      # the roll about the head's centre (and the figure drawn smaller when it would not fit)
            vv = y2 + HEAD_CY
            w = wfun(t) * (sc if roll_deg else 1.0); c0 = int(x1 * W / 2 + W / 2); r0 = int(vv * H / 2 + H / 2); rc = int(w * W / 2) + 2; rr = int(w * H / 2) + 2
            for j in range(r0 - rr, r0 + rr + 1):
                if not 0 <= j < H: continue
                vc = (j + 0.5 - H / 2) / (H / 2)
                for i in range(c0 - rc, c0 + rc + 1):
                    if not 0 <= i < W: continue
                    d2 = ((i + 0.5 - W / 2) / (W / 2) - x1) ** 2 + (vc - vv) ** 2
                    if d2 >= w * w: continue
                    ac = accf is None or accf(t); b = (ARM_TIP_B if accf is not None and ac else bright) * (1.0 - 0.35 * d2 / (w * w)); old = best.get((j, i))
                    if old is None or z2 > old[3]: best[(j, i)] = (vc, b, ac, z2)
    if LOCK_PTS:
        t0 = 1.0 - LOCK_TUFT[0]
        stroke(_spline(LOCK_PTS, 260), lambda t: LOCK_W[0] + (LOCK_W[1] - LOCK_W[0]) * t + (LOCK_TUFT[1] - LOCK_W[1]) * smooth(t0, 0.97, t) * (1.0 if t < 0.985 else 0.5), LOCK_B, LOCK_LIFT, LOCK_HANG_Z, sw * LOCK_SWING)
    if MUS_PTS:
        for sgn in (-1, 1):
            stroke(_spline([(sgn * p[0], p[1], 0.0) for p in MUS_PTS], 140), lambda t: MUS_W[0] + (MUS_W[1] - MUS_W[0]) * t, MUS_B, MUS_LIFT, 0.0, 0.0)
    for k, path in enumerate(ARMS):        # the octopus's arms: a thick stroke along each path, green with the end curl in the accent colour, each shifted by its own swing and wave
        stroke(_spline(path, 90), lambda t: ARM_W[0] + (ARM_W[1] - ARM_W[0]) * t, ARM_B, ARM_LIFT, ARM_HANG_Z, arm_sh[k] / 200.0, lambda t: t > 1.0 - ARM_TIP)
    out = [(j, i, vc, b, ac, z2) for (j, i), (vc, b, ac, z2) in best.items()]
    if len(_HAIR) > 200: _HAIR.clear()
    _HAIR[key] = out; return out

class FaceR:
    """pose = (eyes 0..1, look -1..1, lookv -1(up)..1(down), browr -1(low)..1(raised), brows -1(inner end down, angry)..1(inner end up, worried),
               curve -1(frown)..1(smile), mopen 0..1)"""
    def __init__(self, W, H):
        self.W, self.H = W, H; self.UP = UP_BOX; self.LO = LO_BOX      # the character's boxes (the constants as they are NOW: a new character builds a new FaceR)
        self.acc = [[False] * W for _ in range(H)]     # True where the cell is in the accent colour (a beak, cheeks)
        self.pre = [[None] * W for _ in range(H)]      # brightness before the pose's features and before the final shading; None = outside the head
        self.base = [[' '] * W for _ in range(H)]      # the finished character of every cell that no pose touches
        self.beak = [[False] * W for _ in range(H)]    # True where the cell is the beak (a turned head draws the beak on its own, sticking out of the head)
        self.under = [[0.0] * W for _ in range(H)]     # the brightness the cell had under the beak
        self.beakb = [[0.0] * W for _ in range(H)]     # the beak cell's own brightness (BEAK_X: the ridge, the seam and the hook are in it)
        self.ear = [[None] * W for _ in range(H)]      # the ear's brightness where a cell is in an ear (outside the head), else None
        for j in range(H):
            v = (j + 0.5 - H / 2) / (H / 2)
            for i in range(W):
                u = (i + 0.5 - W / 2) / (W / 2)
                jaw = jaw_w(v)
                hx = u / (HEAD_A * jaw); hy = (v - HEAD_CY) / HEAD_B; d = hx * hx + hy * hy
                if SQUARENESS != 1.0: pw = 2.0 * SQUARENESS; d = (abs(hx) ** pw + abs(hy) ** pw) ** (2.0 / pw)      # the superellipse: the same front outline the 3D head's _map_sq has
                if WOOL: d *= 1.0 + WOOL[6] * (0.5 + 0.5 * math.sin(WOOL[7] * math.atan2(hy, hx)))     # the outline bites inward in clumps (never outward: the 3D head's ellipsoid is the outer bound)
                if BITE and (u - BITE[0]) ** 2 + (v - BITE[1]) ** 2 < BITE[2] ** 2: continue      # the bite: those cells are not the head
                if d > 1.0:
                    eb = ear_b(u, v)
                    if eb is not None: self.ear[j][i] = eb; self.base[j][i] = self._ch(j, v, eb)   # (an ear is never accent)
                    continue
                b = BODY_B + BODY_SHADE * (0.30 * (-hx * 0.7 - hy * 0.5) + 0.25 * (1 - d))
                if RIM[0] > 0: b = clamp(b + RIM[1] * smooth(1.0 - RIM[0], 1.0, d))                                      # the membrane: lighter toward the outline
                if FACET_SEEDS:                                                                                         # a cut stone: the nearest seed's light, and a lighter ridge where two seeds are about equally near
                    ds = sorted(((u - su) ** 2 + (v - sv) ** 2, sg) for su, sv, sg in FACET_SEEDS)
                    b = clamp(b + ds[0][1])
                    if len(ds) > 1 and math.sqrt(ds[1][0]) - math.sqrt(ds[0][0]) < FACET_EDGE: b = clamp(b + FACET_RIDGE)
                au = abs(u); acc = False
                hv = HAIR_V - HAIR_ARCH * u * u + FRINGE_JAG * (rnd(i, 0) - 0.5)                      # the fringe's lower edge wanders per column: strands, not a ruled line
                hair = 0.16 + 0.05 * math.sin(i * 1.3 + j * 0.7) + 0.08 * (1 - d)
                if v < hv or (v < HAIR_SIDE_V and au > HAIR_SIDE_FRAC * head_edge(v)): b = hair   # the fringe and the hair at the temples
                elif v < hv + FRINGE_FADE: b = hair + (b - hair) * smooth(hv, hv + FRINGE_FADE, v)   # fading into the skin
                if v >= hv + FRINGE_FADE and -0.02 < v < 0.14 and 0.20 < au < 0.34: b = min(1.0, b + CHEEKBONE)   # the cheekbone's light
                elif v >= hv + FRINGE_FADE and 0.14 <= v < 0.24 and au > 0.17: b = max(0.0, b - CHEEKBONE)          # and the hollow under it
                if au < NOSE_BUMP[3] and NOSE_BUMP[0] < v < NOSE_BUMP[1]: b = min(1, b + NOSE_BUMP[2])
                if NOSTRIL[1] > 0 and abs(u + 0.025) < NOSTRIL[1] and abs(v - NOSTRIL[0]) < NOSTRIL[2] and au > 0.028: b = 0.12
                if v < CROWN_V + CROWN_JAG * (rnd(i, 0) - 0.5): b *= CROWN_DARK                                  # the tuft of dark feathers on top
                for cu, cv, rx, ry in PATCH:                                                                          # a light patch, its edge fading into the head
                    e = blob(u, v, cu, cv, rx, ry)
                    if e < 1: b = b + (PATCH_B - 0.15 * e - b) * smooth(1.0, 0.7, e)
                if BEAK:
                    bt, bp, bw, bs, bu, bl = BEAK[:6]
                    tw = BEAK_X[0] if BEAK_X else 0.0                                                                    # a sturdy beak ends blunt: its width at the tip, a share of the top width
                    hook = BEAK_X and bp < v <= bp + BEAK_X[5] and au < bw * tw * 0.8                                     # the hook: a short dark blunt end below the tip
                    if (bt <= v <= bp and au < bw * (1.0 - (v - bt) / (bp - bt) * (1.0 - tw)) ** BEAK_CURVE) or hook:                  # the wedge: wide at the top, a point (or a blunt end) at the tip
                        self.beak[j][i] = True; self.under[j][i] = b; b = bu if v < bs else bl; acc = bool(BEAK_ACC)
                        if BEAK_X:
                            if hook: b = BEAK_X[6]
                            else:
                                if au < BEAK_X[1]: b = min(1.0, b + BEAK_X[2])                                           # the ridge along the top of the beak
                                if abs(v - bs) < BEAK_X[3]: b = BEAK_X[4]                                                # the seam: the mouth line
                            self.beakb[j][i] = b
                for cu, cv, rx, ry, ab in ACCENT:
                    if blob(u, v, cu, cv, rx, ry) < 1: b = ab; acc = True
                for tu, tv, tl, tn, tw in TUFTS:                                                                      # a downy tuft: a short light tick leaning outward, thinning to its tip
                    t = (tv - v) / tl
                    if 0.0 <= t <= 1.0 and abs(u - tu - tn * (tv - v)) < tw * (1.0 - 0.6 * t): b = TUFT_B; acc = False
                if CURL[2] > 0:                                                                                       # one curl: a ring of hair with a gap at its lower right
                    dx, dy = u - CURL[0], v - CURL[1]; rr = math.hypot(dx, dy)
                    if abs(rr - CURL[2]) < CURL[3] / 2 and not (dx > 0 and dy > 0 and dy < dx * 0.9): b = 0.12; acc = False
                if WOOL:                                                                                              # the wool: clumps of 3 x 2 cells round the small face, fading into it
                    fcv, fra, frb, wb, wa, wf = WOOL[:6]; e = (u / fra) ** 2 + ((v - fcv) / frb) ** 2
                    if e > 1.0:
                        wl = clamp(wb + wa * (rnd(i // 3, j // 2, 5, 7) - 0.5) * 2 - 0.10 * rnd(i, j, 11, 13) + 0.06 * (1.0 - ((i % 3) + 1.5 * (j % 2)) / 3.0))
                        b = b + (wl - b) * smooth(1.0, 1.0 + wf, e); acc = False
                self.pre[j][i] = b; self.acc[j][i] = acc
                self.base[j][i] = self._ch(j, v, b, acc)
        self.up = self._cells(self.UP); self.lo = self._cells(self.LO); self.spot = self._cells(MANTLE_BOX) if MANTLE_SPOTS else []
        self.rings = edge_rings([[self.pre[j][i] is not None or self.ear[j][i] is not None for i in range(W)] for j in range(H)], W, H, {(j, i) for j in range(H) for i in range(W) if self.ear[j][i] is not None})   # the silhouette's outer rings (head and ears)
    def _ch(self, j, v, b, acc=False):
        if v > 0.62: b *= 0.8
        if j % 2 == 1: b *= 0.88
        return rch(int(clamp(b) * (len(RAMP) - 1)), acc)
    def _cells(self, box):
        a, z, v0, v1 = box; W, H = self.W, self.H; out = []
        for j in range(H):
            v = (j + 0.5 - H / 2) / (H / 2)
            if not (v0 <= v <= v1): continue
            for i in range(W):
                u = (i + 0.5 - W / 2) / (W / 2)
                if a <= abs(u) <= z and self.pre[j][i] is not None: out.append((j, i, u, v))
        return out
    def hair(self, rows, yaw, pitch, swing, solid, tm=0.0, roll=0.0, scale=1.0):
        """the lock and the moustache over the finished head; `solid(j, i)` says whether a cell holds the head (a hair point behind it is hidden); a character without hair parts draws nothing"""
        for j, i, v, b, ac, z2 in hair_cells(self.W, self.H, yaw, pitch, swing, tm, roll, scale):
            if z2 < HAIR_HIDE_Z and solid is not None and solid(j, i): continue
            rows[j][i] = self._ch(j, v, b, ac)
        import fx
        if fx.active(): fx.apply(self, rows, yaw, pitch, tm, roll, scale, solid)      # the roots' and elements' halo, rays, orbits, haze and twinkles (5n); nothing for the other characters
    def render(self, pose, tm=0.0):
        eyes, look, lookv, browr, brows, curve, mopen = pose[:7]; cross = pose[7] if len(pose) > 7 else 0.0     # cross 0..1: both pupils turn toward the nose
        rows = [r[:] for r in self.base]; pre = self.pre; acc = self.acc
        p = (eyes, look, lookv, browr, brows, max(0.012, EYE_RYK * eyes), cross, curve)
        for j, i, u, v in self.up: rows[j][i] = self._ch(j, v, paint_up(u, v, pre[j][i], p), acc[j][i])
        for j, i, u, v in self.lo: rows[j][i] = self._ch(j, v, paint_lo(u, v, pre[j][i], curve, mopen), acc[j][i])
        for j, i, u, v in self.spot: rows[j][i] = self._ch(j, v, paint_mantle(u, v, pre[j][i], tm), acc[j][i])
        soften(rows, self.rings, 0, 0); self.hair(rows, 0.0, 0.0, 0.0, None, tm)
        return [''.join(r) for r in rows]

if __name__ == '__main__':
    import time, sys
    f = FaceR(120, 60)
    for pose in [(0.55, 0, 0, 0, 0, 0.25, 0), (1.0, 0, 0, 1.0, 0, 0, 0.9), (0.75, 0, 0, -0.7, -1.0, -0.9, 0.15), (0.5, 0, 0.8, 0, 1.0, -0.8, 0)]:
        t = time.time(); r = f.render(pose); ms = (time.time() - t) * 1000
        print(pose, '%.2f ms' % ms)
        if len(sys.argv) > 1:
            for row in r[8:56:2]: print(row[20:100].rstrip())
