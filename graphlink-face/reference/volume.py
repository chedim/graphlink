# The volume keys of the face player as the privacy screen (docs/console-face.md 5w). Pure logic around two fakeable edges: the evdev bytes and the `amixer` text. Every number and name below is a PROPOSAL, not approved.
import struct, subprocess
KEY_MUTE, KEY_VOLUMEDOWN, KEY_VOLUMEUP = 113, 114, 115
KEYBOARDS = ('AT Translated Set 2 keyboard', 'Ideapad extra buttons', 'Legion-Controller 1-C1 Keyboard')   # proposal: the devices listened on (which one carries the volume keys on the machine is not known yet)
STEP = 5            # proposal: % per key press
BAR_S = 2.0         # proposal: s the bar stays after a key
BAR_W = 20          # proposal: cells of the bar
VOLUME_DIM_BELOW = 20   # proposal: percent, the volume at or below which the whole screen is drawn in the faint step (docs/console-face.md 5w)
BAR_ROW = 2         # proposal: the row of the bar (under the status bar)
CARD = '1'          # proposal: the sound card (the speech peer plays on plughw:1,0); the player takes FACE_MIXER_CARD over it
CONTROL = 'Master'  # proposal: the mixer control
EV = struct.Struct('llHHi')
def keys(data):
    """the volume keys pressed (or repeating) in a read of evdev events"""
    out = []
    for o in range(0, len(data) - EV.size + 1, EV.size):
        _, _, typ, code, val = EV.unpack_from(data, o)
        if typ == 1 and val in (1, 2) and code in (KEY_MUTE, KEY_VOLUMEDOWN, KEY_VOLUMEUP): out.append(code)
    return out
def parse(text):
    """(percent, switch on) from the first playback line of `amixer sget`, or None"""
    for line in str(text or '').split('\n'):
        if '%]' in line:
            try: pct = int(line.split('[')[1].split('%')[0])
            except Exception: continue
            return pct, '[off]' not in line
    return None
def amixer(card):
    """`run` for Volume: the text of `amixer -c <card> <args>`, or None when it does not answer"""
    def run(args):
        try: return subprocess.run(['amixer', '-c', card] + list(args), capture_output=True, text=True, timeout=2).stdout
        except Exception: return None
    return run
class Volume:
    """the system volume as the keys move it; `run(args)` is `amixer`'s text for ('sget', control) / ('sset', control, value)"""
    def __init__(self, run, control=CONTROL): self.run = run; self.control = control; self.pct = None; self.on = True; self.shown_at = None; self.read()
    def read(self):
        r = parse(self.run(('sget', self.control)))
        if r: self.pct, self.on = r
    def key(self, code, now):
        v = {KEY_VOLUMEUP: '%d%%+' % STEP, KEY_VOLUMEDOWN: '%d%%-' % STEP, KEY_MUTE: 'toggle'}[code]
        r = parse(self.run(('sset', self.control, v)))
        if r: self.pct, self.on = r; self.shown_at = now
    def level(self):
        """0 while the switch is off, the percent otherwise, None when unknown"""
        return None if self.pct is None else (self.pct if self.on else 0)
def draw(ch, st, cols, rows, vol, now):
    """the bar (or the muted icon at level 0) for BAR_S after a key, over the canvas"""
    if vol.shown_at is None or not (0 <= now - vol.shown_at <= BAR_S) or vol.level() is None: return
    lv = vol.level()
    txt = 'VOL  (x)  muted' if lv == 0 else 'VOL [' + '#' * round(lv / 100 * BAR_W) + '-' * (BAR_W - round(lv / 100 * BAR_W)) + '] %d%%' % lv
    x0 = max(0, (cols - len(txt)) // 2)
    for i, g in enumerate(txt):
        if 0 <= BAR_ROW < rows and 0 <= x0 + i < cols: ch[BAR_ROW][x0 + i] = g; st[BAR_ROW][x0 + i] = 2
class Privacy:
    """the privacy screen at the TRANSITIONS of the volume (docs/console-face.md 5w): `ask(level, mic_muted)` is 'mute' once per descent to 0 while the mic listens, 'unmute' once per ascent from 0 when the mic is muted (whoever muted it) or a mute is on its way, None otherwise;
    `seed(level)` is the volume the player found at its start"""
    def __init__(self): self.prev = None; self.pend = False
    def seed(self, level): self.prev = level
    def ask(self, level, mic_muted):
        if level is None: return None
        prev, self.prev = self.prev, level
        if mic_muted: self.pend = False
        if level == 0:
            if mic_muted or prev == 0: return None
            self.pend = True; return 'mute'
        if prev == 0 and (mic_muted or self.pend): self.pend = False; return 'unmute'
        return None

def dim(level, dark):
    """whether the screen is drawn in the faint step: the light sensor says dark OR the volume (`Volume.level()`, None when unknown) is at or below VOLUME_DIM_BELOW: one step, the two are never stacked"""
    return bool(dark) or (level is not None and level <= VOLUME_DIM_BELOW)
def faint(sv):
    """the style `sv` in the faint step: a blank stays blank, the amber accent (5) goes to the faint amber (7), a colour (100 and up) to its own faint (200 and up), the rest to style 1; never black, a drawn cell stays drawn"""
    return 7 if sv == 5 else (200 + sv % 100 if sv >= 100 else (1 if sv else 0))
