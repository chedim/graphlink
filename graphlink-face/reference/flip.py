# SCRATCH (preview, not product): Bit's idle bit-flip gag (docs/console-face.md 5h, 5m). Now and then Bit's head inverts its brightness for a moment (a bit going 0 to 1: dark and light swap),
# the subtitle row shows one of the character's `flip_lines`, and then he is a little startled. Pure drawing: it writes no file, touches no store and no Memo state; any exception ends the flip
# and the normal face is drawn again (the traceback is logged). It only starts when nothing else owns the face: no rotation fall, no poke gag, no poke line. Every number is a PROPOSAL, not approved.
import random, time, traceback
INTERVAL_S = (180.0, 600.0)     # proposal: a flip comes 3 to 10 minutes after the last (or after the character was set)
FLIP_S = 0.3                    # proposal: how long the head is inverted
LINE_S = 2.5                    # proposal: how long the flip's line stays in the subtitle row
ACC0 = 0xE000
RAMP = " .'`:-~=+*oxX#%@"
LAST = len(RAMP) - 1

def invert_rows(rows):
    """dark and light swap on every drawn cell (the ramp 1..15 reversed, an accent cell stays accent); an empty cell stays empty. Twice is the identity."""
    out = []
    for r in rows:
        cs = []
        for c in r:
            if c == ' ': cs.append(c); continue
            a = ord(c) >= ACC0; i = ord(c) - ACC0 if a else RAMP.index(c); j = LAST + 1 - i if i else 0     # 1..15 swap (1 <-> 15, 2 <-> 14, ...): a drawn cell never becomes empty
            cs.append(chr(ACC0 + j) if a else RAMP[j])
        out.append(''.join(cs))
    return out

class Flip:
    def __init__(self, env, rng=None):
        self.E = env; self.rng = rng or random.Random(); self.lines = []; self.on = False; self.until = 0.0; self.next = None; self.n = 0
    def configure(self, data, tm, every=None):
        """the active character's characters.json entry (or None): only a character with `flip_lines` flips. `every` = (lo, hi) seconds, for a test run (the player's FACE_FLIP_EVERY)."""
        ls = data.get('flip_lines') if isinstance(data, dict) else None
        self.lines = [l for l in ls if isinstance(l, str) and l] if isinstance(ls, list) else []
        self.every = every or INTERVAL_S; self.on = False; self.next = (tm + self.rng.uniform(*self.every)) if self.lines else None
    def _free(self, tm):
        E = self.E
        return (not E['GAG'].active and not E['ROLL']['fall'] > 0.01 and not E['ROLL']['hq'] and tm >= E['POKE']['until'] and E['MOOD'].get('rows') is not None)
    def key(self): return 1 if self.on else 0
    def tick(self, tm):
        """start and end a flip; never raises"""
        try:
            E = self.E
            if self.on:
                if tm >= self.until or E['GAG'].active or E['ROLL']['fall'] > 0.01 or E['ROLL']['hq']: self._end(tm)
                return
            if self.next is not None and tm >= self.next and self._free(tm): self._start(tm)
        except Exception:
            self.abort(tm)
    def _start(self, tm):
        E = self.E; self.on = True; self.until = tm + FLIP_S; self.n += 1; line = self.lines[self.rng.randrange(len(self.lines))]
        P = E['POKE']; P['line'] = line; P['until'] = tm + LINE_S; P['look'] = None
        E['MOOD']['pose'] = None; E['log']('flip: on %r' % line)
    def _end(self, tm):
        E = self.E; self.on = False; self.next = tm + self.rng.uniform(*self.every)
        P = E['POKE']; P['look'] = 'startle'; P['look_t'] = tm                    # a little startled, as the poke look 'startle' draws it
        E['MOOD']['pose'] = None; E['log']('flip: off')
    def abort(self, tm=None):
        """whatever went wrong: log it, draw the normal face, schedule the next flip; the screen never stays inverted"""
        try: self.E['log']('flip: aborted\n' + traceback.format_exc())
        except Exception: pass
        self.on = False
        try: self.next = (time.monotonic() if tm is None else tm) + self.rng.uniform(*self.every); self.E['MOOD']['pose'] = None
        except Exception: self.next = None
    def apply(self, rows):
        """the rows as they are, or inverted while a flip lasts; an exception gives back the normal rows"""
        if not self.on: return rows
        try: return invert_rows(rows)
        except Exception:
            self.abort(); return rows
