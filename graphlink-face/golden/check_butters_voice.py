#!/usr/bin/env python3
# Butters' cue sounds (docs/console-face.md 5t in the membrane repository): every recipe validates and stays within the peak limit, and the cues that make a sound are
# pairwise distinct by what is measured in their samples (not by wording): the length, the pitch contour and the tilt of the spectrum.
# Run: python3 -I check_butters_voice.py   (reads ../reference/voice.py, cue.py and characters.json)
# The tolerances are PROPOSALS, not approved: two sounds are distinct when at least one of the three differs by more than its tolerance.
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__)); ref = os.path.join(here, '..', 'reference')
sys.path.insert(0, ref)
import cue, voice
TOL_LEN = 0.20      # proposal: the share of the longer one's length
TOL_ZCR = 0.15      # proposal: the mean difference of the zero-crossing rates of the three parts, as a share of their mean
TOL_TILT = 0.25     # proposal: the share of the larger tilt
def features(x):
    n = len(x); seg = []
    for k in range(3):
        a, b = n * k // 3, n * (k + 1) // 3; z = sum(1 for i in range(a + 1, b) if (x[i - 1] < 0) != (x[i] < 0)); seg.append(z / max(1e-9, (b - a) / voice.SR))
    e = sum(v * v for v in x) or 1e-12; d = sum((x[i] - x[i - 1]) ** 2 for i in range(1, n))
    return {'ms': 1000.0 * n / voice.SR, 'zcr': seg, 'tilt': d / e}
def distinct(f, g):
    if abs(f['ms'] - g['ms']) / max(f['ms'], g['ms']) > TOL_LEN: return True
    m = (sum(f['zcr']) + sum(g['zcr'])) / 6.0 or 1e-9
    if sum(abs(a - b) for a, b in zip(f['zcr'], g['zcr'])) / 3.0 / m > TOL_ZCR: return True
    return abs(f['tilt'] - g['tilt']) / max(f['tilt'], g['tilt'], 1e-12) > TOL_TILT
cues = json.load(open(os.path.join(ref, 'characters.json')))['butters']['cues']
bad = []; feats = {}
errs = cue.validate_cues(cues)
if errs: bad += errs
for name in cue.CUE_NAMES:
    c = cues.get(name)
    if c is None: bad.append('%s: the cue is missing' % name); continue
    if 'sound' not in c: continue
    try: x = voice.render(c['sound'])
    except ValueError as e: bad.append('%s: %s' % (name, e)); continue
    pk = max((abs(v) for v in x), default=0.0)
    if pk > voice.PEAK * 1.0001: bad.append('%s: the peak %.3f is above the limit %.3f' % (name, pk, voice.PEAK))
    if pk == 0: bad.append('%s: the sound is silent' % name)
    feats[name] = features(x)
names = sorted(feats)
for i, a in enumerate(names):
    for b in names[i + 1:]:
        if not distinct(feats[a], feats[b]): bad.append('%s and %s sound alike (length %.0f and %.0f ms)' % (a, b, feats[a]['ms'], feats[b]['ms']))
if bad:
    print('Butters\' cue sounds: %d problem(s)' % len(bad)); [print(' -', m) for m in bad]; sys.exit(1)
print('Butters\' cue sounds: %d sounds, every recipe valid, within the peak, pairwise distinct' % len(feats))
