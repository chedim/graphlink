# SCRATCH (docs/console-face.md 5n): the effects of the roots and the elements, drawn over the finished head from FaceR.hair (so the 2D face and the 3D head share it): a halo (GLOW), the rays of a sun (RAYS),
# tilted orbits with electrons (ORBITS), drifting haze (PUFFS) and twinkles (SPARKLE_PTS). Everything is in the head's own frame (x = u, y = the height above the head's centre, z = toward the viewer), turned by the
# yaw, the pitch and the roll like the octopus's arms are, and a point behind the head is hidden by it. A character that sets none of the constants draws nothing here (active() is False). All numbers are proposals.
import math
import faceparam as P

_GLOW = {}
def active(): return bool(P.GLOW[1] > 0 or P.RAYS[0] or P.ORBITS or P.PUFFS or P.SPARKLE_PTS or P.LOBES)

def _turn(yaw_deg, pitch_deg, roll_deg, sc):
    yaw = math.radians(yaw_deg); pitch = math.radians(pitch_deg); cy, sy, cp, sp = math.cos(yaw), math.sin(yaw), math.cos(pitch), math.sin(pitch)
    roll = math.radians(roll_deg); cr, sr = math.cos(roll), math.sin(roll)
    def place(x, y, z):
        x1 = cy * x + sy * z; z1 = -sy * x + cy * z; y2 = cp * y - sp * z1; z2 = sp * y + cp * z1
        if roll_deg: x1, y2 = (cr * x1 - sr * y2) * sc, (sr * x1 + cr * y2) * sc
        return x1, y2, z2
    return place

def _hash(i, j, k=0): return ((i * 374761393 + j * 668265263 + k * 2147483647) & 0x7fffffff) % 1000 / 1000.0

def _disc(best, W, H, x1, y2, w, b, acc, z2, soft=0.35):
    """a soft disc of half width w (u units) at the screen point (x1, y2 above the head's centre): the nearest (largest z) wins"""
    vv = y2 + P.HEAD_CY; c0 = int(x1 * W / 2 + W / 2); r0 = int(vv * H / 2 + H / 2); rc = int(w * W / 2) + 2; rr = int(w * H / 2) + 2
    for j in range(r0 - rr, r0 + rr + 1):
        if not 0 <= j < H: continue
        vc = (j + 0.5 - H / 2) / (H / 2)
        for i in range(c0 - rc, c0 + rc + 1):
            if not 0 <= i < W: continue
            d2 = ((i + 0.5 - W / 2) / (W / 2) - x1) ** 2 + (vc - vv) ** 2
            if d2 >= w * w: continue
            bb = b * (1.0 - soft * d2 / (w * w)); old = best.get((j, i))
            if old is None or z2 > old[3] or (z2 > old[3] - 0.02 and bb > old[1]): best[(j, i)] = (vc, bb, acc, z2)

def _orbit_pts(o, n):
    rx, ry, tilt, ne, per, ph = o; ct, st = math.cos(math.radians(tilt)), math.sin(math.radians(tilt)); zk = P.ORBIT_DEPTH * rx; out = []
    for k in range(n):
        a = 6.2831853 * k / n; x0, y0, z0 = rx * math.cos(a), ry * math.sin(a), zk * math.sin(a)
        out.append((ct * x0 - st * y0, st * x0 + ct * y0, z0))
    return out

def extent():
    """points (x, y above the head's centre) that the effects can reach at any time: the roll's fit (headrender.Head3D.roll_scale) counts them"""
    pts = []; a, b = P.HEAD_A, P.HEAD_B
    if P.GLOW[1] > 0:
        for q in range(24): t = 6.2831853 * q / 24; pts.append(((a + P.GLOW[0]) * math.cos(t), (b + P.GLOW[0]) * math.sin(t)))
    n, fr, ln, hw, wob, spin = P.RAYS
    if n:
        for q in range(48):
            t = 6.2831853 * q / 48; rad = 1.0 / math.sqrt((math.cos(t) / a) ** 2 + (math.sin(t) / b) ** 2); r = rad * fr + ln * (1.0 + wob) + hw
            pts.append((r * math.cos(t), r * math.sin(t)))
    for o in P.ORBITS:
        for x, y, z in _orbit_pts(o, 48): pts.append((math.copysign(math.hypot(x, z), x) if x else 0.0, y)); pts.append((x, y)); pts.append((-math.hypot(x, z), y)); pts.append((math.hypot(x, z), y))
    for u, v, r, dr, ph in P.PUFFS:
        for q in range(8): t = 6.2831853 * q / 8; pts.append((u + (r * 1.2 + dr) * math.cos(t), v + (r * 1.2 + dr) * math.sin(t)))
    for u, v, r, reach, ph in P.LOBES:
        for q in range(8): t = 6.2831853 * q / 8; pts.append((u + (r * 1.2 + reach) * math.cos(t), v + (r * 1.2 + reach) * math.sin(t)))
    for u, v, ph in P.SPARKLE_PTS:
        for dx, dy in ((0.05, 0), (-0.05, 0), (0, 0.06), (0, -0.06)): pts.append((u + dx, v + dy))
    return pts

