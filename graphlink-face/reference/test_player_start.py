# The REAL player path at a start with the device lying flat (docs/console-face.md 5s): live_player.py is run as a program on stubbed hardware (no sensor, a file for the console, a file for the accelerometer), and the first full frame and the console clear
# must come with no touch and no tilt. Run: python3 test_player_start.py (from this folder; the player is killed after a few seconds)
import os, subprocess, sys, tempfile, time, unittest
HERE = os.path.dirname(os.path.abspath(__file__))
STUB_GAG = "class Gag:\n    active = False\n    def __init__(self, g): pass\n    def poke(self, tm): return False\n    def tick(self, tm): pass\n    def overlay(self, g, tm): return g\n    def inflate(self, rows): return rows\n"
STUB_SITE = "import os\n_l = os.listdir\ndef listdir(p='.'):\n    try: return _l(p)\n    except OSError: return []\nos.listdir = listdir\n"   # the sensors' folders are not there on a test machine: nothing in them

def run_player(accel, seconds=6.0, mood=None, character=None, folder_character=None):
    d = tempfile.mkdtemp(); stub = os.path.join(d, 'stub'); os.makedirs(stub)
    open(os.path.join(stub, 'gag.py'), 'w').write(STUB_GAG); open(os.path.join(stub, 'sitecustomize.py'), 'w').write(STUB_SITE)
    tty, rot, acc = os.path.join(d, 'tty'), os.path.join(d, 'rot'), os.path.join(d, 'accel')
    open(tty, 'w').close(); open(rot, 'w').close(); open(acc, 'w').write(accel)
    for f in ('face', 'in'): os.makedirs(os.path.join(d, f))
    env = dict(os.environ, FACE_DIR=os.path.join(d, 'face'), FACE_IN=os.path.join(d, 'in'), FACE_TTY=tty, FACE_ROT=rot, FACE_ACCEL_FILE=acc, PYTHONPATH=stub + os.pathsep + HERE, PYTHONUNBUFFERED='1')
    for k in ('FACE_SOUND',): env.pop(k, None)
    open(os.path.join(d, 'face', 'graph.json'), 'w').write('{"nodes": [' + ','.join('{"k": "Thing:%d", "cls": "Thing", "label": "Thing", "mass": 4}' % i for i in range(6)) + '], "edges": [[0, 1], [1, 2], [3, 4]]}')
    fr = {'rows': ['#' * 120 for _ in range(60)], 'col': 'A', 'label': 'face'}
    faces = {'landscape': {'cols': 320, 'rows': 100, 'fw': 120, 'fh': 60, 'frames': [fr], 'seq': [0], 'fps': 20}, 'portrait': {'cols': 200, 'rows': 160, 'fw': 160, 'fh': 80, 'frames': [dict(fr, rows=['#' * 160 for _ in range(80)])], 'seq': [0], 'fps': 20}}   # one frame of a solid face: the shape of the real faces2.json, not its art
    import json; json.dump(faces, open(os.path.join(d, 'face', 'faces2.json'), 'w'))
    for n in ('characters.json',): 
        import shutil; shutil.copy(os.path.join(HERE, n), os.path.join(d, 'face', n))
    if mood is not None: import json; open(os.path.join(d, 'in', 'mood.json'), 'w').write(json.dumps(dict(mood, at=time.time())))
    import json
    if character is not None: open(os.path.join(d, 'in', 'character.json'), 'w').write(json.dumps({'name': character}))
    if folder_character is not None: open(os.path.join(d, 'face', 'character.json'), 'w').write(json.dumps({'name': folder_character}))
    p = subprocess.Popen([sys.executable, os.path.join(HERE, 'live_player.py')], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, cwd=d)
    time.sleep(seconds); p.kill(); out = p.communicate()[0]
    return open(tty, errors='replace').read(), open(rot).read(), out

class Start(unittest.TestCase):
    def test_a_device_lying_flat_still_gets_the_first_full_frame_and_the_console_clear_with_no_touch(self):
        tty, rot, out = run_player('0 0 9.8')
        self.assertIn('\033[2J', tty, 'the console is cleared (the boot sheet goes) without a tilt: ' + out[-600:])
        self.assertTrue(len(tty) > 5000, 'a whole frame is written, not only the clear (%d bytes): %s' % (len(tty), out[-600:]))
        self.assertIn('orientation', out); self.assertTrue(rot.strip() != '', 'the console rotation is set')
    def test_a_tilted_device_is_drawn_the_same(self):
        tty, rot, out = run_player('9.0 0.5 0')
        self.assertIn('\033[2J', tty); self.assertTrue(len(tty) > 5000, out[-600:])

class Paused(unittest.TestCase):
    """the seat's pause arrives in mood.json (docs/console-face.md 5f): the player turns its back and says so in its log, once"""
    MOOD = {'word': 'neutral', 'weights': {}, 'dials': {}}
    def test_a_mood_file_that_says_paused_turns_the_player_away(self):
        tty, rot, out = run_player('0 0 9.8', 8.0, dict(self.MOOD, paused=True))
        self.assertEqual(out.count('paused\n'), 1, 'the player says it once: ' + out[-600:])
    def test_a_mood_file_that_says_running_does_not(self):
        tty, rot, out = run_player('0 0 9.8', 8.0, dict(self.MOOD, paused=False))
        self.assertNotIn('paused', out, out[-600:])

class Character(unittest.TestCase):
    """the seat names the character that is drawn in a file of the fs root (Face:main.character_file); the player takes it before the file of its own folder (docs/console-face.md 5g)"""
    def test_the_name_the_seat_wrote_wins_over_the_folders_file(self):
        tty, rot, out = run_player('0 0 9.8', 8.0, character='tux', folder_character='owl')
        self.assertIn('character tux', out, out[-600:]); self.assertNotIn('character owl', out, out[-600:])
    def test_with_no_file_from_the_seat_the_folders_file_is_read_as_before(self):
        tty, rot, out = run_player('0 0 9.8', 8.0, folder_character='owl')
        self.assertIn('character owl', out, out[-600:])

if __name__ == '__main__': unittest.main()
