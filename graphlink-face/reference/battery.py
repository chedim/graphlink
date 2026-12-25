# SCRATCH: Butters' battery behaviour (docs/console-face.md 5i): the reader and the state machine. Pure logic: the player calls update() each tick and reads what to draw and say.
# Every number is a PROPOSAL, not approved.
import os, glob, math
THRESH_COMPLAIN = 15.0     # proposal: percent below which an unplugged Butters complains
THRESH_LOUD = 5.0          # proposal: percent at or below which he meows without stopping
EAT_POINTS = 2             # proposal: points of charge, from the plug-in level, he spends eating
TURN_S = 0.6               # proposal: seconds of the turn away / back
DONE_S = 4.0               # proposal: seconds the done line is shown
CHOMP_HZ = 2.0             # proposal: bobs per second while eating
CHOMP_LINE_S = 1.4         # proposal: seconds each chomp line is shown
MEOW_PERIOD = (5.0, 1.2)   # proposal: seconds between meows at THRESH_COMPLAIN and at THRESH_LOUD
LOUD_EVERY = 4.0           # proposal: seconds between the flat three-meow sound at THRESH_LOUD and below
MEOW_LEN = 1.0             # proposal: seconds a meow lasts
SHAKE_DEG = 4.0            # proposal: the head shake's amplitude (degrees of yaw) at the loudest
SHAKE_HZ = 7.0             # proposal: its rate
ROOT = '/sys/class/power_supply'

def read_battery(root=ROOT, override=None):
    """(percent, charging) or None (no battery, an unreadable or garbled file: never an exception). `override` = a file "<percent> <charging|discharging>" (a test) replaces the read."""
    try:
        if override:
            a = open(override).read().split(); pct = float(a[0]); st = a[1].lower()
            return (pct, st in ('charging', 'full')) if 0 <= pct <= 100 and st in ('charging', 'discharging', 'full') else None
        bats = sorted(glob.glob(os.path.join(root, 'BAT*')))
        if not bats: return None
        pct = float(open(os.path.join(bats[0], 'capacity')).read().split()[0])
        try: st = open(os.path.join(bats[0], 'status')).read().strip().lower()
        except Exception: st = ''
        ac = False
        for d in glob.glob(os.path.join(root, 'A*')) + glob.glob(os.path.join(root, '*ADP*')):
            try: ac = ac or open(os.path.join(d, 'online')).read().strip() == '1'
            except Exception: pass
        return (pct, st in ('charging', 'full') or (ac and st != 'discharging'))
    except Exception:
        return None