def apply(f, rows, yaw_deg, pitch_deg, tm, roll_deg, scale, solid):
    W, H = f.W, f.H; sc = scale if roll_deg else 1.0; place = _turn(yaw_deg, pitch_deg, roll_deg, sc); best = {}; a, b = P.HEAD_A, P.HEAD_B; cyc = P.HEAD_CY
    ridx = P.ridx
    def put(j, i, vc, br, acc):
        old = rows[j][i]
        if old == ' ' or acc or ridx(old) < int(P.clamp(br) * (len(P.RAMP) - 1)): rows[j][i] = f._ch(j, vc, P.clamp(br), acc)
    # the halo: outside the head's outline, fading with the distance, in a fixed dither; shimmers a little with the time
    reach, peak, power, gacc = P.GLOW
    if peak > 0 and reach > 0:
        key = (W, H, int(round(yaw_deg)), int(round(pitch_deg)), int(round(roll_deg)), int(round(scale * 100)), repr(P.GLOW), a, b, cyc); cells = _GLOW.get(key)
        if cells is None:
            cells = []; ca, cb = a * max(0.6, math.cos(math.radians(yaw_deg))), b * max(0.6, math.cos(math.radians(pitch_deg))); rr_ = math.radians(roll_deg); cr, sr = math.cos(rr_), math.sin(rr_)
            for j in range(H):
                vc = (j + 0.5 - H / 2) / (H / 2) - cyc
                for i in range(W):
                    x = (i + 0.5 - W / 2) / (W / 2)
                    if abs(x) > a + reach + 0.1: continue
                    xr = (cr * x + sr * vc) / sc; yr = (-sr * x + cr * vc) / sc; rr = math.hypot(xr / ca, yr / cb)
                    if rr <= 1.0: continue
                    d = (rr - 1.0) * min(ca, cb)
                    if d >= reach: continue
                    br = peak * (1.0 - d / reach) ** power
                    if br < 0.05 or _hash(i, j, 3) > min(1.0, br * 2.4 + 0.2): continue
                    cells.append((j, i, vc + cyc, br, _hash(i, j, 5)))
            if len(_GLOW) > 40: _GLOW.clear()
            _GLOW[key] = cells
        for j, i, vc, br, rn in cells:
            if rows[j][i] == ' ': rows[j][i] = f._ch(j, vc, P.clamp(br * (0.85 + 0.15 * math.sin(6.2831853 * tm / 2.6 + rn * 6.28))), bool(gacc))
    # the rays: n straight rays round the head, tapering, breathing, turning slowly
    n, fr, ln, hw, wob, spin = P.RAYS
    if n:
        for k in range(n):
            t = 6.2831853 * (k / n + spin * tm); L = ln * (1.0 + wob * math.sin(6.2831853 * tm / 3.1 + 1.7 * k)); rad = 1.0 / math.sqrt((math.cos(t) / a) ** 2 + (math.sin(t) / b) ** 2); r0 = rad * fr
            for s in range(0, 31):
                q = s / 30.0; r = r0 + q * L; x, y, z = place(r * math.cos(t), r * math.sin(t), 0.02); _disc(best, W, H, x, y, hw * (1.0 - 0.75 * q), P.RAYS_B * (1.0 - 0.45 * q), bool(P.RAYS_ACC), z, 0.1)
    # the orbits: a dim dotted path each (the far half dimmer and behind the head), the electrons bright in the accent colour
    for o in P.ORBITS:
        pts = _orbit_pts(o, 260)
        for k, (x0, y0, z0) in enumerate(pts):
            x, y, z = place(x0, y0, z0); _disc(best, W, H, x, y, 0.017, P.ORBIT_B * (1.0 if z0 >= 0 else 0.55), False, z - 0.5 if z0 < 0 else z, 0.1)
        rx, ry, tilt, ne, per, ph = o
        for e in range(int(ne)):
            ang = 6.2831853 * (tm / per + e / max(1, ne) + ph); ct, st = math.cos(math.radians(tilt)), math.sin(math.radians(tilt)); x0, y0, z0 = rx * math.cos(ang), ry * math.sin(ang), P.ORBIT_DEPTH * rx * math.sin(ang)
            x, y, z = place(ct * x0 - st * y0, st * x0 + ct * y0, z0); _disc(best, W, H, x, y, P.ELECTRON_R, P.ELECTRON_B, True, z + 0.3)
    # the pseudopods: lobes of the body that grow, shrink and wander, behind the head (only on empty cells), soft at their rim in the body's own dither
    if P.LOBES:
        for u, v, r, reach, ph in P.LOBES:
            cx = u + reach * math.cos(6.2831853 * (tm / 8.0 + ph)); cy_ = v + reach * math.sin(6.2831853 * (tm / 6.0 + ph * 1.7) + 0.8); rr = r * (0.85 + 0.15 * math.sin(6.2831853 * tm / 5.0 + 4.0 * ph))
            x, y, z = place(cx, cy_, 0.0); c0 = int(x * W / 2 + W / 2); r0 = int((y + cyc) * H / 2 + H / 2); rc = int(rr * W / 2) + 2; rw = int(rr * H / 2) + 2
            for j in range(r0 - rw, r0 + rw + 1):
                if not 0 <= j < H: continue
                vc = (j + 0.5 - H / 2) / (H / 2) - cyc
                for i in range(c0 - rc, c0 + rc + 1):
                    if not 0 <= i < W or rows[j][i] != ' ': continue
                    d2 = (((i + 0.5 - W / 2) / (W / 2) - x) ** 2 + (vc - y) ** 2) / (rr * rr)
                    if d2 >= 1.0: continue
                    br = P.LOBE_B * (0.8 + 0.9 * P.smooth(0.5, 0.9, d2)) * (1.0 if d2 < 0.9 else max(0.0, 1.0 - (d2 - 0.9) / 0.1))
                    if br > 0.06 and _hash(i, j, 11) < min(1.0, br * 2.6 + 0.3): rows[j][i] = f._ch(j, vc + cyc, P.clamp(br), False)
    # the haze: drifting lobes, drawn only outside the head (the head's own cells keep their face)
    if P.PUFFS:
        for j in range(H):
            vc = (j + 0.5 - H / 2) / (H / 2) - cyc
            for i in range(W):
                if rows[j][i] != ' ': continue
                x = (i + 0.5 - W / 2) / (W / 2); fld = 0.0
                for u, v, r, dr, ph in P.PUFFS:
                    cx = u + dr * math.cos(6.2831853 * (tm / 7.0 + ph)); cy_ = v + dr * math.sin(6.2831853 * (tm / 9.0 + ph) + 1.3); d2 = ((x - cx) ** 2 + (vc - cy_) ** 2) / (r * r)
                    if d2 < 1.0: fld += (1.0 - d2) ** 1.5
                if fld <= 0.05: continue
                br = P.PUFF_B * min(1.0, fld) * (0.7 + 0.3 * _hash(i, j, int(tm * 1.5)))
                if _hash(i, j, 7) < min(1.0, fld * 1.6 + 0.1): put(j, i, vc + cyc, br, False)
    # the twinkles: a small cross of accent cells that flashes in turn at fixed points on or beside the head
    for u, v, ph in P.SPARKLE_PTS:
        s = (tm / P.SPARKLE_PERIOD_S + ph) % 1.0; inten = max(0.0, 1.0 - abs(s - 0.5) * 9.0)
        if inten <= 0.0: continue
        x, y, z = place(u, v, 0.1); _disc(best, W, H, x, y, 0.02 + 0.012 * inten, 0.5 + 0.5 * inten, True, z)
        if inten > 0.35:
            for dx, dy in ((0.05, 0), (-0.05, 0), (0, 0.05), (0, -0.05)): _disc(best, W, H, x + dx * inten, y + dy * inten, 0.014, 0.6 * inten, True, z)
    for (j, i), (vc, br, acc, z2) in best.items():
        if z2 < P.HAIR_HIDE_Z and solid is not None and solid(j, i): continue
        put(j, i, vc, br, acc)
