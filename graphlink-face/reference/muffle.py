# The muffled head of the face (docs/console-face.md 5f "The muffled head"). Pure drawing: while the microphone is muted every character wears sound-blocking headphones (two cups and a band over the crown, in the accent colour)
# and a cloth gag over its mouth (a patch with a strap to each side), drawn with the head's own ramp cells over the finished rows of the face box, from the character's own constants (faceparam). `look(t)` is the animation:
# the head tries to speak (it shakes, the gag bulges, "mmph!"), then giggles (small quick bounces, "mmph-hmph! hehe"), then rests. Not the sheep joke (gag.py). Every number and line below is a PROPOSAL, not approved.
import math
MUFFLE_PERIOD_S = 6.0     # proposal: s, one round of trying, giggling and resting
MUFFLE_TRY_S = 2.0        # proposal: s the head tries to speak at the start of a round
MUFFLE_GIGGLE_S = 1.6     # proposal: s of giggling after it
MUFFLE_SHAKE_DEG = 8.0    # proposal: degrees, the head's shake to each side while it tries
MUFFLE_SHAKE_HZ = 2.5     # proposal: shakes per second
MUFFLE_BOUNCE_DEG = 4.0   # proposal: degrees, the head's nod up and down while it giggles
MUFFLE_BOUNCE_HZ = 6.0    # proposal: bounces per second
LINE_TRY, LINE_GIGGLE = 'mmph!', 'mmph-hmph! hehe'     # proposal: the muffled lines (the subtitle row)
CUP_HW, CUP_HH = 0.12, 0.28     # proposal: a cup's half width and half height, as shares of the head's half width and half height
CUP_DROP = 0.14                 # proposal: v, the cups' centre below the eye line (the ears)
CUP_MIN = (1.5, 1.5)            # proposal: cells, the least half width and half height of a cup (a tiny head still shows two cups)
BAND_OUT = 1.08                 # proposal: the band's radius and the cups' distance from the middle, as a share of the head's outline
CUP_B, CUP_RIM_B, CUP_RIM_AT = 0.95, 0.5, 0.55   # proposal: a cup's brightness, its rim's, and from what share of its radius the rim starts
BAND_B = 0.9                    # proposal: the band's brightness
GAG_HH, GAG_BULGE = 0.05, 0.03  # proposal: v, the patch's half height and how much taller it gets at a full bulge
GAG_MIN_HW = 0.07               # proposal: u, the least half width of the patch (a mouth narrower than this is covered whole)
GAG_PAD = 0.05                  # proposal: u, the patch's margin beyond the mouth's half width
GAG_B = (0.85, 0.7)             # proposal: the cloth's two brightnesses, in a checker (a weave)
STRAP_B = 0.6                   # proposal: the strap's brightness
HEAD_C = 0.46                   # the head's depth semi-axis the 3D head uses (headrender): how far the front moves in a turn
def look(t):
    """the animation at second t: yaw and pitch offsets (degrees) of the head, the gag's bulge 0..1 and the muffled line (None at rest)"""
    s = t % MUFFLE_PERIOD_S; r = {'yaw': 0.0, 'pitch': 0.0, 'bulge': 0.0, 'line': None}
    if s < MUFFLE_TRY_S:
        a = math.sin(2 * math.pi * MUFFLE_SHAKE_HZ * s)
        r.update(yaw=MUFFLE_SHAKE_DEG * a, bulge=abs(a), line=LINE_TRY)
    elif s < MUFFLE_TRY_S + MUFFLE_GIGGLE_S:
        a = math.sin(2 * math.pi * MUFFLE_BOUNCE_HZ * (s - MUFFLE_TRY_S))
        r.update(pitch=MUFFLE_BOUNCE_DEG * a, bulge=abs(a), line=LINE_GIGGLE)
    return r
def key(t):
    """what the picture depends on, coarse: the player draws the face again only when it changes"""
    l = look(t); return (round(l['yaw']), round(l['pitch']), round(l['bulge'], 1), l['line'])
