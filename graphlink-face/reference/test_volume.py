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

class Dim(unittest.TestCase):
    """a low volume dims the whole screen, never to black (docs/console-face.md 5w): one faint step, combined with the light sensor's by OR, never stacked"""
    def test_the_screen_is_dim_at_or_below_the_proposed_level_and_normal_above_it(self):
        self.assertTrue(volume.dim(0, False)); self.assertTrue(volume.dim(volume.VOLUME_DIM_BELOW, False))
        self.assertFalse(volume.dim(volume.VOLUME_DIM_BELOW + 1, False)); self.assertFalse(volume.dim(100, False))
    def test_the_light_sensors_dark_and_the_volume_make_one_step_not_two(self):
        self.assertTrue(volume.dim(100, True), 'a dark room at full volume is dim'); self.assertTrue(volume.dim(0, True)); self.assertIs(volume.dim(0, True), True, 'one step: a bool, not a sum')
        self.assertFalse(volume.dim(100, False))
    def test_an_unknown_volume_dims_nothing(self):
        self.assertFalse(volume.dim(None, False)); self.assertTrue(volume.dim(None, True), 'the light sensor still decides')
    def test_the_faint_step_is_never_black_and_every_drawn_cell_stays_drawn(self):
        for sv in list(range(1, 10)) + [100 + c for c in range(16)]:
            f = volume.faint(sv); self.assertNotEqual(f, 0, 'style %d is not blanked' % sv)
            if sv >= 100: self.assertEqual(f, 200 + sv % 100, 'a colour stays its colour, faint')
        self.assertEqual(volume.faint(0), 0, 'a blank cell stays blank'); self.assertEqual(volume.faint(5), 7, 'the amber accent goes to the faint amber')
        self.assertNotIn(0, [volume.faint(sv) for sv in range(1, 10)])

class Privacy(unittest.TestCase):
    def test_the_descent_to_zero_mutes_once_while_the_mic_listens(self):
        p = volume.Privacy()
        self.assertIsNone(p.ask(30, False), 'volume up: nothing')
        self.assertEqual(p.ask(0, False), 'mute')
        self.assertIsNone(p.ask(0, False), 'no double request: the seat has not answered yet')
    def test_the_ascent_from_zero_unmutes_once(self):
        p = volume.Privacy(); self.assertEqual(p.ask(0, False), 'mute')
        self.assertEqual(p.ask(20, True), 'unmute', 'the raise from 0 gives it back')
        self.assertIsNone(p.ask(20, True), 'no double request'); self.assertIsNone(p.ask(25, True), 'a press that stays above 0 changes nothing')
    def test_the_ascent_after_a_button_mute_unmutes_too_unconditionally(self):
        p = volume.Privacy(); p.seed(0)                           # volume 0 and muted with the button
        self.assertIsNone(p.ask(0, True), 'volume 0 while already muted asks nothing')
        self.assertEqual(p.ask(30, True), 'unmute')
    def test_a_button_mute_above_zero_stays_muted_while_the_volume_moves(self):
        p = volume.Privacy(); p.seed(50)
        self.assertIsNone(p.ask(55, True)); self.assertIsNone(p.ask(45, True)); self.assertIsNone(p.ask(40, False))
    def test_an_ascent_while_the_mic_listens_asks_nothing(self):
        p = volume.Privacy(); p.seed(0); self.assertIsNone(p.ask(30, False))
    def test_a_rise_before_the_seat_reported_the_mute_still_unmutes_once(self):
        p = volume.Privacy(); self.assertEqual(p.ask(0, False), 'mute')
        self.assertEqual(p.ask(10, False), 'unmute', 'the mute is on its way: the unmute is asked all the same')
        self.assertIsNone(p.ask(15, False)); self.assertIsNone(p.ask(15, True))
    def test_the_first_press_after_a_start_at_zero_unmutes_with_the_seeded_level(self):
        p = volume.Privacy(); p.seed(0); self.assertEqual(p.ask(5, True), 'unmute')
    def test_a_press_that_stays_above_zero_changes_nothing(self):
        p = volume.Privacy(); p.seed(40); self.assertIsNone(p.ask(40, True)); self.assertIsNone(p.ask(45, True)); self.assertIsNone(p.ask(40, False))
    def test_a_new_descent_mutes_again_after_the_volume_rose(self):
        p = volume.Privacy(); p.ask(0, False); p.ask(40, True); self.assertEqual(p.ask(0, False), 'mute')
    def test_an_unknown_level_asks_nothing(self): self.assertIsNone(volume.Privacy().ask(None, False)); self.assertIsNone(volume.Privacy().ask(None, True))

if __name__ == '__main__': unittest.main()
