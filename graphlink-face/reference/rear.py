# The head from behind (docs/console-face.md 5f, 5i): the turn away and back (a squash in x through the centre line), the muted head and Butters' eating turn drawn as THE HEAD ALONE seen from behind: the same silhouette, ears, shading and hair
# parts with the face taken off, nothing below it (no rump, tail, feet or bottom). Every number is a PROPOSAL, not approved.
import math
import faceparam as P
MUTE_TURN_S = 0.8                    # proposal: s, the turn to the back when the microphone is muted (and back when it listens)
BOB_ROWS = 1                         # proposal: rows, how far Butters' head from behind goes down at the bottom of a chomp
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
def shift_rows(rows, dx, dy):
    """the rows moved dx cells right and dy rows down; what leaves the box is gone, what comes in is blank (never wrapped)"""
    H = len(rows); W = len(rows[0]) if rows else 0; out = [' ' * W for _ in range(H)]
    for j, r in enumerate(rows):
        k = j + dy
        if 0 <= k < H: out[k] = (' ' * dx + r)[:W] if dx >= 0 else (r[-dx:] + ' ' * -dx)[:W]
    return out
def back_shift(W, H, yaw, pitch):
    """(dx, dy) in cells for the head's turn and nod in degrees: the back moves as the front's nose does (sideways by the turn's depth, up for a nod up)"""
    return int(round(math.sin(math.radians(yaw)) * P.HEAD_C * W / 2)), int(round(-math.sin(math.radians(pitch)) * P.HEAD_C * H / 2))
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
