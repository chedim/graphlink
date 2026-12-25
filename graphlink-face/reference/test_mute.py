# The mic button of the face (docs/console-face.md 5f "The microphone button"): a bordered, padded box with a microphone icon that floats over the graph at the bottom left, muted unless a fresh mic.json
# says it listens; the whole box is the tap area. Run: python3 test_mute.py (from this folder)
import json, os, tempfile, unittest
import mute

COLS, ROWS, CW, CH = 100, 40, 8, 16
def canvas(c='.'): return [[c] * COLS for _ in range(ROWS)], [[0] * COLS for _ in range(ROWS)]
def box_rows(ch):
    x0, y0, w, h = mute.box(COLS, ROWS)
    return [''.join(ch[y][x0:x0 + w]) for y in range(y0, y0 + h)]

class Mute(unittest.TestCase):
    def test_the_box_has_a_border_and_at_least_one_padded_row_above_and_below_the_icon(self):
        ch, st = canvas(' '); mute.draw(ch, st, COLS, ROWS, True)
        rows = box_rows(ch); w = len(rows[0])
        self.assertEqual(rows[0], mute.BORDER[0] + mute.BORDER[1] * (w - 2) + mute.BORDER[0], 'the top border')
        self.assertEqual(rows[-1], rows[0], 'the bottom border')
        self.assertTrue(all(r[0] == mute.BORDER[2] and r[-1] == mute.BORDER[2] for r in rows[1:-1]), 'the sides')
        self.assertGreaterEqual(mute.PAD_ROWS, 1)
        for r in rows[1:1 + mute.PAD_ROWS] + rows[-1 - mute.PAD_ROWS:-1]: self.assertEqual(r.strip(mute.BORDER[2]).strip(), '', 'the padding rows are blank')
        self.assertGreaterEqual(len(rows), 2 + 2 * mute.PAD_ROWS + len(mute.LISTENING))

    def test_the_box_floats_at_the_margins_over_what_is_under_it_and_touches_nothing_else(self):
        ch, st = canvas('#'); mute.draw(ch, st, COLS, ROWS, True)
        x0, y0, w, h = mute.box(COLS, ROWS)
        self.assertEqual((x0, y0 + h), (mute.MARGIN_COLS, ROWS - mute.MARGIN_ROWS), 'the margins from the left edge and the bottom')
        for y in range(ROWS):
            for x in range(COLS):
                inside = x0 <= x < x0 + w and y0 <= y < y0 + h
                if not inside: self.assertEqual(ch[y][x], '#', 'nothing is drawn outside the box (%d,%d)' % (x, y))
        self.assertNotIn('#', ''.join(box_rows(ch)), 'the box is opaque: the graph does not show through its padding')

    def test_the_two_icons_differ_and_have_the_same_size(self):
        a, b = canvas(' '), canvas(' ')
        mute.draw(*a, COLS, ROWS, True); mute.draw(*b, COLS, ROWS, False)
        self.assertNotEqual(box_rows(a[0]), box_rows(b[0]))
        self.assertEqual(len(box_rows(a[0])), len(box_rows(b[0])))
        self.assertTrue(any('X' in r for r in box_rows(a[0])) and not any('X' in r for r in box_rows(b[0])))

    def test_the_hit_area_is_the_whole_box_and_nothing_more(self):
        x0, y0, w, h = mute.box(COLS, ROWS)
        hit = lambda x, y: mute.hit(x * CW + 1, y * CH + 1, COLS, ROWS, CW, CH)
        for y in range(y0, y0 + h):
            for x in range(x0, x0 + w): self.assertTrue(hit(x, y), 'inside the box (%d,%d): border and padding count' % (x, y))
        self.assertFalse(hit(x0 - 1, y0 + 1) or hit(x0 + w, y0 + 1) or hit(x0 + 1, y0 - 1) or hit(x0 + 1, y0 + h), 'one cell outside on each side')
        self.assertFalse(hit(COLS // 2, ROWS // 2), 'the middle of the screen')
        self.assertTrue(mute.hit(x0 * CW, y0 * CH, COLS, ROWS, CW, CH) and not mute.hit((x0 + w) * CW, y0 * CH, COLS, ROWS, CW, CH), 'the edges in pixels')

    def test_a_finger_can_land_on_it_at_the_real_cell_size(self):
        x0, y0, w, h = mute.box(COLS, ROWS)
        self.assertGreaterEqual(w * CW, 120); self.assertGreaterEqual(h * CH, 144)   # proposal: bigger than a fingertip at the Legion Go's density (the operator: 'still too small'); the number is a reading, not a rule

    def test_the_state_is_muted_unless_a_fresh_file_says_it_listens(self):
        d = tempfile.mkdtemp(); p = os.path.join(d, 'mic.json'); now = 1000.0
        self.assertTrue(mute.read_muted(p, now), 'no file: muted')
        open(p, 'w').write('not json'); self.assertTrue(mute.read_muted(p, now), 'garbled: muted')
        open(p, 'w').write(json.dumps({'muted': False, 'at': now - 1})); self.assertFalse(mute.read_muted(p, now), 'a fresh file that says listening')
        open(p, 'w').write(json.dumps({'muted': False, 'at': now - 600})); self.assertTrue(mute.read_muted(p, now), 'an old file: muted')
        open(p, 'w').write(json.dumps({'muted': True, 'at': now - 1})); self.assertTrue(mute.read_muted(p, now))
        open(p, 'w').write(json.dumps({'muted': 'no', 'at': now - 1})); self.assertTrue(mute.read_muted(p, now), 'only a real false is listening')

class Feedback(unittest.TestCase):
    def test_a_finger_down_in_the_box_draws_the_pressed_border_at_once(self):
        a, b = canvas(' '), canvas(' ')
        mute.draw(*a, COLS, ROWS, True); mute.draw(*b, COLS, ROWS, True, pressed=True)
        self.assertNotEqual(box_rows(a[0]), box_rows(b[0]))
        self.assertEqual(box_rows(b[0])[0][0], mute.BORDER_PRESSED[0]); self.assertEqual(box_rows(b[0])[0][1], mute.BORDER_PRESSED[1])
        self.assertEqual(len(box_rows(a[0])), len(box_rows(b[0])), 'the same size: nothing moves under the finger')

    def test_after_a_tap_the_new_state_shows_until_the_file_says_it_or_the_time_is_up(self):
        t0 = 100.0; pend = mute.tap_pending(True, t0)          # muted, tapped: it asks to listen
        self.assertEqual(pend, {'want': False, 'at': t0})
        self.assertFalse(mute.shown(True, pend, t0 + 0.1), 'the new state at once')
        self.assertTrue(mute.shown(True, pend, t0 + mute.PENDING_S + 0.1), 'the file is believed again after PENDING_S')
        self.assertIsNone(mute.settle(pend, False, t0 + 0.5), 'the file says it: the pending state is over')
        self.assertEqual(mute.settle(pend, True, t0 + 0.5), pend, 'the file still says the old state: still pending')
        self.assertIsNone(mute.settle(pend, True, t0 + mute.PENDING_S + 0.1), 'out of time')
        self.assertTrue(mute.shown(True, None, t0), 'no pending: the file')

if __name__ == '__main__': unittest.main()