class Battery:
    def __init__(self):
        self.on = False; self.data = {}; self.state = 'fine'; self.turn = 0.0; self.t = None; self.plug = None
        self.events = []; self.flat_t = -99.0; self.chomp_n = -1; self.eat_t = 0.0; self.done_t = -99.0; self.meow_t = -99.0; self.meow_i = 0; self.pct = None; self.first = None
    def configure(self, d):
        """the character's data (a dict, or None): active only with battery == 'butters'"""
        self.on = isinstance(d, dict) and d.get('battery') == 'butters'; self.data = d if self.on else {}
        if not self.on: self.state = 'fine'; self.turn = 0.0; self.first = None
    def _lines(self, k): return [x for x in (self.data.get(k) or []) if isinstance(x, str)]
    def _free(self, pct): return 'complaining' if pct < THRESH_COMPLAIN else 'fine'
    def update(self, tm, rd):
        """rd = (percent, charging) or None; tm = seconds"""
        dt = 0.0 if self.t is None else max(0.0, min(0.5, tm - self.t)); self.t = tm
        if not self.on or rd is None:
            self.state = 'fine'; self.pct = None if rd is None else rd[0]; self.turn = max(0.0, self.turn - dt / TURN_S); self.plug = None; return
        pct, chg = rd; self.pct = pct; s = self.state
        if s == 'fine':
            if not chg and pct < THRESH_COMPLAIN: s = 'complaining'
        elif s == 'complaining':
            if chg: s = 'eating'; self.plug = pct; self.eat_t = tm; self.chomp_n = -1
            elif pct >= THRESH_COMPLAIN: s = 'fine'
        elif s == 'eating':
            if not chg: s = self._free(pct)
            elif pct >= self.plug + EAT_POINTS: s = 'done'; self.done_t = tm; self.first = self.data.get('done_line'); self.events.append(('done',))
        elif s == 'done':
            if not chg: s = self._free(pct)
            elif tm - self.done_t >= DONE_S: s = 'fine'
        if s == 'complaining' and self.state != 'complaining': self.meow_t = -99.0; self.flat_t = -99.0
        if s in ('complaining', 'eating') and self.state != s and s != 'eating' or (s == 'eating' and self.state != 'eating'): self.first = None
        self.state = s
        tgt = 1.0 if s == 'eating' else 0.0
        self.turn = min(tgt, self.turn + dt / TURN_S) if tgt > self.turn else max(tgt, self.turn - dt / TURN_S)
        if s == 'complaining': self._meow(tm)
        if s == 'eating':
            n = int((tm - self.eat_t) * CHOMP_HZ)
            if n != self.chomp_n: self.chomp_n = n; self.events.append(('zap',))
    def _k(self): return max(0.0, min(1.0, (THRESH_COMPLAIN - self.pct) / (THRESH_COMPLAIN - THRESH_LOUD)))
    def _meow(self, tm):
        ls = self._lines('meow_lines')
        if self.pct <= THRESH_LOUD:
            if tm - self.flat_t >= LOUD_EVERY: self.flat_t = tm; self.events.append(('flat',))
            return
        if not ls: return
        k = self._k(); per = MEOW_PERIOD[0] + (MEOW_PERIOD[1] - MEOW_PERIOD[0]) * k
        if tm - self.meow_t >= per: self.meow_t = tm; self.meow_i = min(max(0, len(ls) - 2), int(k * (len(ls) - 1))); self.events.append(('meow', k))
    def loud(self): return self.state == 'complaining' and self.pct is not None and self.pct <= THRESH_LOUD
    def meowing(self, tm): return self.state == 'complaining' and (self.loud() or 0.0 <= tm - self.meow_t < MEOW_LEN)
    def line(self, tm):
        """the subtitle now, or None"""
        s = self.state
        if s == 'complaining' and self.meowing(tm):
            ls = self._lines('meow_lines'); return None if not ls else ls[-1] if self.loud() else ls[min(self.meow_i, len(ls) - 1)]
        if s == 'eating':
            ls = self._lines('chomp_lines'); return None if not ls else ls[int((tm - self.eat_t) / CHOMP_LINE_S) % len(ls)]
        if s == 'done' and tm - self.done_t < DONE_S: return self.data.get('done_line')
        return None
    def pop_events(self):
        """the sound events since the last call: ('meow', level), ('flat',), ('zap',), ('done',)"""
        e = self.events; self.events = []; return e
    def take_first(self):
        """the first poke line after eating (once)"""
        f = self.first; self.first = None; return f
    def look(self, tm):
        """what the face does now: eyes (a factor), mopen (a floor), shake (degrees of yaw) while complaining; None when nothing"""
        if not (self.on and self.state == 'complaining' and self.meowing(tm)): return None
        k = 1.0 if self.loud() else self._k()
        mo = 0.5 + 0.5 * k; ph = tm * 2.0 * math.pi
        if self.loud(): mo = 0.55 + 0.45 * abs(math.sin(ph * 1.2))
        return {'eyes': 0.45, 'mopen': round(mo, 1), 'shake': SHAKE_DEG * (0.4 + 0.6 * k) * math.sin(ph * SHAKE_HZ)}
    def bob(self, tm): return 0.5 - 0.5 * math.cos(2.0 * math.pi * CHOMP_HZ * (tm - self.eat_t))
    def key(self, tm):
        """changes when the turn / rear figure must be drawn again (quantised so it changes ~25 times a second at most)"""
        if self.turn <= 0.0: return None
        return (round(self.turn * 20), int(self.bob(tm) * 7.99) if self.state == 'eating' else 0, int(((tm * 1.6) % 1.0) * 12), int(tm * 8.0) % 8)
