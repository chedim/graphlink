# SCRATCH: Butters seen from BEHIND, eating ELECTRICITY (docs/console-face.md 5i): a round fluffy tuxedo rump, a tail up in a gentle S that flicks, white hind feet, and between them at the bottom edge a wall socket with a glow and
# sparks that flick up with every chomp. His head is NOT drawn (it is down in the bowl). Drawn from scratch; the figure lives in the unit circle of its box (its smaller side, in pixels: a cell is 8 x 16), so it stays inside at every roll and size. PROPOSALS, not approved.
import math
import faceparam as P
RUMP = (0.0, 0.03, 0.60, 0.50)       # proposal: centre u, v and half width, half height (in the figure's own units: the unit circle)
FEET = (0.42, 0.42, 0.13, 0.06)     # proposal: the white hind feet: |u|, v, half width, half height
TAIL = (0.30, -0.40, 0.42, 0.10, 0.09)   # proposal: tail base u, base v, length (v), the S's amplitude (u), the flick's amplitude at the tip (u)
BOB_RUMP = 0.025                     # proposal: how far (v) the rump goes down at the bottom of a chomp
SOCKET = (0.0, 0.80, 0.13, 0.075)    # proposal: the wall socket between the feet: centre u, v, half width, half height
GLOW = (0.0, 0.80, 0.26, 0.15)       # proposal: the glow round it (the accent colour): centre u, v, half width, half height
SPARKS = 7                           # proposal: sparks per side at the bottom of a chomp
SPARK_REACH = (0.06, 0.20)           # proposal: how far (v) a spark flies up from the socket at the top of the bob and at the bottom
FIT = 1.10                           # proposal: the figure is shrunk by this much, so its farthest point is inside the circle
MUTE_TURN_S = 0.8                    # proposal: s, the turn to the back when the microphone is muted (and back when it listens)
BODY, SHADE, WHITE, EAR_IN = 0.30, 0.20, 0.95, 0.52   # proposal: the fur's base brightness, its shading, the white, the inner ear
def _blob(u, v, cu, cv, rx, ry): return ((u - cu) / rx) ** 2 + ((v - cv) / ry) ** 2
def field(u, v, i, j, bob, tm, prm):
    """brightness at (u, v) or None (outside the figure)"""
    b = None
    rump = prm.get('rump', RUMP); tail = prm.get('tail', TAIL)
    ry = rump[1] + BOB_RUMP * bob
    # the tail: a stroke up from the rump's top with a gentle S and a flick that grows toward the tip
    s = (tail[1] - v) / tail[2]
    if 0.0 <= s <= 1.0:
        cu = tail[0] + tail[3] * math.sin(2.0 * math.pi * 0.9 * s) + tail[4] * s * s * math.sin(2.0 * math.pi * 1.6 * tm)
        w = 0.058 * (1.0 - 0.35 * s)
        if abs(u - cu) < w: b = WHITE if s > 0.86 else BODY + 0.10 + 0.05 * s
    # the rump: a round soft body: a lit upper left, a fluffy edge (the outer cells thin out)
    d = _blob(u, v, rump[0], ry, rump[2], rump[3])
    if d < 1.0 and (d < 0.80 or P.rnd(i, j) > (d - 0.80) / 0.20):
        lit = 0.5 * (-(u - rump[0]) / rump[2] - (v - ry) / rump[3])
        b = BODY + SHADE * (0.5 * (1.0 - d) + 0.25 * lit) + 0.04 * (P.rnd(i + 7, j + 3) - 0.5)
    # the white hind feet under the rump
    for sg in (-1, 1):
        if _blob(u, v, sg * FEET[0], FEET[1] + BOB_RUMP * bob, FEET[2], FEET[3]) < 1.0: b = WHITE - 0.08 * P.rnd(i, j + 11)
    return b
def _cell(u, v, W, H, ra):
    """the cell of the figure's own point (u, v) (the inverse of the mapping in rows)"""
    R = min(W * 4.0, H * 8.0); a = u / FIT * R; b = v / FIT * R; cr, sr = math.cos(ra), math.sin(ra)
    return int(round((a * cr - b * sr) / 8.0 + W / 2.0 - 0.5)), int(round((a * sr + b * cr) / 16.0 + H / 2.0 - 0.5))
