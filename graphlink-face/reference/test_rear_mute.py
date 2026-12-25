# The muted head turns its back (docs/console-face.md 5f "The muted head turns its back"): every character is drawn from behind while the microphone is muted, turning round in MUTE_TURN_S, and faces us when it listens.
# Run: python3 test_rear_mute.py (from this folder)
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

    def test_the_back_is_the_same_every_time_and_does_not_change_the_character(self):
        f, front = built('baby'); a = rear.head_back(f); self.assertEqual(a, rear.head_back(f)); self.assertEqual(headrender.Head3D(f).render(POSE), front)

    def test_the_turn_runs_in_the_named_time_to_the_back_and_home(self):
        p = 0.0; dt = rear.MUTE_TURN_S / 20; seen = []
        for k in range(30): p = rear.mute_turn(p, True, dt); seen.append(p)
        self.assertAlmostEqual(seen[19], 1.0, 6, 'muted: the back after MUTE_TURN_S'); self.assertEqual(seen[-1], 1.0, 'and it stays')
        self.assertTrue(all(b >= a for a, b in zip(seen, seen[1:])), 'steadily')
        self.assertAlmostEqual(seen[9], 0.5, 6)
        for k in range(30): p = rear.mute_turn(p, False, dt); seen.append(p)
        self.assertEqual(seen[-1], 0.0, 'listening: facing us again'); self.assertEqual(rear.mute_turn(0.0, False, dt), 0.0)
        self.assertGreater(rear.mute_turn(0.5, True, dt), 0.5); self.assertLess(rear.mute_turn(0.5, False, dt), 0.5, 'a turn can reverse half way')

    def test_the_picture_turns_through_a_line(self):
        f, front = built('vulcan'); back = rear.head_back(f)
        half = rear.turn_rows(0.5, front, back); self.assertEqual(half, [' ' * W] * H, 'edge on: nothing')
        self.assertEqual(rear.turn_rows(0.0, front, back), front); self.assertEqual(rear.turn_rows(1.0, front, back), back)
        a, b = rear.turn_rows(0.25, front, back), rear.turn_rows(0.75, front, back)
        self.assertNotEqual(a, front); self.assertNotEqual(b, back); self.assertNotEqual(a, b)

if __name__ == '__main__': unittest.main()
