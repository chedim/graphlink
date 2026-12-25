# The power cues of the face (docs/console-face.md 5j "The power cues"). Pure logic: the player calls poll() about once a second and plays the cue names it returns (`plugged`, `unplugged`, `low_battery`) on the head it shows.
# A name is returned only on a CHANGE from a state that was read before: the first read of the player (or the first one after the supply appeared) is the baseline and raises nothing. The reading is battery.read_battery's.
import os, glob
import battery
def online(root=battery.ROOT):
    """True when a charger (a supply named A* or *ADP*) is online, False when there are chargers and none is, None when there is none or it cannot be read"""
    seen = False
    for d in glob.glob(os.path.join(root, 'A*')) + glob.glob(os.path.join(root, '*ADP*')):
        try: v = open(os.path.join(d, 'online')).read().strip()
        except Exception: continue
        if v in ('0', '1'):
            if v == '1': return True
            seen = True
    return False if seen else None
class Plug:
    def __init__(self, root=battery.ROOT): self.root = root; self.on = None; self.low = None
    def poll(self):
        """the cue names raised by what changed since the last poll, in the order they happened"""
        on = online(self.root); rd = battery.read_battery(self.root)
        low = None if rd is None else (rd[0] < battery.THRESH_COMPLAIN and not rd[1] and on is not True)
        out = []
        if on is not None and self.on is not None and on != self.on: out.append('plugged' if on else 'unplugged')
        if low and self.low is False: out.append('low_battery')
        if on is not None: self.on = on
        if low is not None: self.low = low
        return out
def skip_for_battery(state):
    """the names not raised for Butters while his battery machine (5i) is in `state`: it reacts to them itself (he meows when low, eats when plugged while complaining, stops when unplugged while eating)"""
    return {'low_battery'} | ({'plugged'} if state == 'complaining' else set()) | ({'unplugged'} if state in ('eating', 'done') else set())
class Held:
    """a head turned away does not play a cue: the newest is held and given back when the head faces us"""
    def __init__(self): self.name = None
    def take(self, names, facing):
        """the cue to play now, or None: `names` (newest last) come in, `facing` says whether the head faces us"""
        if names: self.name = names[-1]
        if not facing or self.name is None: return None
        n, self.name = self.name, None; return n