def sparks(bob, tm):
    """[(u, v, glyph, accent)] flying up out of the socket: more and higher at the bottom of the bob (bob = 1), a new scatter about 8 times a second"""
    out = []; ph = int(tm * 8.0); reach = SPARK_REACH[0] + (SPARK_REACH[1] - SPARK_REACH[0]) * bob; n = int(round(SPARKS * (0.25 + 0.75 * bob)))
    for sg in (-1, 1):
        for k in range(n):
            r = P.rnd(k + 3 * ph, ph + (7 if sg > 0 else 0)); q = P.rnd(ph + k, k * 5 + (2 if sg > 0 else 9))
            h = reach * (0.25 + 0.75 * r); u = sg * (0.03 + 0.20 * q * (0.4 + h / reach)); v = SOCKET[1] - SOCKET[3] - 0.03 - h
            g = '*' if h < 0.35 * reach else ('+' if q < 0.4 else ('/' if sg > 0 else '\\'))
            out.append((u, v, g, g in '*+'))
    return out
def rows(W, H, bob=0.0, tm=0.0, roll_deg=0.0, prm=None):
    """the rear figure on a W x H grid of cells (8 x 16 px): list of strings drawn with the face's ramp; roll_deg rotates it about the centre. The socket, its glow and the sparks are drawn on top, the glow and the `*`/`+` sparks in the accent colour."""
    prm = prm or {}; ra = math.radians(roll_deg); cr, sr = math.cos(ra), math.sin(ra); R = min(W * 4.0, H * 8.0); n = len(P.RAMP) - 1
    out = []
    for j in range(H):
        row = []
        for i in range(W):
            x = (i + 0.5 - W / 2.0) * 8.0; y = (j + 0.5 - H / 2.0) * 16.0
            u = (x * cr + y * sr) / R * FIT; v = (-x * sr + y * cr) / R * FIT          # a point of the screen, turned back by the roll: the figure's own coordinates
            b = field(u, v, i, j, bob, tm, prm); ac = False
            sk = _blob(u, v, *SOCKET)
            if abs(u - SOCKET[0]) < SOCKET[2] and abs(v - SOCKET[1]) < SOCKET[3]:           # the socket: a bright plate with two dark slots
                b = 0.80 if not (abs(abs(u) - 0.045) < 0.016 and abs(v - SOCKET[1]) < 0.035) else 0.12; ac = False
            else:
                gl = _blob(u, v, *GLOW)
                if gl < 1.0 and (b is None or b < 0.5): b = 0.20 + 0.35 * (1.0 - gl) + 0.05 * (P.rnd(i + 1, j + 4) - 0.5); ac = True       # the glow, in the accent colour
            row.append(' ' if b is None or b < 0.04 else (chr(P.ACC0 + max(1, min(n, int(round(b * n))))) if ac else P.RAMP[max(1, min(n, int(round(b * n))))]))
        out.append(row)
    for u, v, g, acc in sparks(bob, tm):
        i, j = _cell(u, v, W, H, ra)
        if 0 <= i < W and 0 <= j < H: out[j][i] = chr(P.ACC0 + P.RAMP.index(g)) if acc else g
    return [''.join(r) for r in out]
def squash(rs, w):
    """the rows squashed in x about the centre line to the share w (0..1): the turn away / back"""
    W = len(rs[0]) if rs else 0
    if w < 0.04: return [' ' * W for _ in rs]
    c = (W - 1) / 2.0; out = []
    for r in rs:
        row = []
        for x in range(W):
            sx = int(round((x - c) / w + c)); row.append(r[sx] if 0 <= sx < W else ' ')
        out.append(''.join(row))
    return out
def mute_turn(p, muted, dt):
    """the turn 0 (facing us) .. 1 (the back) one step on: toward the back while the microphone is muted, toward us when it listens, MUTE_TURN_S for the whole way"""
    return min(1.0, p + dt / MUTE_TURN_S) if muted else max(0.0, p - dt / MUTE_TURN_S)
def turn_rows(p, front, back):
    """the picture at turn p: the front squashing to a line (p to 0.5), then the back widening from it"""
    if p <= 0.0: return front
    if p >= 1.0: return back
    return squash(front if p < 0.5 else back, abs(math.cos(math.pi * p)))
def head_back(f):
    """the head of the FaceR `f` seen from behind: its silhouette, ears, shading and hair parts, with the face (eyes, brows, mouth, beak, cheeks) taken off: every cell the pose paints, and the beak, is the plain head"""
    H, W = f.H, f.W; rows = [r[:] for r in f.base]
    for j, i, u, v in f.up + f.lo: rows[j][i] = f._ch(j, v, f.pre[j][i])
    for j in range(H):
        for i in range(W):
            if f.beak[j][i]: rows[j][i] = f._ch(j, (j + 0.5 - H / 2) / (H / 2), f.under[j][i])
            elif f.acc[j][i]: rows[j][i] = f._ch(j, (j + 0.5 - H / 2) / (H / 2), f.pre[j][i])
    P.soften(rows, f.rings, 0, 0); f.hair(rows, 0.0, 0.0, 0.0, None, 0.0)
    return [''.join(r) for r in rows]
