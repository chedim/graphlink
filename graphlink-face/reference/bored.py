# The bored activities of the face and the cues it raises itself (docs/console-face.md 5v). Pure logic, one runner for every character: a head that has been quiet for a while stops watching the graph and plays a short scene
# of its own (a character's `bored` list: steps of an animation, a line, a sound, with a prop drawn beside the head), then goes back. A touch, a poke or a cue ends it at once. `Quiet` raises `startup` once and `idle` once per quiet spell.
# Every number below is a PROPOSAL, not approved.
import random as _random
import cue
IDLE_CUE_S = 600.0        # proposal: s of quiet after which the `idle` cue is raised (once per quiet spell)
BORED_AFTER_S = 300.0     # proposal: s of quiet before any scene may start (an entry may ask for more: `after_s`)
BORED_GAP_S = 180.0       # proposal: s between two scenes, over all entries (face-forms 2b, decision 4)
BORED_COOLDOWN_S = 1800.0 # proposal: s before the same scene may play again (an entry may say its own: `every_s`)
PROP_FRAME_S = 0.4        # proposal: s each frame of a prop is shown
PROP_AT_Y = 0.55          # proposal: the prop's top row, as a share of the face box's height; it sits at the right edge, PROP_MARGIN cells in
PROP_MARGIN = 2           # proposal: cells between the prop and the face box's right edge
PROPS = {                 # proposal: the pictures, a few rows each, frames that change; a space is clear
    'none': [[' ']],
    'book': [['.---.', '|===|', "'---'"], ['.---.', '|=-=|', "'---'"], ['.---.', '|-==|', "'---'"]],
    'ball': [['(o)', '   ', '   '], ['   ', '(o)', '   '], ['   ', '   ', '(o)'], ['   ', '(o)', '   ']],
    'rod': [['   /|', '  / |', ' /  o'], ['   /|', '  / |', ' /  O'], ['   /|', '  / o', ' /   ']],
    'note': [[' ,~', ' | ', '(o '], ['~, ', ' | ', ' (o'], [' ,~', ' | ', '(o ']],
    'star': [['.*.', '***', "'*'"], ['.+.', '+*+', "'+'"]],
    'spark': [['\\|/', '-*-', '/|\\'], ['\\ /', ' + ', '/ \\']],
    'gear': [['/*\\', '|*|', '\\*/'], ['/+\\', '|+|', '\\+/']],
    'bubble': [[' o ', 'o  ', ' O '], ['  o', ' O ', 'o  '], [' O ', '  o', 'o  ']],
    'leaf': [[' ,/', '/_/ ', '    '], ['  /', ' /_/', '    ']],
    'feather': [[' _/', '/_/', '/  '], ['  /', ' //', '/_ ']],
    'brush': [['  /', ' / ', '*  '], [' / ', '/  ', '*~ ']],
    'gift': [['.-+-.', '|_+_|', '|___|'], ['.-+-.', '|_+_|', '|___|'.replace('_', '=')]],
    'egg': [['.-.', '( )', "'-'"], ['.-.', '(v)', "'-'"]],
    'lens': [[' __ ', '(oo)', ' \\\\ '], [' __ ', '(OO)', ' \\\\ ']],
    'hands': [['\\ /', ' V ', '   '], ['\\_/', '   ', '   ']],
    'antenna': [[' o ', ' | ', '/|\\'], ['o  ', ' \\ ', '/|\\'], ['  o', ' / ', '/|\\']],
}
EYE_ANIMS = ('blink', 'spin-eyes')   # the animations made of eyes: not seen from behind, so a head turned away skips the scenes that use them
def step_s(step):
    """the length of a step, s: its animation's, at least MIN_LINE_S when it says something"""
    a = step.get('anim'); ams = (a.get('ms') or cue.ANIMS[a['name']]) if a else 0
    return max(ams / 1000.0, cue.MIN_LINE_S if step.get('line') else 0.0, 0.0 if ams or step.get('line') else 1.0)
def validate_entry(e):
    """[the reasons a `bored` entry is refused]; [] when it is valid"""
    if not isinstance(e, dict): return ['an entry is an object']
    r = []
    if not (isinstance(e.get('name'), str) and e['name']): r.append('name is text')
    st = e.get('steps')
    if not (isinstance(st, list) and st): r.append('steps is a list of steps'); st = []
    for s in st:
        r += cue.validate_cue({k: v for k, v in s.items() if k != 'prop'}) if isinstance(s, dict) else ['a step is an object']
        if isinstance(s, dict) and not any(k in s for k in ('anim', 'line', 'sound')): r.append('a step has an anim, a line or a sound')
        if isinstance(s, dict) and 'prop' in s and s['prop'] not in PROPS: r.append('prop is one of %s' % ', '.join(PROPS))
    if 'prop' in e and e['prop'] not in PROPS: r.append('prop is one of %s' % ', '.join(PROPS))
    for k in ('after_s', 'every_s'):
        if k in e and not (cue._num(e[k]) and e[k] > 0): r.append('%s is a number of seconds above 0' % k)
    if 'hours' in e:
        h = e['hours']
        if not (isinstance(h, list) and h and all(isinstance(w, list) and len(w) == 2 and all(isinstance(x, int) and 0 <= x <= 24 for x in w) for w in h)): r.append('hours is a list of [from, to] hour windows (0..24)')
    return r
