# The muffled head (docs/console-face.md 5f "The muffled head"): while the microphone is muted every character wears headphones and a gag, drawn with the head's own cells; the animation tries to speak, then giggles, then rests.
# Run: python3 test_muffle.py (from this folder)
import json, unittest
import faceparam, headrender, muffle

W, H = 120, 60
POSE = (.55, 0, 0, 0, 0, .25, 0)
NAMES = list(json.load(open(faceparam.CHAR_FILE)))
def plain(name):
    faceparam.set_character(name); return headrender.Head3D(faceparam.FaceR(W, H)).render(POSE)
def muffled(name, **k):
    rows = plain(name); return muffle.apply(rows, W, H, faceparam, **k)
def diff(a, b): return {(j, i) for j in range(H) for i in range(W) if a[j][i] != b[j][i]}
def cell(u, v): return int((v + 1) * H / 2), int((u + 1) * W / 2)
def near(cells, u, v, rj=3, ri=5):
    j, i = cell(u, v); return any(abs(a - j) <= rj and abs(b - i) <= ri for a, b in cells)

class Muffle(unittest.TestCase):
    def test_every_character_gets_both_cups_the_band_and_the_gag_in_the_right_places(self):
        for n in NAMES:
            d = diff(plain(n), muffled(n)); P = faceparam
            vc = P.EYE_V + muffle.CUP_DROP; uc = P.HEAD_A * P.jaw_w(vc) * muffle.BAND_OUT
            beak = P.BEAK and P.MOUTH_W == 0
            gv = P.BEAK[3] if beak else P.MOUTH_V
            self.assertTrue(near(d, -uc, vc) and near(d, uc, vc), n + ': a cup at each side of the head')
            self.assertTrue(near(d, 0.0, P.HEAD_CY - P.HEAD_B * muffle.BAND_OUT * 0.97, rj=4, ri=8) or any(j < cell(0, P.HEAD_CY - P.HEAD_B * 0.6)[0] for j, i in d), n + ': the band over the crown')
            self.assertTrue(near(d, 0.0, gv, rj=2, ri=3), n + ': the gag at the mouth')
            self.assertLess(len(d), W * H * 0.30, n + ': nothing far from the head is drawn')
            self.assertGreater(len(d), 40, n)

    def test_the_cups_are_left_and_right_of_the_middle_and_symmetric(self):
        for n in ('vulcan', 'baby', 'byte', 'whale'):
            d = diff(plain(n), muffled(n)); c = W // 2
            self.assertTrue(any(i < c - 8 for j, i in d) and any(i >= c + 8 for j, i in d), n)
            self.assertAlmostEqual(sum(1 for j, i in d if i < c), sum(1 for j, i in d if i >= c), delta=len(d) * 0.15, msg=n)

    def test_the_gag_is_plain_and_the_headphones_are_the_accent_colour(self):
        rows = muffled('vulcan'); P = faceparam; j, i = cell(0.0, P.MOUTH_V)
        self.assertLess(ord(rows[j][i]), faceparam.ACC0, 'the cloth is the face colour')
        vc = P.EYE_V + muffle.CUP_DROP; jj, ii = cell(-P.HEAD_A * P.jaw_w(vc) * muffle.BAND_OUT, vc)
        self.assertGreaterEqual(ord(rows[jj][ii]), faceparam.ACC0, 'the cup is the accent colour')

    def test_the_gag_bulges_and_follows_the_nose_in_a_turn(self):
        a = diff(plain('vulcan'), muffled('vulcan', bulge=0.0)); b = diff(plain('vulcan'), muffled('vulcan', bulge=1.0))
        self.assertGreater(len(b), len(a), 'a try bulges the patch')
        self.assertNotEqual(muffled('vulcan', yaw=0.0), muffled('vulcan', yaw=20.0), 'a turn moves the gag')

    def test_the_plain_head_is_not_touched(self):
        for n in NAMES: self.assertEqual(plain(n), plain(n))
        rows = plain('baby'); keep = list(rows); muffle.apply(rows, W, H, faceparam); self.assertEqual(rows, keep, 'apply returns new rows')

    def test_the_animation_tries_then_giggles_then_rests_and_repeats(self):
        T, G, Pd = muffle.MUFFLE_TRY_S, muffle.MUFFLE_GIGGLE_S, muffle.MUFFLE_PERIOD_S
        self.assertLess(T + G, Pd)
        trying = [muffle.look(t / 100.0 * T) for t in range(100)]
        self.assertGreater(max(abs(l['yaw']) for l in trying), 1.0, 'the head shakes while it tries')
        self.assertLess(min(l['yaw'] for l in trying), -1.0); self.assertGreater(max(l['yaw'] for l in trying), 1.0)
        self.assertTrue(all(l['line'] == muffle.LINE_TRY for l in trying) and all(abs(l['pitch']) < 1e-6 for l in trying))
        gig = [muffle.look(T + t / 100.0 * G) for t in range(100)]
        self.assertGreater(max(abs(l['pitch']) for l in gig), 1.0, 'the head bounces while it giggles')
        self.assertTrue(all(l['line'] == muffle.LINE_GIGGLE for l in gig))
        self.assertNotEqual(muffle.LINE_TRY, muffle.LINE_GIGGLE)
        rest = muffle.look(T + G + 0.1)
        self.assertEqual((rest['yaw'], rest['pitch'], rest['bulge'], rest['line']), (0.0, 0.0, 0.0, None), 'it rests')
        for t in (0.13, 0.4, T + 0.3):
            a, b = muffle.look(t), muffle.look(t + Pd); self.assertEqual(a['line'], b['line'])
            for k in ('yaw', 'pitch', 'bulge'): self.assertAlmostEqual(a[k], b[k], 6, 'the period repeats')
        self.assertGreater(max(l['bulge'] for l in trying), 0.5); self.assertGreater(max(l['bulge'] for l in gig), 0.5)

    def test_the_animation_advances_the_drawn_cells(self):
        n = 'vulcan'; seen = set()
        for k in range(40):
            l = muffle.look(k * 0.05); seen.add(tuple(muffled(n, bulge=l['bulge'], yaw=l['yaw'], pitch=l['pitch'])))
        self.assertGreater(len(seen), 4)

if __name__ == '__main__': unittest.main()
