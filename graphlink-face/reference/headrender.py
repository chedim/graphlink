# SCRATCH (preview, not product): the face on a 3D head. The existing face (faceparam.FaceR) is the TEXTURE; the head is an ellipsoid turned by yaw and pitch;
# every screen cell is traced to the ellipsoid, and its front-view coordinates (qx, qy) pick the texture cell and place the features (brows, eyes, mouth) analytically,
# so at yaw = pitch = 0 the result is the 2D face character for character. Light changes only by what the turn changes. All numbers are proposals, not approved.
import math
import faceparam as P      # the character's constants are read from the module at use (a new character switches them)
from faceparam import FaceR, clamp, smooth, jaw_w, ear_b, paint_up, paint_lo, edge_rings, soften, bucket

HEAD_C = P.HEAD_C                                            # the head's depth semi-axis (faceparam's, since the hair parts need it too; the width and height semi-axes P.HEAD_A, P.HEAD_B and the centre P.HEAD_CY are faceparam's: ONE head for the 2D and the 3D face)
LIGHT = (-0.45, -0.55, 0.70)                                 # proposal: light direction (screen x right, y down, z toward the viewer), matches the baked front light
LIGHT_GAIN = 0.55                                            # proposal: how much the turn changes the shading
FAR_EYE_HIDE = (40.0, 60.0)                                  # proposal: degrees of yaw between which the far eye fades out (the live head turns at most 35, so within its limits BOTH eyes stay; operator 2026-12-24: one eye disappeared when the head looked to the side)
TANGENT, SILH_Z, FILL_R = 0.03, 0.04, 2                    # proposals: how near a miss still counts as a graze (relative), how far behind the equator a cell may still show, how far a missing texture cell looks for a neighbour
ROLL_MARGIN = 2.0                                            # proposal: cells kept clear between the rolled figure (head, ears, lock, arms) and the face box's edge; a character whose figure would come nearer is drawn smaller about the head's centre
ROLL_STEP = 3.0                                              # proposal: the roll (the head turned about the view axis, degrees) is quantised to this; one mapping per step is built once and cached
ANGLE_STEP = 1.0                                             # proposal: yaw/pitch are quantised to this many degrees; a mapping is built once per pair and cached