def in_hours(hours, h): return not hours or any((a <= h < b) if a <= b else (h >= a or h < b) for a, b in hours)
def draw_prop(rows, name, frame):
    """new rows with the prop's frame drawn at the right of the face box (the rows are W cells wide); spaces of the picture are clear"""
    fr = PROPS.get(name) or PROPS['none']; pic = fr[frame % len(fr)]
    if pic == [' ']: return rows
    H = len(rows); W = len(rows[0]) if rows else 0; w = max(len(r) for r in pic); x0 = W - w - PROP_MARGIN; y0 = int(H * PROP_AT_Y)
    g = [list(r) for r in rows]
    for j, line in enumerate(pic):
        for i, c in enumerate(line):
            if c != ' ' and 0 <= y0 + j < H and 0 <= x0 + i < W: g[y0 + j][x0 + i] = c
    return [''.join(r) for r in g]
class Bored:
    def __init__(self): self.data = []; self.last_at = {}; self.last_any = -1e9; self.last_name = None; self.cur = None; self.events = []
    def configure(self, entries):
        """the character's `bored` list (None = none); an entry that does not validate is skipped, not raised"""
        self.data = [e for e in entries if not validate_entry(e)] if isinstance(entries, list) else []; self.cur = None; self.last_name = None
    def pick(self, tm, quiet, hour, rnd=_random, back=False):
        """start one scene if the head has been quiet long enough and one is allowed (cooldowns, the gap, the hours, not the last one, nothing made of eyes for a head turned away `back`): True when it started"""
        if self.cur or not self.data or tm - self.last_any < BORED_GAP_S: return False
        ok = [e for e in self.data if quiet >= e.get('after_s', BORED_AFTER_S) and tm - self.last_at.get(e['name'], -1e9) >= e.get('every_s', BORED_COOLDOWN_S)
              and in_hours(e.get('hours'), hour) and e['name'] != self.last_name
              and not (back and any((s.get('anim') or {}).get('name') in EYE_ANIMS for s in e['steps']))]
        if not ok: return False
        e = rnd.choice(ok); self.last_at[e['name']] = self.last_any = tm; self.last_name = e['name']
        self.cur = {'name': e['name'], 'entry': e, 'steps': e['steps'], 't0': tm, 'end': tm + sum(step_s(s) for s in e['steps']), 'k': -1}
        return True
    def cancel(self): self.cur = None
    def active(self, tm): return bool(self.cur) and tm < self.cur['end']
    def tick(self, tm, quiet, owned, hour=0, rnd=_random, back=False):
        """one look of the player: a scene ends when something else owns the face or something happened after it began (quiet is shorter than the scene has run); else one may start. True when one started"""
        c = self.cur
        if c and (owned or tm >= c['end'] or quiet < tm - c['t0']): self.cur = None
        if self.cur or owned: return False
        return self.pick(tm, quiet, hour, rnd, back)
    def _step(self, tm):
        c = self.cur
        if not c or tm >= c['end']: return None, 0.0
        t = tm - c['t0']
        for k, s in enumerate(c['steps']):
            d = step_s(s)
            if t < d:
                if k != c['k']:
                    c['k'] = k
                    if 'sound' in s: self.events.append(s['sound'])
                return s, t
            t -= d
        return None, 0.0
    def look(self, tm):
        """the head's offsets now (cue.anim_at keys) or None when no scene runs"""
        s, t = self._step(tm)
        if s is None: return None
        a = s.get('anim'); return (cue.anim_at(a['name'], t, a.get('ms')) or {}) if a else {}
    def line(self, tm):
        s, t = self._step(tm); return s.get('line') if s else None
    def prop(self, tm):
        """(name, frame) of the prop now, or None"""
        s, t = self._step(tm)
        if s is None: return None
        name = s.get('prop') or self.cur['entry'].get('prop')
        return (name, int((tm - self.cur['t0']) / PROP_FRAME_S) % len(PROPS[name])) if name and name != 'none' else None
    def pop_events(self): e = self.events; self.events = []; return e
class Quiet:
    """the cues the player raises by itself out of the quiet: `startup` once, `idle` once per quiet spell (a touch, a poke or a cue ends a spell)"""
    def __init__(self): self.started = False; self.fired = False; self.prev = 0.0
    def poll(self, tm, quiet):
        out = []
        if not self.started: self.started = True; out.append('startup')
        if quiet < self.prev: self.fired = False
        self.prev = quiet
        if quiet >= IDLE_CUE_S and not self.fired: self.fired = True; out.append('idle')
        return out
