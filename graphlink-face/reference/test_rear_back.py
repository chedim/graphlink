# The paused seat turns its back (docs/console-face.md 5f "The paused seat turns its back"): every character is drawn from behind while the seat is paused, turning round in BACK_TURN_S, and faces us when it runs. A muted microphone does not turn it.
# Run: python3 test_rear_back.py (from this folder)
import json, unittest
import faceparam, headrender, rear

W, H = 120, 60
POSE = (.8, 0, 0, 0, 0, .6, .5)
NAMES = list(json.load(open(faceparam.CHAR_FILE)))
def built(name):
    faceparam.set_character(name); f = faceparam.FaceR(W, H); return f, headrender.Head3D(f).render(POSE)
def region(rows, box):       # the cells of a box (|u| from, |u| to, v from, v to)
    a, z, v0, v1 = box; out = []
    for j in range(H):
        v = (j + 0.5 - H / 2) / (H / 2)
        for i in range(W):
            u = (i + 0.5 - W / 2) / (W / 2)
            if a <= abs(u) <= z and v0 <= v <= v1: out.append(rows[j][i])
    return out

class RearMute(unittest.TestCase):
    def test_every_character_from_behind_loses_its_face_and_keeps_its_shape(self):
        for n in NAMES:
            f, front = built(n); back = rear.head_back(f)
            self.assertEqual((len(back), len(back[0])), (H, W), n)
            self.assertTrue(back != front, n)
            self.assertTrue(region(back, faceparam.UP_BOX) != region(front, faceparam.UP_BOX), n + ': the eyes and brows are gone')
            P = faceparam; box = (0.0, max(P.MOUTH_W, 0.1), P.MOUTH_V - 0.08, P.MOUTH_V + 0.08) if P.MOUTH_W else (0.0, P.BEAK[2], P.BEAK[0], P.BEAK[1])   # (the owl, the crow and the parrot have only a beak)
            self.assertTrue(region(back, box) != region(front, box), n + ': the mouth or the beak is gone')
            blank = lambda r: [[c == ' ' for c in row] for row in r]
            same = sum(a == b for ra, rb in zip(blank(back), blank(front)) for a, b in zip(ra, rb)); self.assertGreater(same, W * H * 0.95, n + ': the same silhouette')
            self.assertFalse(any(ord(c) >= faceparam.ACC0 for c in ''.join(region(back, faceparam.UP_BOX))), n + ': no accent where the eyes were')

    def test_the_back_stays_within_the_front_views_own_extent_nothing_below_the_head(self):
        def box(rows):
            cs = [(j, i) for j, r in enumerate(rows) for i, c in enumerate(r) if c != ' ']; return min(j for j, i in cs), max(j for j, i in cs), min(i for j, i in cs), max(i for j, i in cs)
        for n in NAMES:
            f, front = built(n); back = rear.head_back(f); fb, bb = box(front), box(back)
            self.assertTrue(fb[0] <= bb[0] and bb[1] <= fb[1] and fb[2] <= bb[2] and bb[3] <= fb[3], '%s: the back %s is inside the front %s: no rump, tail or seat' % (n, bb, fb))
    def test_butters_eating_turn_is_his_head_from_behind_and_the_rump_is_gone(self):
        self.assertFalse(any(hasattr(rear, x) for x in ('rows', 'field', 'sparks', 'RUMP', 'FEET', 'TAIL', 'SOCKET')), 'no rump, tail, feet or socket is drawn any more')
    def test_the_back_follows_a_turn_and_a_nod_and_never_leaves_the_box(self):
        f, front = built('vulcan'); back = rear.head_back(f)
        r = rear.shift_rows(back, 3, 0); self.assertNotEqual(r, back); self.assertEqual(r[10][8 + 3], back[10][8]); self.assertEqual(rear.shift_rows(back, 0, 0), back)
        self.assertEqual(rear.shift_rows(back, -5, 2)[2 + 0], rear.shift_rows(back, -5, 0)[0], 'down by two rows')
        self.assertEqual((len(r), len(r[0])), (H, W)); self.assertEqual(rear.shift_rows(back, W, 0), [' ' * W] * H, 'all the way out: empty, not wrapped')
        y, p = rear.back_shift(W, H, 10.0, 0.0), rear.back_shift(W, H, 0.0, 10.0)
        self.assertGreater(y[0], 0); self.assertEqual(y[1], 0); self.assertEqual(p[0], 0); self.assertLess(p[1], 0, 'a nod up moves the back up'); self.assertEqual(rear.back_shift(W, H, 0.0, 0.0), (0, 0))
        self.assertEqual(rear.back_shift(W, H, -10.0, 0.0)[0], -y[0])
    def test_the_back_is_the_same_every_time_and_does_not_change_the_character(self):
        f, front = built('baby'); a = rear.head_back(f); self.assertEqual(a, rear.head_back(f)); self.assertEqual(headrender.Head3D(f).render(POSE), front)

    def test_the_turn_runs_in_the_named_time_to_the_back_and_home(self):
        p = 0.0; dt = rear.BACK_TURN_S / 20; seen = []
        for k in range(30): p = rear.back_turn(p, True, dt); seen.append(p)
        self.assertAlmostEqual(seen[19], 1.0, 6, 'paused: the back after BACK_TURN_S'); self.assertEqual(seen[-1], 1.0, 'and it stays')
        self.assertTrue(all(b >= a for a, b in zip(seen, seen[1:])), 'steadily')
        self.assertAlmostEqual(seen[9], 0.5, 6)
        for k in range(30): p = rear.back_turn(p, False, dt); seen.append(p)
        self.assertEqual(seen[-1], 0.0, 'running: facing us again'); self.assertEqual(rear.back_turn(0.0, False, dt), 0.0)
        self.assertGreater(rear.back_turn(0.5, True, dt), 0.5); self.assertLess(rear.back_turn(0.5, False, dt), 0.5, 'a turn can reverse half way')

    def test_a_muted_microphone_does_not_turn_the_head_the_pause_does(self):
        self.assertFalse(hasattr(rear, 'mute_turn') or hasattr(rear, 'MUTE_TURN_S'), 'the turn is not the microphone\'s any more')
        self.assertEqual(rear.back_turn(0.0, False, 1.0), 0.0, 'a seat that runs stays facing us, whatever the microphone says')
        self.assertEqual(rear.back_turn(0.0, True, 10.0), 1.0, 'a paused seat turns its back')

    def test_the_picture_turns_through_a_line(self):
        f, front = built('vulcan'); back = rear.head_back(f)
        half = rear.turn_rows(0.5, front, back); self.assertEqual(half, [' ' * W] * H, 'edge on: nothing')
        self.assertEqual(rear.turn_rows(0.0, front, back), front); self.assertEqual(rear.turn_rows(1.0, front, back), back)
        a, b = rear.turn_rows(0.25, front, back), rear.turn_rows(0.75, front, back)
        self.assertNotEqual(a, front); self.assertNotEqual(b, back); self.assertNotEqual(a, b)

if __name__ == '__main__': unittest.main()
