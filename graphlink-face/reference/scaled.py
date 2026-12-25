# SCRATCH: a figure smaller than its box. The character's SCALE (faceparam.SCALE) says how large the head is in the box: the same renderer runs on a grid of that share of the box
# (so every cell of the smaller grid is a whole cell and nothing is resampled) and the result is centred in the box. SCALE = 1.0 is the plain renderer.
import faceparam as P, headrender
class Figure:
    def __init__(self, W, H):
        self.W, self.H = W, H; s = P.SCALE
        self.w, self.h = (W, H) if s == 1.0 else (max(8, int(round(W * s))), max(4, int(round(H * s))))
        self.f = P.FaceR(self.w, self.h); self.head = headrender.Head3D(self.f)
        self.ox, self.oy = (W - self.w) // 2, (H - self.h) // 2
    def render(self, pose, yaw=0.0, pitch=0.0, swing=0.0, tm=0.0, roll=0.0):
        rows = self.head.render(pose, yaw, pitch, force3d=True, swing=swing, tm=tm, roll_deg=roll)
        if (self.w, self.h) == (self.W, self.H): return rows
        out = [' ' * self.W for _ in range(self.H)]
        for j, r in enumerate(rows): out[j + self.oy] = ' ' * self.ox + r + ' ' * (self.W - self.ox - self.w)
        return out
