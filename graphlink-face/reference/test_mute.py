# The mic button of the face (docs/console-face.md 5f "The microphone button"): drawn in the bottom left corner, muted unless a fresh mic.json says it listens, and a tap inside its box.
# Run: python3 test_mute.py (from this folder)
import json, os, tempfile, time, unittest
import mute

COLS, ROWS, CW, CH = 100, 40, 8, 16
def blank(): return [[' '] * COLS for _ in range(ROWS)], [[0] * COLS for _ in range(ROWS)]
def row(ch, y): return ''.join(ch[y])

class Mute(unittest.TestCase):
    def test_the_button_is_drawn_bottom_left_in_the_row_above_the_views_strip(self):
        ch, st = blank(); mute.draw(ch, st, COLS, ROWS, True)
        self.assertEqual(row(ch, ROWS - 2).strip(), '[ mic: muted ]')
        self.assertTrue(row(ch, ROWS - 2).startswith(' [ mic: muted ]'), 'one cell from the left edge')
        self.assertEqual(sum(1 for y in range(ROWS) if y != ROWS - 2 and row(ch, y).strip()), 0, 'nothing else is drawn')

    def test_a_listening_microphone_says_so(self):
        ch, st = blank(); mute.draw(ch, st, COLS, ROWS, False)
        self.assertEqual(row(ch, ROWS - 2).strip(), '[ mic: listening ]')

    def test_the_state_is_muted_unless_a_fresh_file_says_it_listens(self):
        d = tempfile.mkdtemp(); p = os.path.join(d, 'mic.json'); now = 1000.0
        self.assertTrue(mute.read_muted(p, now), 'no file: muted')
        open(p, 'w').write('not json'); self.assertTrue(mute.read_muted(p, now), 'garbled: muted')
        open(p, 'w').write(json.dumps({'muted': False, 'at': now - 1})); self.assertFalse(mute.read_muted(p, now), 'a fresh file that says listening')
        open(p, 'w').write(json.dumps({'muted': False, 'at': now - 600})); self.assertTrue(mute.read_muted(p, now), 'an old file: muted')
        open(p, 'w').write(json.dumps({'muted': True, 'at': now - 1})); self.assertTrue(mute.read_muted(p, now))
        open(p, 'w').write(json.dumps({'muted': 'no', 'at': now - 1})); self.assertTrue(mute.read_muted(p, now), 'only a real false is listening')

    def test_the_hit_box_is_the_label_and_a_cell_round_it_in_the_bottom_left(self):
        hit = lambda x, y: mute.hit(x * CW + 1, y * CH + 1, COLS, ROWS, CW, CH)
        self.assertTrue(hit(1, ROWS - 2) and hit(10, ROWS - 2), 'on the label')
        self.assertTrue(hit(0, ROWS - 2), 'the margin')
        self.assertTrue(hit(5, ROWS - 3), 'the margin above')
        self.assertFalse(hit(40, ROWS - 2), 'far to the right')
        self.assertFalse(hit(5, 10), 'the middle of the screen')

    def test_the_hit_box_is_as_wide_as_the_longer_label(self):
        edge = len(mute.LISTENING) + 1
        self.assertTrue(mute.hit(edge * CW + 1, (ROWS - 2) * CH + 1, COLS, ROWS, CW, CH))
        self.assertFalse(mute.hit((edge + 3) * CW, (ROWS - 2) * CH + 1, COLS, ROWS, CW, CH))

if __name__ == '__main__': unittest.main()