def _acc(P, b): return P.rch(int(max(0.0, min(1.0, b)) * (len(P.RAMP) - 1)), True)
def _pl(P, b): return P.rch(int(max(0.0, min(1.0, b)) * (len(P.RAMP) - 1)), False)
def apply(rows, W, H, P, bulge=0.0, yaw=0.0, pitch=0.0):
    """new rows: `rows` (strings of W cells, H of them: the finished face box of the character whose constants are in the module P) with the headphones and the gag over them"""
    g = [list(r) for r in rows]
    def put(j, i, c):
        if 0 <= j < H and 0 <= i < W: g[j][i] = c
    ci = lambda u: int((u + 1) * W / 2); cj = lambda v: int((v + 1) * H / 2)
    A, B, CY, pw = P.HEAD_A, P.HEAD_B, P.HEAD_CY, 2.0 * P.SQUARENESS
    vc = P.EYE_V + CUP_DROP; uc = A * P.jaw_w(vc) * BAND_OUT; hw = max(CUP_HW * A, CUP_MIN[0] * 2 / W); hh = max(CUP_HH * B, CUP_MIN[1] * 2 / H)
    top = vc - hh * 0.6                                                  # the band ends in the cups' upper part
    n = 600
    for k in range(n + 1):                                                # the band: the head's outline (a superellipse for a squarer head) a little outside, over the crown
        a = math.pi * k / n; x = math.cos(a); y = math.sin(a)
        u = A * BAND_OUT * math.copysign(abs(x) ** (2.0 / pw), x); v = CY - B * BAND_OUT * abs(y) ** (2.0 / pw)
        if v <= top:
            for d in (0, 1): put(cj(v), ci(u) + d, _acc(P, BAND_B))
    for sgn in (-1, 1):                                                   # the cups: a filled oval with a darker rim
        j0, i0 = cj(vc - hh), ci(sgn * uc - hw); j1, i1 = cj(vc + hh), ci(sgn * uc + hw)
        for j in range(j0 - 1, j1 + 2):
            for i in range(i0 - 1, i1 + 2):
                r = math.hypot(((i + 0.5) * 2 / W - 1 - sgn * uc) / hw, ((j + 0.5) * 2 / H - 1 - vc) / hh)
                if r <= 1.0: put(j, i, _acc(P, CUP_B if r < CUP_RIM_AT else CUP_RIM_B))
    beak = bool(P.BEAK) and P.MOUTH_W == 0                                # a beaked head whose mouth is the beak: the gag is on the beak's seam
    gv = P.BEAK[3] if beak else P.MOUTH_V; mw = P.BEAK[2] if beak else P.MOUTH_W
    ghw = max(GAG_MIN_HW, mw + GAG_PAD) if not P.BEAK or beak else max(GAG_MIN_HW, mw + GAG_PAD, P.BEAK[2])
    dx = int(round(math.sin(math.radians(yaw)) * HEAD_C * W / 2)); dy = int(round(-math.sin(math.radians(pitch)) * HEAD_C * H / 2))   # the gag rides on the front of the head
    hh_g = GAG_HH + GAG_BULGE * max(0.0, min(1.0, bulge)); edge = A * P.jaw_w(gv)
    jm = cj(gv) + dy; ja, jb = cj(gv - hh_g) + dy, cj(gv + hh_g) + dy; ia, ib = ci(-ghw) + dx, ci(ghw) + dx
    for sgn, i_from, i_to in ((-1, ci(-edge) + dx, ia), (1, ib, ci(edge) + dx)):          # the straps to the head's edge
        for i in range(min(i_from, i_to), max(i_from, i_to) + 1): put(jm, i, _acc(P, STRAP_B))
    for j in range(ja, max(ja, jb) + 1):
        for i in range(ia, ib + 1): put(j, i, _pl(P, GAG_B[(i + j) % 2]))
    return [''.join(r) for r in g]
