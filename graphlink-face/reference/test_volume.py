# The volume keys as the privacy screen (docs/console-face.md 5w): the evdev key events, the amixer glue against a fake, the bar, and the rule that volume 0 asks for the microphone to be muted and a raise never unmutes.
# Run: python3 test_volume.py (from this folder)
import struct, unittest
import volume

def ev(code, value=1, typ=1): return struct.pack('llHHi', 0, 0, typ, code, value)
COLS, ROWS = 100, 40
class Fake:
    def __init__(self, pct=50, on=True): self.pct, self.on, self.calls = pct, on, []
    def __call__(self, args):
        self.calls.append(args)
        if args[0] == 'sset':
            a = args[2]
            if a == 'toggle': self.on = not self.on
            elif a.endswith('%+'): self.pct = min(100, self.pct + int(a[:-2]))
            elif a.endswith('%-'): self.pct = max(0, self.pct - int(a[:-2]))
        return '  Front Left: Playback %d [%d%%] [%s]\n' % (self.pct * 65536 // 100, self.pct, 'on' if self.on else 'off')

class Keys(unittest.TestCase):
    def test_only_presses_and_repeats_of_the_three_volume_keys_count(self):
        data = ev(volume.KEY_VOLUMEUP) + ev(volume.KEY_VOLUMEDOWN, 2) + ev(volume.KEY_MUTE) + ev(volume.KEY_VOLUMEUP, 0) + ev(30) + ev(volume.KEY_VOLUMEUP, 1, 3) + ev(0, 0, 0)
        self.assertEqual(volume.keys(data), [volume.KEY_VOLUMEUP, volume.KEY_VOLUMEDOWN, volume.KEY_MUTE])
    def test_a_partial_event_is_ignored(self): self.assertEqual(volume.keys(ev(volume.KEY_VOLUMEUP)[:20]), [])

class Mixer(unittest.TestCase):
    def test_the_amixer_text_is_read_as_a_percent_and_a_switch(self):
        self.assertEqual(volume.parse('  Front Left: Playback 40 [61%] [on]\n  Front Right: Playback 40 [61%] [on]'), (61, True))
        self.assertEqual(volume.parse('Mono: Playback 0 [0%] [off]'), (0, False))
        self.assertIsNone(volume.parse('amixer: Mixer attach default error'))
    def test_a_key_sets_the_volume_by_one_step_and_reads_it_back(self):
        f = Fake(50); v = volume.Volume(f)
        v.key(volume.KEY_VOLUMEUP, 10.0); self.assertEqual(v.pct, 50 + volume.STEP)
        v.key(volume.KEY_VOLUMEDOWN, 10.1); v.key(volume.KEY_VOLUMEDOWN, 10.2); self.assertEqual(v.pct, 50 - volume.STEP)
        self.assertIn('sset', [c[0] for c in f.calls])
    def test_the_mute_key_toggles_the_switch_and_the_level_reads_zero_while_it_is_off(self):
        v = volume.Volume(Fake(50)); v.key(volume.KEY_MUTE, 1.0)
        self.assertFalse(v.on); self.assertEqual(v.level(), 0); v.key(volume.KEY_MUTE, 2.0); self.assertEqual(v.level(), 50)
    def test_a_mixer_that_does_not_answer_changes_nothing_and_does_not_raise(self):
        v = volume.Volume(lambda a: None); v.key(volume.KEY_VOLUMEUP, 1.0); self.assertIsNone(v.pct); self.assertIsNone(v.level())

class Bar(unittest.TestCase):
    def grid(self): return [[' '] * COLS for _ in range(ROWS)], [[0] * COLS for _ in range(ROWS)]
    def test_the_bar_shows_for_BAR_S_after_a_key_and_not_before_or_after(self):
        v = volume.Volume(Fake(50)); g = self.grid(); volume.draw(*g, COLS, ROWS, v, 5.0); self.assertEqual(''.join(g[0][1]).strip(), '', 'no key yet')
        v.key(volume.KEY_VOLUMEUP, 10.0)
        g = self.grid(); volume.draw(*g, COLS, ROWS, v, 10.5); txt = ''.join(g[0][volume.BAR_ROW])
        self.assertIn('VOL', txt); self.assertIn('55%', txt); self.assertEqual(txt.count('#'), round(55 / 100 * volume.BAR_W))
        g = self.grid(); volume.draw(*g, COLS, ROWS, v, 10.0 + volume.BAR_S + 0.1); self.assertEqual(''.join(g[0][volume.BAR_ROW]).strip(), '')
    def test_at_level_zero_the_muted_icon_shows_instead_of_a_bar(self):
        v = volume.Volume(Fake(0)); v.key(volume.KEY_VOLUMEDOWN, 1.0); g = self.grid(); volume.draw(*g, COLS, ROWS, v, 1.1)
        txt = ''.join(g[0][volume.BAR_ROW]); self.assertIn('(x)', txt); self.assertNotIn('#', txt)

class Privacy(unittest.TestCase):
    def test_volume_zero_asks_for_the_mic_to_be_muted_once_while_it_listens(self):
        p = volume.Privacy()
        self.assertFalse(p.ask(30, False), 'volume up: nothing')
        self.assertTrue(p.ask(0, False), 'zero and listening: ask')
        self.assertFalse(p.ask(0, False), 'once per descent: the seat has not answered yet, do not ask again')
    def test_a_muted_microphone_is_not_asked_and_a_raise_never_unmutes(self):
        p = volume.Privacy(); self.assertFalse(p.ask(0, True), 'already muted: nothing to ask')
        self.assertFalse(p.ask(60, True), 'a raise asks nothing: only the button unmutes')
    def test_a_new_descent_asks_again_after_the_volume_rose(self):
        p = volume.Privacy(); self.assertTrue(p.ask(0, False)); p.ask(40, False); self.assertTrue(p.ask(0, False))
    def test_an_unknown_level_asks_nothing(self): self.assertFalse(volume.Privacy().ask(None, False))

if __name__ == '__main__': unittest.main()
