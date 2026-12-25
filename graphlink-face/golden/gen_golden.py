# Writes golden.json: the frames of the reference renderer (../reference/faceparam.py) at fixed poses and grids; the Rust kernel must equal them cell for cell.
# Run: python3 -I graphlink-face/golden/gen_golden.py  (FACEDIR overrides the folder with faceparam.py and characters.json)
# A frame is two layers of rows: `g` (the head's cells; an accent cell is a space) and `a` (the accent cells: every other cell is a space).
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
d = os.environ.get('FACEDIR', os.path.join(here, '..', 'reference')); sys.path.insert(0, d); os.environ['FACE_CHARACTERS'] = os.path.join(d, 'characters.json')
import faceparam as F
POSES = {'neutral': (0.55, 0, 0, 0, 0, 0.1, 0), 'happy': (0.8, 0, 0, 0.3, 0, 1.0, 0.3), 'blink': (0, 0, 0, 0, 0, 0.1, 0), 'open': (0.55, 0, 0, 0, 0, 0.1, 0.9),
         'sad': (0.5, 0, 0, 0, 1.0, -0.8, 0), 'surprised': (1, 0, 0, 1.0, 0, 0, 0.9)}
GRIDS = {h: (2 * h, h) for h in sorted({16, 20, 24, 28, 30, 32, 35, 36, 40, 60, 80} | {int(x) for x in os.environ.get('GRID_H', '').split(',') if x})}    # W = 2H (cells are twice as tall as wide: a square box); 60 and 80 are the console's 120x60 and 160x80
def layers(rows):
    g = [''.join(' ' if ord(c) >= F.ACC0 else c for c in r) for r in rows]
    a = [''.join(F.RAMP[ord(c) - F.ACC0] if ord(c) >= F.ACC0 else ' ' for c in r) for r in rows]
    return g, a
out = {}
for name in sys.argv[1:] or ['baby']:
    F.set_character(name); out[name] = {}
    for h, (w, hh) in GRIDS.items():
        fr = F.FaceR(w, hh); poses = POSES if h == 28 else {k: POSES[k] for k in (('neutral', 'happy', 'blink', 'open') if h <= 50 else ('neutral', 'happy'))}
        for pn, p in poses.items():
            g, a = layers(fr.render(p)); out[name]['%d:%s' % (h, pn)] = {'g': g, 'a': a}
json.dump({'ramp': F.RAMP, 'poses': POSES, 'frames': out}, open(os.path.join(here, 'golden.json'), 'w'), separators=(',', ':'))
print('ok', {n: len(f) for n, f in out.items()})
