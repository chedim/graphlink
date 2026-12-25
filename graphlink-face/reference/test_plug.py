# The power cues (docs/console-face.md 5j "The power cues"): the player raises `plugged`, `unplugged` and `low_battery` itself, on a change of the charger or of the charge, for every character.
# Run: python3 test_plug.py (from this folder)
import os, tempfile, unittest
import battery, cue, plug

def supply(root, ac=None, pct=None, status='Discharging'):
    """a fake /sys/class/power_supply: the charger ACAD (online 0/1) and the battery BAT0 (capacity, status); None leaves it as it is"""
    if ac is not None:
        os.makedirs(os.path.join(root, 'ACAD'), exist_ok=True); open(os.path.join(root, 'ACAD', 'online'), 'w').write('%d\n' % ac)
    if pct is not None:
        os.makedirs(os.path.join(root, 'BAT0'), exist_ok=True)
        open(os.path.join(root, 'BAT0', 'capacity'), 'w').write('%d\n' % pct); open(os.path.join(root, 'BAT0', 'status'), 'w').write(status + '\n')

class Plug(unittest.TestCase):
    def setUp(self): self.d = tempfile.mkdtemp(); self.p = plug.Plug(self.d)
    def test_the_start_raises_nothing_whatever_the_state(self):
        supply(self.d, 1, 50, 'Charging'); self.assertEqual(self.p.poll(), []); self.assertEqual(self.p.poll(), [])
        d2 = tempfile.mkdtemp(); supply(d2, 0, 3); self.assertEqual(plug.Plug(d2).poll(), [], 'low at the start: no cue for a state it started in')
    def test_a_change_raises_one_cue_once(self):
        supply(self.d, 0, 50); self.p.poll()
        supply(self.d, 1, 50, 'Charging'); self.assertEqual(self.p.poll(), ['plugged']); self.assertEqual(self.p.poll(), [], 'steady: nothing')
        supply(self.d, 0, 50); self.assertEqual(self.p.poll(), ['unplugged']); self.assertEqual(self.p.poll(), [])
    def test_the_charge_falling_below_the_level_raises_low_battery_once(self):
        supply(self.d, 0, 40); self.p.poll(); supply(self.d, 0, 20); self.assertEqual(self.p.poll(), [])
        supply(self.d, 0, int(battery.THRESH_COMPLAIN) - 1); self.assertEqual(self.p.poll(), ['low_battery']); supply(self.d, 0, 10); self.assertEqual(self.p.poll(), [], 'once')
        supply(self.d, 1, 10, 'Charging'); self.assertEqual(self.p.poll(), ['plugged'], 'plugged while low: the plug, not a low battery')
        supply(self.d, 0, 10); self.assertEqual(self.p.poll(), ['unplugged', 'low_battery'], 'unplugged while low: it is low again')
    def test_no_supplies_or_garbage_raise_nothing_and_never_raise(self):
        self.assertEqual(self.p.poll(), [])
        os.makedirs(os.path.join(self.d, 'ACAD')); open(os.path.join(self.d, 'ACAD', 'online'), 'w').write('x'); self.assertEqual(self.p.poll(), [])
    def test_butters_own_reactions_are_not_doubled_by_a_cue(self):
        S = plug.skip_for_battery
        self.assertEqual(S('fine'), {'low_battery'}); self.assertEqual(S('complaining'), {'low_battery', 'plugged'})
        self.assertEqual(S('eating'), {'low_battery', 'unplugged'}); self.assertEqual(S('done'), {'low_battery', 'unplugged'})
    def test_a_head_turned_away_holds_the_newest_cue_until_it_faces_us(self):
        h = plug.Held()
        self.assertIsNone(h.take(['plugged'], facing=False)); self.assertIsNone(h.take(['unplugged'], facing=False), 'still turned')
        self.assertEqual(h.take([], facing=True), 'unplugged', 'the newest, when it turns back'); self.assertIsNone(h.take([], facing=True), 'once')
        self.assertEqual(h.take(['plugged'], facing=True), 'plugged', 'facing us: at once')
    def test_the_cue_engine_plays_a_named_cue_of_every_pack(self):
        import json, faceparam
        for n, d in json.load(open(faceparam.CHAR_FILE)).items():
            if not isinstance(d, dict) or not d.get('cues'): continue
            c = cue.Cues(); c.configure(d['cues'])
            for name in ('plugged', 'unplugged', 'low_battery'):
                self.assertTrue(c.play(name, 100.0 + 10 * ('plugged unplugged low_battery'.split().index(name))), n + ' ' + name); self.assertEqual(c.cur['name'], name)
            self.assertFalse(c.play('nonesuch', 500.0))
    def test_the_gap_drops_a_cue_that_comes_too_soon(self):
        import json, faceparam
        c = cue.Cues(); c.configure(json.load(open(faceparam.CHAR_FILE))['baby']['cues']); self.assertTrue(c.play('plugged', 10.0)); self.assertFalse(c.play('unplugged', 10.0 + cue.CUE_GAP_S / 2))

if __name__ == '__main__': unittest.main()