class Head3D:
    def __init__(self, face):
        self.f = face; self.W, self.H = face.W, face.H; self.cache = {}; self.ears = {}; self.rings = {}; self.hull = None; self.fit = {}
        self.L = LIGHT; n = math.sqrt(sum(c * c for c in self.L)); self.L = tuple(c / n for c in self.L)
    def _map(self, ky, kp):
        """per cell: (source column, source row, light factor, qx, qy) or None; built once for a quantised angle pair"""
        if P.SQUARENESS != 1.0: return self._map_sq(ky, kp)          # a boxy head (the robot): the surface has no closed form: the same table by a numeric search
        W, H = self.W, self.H; yaw = math.radians(ky * ANGLE_STEP); pitch = math.radians(kp * ANGLE_STEP)
        cy, sy, cp, sp = math.cos(yaw), math.sin(yaw), math.cos(pitch), math.sin(pitch)
        # R q: x' = cy*qx + sy*qz ; z1 = -sy*qx + cy*qz ; y' = cp*qy - sp*z1 ; z' = sp*qy + cp*z1.  The inverse (R^T) maps a screen point back to q.
        def inv(x, y, z):                                   # q = R^T p
            y1 = cp * y + sp * z; z1 = -sp * y + cp * z     # undo pitch
            return (cy * x - sy * z1, y1, sy * x + cy * z1)  # undo yaw
        def fwd(x, y, z):
            x1 = cy * x + sy * z; z1 = -sy * x + cy * z
            return (x1, cp * y - sp * z1, sp * y + cp * z1)
        a, b, c = P.HEAD_A, P.HEAD_B, HEAD_C; out = [[None] * W for _ in range(H)]; ears = {}
        A0 = inv(0, 0, 0); B = inv(0, 0, 1)
        al = (B[0] / a) ** 2 + (B[1] / b) ** 2 + (B[2] / c) ** 2
        for j in range(H):
            v = (j + 0.5 - H / 2) / (H / 2) - P.HEAD_CY
            for i in range(W):
                u = (i + 0.5 - W / 2) / (W / 2)
                if u > 0.70 or u < -0.70: continue                   # nothing of the head or the ears reaches the outer thirds of the box
                A = inv(u, v, 0); zh = None
                for _once in (0,):                                    # the head's cell: a `continue` here leaves only this block (the ear below is still looked at)
                    be = 2 * (A[0] * B[0] / (a * a) + A[1] * B[1] / (b * b) + A[2] * B[2] / (c * c))
                    ga = (A[0] / a) ** 2 + (A[1] / b) ** 2 + (A[2] / c) ** 2 - 1
                    disc = be * be - 4 * al * ga
                    if disc < 0 and ky == 0 and kp == 0: continue
                    if disc < 0 and not (disc > -TANGENT * be * be): continue
                    if disc < 0: disc = 0.0                                  # a graze of the silhouette still lands on it (turned head only)
                    z = (-be + math.sqrt(disc)) / (2 * al)
                    qx, qy, qz = A[0] + z * B[0], A[1] + z * B[1], A[2] + z * B[2]
                    if qz < 0: continue
                    a2 = c2 = 1.0
                    turned = ky != 0 or kp != 0            # the identity at yaw = pitch = 0 must stay character for character the 2D face: the fill-ins below apply only to a turned head
                    jw = jaw_w(qy + P.HEAD_CY)       # the 2D face jaw: the head narrows below the cheeks (faceparam.FaceR), so the 3D head does too, as ONE surface
                    if jw < 0.9999:                                         # above the jaw the first landing point is already on the one surface
                        ok = False
                        for _ in range(3 if turned else 1):                    # the taper depends on where the ray lands: iterate (the landing point moves a little with the taper), so the outline is one smooth surface
                            a2, c2 = a * jw, c * jw
                            al2 = (B[0] / a2) ** 2 + (B[1] / b) ** 2 + (B[2] / c2) ** 2
                            be2 = 2 * (A[0] * B[0] / (a2 * a2) + A[1] * B[1] / (b * b) + A[2] * B[2] / (c2 * c2))
                            ga2 = (A[0] / a2) ** 2 + (A[1] / b) ** 2 + (A[2] / c2) ** 2 - 1
                            disc2 = be2 * be2 - 4 * al2 * ga2
                            if disc2 < 0 and turned and disc2 > -TANGENT * be2 * be2: disc2 = 0.0     # a ray that only grazes the silhouette still lands on it (no rounding holes along the outline)
                            if disc2 < 0: break
                            z = (-be2 + math.sqrt(disc2)) / (2 * al2)
                            qx, qy, qz = A[0] + z * B[0], A[1] + z * B[1], A[2] + z * B[2]; ok = True
                            if not turned: break
                            jw = jaw_w(qy + P.HEAD_CY)
                        if not ok: continue
                        if qz < 0 and not (turned and qz > -SILH_Z): continue
                    else: a2, c2 = a, c
                    tu, tv = qx, qy + P.HEAD_CY                         # the front-view coordinates of this surface point = the texture
                    si = int(tu * W / 2 + W / 2); sj = int(tv * H / 2 + H / 2)
                    if not (0 <= si < W and 0 <= sj < H) or self.f.pre[sj][si] is None:
                        if not turned: continue
                        best = None                                   # the nearest texture cell (within FILL_R cells) takes the place: no holes where the texture edge rounds
                        for d in range(1, FILL_R + 1):
                            for dj in range(-d, d + 1):
                                for di in range(-d, d + 1):
                                    if max(abs(dj), abs(di)) != d: continue
                                    ti, tj = si + di, sj + dj
                                    if 0 <= ti < W and 0 <= tj < H and self.f.pre[tj][ti] is not None: best = (ti, tj); break
                                if best: break
                            if best: break
                        if best is None: continue
                        si, sj = best
                    n0 = (qx / (a2 * a2), qy / (b * b), qz / (c2 * c2)); nl = math.sqrt(sum(t * t for t in n0)); n0 = (n0[0] / nl, n0[1] / nl, n0[2] / nl)
                    n1 = fwd(*n0); L = self.L
                    light = 1.0 + LIGHT_GAIN * ((n1[0] * L[0] + n1[1] * L[1] + n1[2] * L[2]) - (n0[0] * L[0] + n0[1] * L[1] + n0[2] * L[2]))
                    out[j][i] = (si, sj, light, tu, tv); zh = z
                if 0.10 < abs(u) < 0.80 and -1.0 < v < 0.35 and abs(B[2]) > 1e-6:           # an ear can only be near the sides of the screen box, at about the eyes' height
                    ze = (P.EAR_Z - A[2]) / B[2]
                    if zh is None or ze > zh:
                        qx, qy = A[0] + ze * B[0], A[1] + ze * B[1]
                        eb = ear_b(qx, qy + P.HEAD_CY)
                        if eb is not None: ears[(j, i)] = (qx, qy + P.HEAD_CY, eb)
        self.ears[(ky, kp, 0)] = ears
        self.rings[(ky, kp, 0)] = edge_rings([[out[j][i] is not None or (j, i) in ears for i in range(W)] for j in range(H)], W, H, ears)
        return out
    def _map_sq(self, ky, kp):
        """_map for a boxy head: the surface is |x/a|^p + |y/b|^p + |z/c|^p = 1 (p = 2 * SQUARENESS, no jaw taper). Per cell the ray from the viewer is searched from the front back for the first point inside (then bisected); the texture, the light and the silhouette rings are the same as _map's"""
        W, H = self.W, self.H; yaw = math.radians(ky * ANGLE_STEP); pitch = math.radians(kp * ANGLE_STEP)
        cy, sy, cp, sp = math.cos(yaw), math.sin(yaw), math.cos(pitch), math.sin(pitch)
        def inv(x, y, z):
            y1 = cp * y + sp * z; z1 = -sp * y + cp * z
            return (cy * x - sy * z1, y1, sy * x + cy * z1)
        def fwd(x, y, z):
            x1 = cy * x + sy * z; z1 = -sy * x + cy * z
            return (x1, cp * y - sp * z1, sp * y + cp * z1)
        a, b, c = P.HEAD_A, P.HEAD_B, P.HEAD_C; pw = 2.0 * P.SQUARENESS; turned = ky != 0 or kp != 0
        bite = P.BITE; cyh = P.HEAD_CY
        def F(x, y, z):
            if bite and (x - bite[0]) ** 2 + (y + cyh - bite[1]) ** 2 < bite[2] ** 2: return 2.0      # the bite: a cut through the whole depth, outside the head
            return (abs(x) / a) ** pw + (abs(y) / b) ** pw + (abs(z) / c) ** pw
        out = [[None] * W for _ in range(H)]; B = inv(0, 0, 1); R = 1.15; STEP = 0.025
        for j in range(H):
            vs = (j + 0.5 - H / 2) / (H / 2)
            for i in range(W):
                u = (i + 0.5 - W / 2) / (W / 2)
                if not turned:                                        # the front view is the 2D face's own outline: the same test, so the identity holds cell for cell
                    hx = u / (a * 1.0); hy = (vs - P.HEAD_CY) / b
                    if (abs(hx) ** pw + abs(hy) ** pw) ** (2.0 / pw) > 1.0: continue
                    if bite and (u - bite[0]) ** 2 + (vs - bite[1]) ** 2 < bite[2] ** 2: continue
                    qx, qy = u, vs - P.HEAD_CY; lo_z, hi_z = 0.0, c * 1.2
                    for _ in range(40):
                        mid = 0.5 * (lo_z + hi_z)
                        if F(qx, qy, mid) <= 1.0: lo_z = mid
                        else: hi_z = mid
                    qz = lo_z
                else:
                    A = inv(u, vs - P.HEAD_CY, 0.0); t = R; inside = None
                    while t > -R:
                        q = (A[0] + t * B[0], A[1] + t * B[1], A[2] + t * B[2])
                        if F(*q) <= 1.0: inside = t; break
                        t -= STEP
                    if inside is None: continue
                    lo_t, hi_t = inside, inside + STEP                     # lo_t is inside, hi_t is outside (or the start)
                    for _ in range(22):
                        mid = 0.5 * (lo_t + hi_t)
                        if F(A[0] + mid * B[0], A[1] + mid * B[1], A[2] + mid * B[2]) <= 1.0: lo_t = mid
                        else: hi_t = mid
                    qx, qy, qz = A[0] + lo_t * B[0], A[1] + lo_t * B[1], A[2] + lo_t * B[2]
                    if qz < 0 and not qz > -SILH_Z: continue
                tu, tv = qx, qy + P.HEAD_CY; si = int(tu * W / 2 + W / 2); sj = int(tv * H / 2 + H / 2)
                if not (0 <= si < W and 0 <= sj < H) or self.f.pre[sj][si] is None:
                    if not turned: continue
                    best = None
                    for d in range(1, FILL_R + 1):
                        for dj in range(-d, d + 1):
                            for di in range(-d, d + 1):
                                if max(abs(dj), abs(di)) != d: continue
                                ti, tj = si + di, sj + dj
                                if 0 <= ti < W and 0 <= tj < H and self.f.pre[tj][ti] is not None: best = (ti, tj); break
                            if best: break
                        if best: break
                    if best is None: continue
                    si, sj = best
                g = (math.copysign(abs(qx) ** (pw - 1) / a ** pw, qx), math.copysign(abs(qy) ** (pw - 1) / b ** pw, qy), math.copysign(abs(qz) ** (pw - 1) / c ** pw, qz))
                nl = math.sqrt(sum(q * q for q in g)) or 1.0; n0 = (g[0] / nl, g[1] / nl, g[2] / nl); n1 = fwd(*n0); L = self.L
                light = 1.0 + LIGHT_GAIN * ((n1[0] * L[0] + n1[1] * L[1] + n1[2] * L[2]) - (n0[0] * L[0] + n0[1] * L[1] + n0[2] * L[2]))
                out[j][i] = (si, sj, light, tu, tv)
        self.ears[(ky, kp, 0)] = {}
        self.rings[(ky, kp, 0)] = edge_rings([[out[j][i] is not None for i in range(W)] for j in range(H)], W, H, {})
        return out
    def roll_scale(self, kr):
        """the share (0..1) the figure is drawn at when rolled by kr * ROLL_STEP so that nothing of it comes nearer than ROLL_MARGIN cells to the face box's edge; 1.0 for a figure that fits as it is (the head alone does). The figure is the finished face at roll 0 (head, ears, lock, arms): its cells, turned"""
        got = self.fit.get(kr)
        if got is not None: return got
        W, H = self.W, self.H
        if self.hull is None:
            rows = self.f.render((0.55, 0, 0, 0, 0, 0.25, 0, 0)); cy = P.HEAD_CY
            cells = {(j, i) for j, r in enumerate(rows) for i, c in enumerate(r) if c != ' '}
            for sw in (-1.0, 1.0):                    # the lock and the arms swing and wave: every place they can reach counts
                for q in range(4): cells.update((j, i) for j, i, *_ in P.hair_cells(W, H, 0.0, 0.0, sw, q * P.ARM_PERIOD / 4.0))
            self.hull = [((i + 0.5 - W / 2) / (W / 2), (j + 0.5 - H / 2) / (H / 2) - cy) for j, i in cells]
            import fx
            if fx.active(): self.hull += fx.extent()                    # the halo, rays, orbits, haze and twinkles can reach this far at any time (5n)
        roll = math.radians(kr * ROLL_STEP); cr, sr = math.cos(roll), math.sin(roll); cy = P.HEAD_CY
        limx = 1.0 - ROLL_MARGIN / (W / 2); limy = 1.0 - ROLL_MARGIN / (H / 2)
        xs = [cr * u - sr * v for u, v in self.hull]; ys = [sr * u + cr * v for u, v in self.hull]
        k = 1.0
        if xs: k = min(k, limx / max(max(xs), -min(xs), 1e-6), (limy - cy) / max(max(ys), 1e-6), (limy + cy) / max(-min(ys), 1e-6))
        k = max(0.3, min(1.0, k)); self.fit[kr] = k; return k
    def _map_roll(self, kr):
        """the same table as _map for the head looking straight (yaw = pitch = 0) and turned about the view axis through its centre by kr * ROLL_STEP degrees (positive = clockwise on the screen). In the head's own frame the front view is a closed form (the tapered ellipsoid is hit straight on), so this is about ten times cheaper than the ray tracing of _map: a fall builds a table per frame. The face box is square in px, so (u, v) turn as they are."""
        W, H = self.W, self.H; roll = math.radians(kr * ROLL_STEP); cr, sr = math.cos(roll), math.sin(roll); k = self.roll_scale(kr)
        a, b, c = P.HEAD_A, P.HEAD_B, HEAD_C; pre = self.f.pre; L = self.L; out = [[None] * W for _ in range(H)]; ears = {}
        sq = P.SQUARENESS != 1.0; pw = 2.0 * P.SQUARENESS; bite = P.BITE
        for j in range(H):
            vs = (j + 0.5 - H / 2) / (H / 2) - P.HEAD_CY
            for i in range(W):
                us = (i + 0.5 - W / 2) / (W / 2); u = (cr * us + sr * vs) / k; v = (-sr * us + cr * vs) / k      # the head's own frame: the screen point turned back by the roll (and enlarged when the figure is drawn smaller)
                if abs(u) > max(0.70, a + 0.05): continue
                zh = None; jw = jaw_w(v + P.HEAD_CY); a2, c2 = a * jw, c * jw
                if sq: s = 1.0 - (abs(u) / a2) ** pw - (abs(v) / b) ** pw        # a boxy head (the robot): the same superellipsoid as _map_sq
                else: s = 1.0 - (u / a2) ** 2 - (v / b) ** 2
                if s > 0.0 and bite and (u - bite[0]) ** 2 + (v + P.HEAD_CY - bite[1]) ** 2 < bite[2] ** 2: s = 0.0      # the bite is not the head
                if s > 0.0:
                    qz = c2 * s ** (1.0 / pw) if sq else c2 * math.sqrt(s); tu, tv = u, v + P.HEAD_CY
                    si = int(tu * W / 2 + W / 2); sj = int(tv * H / 2 + H / 2)
                    if not (0 <= si < W and 0 <= sj < H) or pre[sj][si] is None:
                        best = None                                   # the nearest texture cell (within FILL_R cells) takes the place, as in _map
                        for d in range(1, FILL_R + 1):
                            for dj in range(-d, d + 1):
                                for di in range(-d, d + 1):
                                    if max(abs(dj), abs(di)) != d: continue
                                    ti, tj = si + di, sj + dj
                                    if 0 <= ti < W and 0 <= tj < H and pre[tj][ti] is not None: best = (ti, tj); break
                                if best: break
                            if best: break
                        si, sj = (best if best else (None, None))
                    if si is not None:
                        n0 = ((math.copysign(abs(u) ** (pw - 1) / a2 ** pw, u), math.copysign(abs(v) ** (pw - 1) / b ** pw, v), qz ** (pw - 1) / c2 ** pw) if sq
                              else (u / (a2 * a2), v / (b * b), qz / (c2 * c2))); nl = math.sqrt(sum(t * t for t in n0)) or 1.0; n0 = (n0[0] / nl, n0[1] / nl, n0[2] / nl)
                        n1 = (cr * n0[0] - sr * n0[1], sr * n0[0] + cr * n0[1], n0[2])
                        light = 1.0 + LIGHT_GAIN * ((n1[0] * L[0] + n1[1] * L[1] + n1[2] * L[2]) - (n0[0] * L[0] + n0[1] * L[1] + n0[2] * L[2]))
                        out[j][i] = (si, sj, light, tu, tv); zh = qz
                if 0.10 < abs(u) < 0.80 and -1.0 < v < 0.35 and (zh is None or P.EAR_Z > zh):      # an ear: the same place and test as in _map
                    eb = ear_b(u, v + P.HEAD_CY)
                    if eb is not None: ears[(j, i)] = (u, v + P.HEAD_CY, eb)
        k = (0, 0, kr); self.ears[k] = ears
        self.rings[k] = edge_rings([[out[j][i] is not None or (j, i) in ears for i in range(W)] for j in range(H)], W, H, ears)
        return out
    def _beak(self, rows, ak):
        """the beak of a turned head: each front-view beak point is lifted off the surface (more toward the tip), turned with the head and drawn where it lands; the nearest wins"""
        f = self.f; W, H = self.W, self.H; yaw = math.radians(ak[0] * ANGLE_STEP); pitch = math.radians(ak[1] * ANGLE_STEP)
        cy, sy, cp, sp = math.cos(yaw), math.sin(yaw), math.cos(pitch), math.sin(pitch)
        bt, bp, bw, bs, bu, bl, prot = P.BEAK; a, b, c = P.HEAD_A, P.HEAD_B, HEAD_C; pts = []
        for j in range(H):
            for i in range(W):
                if not f.beak[j][i]: continue
                for dj in (0.25, 0.75):
                    for di in (0.25, 0.75):
                        u = (i + di - W / 2) / (W / 2); v = (j + dj - H / 2) / (H / 2); qy = v - P.HEAD_CY; jw = jaw_w(v)
                        s = 1.0 - (u / (a * jw)) ** 2 - (qy / b) ** 2
                        if s <= 0: continue
                        qz = c * jw * math.sqrt(s); t = clamp((v - bt) / (bp - bt)); qz += prot * (0.3 + 0.7 * t)
                        x1 = cy * u + sy * qz; z1 = -sy * u + cy * qz; y2 = cp * qy - sp * z1; z2 = sp * qy + cp * z1
                        n0 = (u / (a * jw) ** 2, qy / b ** 2, qz / (c * jw) ** 2); nl = math.sqrt(sum(q * q for q in n0)); n0 = tuple(q / nl for q in n0)
                        nx = cy * n0[0] + sy * n0[2]; nz1 = -sy * n0[0] + cy * n0[2]; n1 = (nx, cp * n0[1] - sp * nz1, sp * n0[1] + cp * nz1)
                        light = 1.0 + LIGHT_GAIN * ((n1[0] * self.L[0] + n1[1] * self.L[1] + n1[2] * self.L[2]) - (n0[0] * self.L[0] + n0[1] * self.L[1] + n0[2] * self.L[2]))
                        pts.append((z2, x1, y2 + P.HEAD_CY, f.beakb[j][i] if P.BEAK_X else (bu if v < bs else bl), light, v))
        pts.sort(key=lambda p: p[0])
        for z2, x, y, br, light, v in pts:
            if z2 < 0.02: continue
            i = int(x * W / 2 + W / 2); j = int(y * H / 2 + H / 2)
            if 0 <= i < W and 0 <= j < H: rows[j][i] = f._ch(j, y, clamp(br * light), bool(P.BEAK_ACC))
    def mapping(self, yaw_deg, pitch_deg, roll_deg=0.0):
        """the table for a quantised (yaw, pitch, roll); a rolled head looks straight: the roll is never combined with a turn"""
        kr = int(round(roll_deg / ROLL_STEP)); k = (0, 0, kr) if kr else (int(round(yaw_deg / ANGLE_STEP)), int(round(pitch_deg / ANGLE_STEP)), 0)
        m = self.cache.get(k)
        if m is None:
            if len(self.cache) > 600: self.cache.clear(); self.ears.clear(); self.rings.clear()
            m = self.cache[k] = self._map_roll(kr) if kr else self._map(k[0], k[1])
        return m
    def render(self, pose, yaw_deg=0.0, pitch_deg=0.0, force3d=False, swing=0.0, tm=0.0, roll_deg=0.0):
        kr = int(round(roll_deg / ROLL_STEP))
        if kr: yaw_deg = pitch_deg = 0.0                      # a rolled head looks straight (_map_roll)
        if not force3d and not kr and abs(yaw_deg) < 0.5 and abs(pitch_deg) < 0.5: return self.f.render(pose, tm)
        f = self.f; eyes, look, lookv, browr, brows, curve, mopen = pose[:7]; cross = pose[7] if len(pose) > 7 else 0.0
        m = self.mapping(yaw_deg, pitch_deg, roll_deg); W, H = self.W, self.H; pre = f.pre; ak = (int(round(yaw_deg / ANGLE_STEP)), int(round(pitch_deg / ANGLE_STEP)), kr)
        ew = max(0.012, P.EYE_RYK * eyes); p = (eyes, look, lookv, browr, brows, ew, cross, curve); mw = P.MOUTH_W
        hide = smooth(FAR_EYE_HIDE[0], FAR_EYE_HIDE[1], abs(yaw_deg)); far = 1 if yaw_deg > 0 else -1; skip = far if hide > 0.5 else 0   # the far eye is on the side the head turns away from
        UP, LO = f.UP, f.LO; rows = []; acc = f.acc; beaky = bool(P.BEAK) and ak[:2] != (0, 0); spots = bool(P.MANTLE_SPOTS); SB = P.MANTLE_BOX
        for j in range(H):
            row = []
            for i in range(W):
                s = m[j][i]
                if s is None: row.append(' '); continue
                si, sj, light, u, v = s; b = pre[sj][si]
                if beaky and f.beak[sj][si]: b = f.under[sj][si]; accd = False      # a turned head draws its beak below, sticking out
                else: accd = acc[sj][si]
                au = abs(u)
                if UP[0] <= au <= UP[1] and UP[2] <= v <= UP[3]: b = paint_up(u, v, b, p, skip)
                elif LO[0] <= au <= LO[1] and LO[2] <= v <= LO[3] and au < mw: b = paint_lo(u, v, b, curve, mopen)
                elif spots and SB[0] <= au <= SB[1] and SB[2] <= v <= SB[3]: b = P.paint_mantle(u, v, b, tm)
                row.append(f._ch(j, v, clamp(b * light), accd))
            rows.append(row)
        if beaky: self._beak(rows, ak)
        for (j, i), (tu, tv, eb) in self.ears.get(ak, {}).items(): rows[j][i] = f._ch(j, tv, clamp(eb))     # the ears, in front of or beside the head
        bx, by = bucket(yaw_deg, pitch_deg); soften(rows, self.rings[ak], bx, by)     # the soft, ragged silhouette, the same function as the 2D face's
        f.hair(rows, yaw_deg, pitch_deg, swing, lambda j, i: m[j][i] is not None, tm, kr * ROLL_STEP, self.roll_scale(kr) if kr else 1.0)     # the cossack's lock and moustache and the octopus's arms (none for the other characters)
        return [''.join(r) for r in rows]

