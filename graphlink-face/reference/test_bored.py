# The wired cues and the bored activities (docs/console-face.md 5v): a head with nothing to do stops watching the graph and does a short scene of its own, then goes back; `startup` once and `idle` once per quiet spell.
# Run: python3 test_bored.py (from this folder)
import json, random, unittest
import bored, cue, faceparam

REC = json.load(open(faceparam.CHAR_FILE))
def act(name, steps=None, **o):
    d = {'name': name, 'steps': steps or [{'anim': {'name': 'nod', 'ms': 2000}, 'line': name + ' 1'}, {'anim': {'name': 'bounce', 'ms': 2000}, 'line': name + ' 2'}]}; d.update(o); return d
def runner(*acts):
    b = bored.Bored(); b.configure(list(acts)); return b
Q = 1000.0     # a long quiet (s)

class Bored(unittest.TestCase):
    def test_a_scene_plays_its_steps_in_order_then_ends(self):
        b = runner(act('A')); self.assertTrue(b.pick(0.0, Q, 12, random.Random(1)))
        self.assertEqual(b.line(1.0), 'A 1'); self.assertEqual(b.line(3.0), 'A 2'); self.assertIsNone(b.line(4.5)); self.assertFalse(b.active(4.5), 'then the head is the player\'s again')
        self.assertIn('pitch', b.look(2.2)); self.assertIsNone(b.look(4.5))
    def test_it_starts_only_after_the_quiet(self):
        b = runner(act('A')); self.assertFalse(b.pick(0.0, bored.BORED_AFTER_S - 1, 12, random.Random(1))); self.assertTrue(b.pick(0.0, bored.BORED_AFTER_S, 12, random.Random(1)))
        b = runner(act('A', after_s=900)); self.assertFalse(b.pick(0.0, 600, 12, random.Random(1)), 'its own quiet'); self.assertTrue(b.pick(0.0, 900, 12, random.Random(1)))
    def test_each_has_a_cooldown_and_all_together_a_gap(self):
        b = runner(act('A', every_s=500), act('B', every_s=500)); r = random.Random(3)
        self.assertTrue(b.pick(0.0, Q, 12, r)); b.cancel()
        self.assertFalse(b.pick(bored.BORED_GAP_S - 5, Q, 12, r), 'the gap between any two'); self.assertTrue(b.pick(bored.BORED_GAP_S + 1, Q, 12, r))
    def test_never_the_same_twice_in_a_row_and_a_cooldown_per_entry(self):
        b = runner(act('A', every_s=10), act('B', every_s=10)); r = random.Random(5); last = None; t = 0.0
        for k in range(12):
            self.assertTrue(b.pick(t, Q, 12, r)); n = b.cur['name']; self.assertNotEqual(n, last); last = n; b.cancel(); t += bored.BORED_GAP_S + 5
        b = runner(act('A', every_s=5000)); self.assertTrue(b.pick(0.0, Q, 12, random.Random(1))); b.cancel()
        self.assertFalse(b.pick(bored.BORED_GAP_S + 10, Q, 12, random.Random(1)), 'its own cooldown has not passed (and it would be the same twice)')
    def test_the_hours_windows_including_past_midnight(self):
        b = runner(act('N', hours=[[22, 24], [0, 5]]))
        for h, ok in ((21, False), (22, True), (23, True), (0, True), (4, True), (5, False), (12, False)):
            b.cur = None; b.last_any = -1e9; b.last_name = None; b.last_at.clear(); self.assertEqual(bool(b.pick(0.0, Q, h, random.Random(1))), ok, 'hour %d' % h)
    def test_a_head_turned_away_skips_what_is_made_of_eyes_and_plays_the_rest(self):
        eyes = act('E', steps=[{'anim': {'name': 'blink'}, 'line': 'e'}]); body = act('D', steps=[{'anim': {'name': 'dance'}, 'line': 'd'}])
        b = runner(eyes); self.assertFalse(b.pick(0.0, Q, 12, random.Random(1), back=True), 'a blink is not seen from behind'); self.assertTrue(b.pick(0.0, Q, 12, random.Random(1)))
        b = runner(eyes, body)
        for k in range(6): b.cur = None; b.last_any = -1e9; b.last_name = None; b.last_at.clear(); self.assertTrue(b.pick(0.0, Q, 12, random.Random(k), back=True)); self.assertEqual(b.cur['name'], 'D')
        for anim in ('blink', 'spin-eyes'): self.assertIn(anim, bored.EYE_ANIMS)
    def test_a_touch_ends_a_scene_at_once(self):
        b = runner(act('A')); b.pick(0.0, Q, 12, random.Random(1)); self.assertTrue(b.active(0.5))
        b.tick(0.6, quiet=0.2, owned=False); self.assertFalse(b.active(0.6), 'something happened after it began: it is over'); self.assertIsNone(b.look(0.6))
    def test_while_another_thing_owns_the_face_nothing_starts_and_a_scene_ends(self):
        b = runner(act('A')); self.assertFalse(b.tick(0.0, quiet=Q, owned=True)); self.assertFalse(b.active(0.0))
        self.assertTrue(b.tick(0.0, quiet=Q, owned=False, hour=12, rnd=random.Random(1))); b.tick(0.5, quiet=Q + 0.5, owned=True); self.assertFalse(b.active(0.5))
    def test_a_prop_has_frames_that_advance_and_is_drawn_in_the_face_box(self):
        W, H = 120, 60; blank = [' ' * W for _ in range(H)]
        for name, frames in ((n, f) for n, f in bored.PROPS.items() if n != 'none'):
            self.assertGreaterEqual(len(frames), 2, name); self.assertTrue(len({tuple(f) for f in frames}) >= 2, name + ': the frames differ')
            a, b = bored.draw_prop(blank, name, 0), bored.draw_prop(blank, name, 1)
            self.assertNotEqual(a, blank, name); self.assertNotEqual(a, b, name + ': a frame later it moved'); self.assertEqual((len(a), len(a[0])), (H, W))
            cells = [(j, i) for j in range(H) for i in range(W) if a[j][i] != ' ']; self.assertTrue(all(i > W * 0.7 for j, i in cells), name + ': beside the head, at the right')
        self.assertEqual(bored.draw_prop(blank, 'none', 0), blank)
    def test_the_prop_frame_follows_the_time(self):
        b = runner(act('A', steps=[{'anim': {'name': 'nod', 'ms': 4000}, 'prop': 'book'}])); b.pick(0.0, Q, 12, random.Random(1))
        self.assertEqual(b.prop(0.1), ('book', 0)); self.assertEqual(b.prop(0.1 + bored.PROP_FRAME_S), ('book', 1)); self.assertIsNone(b.prop(5.0))
    def test_the_dance_moves_the_head_in_time(self):
        ys = [cue.anim_at('dance', k / 30.0)['yaw'] for k in range(60)]; self.assertGreater(max(ys), 1.0); self.assertLess(min(ys), -1.0)
        self.assertIn('dance', cue.ANIMS); self.assertTrue(all(cue.anim_at('dance', k / 30.0)['pitch'] >= 0 for k in range(60)))
    def test_a_bad_entry_is_skipped_not_raised(self):
        b = bored.Bored(); b.configure([act('ok'), {'name': 'x', 'steps': []}, {'steps': [{}]}, act('bad', steps=[{'anim': {'name': 'cartwheel'}}]), act('p', steps=[{'prop': 'zeppelin'}]), 5, None])
        self.assertEqual([g['name'] for g in b.data], ['ok']); b.configure(None); self.assertEqual(b.data, [])
    def test_every_characters_list_is_valid_and_each_form_with_cues_has_activities(self):
        for n, d in REC.items():
            if not (isinstance(d, dict) and d.get('cues')): self.assertNotIn('bored', d, n); continue
            self.assertGreaterEqual(len(d.get('bored', [])), 3, n); b = bored.Bored(); b.configure(d['bored']); self.assertEqual(len(b.data), len(d['bored']), n + ': every entry validates')
            self.assertEqual(len({g['name'] for g in d['bored']}), len(d['bored']), n + ': names differ')
    def test_a_real_scene_of_a_real_form_plays_to_the_end(self):
        b = bored.Bored(); b.configure(REC['dog']['bored']); self.assertTrue(b.pick(0.0, Q, 12, random.Random(2)))
        end = sum(bored.step_s(s) for s in b.cur['steps']); self.assertTrue(b.active(end - 0.1)); self.assertFalse(b.active(end + 0.1))

class Quiet(unittest.TestCase):
    def test_startup_once(self):
        q = bored.Quiet(); self.assertEqual(q.poll(0.0, 0.0), ['startup']); self.assertEqual(q.poll(1.0, 1.0), [])
    def test_idle_once_per_quiet_spell_and_again_after_activity(self):
        q = bored.Quiet(); q.poll(0.0, 0.0)
        self.assertEqual(q.poll(100.0, bored.IDLE_CUE_S - 1), []); self.assertEqual(q.poll(101.0, bored.IDLE_CUE_S), ['idle']); self.assertEqual(q.poll(102.0, bored.IDLE_CUE_S + 1), [], 'once')
        self.assertEqual(q.poll(103.0, 2.0), [], 'a touch ends the spell'); self.assertEqual(q.poll(2000.0, bored.IDLE_CUE_S + 5), ['idle'], 'the next spell')

if __name__ == '__main__': unittest.main()