LOCK_SPRING, LOCK_DAMP, LOCK_RATE = 40.0, 7.0, 60.0   # proposals: the lock's spring (1/s^2), its damping (1/s) and the head's turn rate (degrees per second) that swings it fully
class LockSwing:
    """the lock lags the head: a damped spring toward minus the head's turn rate; step() once per frame, give the result to Head3D.render(swing=...)"""
    def __init__(self): self.x = 0.0; self.v = 0.0; self.yaw = None
    def step(self, yaw_deg, dt):
        rate = 0.0 if self.yaw is None or dt <= 0 else (yaw_deg - self.yaw) / dt; self.yaw = yaw_deg
        target = -clamp(rate / LOCK_RATE, -1.0, 1.0); self.v += (LOCK_SPRING * (target - self.x) - LOCK_DAMP * self.v) * dt; self.x = clamp(self.x + self.v * dt, -1.0, 1.0)
        return self.x
ARM_SPRING, ARM_DAMP = (22.0, 50.0), 6.0   # proposals: the arms' springs run from the first value (the arm that lags most) to the second (1/s^2), one damping (1/s) for all; the head's turn rate that swings them fully is LOCK_RATE
class ArmSwing:
    """each arm lags the head with a spring of its own (arm k's spring runs between ARM_SPRING's two values): step() once per frame returns the list of swings, one per arm, for Head3D.render(swing=...)"""
    def __init__(self, n):
        self.n = n; self.x = [0.0] * n; self.v = [0.0] * n; self.yaw = None
        self.k = [ARM_SPRING[0] + (ARM_SPRING[1] - ARM_SPRING[0]) * (q / max(1, n - 1)) for q in range(n)]
    def step(self, yaw_deg, dt):
        rate = 0.0 if self.yaw is None or dt <= 0 else (yaw_deg - self.yaw) / dt; self.yaw = yaw_deg
        target = -clamp(rate / LOCK_RATE, -1.0, 1.0)
        for q in range(self.n):
            self.v[q] += (self.k[q] * (target - self.x[q]) - ARM_DAMP * self.v[q]) * dt; self.x[q] = clamp(self.x[q] + self.v[q] * dt, -1.0, 1.0)
        return list(self.x)
if __name__ == '__main__':
    import sys, time
    f = FaceR(120, 60); h = Head3D(f)
    poses = [(0.55, 0, 0, 0, 0, 0.25, 0, 0), (1.0, 0.4, -0.3, 1.0, 0, 0, 0.9, 0), (0.75, 0, 0, -0.7, -1.0, -0.9, 0.15, 0.6), (0.5, 0, 0.8, 0, 1.0, -0.8, 0, 0)]
    for pose in poses:      # the 3D path at yaw = pitch = 0 against the 2D face
        a = f.render(pose); b = h.render(pose, 0.0, 0.0, force3d=True)
        diff = sum(1 for ra, rb in zip(a, b) for x, y in zip(ra, rb) if x != y); print('identity: differing cells', diff, 'of', 120 * 60)
    for yaw, pit in [(0.6, 0), (20, 0), (-30, 8), (35, -10)]:
        t = time.time(); r = h.render(poses[0], yaw, pit); ms = (time.time() - t) * 1000
        t = time.time(); r = h.render(poses[0], yaw, pit); ms2 = (time.time() - t) * 1000
        print(yaw, pit, 'first %.1f ms cached %.1f ms' % (ms, ms2))
