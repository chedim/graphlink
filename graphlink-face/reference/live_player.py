#!/usr/bin/env python3
# PREVIEW, scratch, not product. The face over a LIVE 3D graph on tty1: the layout settles for a few seconds then rests, a finger drags
# the camera (a drag of d px turns by a = d * 0.01 rad, two fingers zoom), a status bar on top, the subtitle
# line shows /home/chedim/face/subtitle.txt. Sensors as in sensor_player.py (accelerometer turns the console, the light sensor dims).
# Every constant below is a PROPOSAL, not approved (docs/console-face.md). The camera/layout/projection copy cliffvm's field_view.c1f.
import os, sys, time, json, math, random, struct, fcntl, threading
D = os.environ.get('FACE_DIR', '/home/chedim/face')   # (the env override is for test runs only: check_roll.py runs a copy of the files in its own folder)
IN = os.environ.get('FACE_IN', '/home/chedim/memo-home/face')   # proposal: where Memo writes mood.json and status.txt (the fs peers root); the env override is for test runs only
sys.path.insert(0, D)
IIO = '/sys/bus/iio/devices'; TTY = os.environ.get('FACE_TTY', '/dev/tty1'); ROT = os.environ.get('FACE_ROT', '/sys/class/graphics/fbcon/rotate_all')   # (the env overrides are for test runs only: a test never touches the real console)
RATIO, POLL, DARK_BELOW, LIGHT_ABOVE = 1.5, 0.25, 3, 6      # proposals (POLL was 1.0 s: the screen turns this soon after the device does, so the head's fall goes with the rotation; the dead band between the two ratios is the hysteresis)
FPS = 30                                                      # proposal: fixed frame rate; a tick that cannot be met is skipped, never drawn late
PERIOD = 1.0 / FPS
STEP_EVERY = 4                                                # proposal: one layout step per this many ticks (about the old 0.12 s pace)
MERGE = 4                                                     # proposal: changed runs closer than this many cells are written as one (a cursor move costs about 8 bytes)
SUB_POLL = 0.5                                                # proposal: the subtitle file is looked at this often (s)
REPORT = 5.0                                                  # the player logs its frame statistics this often (s)
REP, REST, PULL, CENTRE, COOL, HEAT0 = 8000.0, 16.0, 0.08, 0.015, 0.985, 1.0   # field_view.c1f layout values
FOCAL, DRAG, DRAG_PX, ZMIN, ZMAX = 300.0, 0.01, 3.0, 0.25, 8.0                 # field_view.c1f camera values
CELL_W, CELL_H = 8, 16                                        # the console font, px
LABELS = 8                                                    # proposal: this many heaviest nodes get a name
SPREAD = 0.42                                                 # proposal: the layout fills this share of the short screen side
BAR_POLL = 2.0                                                # proposal: the status bar reads the box this often (s)
BAT_LOW = 20                                                  # proposal: battery below this % is amber
TEMP_HOT = 85                                                 # proposal: CPU temperature above this C is shown, amber
LOAD_HIGH = 0.9                                               # proposal: load per thread above this is shown, amber
MEM_HIGH = 0.9                                                # proposal: memory used share above this is shown, amber
INITIAL_ZOOM = 3.86                                           # initial zoom: the value the operator set by hand on 2026-12-24
LENS_MARGIN = 24                                              # proposal: px of clear space around the face's half-size (the hole's rim); cells are 8x16 px
RING = 1.25                                                   # proposal: nodes whose lensed radius (rim = 1) is below this form the bright ring
EDGE_SEG_PX = 60                                              # proposal: an edge is cut into one segment per this many px (4 to 8 segments)
EASE = 0.35                                                   # proposal: share of the way a node slides to its place per 0.12 s (as before); per tick it is scaled to the frame period
EASE_T = 1 - (1 - EASE) ** (PERIOD / 0.12)
# PARALLAX: the graph layer shifts a little as the device is moved (the accelerometer's change from where it was resting); every number is a proposal
PAR_GAIN = 1.2          # proposal: cells of shift in x per accelerometer unit (raw units are about m/s^2; one unit is about 6 degrees of tilt)
PAR_MAX = 6.0           # proposal: the largest shift in x, cells (y is half of it: a cell is twice as tall)
PAR_DEAD = 0.8          # proposal: a deviation below this many units is noise and does nothing
PAR_TAU_REST = 6.0      # proposal: seconds in which a new resting posture becomes the new zero
PAR_TAU_FAST = 0.25     # proposal: seconds of smoothing of the reading (the sensor has whole-unit steps)
PAR_EASE = 0.15         # proposal: share of the way the shift moves to its target per read
PAR_FAR = 0.25          # proposal: the farthest nodes shift this share of what the nearest do
PAR_STEP = 0.25         # proposal: the layer is redrawn when the shift moved by this many cells
PAR_EVERY = 2           # proposal: the accelerometer is read every this many ticks
PAR_FLIP = 1.0          # the sign of the parallax: -1.0 reverses it (the direction could only be judged by moving the device)
PALETTE = ['76,155,232', '240,140,60', '90,190,120', '200,100,200', '230,200,70', '90,200,210',
           '225,95,95', '150,150,240', '170,120,80', '140,200,60', '240,150,190', '120,120,120']   # field_view.c1f: the twelfth serves every class after the eleventh
SLOTS = [1, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15]            # console colour slots reprogrammed for the 12; 0 black, 2 green, 3 amber, 10 bright green stay for the face and the bar
TOUCH_NAME = 'NVTK0603:00 0603:F001'
WIFI = 'wlp1s0'; PS = '/sys/class/power_supply'
def log(*a): print(*a, flush=True)
def rd(p):
    try: return float(open(p).read().strip())
    except Exception: return None
def rds(p):
    try: return open(p).read().strip()
    except Exception: return None
def find(name):
    for d in sorted(os.listdir(IIO)):
        if d.startswith('iio:device') and open(f'{IIO}/{d}/name').read().strip() == name: return f'{IIO}/{d}'
acc = find('accel_3d'); als = find('als')
def hwmon(name):
    base = '/sys/class/hwmon'
    for d in sorted(os.listdir(base)):
        if rds(f'{base}/{d}/name') == name: return f'{base}/{d}'
K10 = hwmon('k10temp')
ACCEL_FILE = os.environ.get('FACE_ACCEL_FILE')        # (a test run only: a file holding "x y z" replaces the accelerometer's reads, so a script can turn the device)
def accel_xy():
    if ACCEL_FILE:
        try: v = open(ACCEL_FILE).read().split(); return float(v[0]), float(v[1])
        except Exception: return None, None
    return rd(acc + '/in_accel_x_raw'), rd(acc + '/in_accel_y_raw')
def orient(cur):
    x, y = accel_xy(); return tilt.decide(x, y, cur, RATIO)
def settty(s):
    with open(TTY, 'a') as t: t.write(s)                      # ('a': on a console no different, and a test that points FACE_TTY at a file gets an ordered log, not a truncated one)

# ---------- the status bar: [(text, warn)] left, [(text, warn)] right; only what is worth a glance
def bar_read():
    left = []; right = []
    st = rds(IN + '/status.txt') or ''
    left.append((st.split('\n')[0] if st else 'memo: ?', False))
    if MOOD.get('fault'): left.append(('FAULT', 'F'))        # the mood never hides a fault (mood.c1f): a red marker whatever the face shows
    q = None
    for ln in (rds('/proc/net/wireless') or '').split('\n')[2:]:
        if ln.split(':')[0].strip() == WIFI:
            try: q = float(ln.split()[2].rstrip('.'))
            except Exception: pass
    up = rds(f'/sys/class/net/{WIFI}/operstate') == 'up' and rds(f'/sys/class/net/{WIFI}/carrier') == '1'
    if not up: right.append(('wifi down', True))
    else:
        b = 0 if q is None else (1 if q < 24 else 2 if q < 47 else 3)      # proposal: quality of 70 split in thirds
        right.append(('wifi ' + '#' * b + '-' * (3 - b), False))
    cap = rd(f'{PS}/BATT/capacity'); stt = rds(f'{PS}/BATT/status')
    if cap is not None:
        right.append(('bat %d%%%s' % (cap, ' +' if stt == 'Charging' else ''), cap < BAT_LOW and stt != 'Charging'))
    t = rd(K10 + '/temp1_input') if K10 else None
    if t is not None and t / 1000 > TEMP_HOT: right.append(('hot %dC' % (t / 1000), True))
    try:
        ld = float(open('/proc/loadavg').read().split()[0])
        if ld / (os.cpu_count() or 1) > LOAD_HIGH: right.append(('cpu busy', True))
    except Exception: pass
    mi = {}
    for ln in (rds('/proc/meminfo') or '').split('\n')[:6]:
        k, _, v = ln.partition(':'); mi[k] = float(v.split()[0]) if v.split() else 0
    if mi.get('MemTotal') and 1 - mi.get('MemAvailable', 0) / mi['MemTotal'] > MEM_HIGH: right.append(('mem full', True))
    right.append((time.strftime('%H:%M'), False))
    return left, right

# ---------- vectors
def add(a, b): return [a[0]+b[0], a[1]+b[1], a[2]+b[2]]
def mul(a, k): return [a[0]*k, a[1]*k, a[2]*k]
def dot(a, b): return a[0]*b[0] + a[1]*b[1] + a[2]*b[2]
def unit(a):
    n = math.sqrt(dot(a, a)) or 1.0
    return [a[0]/n, a[1]/n, a[2]/n]

# ---------- the graph and its layout (repel all, owner and edge springs, a pull to the middle, cooling heat)
G = json.load(open(D + '/graph.json'))
NODES = G['nodes']; N = len(NODES)
idx = {n['k']: i for i, n in enumerate(NODES)}
springs = {tuple(sorted(e)) for e in G['edges']}
for i, n in enumerate(NODES):
    k = n['k']
    while ':' in k:
        k = k.rsplit(':', 1)[0]
        if k in idx and idx[k] != i: springs.add(tuple(sorted((i, idx[k])))); break
springs = sorted(springs)
random.seed(7)
P = [[random.uniform(-30, 30) for _ in range(3)] for _ in range(N)]
heat = HEAT0
def step():
    global heat
    F = []
    for i in range(N):
        p = P[i]; fx = fy = fz = 0.0
        for j in range(N):
            if j == i: continue
            q = P[j]; dx = p[0]-q[0]; dy = p[1]-q[1]; dz = p[2]-q[2]
            d2 = dx*dx + dy*dy + dz*dz + 1.0
            w = REP / (d2*d2); fx += w*dx; fy += w*dy; fz += w*dz
        F.append([fx - p[0]*CENTRE, fy - p[1]*CENTRE, fz - p[2]*CENTRE])
    for i, j in springs:
        g = [P[j][c] - P[i][c] for c in range(3)]; L = math.sqrt(dot(g, g)) or 0.1
        k = PULL * (L - REST) / max(L, 0.1)
        for c in range(3): F[i][c] += g[c]*k; F[j][c] -= g[c]*k
    for i in range(N):
        f = F[i]; s = heat * min(1.0, 4.0 / max(math.sqrt(dot(f, f)), 0.01))
        for c in range(3): P[i][c] += f[c]*s
    heat = heat * COOL if heat > 0.02 else 0.0
CLASSES = sorted({n['cls'] for n in NODES})
HUE = {c: min(r, 11) for r, c in enumerate(CLASSES)}          # a class takes the next palette colour; the twelfth serves the rest
SLOT = [SLOTS[HUE[n['cls']]] for n in NODES]
CHILD = {}
for i, j in springs: CHILD[(i, j)] = i if len(NODES[i]['k']) > len(NODES[j]['k']) else j   # the longer id is the owned end
def palette_set():
    settty(''.join('\033]P%X%02x%02x%02x' % (SLOTS[h], *[int(v) for v in PALETTE[h].split(',')]) for h in range(12)))
def palette_reset(*_):
    try: settty('\033]R\033[0m')
    except Exception: pass
    if _: os._exit(0)
import signal, atexit
signal.signal(signal.SIGTERM, palette_reset); signal.signal(signal.SIGINT, palette_reset); atexit.register(palette_reset)
MASS = [n['mass'] for n in NODES]
NAMED = sorted(range(N), key=lambda i: -MASS[i])[:LABELS]

# ---------- the camera (field_view.c1f)
cam = {'rx': [1.0, 0.0, 0.0], 'ry': [0.0, 1.0, 0.0], 'rz': [0.0, 0.0, 1.0], 'zoom': INITIAL_ZOOM}
def turn(dx, dy):                                   # a drag of (dx, dy) px
    a = dx * DRAG; b = dy * DRAG
    rx, ry, rz = cam['rx'], cam['ry'], cam['rz']
    nx = unit(add(mul(rx, 1 - a*a/2), mul(rz, a)))
    nz = unit(add(mul(rz, 1 - a*a/2), mul(rx, -a)))
    ny = unit(add(mul(ry, 1 - b*b/2), mul(nz, -b)))
    mz = unit(add(mul(nz, 1 - b*b/2), mul(ry, b)))
    cam['rx'], cam['ry'], cam['rz'] = nx, ny, mz
def zoomby(r): cam['zoom'] = max(ZMIN, min(ZMAX, cam['zoom'] * r))

# ---------- the screen: row 0 the status bar, rows 1..rows-3 the canvas, rows-3 the subtitle (the mic button floats over the bottom left, mute.py)
SGR = {1: '\033[2;32m', 2: '\033[32m', 3: '\033[1;32m', 4: '\033[32m', 5: '\033[33m', 6: '\033[7;32m', 7: '\033[2;33m', 8: '\033[92m', 9: '\033[1;97m'}
S = {'kind': None, 'cols': 0, 'rows': 0, 'faces': None, 'rot': 0, 'scale': 1.0, 'dark': False, 'bar': ([], [])}
FACES = json.load(open(D + '/faces2.json'))

# ---------- THE MOOD FACE (preview): the face drawn from /home/chedim/face/mood.json when it is fresh, else the baked states above.
# mood.json = {"word": "curious", "weights": {"curious": 0.5, "calm": 0.3}, "dials": {"bright": .7, "pace": 1.2, "wires": .4, "tint": .6, "r": 60, "g": 200, "b": 190}, "fault": false}
# the shape of Mood:main (membrane/packs/mood.c1f): `word`, `weights`, `dials`. EVERY number below is a PROPOSAL, not approved.
import faceparam
import headrender
import gag
import battery, rear, voice, cue, flip, mute, plug, bored, volume, tilt
# ---- THE HEAD TURN: after a long time without a touch, the whole head (a 3D ellipsoid carrying the same face: headrender.py) turns toward the graph's strongest recent activity ----
IDLE_TURN_S = 5.0        # OPERATOR'S CHOICE (2026-12-24): 5 s for now, for testing; they chose 60 s earlier: put it back to 60 when they say
HEAD_MAX_YAW = 35.0      # proposal: degrees, the head's largest turn to the side
HEAD_MAX_PITCH = 20.0    # proposal: degrees, the head's largest nod up or down
HEAD_TAU = 0.8           # proposal: s, the head's ease toward the target (the eyes are faster, so they lead the head)
HEAD_BACK_TAU = 0.2      # proposal: s, the ease back to the front when touched (about 0.6 s to settle)
HEAD_ACT_LOSS = 10.0     # proposal: s without any activity and the head goes back to the front
HEAD_TEST = '--test-head' in sys.argv     # a test run: the head sweeps a scripted path whatever the idle time and the activity
HEAD = {'yaw': 0.0, 'pitch': 0.0, 't': None, 't0': time.monotonic(), 'r': {}, 'ms': [], 'log': 0.0}
SWING = {'lock': None, 'arms': None, 'last': None}
def swing_tick(tm):
    """the swing of the cossack's lock and the octopus's arms (they lag the head's turn) and the time of the arms' wave and the mantle's spots, quantised so the face is drawn again only when they moved; (0.0, 0.0) for a character without those parts"""
    P = faceparam
    if not (P.LOCK_PTS or P.MUS_PTS or P.ARMS or P.MANTLE_SPOTS): SWING['last'] = None; return (0.0, 0.0)
    dt = min(0.25, tm - SWING['last']) if SWING['last'] else PERIOD; SWING['last'] = tm
    if SWING['lock'] is None: SWING['lock'] = headrender.LockSwing()
    if P.ARMS and (SWING['arms'] is None or SWING['arms'].n != len(P.ARMS)): SWING['arms'] = headrender.ArmSwing(len(P.ARMS))
    sw = SWING['arms'].step(HEAD['yaw'] + ROLL_SWING * ROLL['head'], dt) if P.ARMS else SWING['lock'].step(HEAD['yaw'] + ROLL_SWING * ROLL['head'], dt)
    q = lambda x: round(round(x / 0.05) * 0.05, 2)
    sw = [q(x) for x in sw] if isinstance(sw, list) else q(sw)
    return (sw, round(tm / 0.1) * 0.1 if (P.ARMS or P.MANTLE_SPOTS) else 0.0)
def head_q():
    """the quantised angles the face is drawn at (the renderer caches one mapping per pair)"""
    st = headrender.ANGLE_STEP
    return (round(HEAD['yaw'] / st) * st, round(HEAD['pitch'] / st) * st)
def head_comp():
    """the part of the activity gaze the head's own turn already covers (look = -1..1 per axis; the eyes keep only what is left)"""
    if ROLL['hq']: return 0.0, 0.0                              # a rolled head looks straight (headrender.Head3D)
    return HEAD['yaw'] / HEAD_MAX_YAW, -HEAD['pitch'] / HEAD_MAX_PITCH
def head_nose_shift(hw, hh):
    """where the nose moved on the screen (px) because the head turned: the tip is about HEAD_C deep, a turn moves it sideways and a nod moves it up or down"""
    yw = math.radians(HEAD['yaw']); pt = math.radians(HEAD['pitch'])
    return headrender.HEAD_C * math.sin(yw) * hw, -headrender.HEAD_C * math.sin(pt) * math.cos(yw) * hh
def head_tick(tm):
    """eases the head toward its target and returns the quantised angles; the target is the strongest recent pulse after IDLE_TURN_S of no touch"""
    H = HEAD; dt = min(0.25, tm - H['t']) if H['t'] else PERIOD; H['t'] = tm
    ty = tp = 0.0; fast = False
    if HEAD_TEST:
        ty = HEAD_MAX_YAW * math.sin(tm * 0.5); tp = 0.6 * HEAD_MAX_PITCH * math.sin(tm * 0.31)
    else:
        last_user = tm if TOUCH['down'] else max(TOUCH['up_t'], TOUCH['tap_t'], H['t0'])
        ai = act_idle(tm); tgt = ACT.get('tgt'); lens = S.get('lens'); pr = S.get('pr')
        if tm - last_user >= IDLE_TURN_S and tgt is not None and ai is not None and ai < HEAD_ACT_LOSS and lens and pr and 0 <= tgt < len(pr):
            px, py = pr[tgt][0] * CELL_W, pr[tgt][1] * CELL_H
            ty = HEAD_MAX_YAW * max(-1.0, min(1.0, (px - lens[0]) / (S['cols'] * CELL_W * ACT_GAZE_SPAN)))
            tp = -HEAD_MAX_PITCH * max(-1.0, min(1.0, (py - lens[1]) / (S['rows'] * CELL_H * ACT_GAZE_SPAN)))     # looking down = nose down = negative pitch
        fast = TOUCH['down'] or tm - last_user < IDLE_TURN_S
    k = 1 - math.exp(-dt / (HEAD_BACK_TAU if fast else HEAD_TAU))
    H['yaw'] += (ty - H['yaw']) * k; H['pitch'] += (tp - H['pitch']) * k
    if abs(H['yaw']) < 0.05 and ty == 0.0: H['yaw'] = 0.0
    if abs(H['pitch']) < 0.05 and tp == 0.0: H['pitch'] = 0.0
    return head_q()
MOOD_FILE = os.environ.get('FACE_MOOD_FILE', IN + '/mood.json')   # (the env override is for test runs only)
MOOD_POLL = 1.0       # proposal: the file is read this often (s)
MOOD_STALE = 20.0     # proposal: a mood.json older than this many s is ignored (the baked states return)
MOOD_TAU = 0.6        # proposal: seconds in which the face parameters move most of the way to a new mood (divided by pace)
MOOD_LOOK_TAU = 0.15  # proposal: seconds of the eye movement's smoothing
MOOD_COL_TAU = 0.8    # proposal: seconds in which the colour glides to the new mood's colour
MOOD_COL_MIN = 0.45   # proposal: the face's brightness share at bright = 0 (bright = 1 is full)
MOOD_COL_STEP = 3     # proposal: the palette is rewritten when a channel moved by this many (0..255)
MOOD_COL_EVERY = 0.12 # proposal: ... and at most this often (s): a palette write makes the console repaint the face
MOOD_BLINK = 0.16     # proposal: the length of a blink (s)
MOOD_COOL, MOOD_WARM = (94, 234, 212), (240, 150, 60)   # proposal: the colours when mood.json has tint but no r, g, b: cool -> warm
# word -> (eyes 0..1, brow raise -1..1, brow tilt -1(angry)..1(worried), mouth curve -1(frown)..1(smile), mouth open 0..1, look behaviour, blink rate)  PROPOSALS
POSES = {
    'neutral': (.55, 0, 0, .1, 0, 'steady', 1.0), 'calm': (.55, 0, 0, .25, 0, 'steady', 1.0), 'focused': (.75, -.3, -.2, 0, 0, 'steady', .4),
    'stuck': (.8, -.1, .5, -.4, 0, 'scan', .6), 'curious': (1.0, .6, .2, .1, .2, 'glance', .8), 'playful': (.9, .4, -.1, .8, .4, 'glance', 1.4),
    'bored': (.4, 0, 0, -.15, 0, 'down', .5), 'happy': (.8, .3, 0, 1.0, .3, 'steady', 1.0), 'excited': (1.0, .8, 0, .9, .7, 'fast', 1.5),
    'tired': (.25, -.2, .3, -.1, .1, 'down', .4), 'worried': (.9, .3, .9, -.5, 0, 'glance', 1.2), 'frustrated': (.7, -.5, -.7, -.7, .1, 'steady', 1.0),
    'confused': (.9, .3, .6, -.15, .1, 'scan', .9), 'proud': (.6, .2, -.1, .6, 0, 'up', .6), 'sad': (.5, 0, 1.0, -.8, 0, 'down', .5),
    'angry': (.75, -.7, -1.0, -.9, .15, 'steady', .5), 'lonely': (.55, .1, .6, -.5, 0, 'down', .7), 'grateful': (.5, .3, .3, .7, 0, 'steady', .6),
    'hopeful': (.95, .5, .5, .4, 0, 'up', .8), 'surprised': (1.0, 1.0, 0, 0, .9, 'steady', .3), 'determined': (.8, -.4, -.5, .1, 0, 'steady', .4),
    'relaxed': (.4, 0, 0, .5, 0, 'drift', .7), 'overwhelmed': (1.0, .6, .8, -.3, .4, 'fast', 1.8), 'embarrassed': (.6, .1, .6, .3, 0, 'away', 1.2),
    'amused': (.65, .3, -.2, .9, .35, 'glance', 1.2),
}
MOOD = {'tgt': None, 'on': False, 'read': -9.0, 't': 0.0, 'cur': None, 'lh': 0.0, 'lv': 0.0, 'gl': (0.0, 0.0), 'gnext': 0.0, 'nextblink': 0.0, 'bstart': -9.0,
        'pose': None, 'rows': None, 'label': '', 'changed': True, 'rgb': None, 'sent': None, 'csent': 0.0, 'fault': False, 'paused': False, 'fr': {}, 'pace': 1.0}

# ---------- touch: the eyes follow a finger, a tap startles; every number is a PROPOSAL, not approved
TOUCH_GAZE_SPAN = 0.25   # proposal: a finger this share of the screen side away from the eyes turns them all the way (look = +-1)
TOUCH_GAZE_TAU = 0.12    # proposal: seconds in which the eyes turn toward a touch
TOUCH_GAZE_HOLD = 1.0    # proposal: seconds the eyes stay on the place after the finger is lifted
TOUCH_GAZE_OUT_TAU = 0.5 # proposal: seconds in which the eyes return to the mood's own look after the hold
TOUCH_STARTLE_T = 0.5    # proposal: seconds in which a tap's brow lift eases out
TOUCH_STARTLE = 0.8      # proposal: how far a tap lifts the brows (0..1 on the brow-raise scale)
TOUCH_FILE = D + '/touch.json'
TOUCH_OUT = os.environ.get('FACE_TOUCH_FILE', IN + '/touch.json')   # what Memo reads (Face.touch, FEED.md): {"at", "kind", "x", "y"}; TOUCH_FILE above is the player's own record, a different file
TOUCH_FILE_EVERY = 0.1   # proposal: touch.json is written at most this often (s) while the state changes (a lift is always written)
POKE_FILE = D + '/pokes.json'; POKE_OUT = D + '/poke.json'; TOAST_OUT = D + '/toast.json'
POKE_LOOK_S = 1.6        # proposal: seconds a poke line's look (sigh, dizzy, away) lasts
POKE_DIZZY_HZ = 1.2      # proposal: turns per second of the dizzy look
NOSE_MARGIN = 1.5        # proposal: cells added around the nose region (a tap just beside it is a normal poke)
BOOP_CROSS_S = 0.8       # proposal: seconds the eyes stay crossed on the nose after a boop
BOOP_CROSS_IN, BOOP_CROSS_OUT = 0.1, 0.15   # proposal: seconds of the eyes going cross-eyed and uncrossing
BOOP_SQUISH_S = 0.12     # proposal: seconds (about 3 frames) the mouth flattens in a boop
TOAST_FADE = 0.25        # proposal: seconds of each fade step (dim) at the start and end of a toast
TOUCH = {'down': False, 'pt': None, 'n': 0, 'up_t': -9.0, 'tap_t': -9.0, 'tap_id': 0, 'gt': 0.0, 'g': {'w': 0.0, 'gx': 0.0, 'gy': 0.0},
         'wstate': None, 'wt': 0.0, 'logt': 0.0}
POKE = {'n': 0, 'last': -99.0, 'line': None, 'until': 0.0, 'look': None, 'look_t': -9.0, 'shown': False, 'cfg': None, 'mt': 0.0, 'chk': 0.0, 'b': {'n': 0, 'last': -99.0}, 'boop_t': -9.0,
        'boops': {}, 'bmt': 0.0, 'bchk': -9.0, 'voice': None, 'eff': None}
TOAST = {'text': None, 't0': 0.0, 'step': 0}
TOUCH_TEST = '--test-touch' in sys.argv
TOUCH_FALLBACK = {'p': [.55, 0, 0, .1, 0], 'mode': 'steady', 'blink': 1.0, 'pace': 1.0, 'rgb': [85, 255, 85], 'word': ''}   # the face drawn from parameters when there is no mood file
def atomic_json(path, obj):
    try:
        tmp = path + '.tmp'; open(tmp, 'w').write(json.dumps(obj)); os.replace(tmp, path)
    except Exception: pass
def touch_out(kind, x, y):
    atomic_json(TOUCH_OUT, {'at': round(time.time(), 3), 'kind': kind, 'x': x, 'y': y})
def touch_report(pts):
    """pts: {slot: (u, v)} console px, the fingers now down ({} = none). Keeps the centroid, writes touch.json on a change."""
    T = TOUCH; tm = time.monotonic(); was = T['down']
    if pts:
        T['pt'] = (sum(p[0] for p in pts.values()) / len(pts), sum(p[1] for p in pts.values()) / len(pts)); T['n'] = len(pts); T['down'] = True
    else:
        T['n'] = 0; T['down'] = False
        if was: T['up_t'] = tm
    if T['pt'] is None: return
    state = (T['down'], int(T['pt'][0] // CELL_W), int(T['pt'][1] // CELL_H), T['n'])
    if state != T['wstate'] and ((was and not T['down']) or tm - T['wt'] >= TOUCH_FILE_EVERY):
        T['wstate'] = state; T['wt'] = tm
        atomic_json(TOUCH_FILE, {'down': state[0], 'x': state[1], 'y': state[2], 'fingers': state[3], 'at': round(time.time(), 3)})
        touch_out(('move' if was else 'down') if T['down'] else ('mute' if T.pop('mute_up', False) else 'up'), state[1], state[2])   # a tap on the mic button is written ONCE, as the lift's kind (a separate write would be overwritten by the lift at once)
def face_hit(u, v):
    L = S.get('lens')
    return bool(L) and ((u - L[0]) / L[2]) ** 2 + ((v - L[1]) / L[3]) ** 2 <= 1.0
def nose_rect():
    """The nose region as a pixel rectangle (x0, y0, x1, y1) in the 2D face as faceparam lays it out. The 3D head work replaces THIS function."""
    L = S.get('lens'); fa = S.get('faces')
    if not L or not fa: return None
    hw = fa['fw'] / 2 * CELL_W; hh = fa['fh'] / 2 * CELL_H; mx = NOSE_MARGIN * CELL_W; my = NOSE_MARGIN * CELL_H
    dx, dy = head_nose_shift(hw, hh)
    nu, nv0, nv1 = faceparam.NOSE_BOX      # the character's own nose (a beak for tux)
    return L[0] + dx - nu * hw - mx, L[1] + dy + nv0 * hh - my, L[0] + dx + nu * hw + mx, L[1] + dy + nv1 * hh + my
def nose_hit(u, v):
    r = nose_rect()
    return bool(r) and r[0] <= u <= r[2] and r[1] <= v <= r[3]
BACK_TURN = [0.0]; BACK_T = [None]       # how far the head has turned its back for a paused seat: 0 facing us .. 1 the back (rear.back_turn)
MIC_FILE = os.environ.get('FACE_MIC_FILE', IN + '/mic.json'); MIC = {'muted': True, 'pend': None}   # the mic button (docs/console-face.md 5f): what the seat says (face/mic.json), muted unless it is fresh and says otherwise
def touch_tap(u, v):
    TOUCH['tap_t'] = time.monotonic(); TOUCH['tap_id'] += 1
    if TOUCH['pt'] is None or not TOUCH['down']: TOUCH['pt'] = (u, v)
    if mute.hit(u, v, S['cols'], S['rows'], CELL_W, CELL_H): TOUCH['mute_up'] = True; MIC['pend'] = mute.tap_pending(MIC['muted'], time.monotonic()); S['dirty'] = True; return   # the mic button: the lift reports it (touch_report), nothing else happens here (the seat flips the microphone)
    if nose_hit(u, v): kind = 'boop'; boop_fire(time.monotonic())            # a boop has its own streak and lines
    elif face_hit(u, v): kind = 'poke'; poke_fire(time.monotonic())
    else: kind = 'tap'
    touch_out(kind, int(u // CELL_W), int(v // CELL_H))
def touch_gaze(tm):
    """The gaze and the startle for this tick: {'active', 'w' (0..1 how much the eyes follow the touch), 'gx', 'gy' (look, -1..1), 'k' (startle 0..1)}."""
    T = TOUCH; g = T['g']; lens = S.get('lens'); fa = S.get('faces')
    dt = min(0.25, tm - T['gt']) if T['gt'] else PERIOD; T['gt'] = tm
    if lens is None or fa is None or T['pt'] is None: return {'active': False, 'w': 0.0, 'gx': 0.0, 'gy': 0.0, 'k': 0.0}
    holding = T['down'] or tm - T['up_t'] < TOUCH_GAZE_HOLD
    tgt = 1.0 if holding else 0.0
    g['w'] += (tgt - g['w']) * (1 - math.exp(-dt / (TOUCH_GAZE_TAU if tgt > g['w'] else TOUCH_GAZE_OUT_TAU)))
    if g['w'] < 0.01 and not holding: g['w'] = 0.0
    ex = lens[0]; ey = lens[1] - 0.14 * fa['fh'] / 2 * CELL_H                  # the eye line: 0.14 of the half height above the face's centre
    px, py = T['pt']
    g['gx'] = max(-1.0, min(1.0, (px - ex) / (S['cols'] * CELL_W * TOUCH_GAZE_SPAN))); g['gy'] = max(-1.0, min(1.0, (py - ey) / (S['rows'] * CELL_H * TOUCH_GAZE_SPAN)))
    age = tm - T['tap_t']; k = (1 - age / TOUCH_STARTLE_T) ** 2 if 0 <= age < TOUCH_STARTLE_T else 0.0
    if TOUCH_TEST and tm - T['logt'] >= 1.0: T['logt'] = tm; log('touch gaze w %.2f gx %.2f gy %.2f k %.2f down %s n %d' % (g['w'], g['gx'], g['gy'], k, T['down'], T['n']))
    return {'active': g['w'] > 0 or k > 0 or holding, 'w': g['w'], 'gx': g['gx'], 'gy': g['gy'], 'k': k}
# ---------- pokes: poking the face repeatedly shows the next line in the subtitle row (the lines are data: pokes.json is the common set, a character's own `boops` in characters.json lay over it; docs: BOOPS.md)
def poke_common(tm):
    P = POKE
    if P['cfg'] is None or tm - P['chk'] >= 2.0:
        P['chk'] = tm
        try:
            mt = os.stat(POKE_FILE).st_mtime
            if P['cfg'] is None or mt != P['mt']:
                c = json.load(open(POKE_FILE)); c['lines'] = sorted(c['lines'], key=lambda l: l['after']); P['cfg'] = c; P['mt'] = mt
        except Exception:
            if P['cfg'] is None: P['cfg'] = {'lines': [{'after': 1, 'text': 'Yes?', 'look': 'glance'}], 'window_s': 2.5, 'reset_s': 8.0, 'show_s': 3.5, 'toast_s': 2.5, 'toasts': [], 'nose_lines': [{'after': 1, 'text': 'Boop.'}]}
    return P['cfg']
BOOPS_AGE_CUTS = (0.25, 0.75)   # proposal: `aging` speaks with its nearest keyframe's boops: the baby's below the first cut, the bubblehead's below the second, the vulcan's above
def boops_voice():
    """whose boops are heard: the active character's; `aging` borrows its nearest keyframe's (BOOPS_AGE_CUTS)"""
    name = CHAR['name']
    if name != 'aging': return name
    q = CHAR['key'][1] or 0.0
    return 'vulcan' if q >= BOOPS_AGE_CUTS[1] else 'bubblehead' if q >= BOOPS_AGE_CUTS[0] else 'baby'
def boops_load(tm):
    """the `boops` of every character in characters.json: looked at every 2 s, read again when the file changes"""
    P = POKE
    if tm - P['bchk'] < 2.0: return
    P['bchk'] = tm
    try:
        mt = os.stat(faceparam.CHAR_FILE).st_mtime
        if mt == P['bmt']: return
        d = json.load(open(faceparam.CHAR_FILE))
        P['boops'] = {k: v['boops'] for k, v in d.items() if isinstance(v, dict) and isinstance(v.get('boops'), dict)}; P['bmt'] = mt; P['eff'] = None
    except Exception: pass                                      # a half-written file: the boops read last stay
def poke_cfg(tm):
    """the common pokes.json with the heard character's own boops laid over it (its pokes, nose_lines and the text of the toast); a character without `boops` speaks the common set; a new voice starts both streaks over"""
    P = POKE; c = poke_common(tm); boops_load(tm); v = boops_voice()
    if v != P['voice']:
        P['voice'] = v; P['n'] = 0; P['last'] = -99.0; P['b']['n'] = 0; P['b']['last'] = -99.0; P['eff'] = None
    if P['eff'] is not None and P['eff'][0] is c: return P['eff'][1]
    bo = P['boops'].get(v); e = c
    if bo:
        e = dict(c)
        if bo.get('pokes'): e['lines'] = [{'after': i + 1, 'text': l['text'], 'look': l.get('look')} for i, l in enumerate(bo['pokes'])]
        if bo.get('nose_lines'): e['nose_lines'] = [{'after': i + 1, 'text': t} for i, t in enumerate(bo['nose_lines'])]
        if bo.get('toast'): e['toasts'] = [{'at': (c.get('toasts') or [{'at': 7}])[0]['at'], 'text': bo['toast']}]
    P['eff'] = (c, e)
    return e
def poke_fire(tm):
    if GAG.poke(tm): return                     # the sheep easter egg (gag.py, SHEEP.md): a long streak, or the pokes of its own sequence
    P = POKE; c = poke_cfg(tm); gap = tm - P['last']; adv = True
    if gap <= c.get('window_s', 2.5): P['n'] += 1
    elif gap <= c.get('reset_s', 8.0) and P['n'] > 0: adv = False                  # a slow poke: the streak holds on the same line
    else: P['n'] = 1
    P['last'] = tm; n = P['n']
    ln = [l for l in c['lines'] if l['after'] <= n]; ln = ln[-1] if ln else c['lines'][0]
    fp = BAT.take_first()                                              # the first poke after he has eaten
    if fp: ln = {'text': fp, 'look': None}
    P['line'] = ln['text']; P['until'] = tm + c.get('show_s', 3.5); P['look'] = ln.get('look'); P['look_t'] = tm
    atomic_json(POKE_OUT, {'text': ln['text'], 'n': n, 'at': round(time.time(), 3)})
    if TOUCH_TEST: log('poke', n, ln['text'])
    if adv:
        for t in c.get('toasts', []):
            if t.get('at') == n: toast_show(t['text'], tm)
def boop_fire(tm):
    P = POKE; B = P['b']; c = poke_cfg(tm); gap = tm - B['last']
    if gap <= c.get('window_s', 2.5): B['n'] += 1
    elif gap > c.get('reset_s', 8.0) or B['n'] == 0: B['n'] = 1
    B['last'] = tm; n = B['n']
    ls = sorted(c.get('nose_lines') or [{'after': 1, 'text': 'Boop.'}], key=lambda l: l['after']); ln = [l for l in ls if l['after'] <= n]; ln = ln[-1] if ln else ls[0]
    P['line'] = ln['text']; P['until'] = tm + c.get('show_s', 3.5); P['boop_t'] = tm; P['look'] = None
    atomic_json(POKE_OUT, {'text': ln['text'], 'n': n, 'nose': True, 'at': round(time.time(), 3)})
    if TOUCH_TEST: log('boop', n, ln['text'])
def poke_tick(tm):
    """True when the subtitle row must be rebuilt (a poke line appeared or left)."""
    P = POKE; poke_cfg(tm); on = tm < P['until']; ch = False
    if on != P['shown']: P['shown'] = on; ch = True
    bl = BAT.line(tm)                                                  # Butters' battery lines (a meow, a chomp, the done line)
    if bl != P.get('bl'): P['bl'] = bl; ch = True
    cl = CUES.line(tm)                                                 # a cue's line (5j), while the cue lasts
    if cl != P.get('cl'): P['cl'] = cl; ch = True
    bo = BORED.line(tm)                                                # a bored activity's line (5v), while it lasts
    if bo != P.get('bo'): P['bo'] = bo; ch = True
    return ch
def poke_sub(tm, sub):
    if tm < POKE['until']: S['subst'] = 1; return POKE['line']
    if POKE.get('cl'): S['subst'] = 1; return POKE['cl']                          # a cue's line
    if POKE.get('bo'): S['subst'] = 1; return POKE['bo']                         # a bored activity's line
    if POKE.get('bl'): S['subst'] = 1; return POKE['bl']                         # the poke line is dim, the real subtitle stays in its file
    if ROLL['line'] is not None: S['subst'] = 1; return ROLL['line']                    # after a flip the character says what it felt
    S['subst'] = 3; return sub
def poke_look(tm):
    P = POKE; r = {'active': False, 'w': 0.0, 'lh': 0.0, 'lv': 0.0, 'close': 0.0, 'flat': 0.0, 'cross': 0.0}; age = tm - P['look_t']; ba = tm - P['boop_t']
    if 0 <= ba < BOOP_CROSS_S:                                   # a boop: both eyes converge on the nose, the mouth squishes flat for a moment, then they uncross
        r.update(active=True, w=1.0, lh=0.0, lv=0.6, cross=max(0.0, min(1.0, ba / BOOP_CROSS_IN, (BOOP_CROSS_S - ba) / BOOP_CROSS_OUT)))
        if ba < BOOP_SQUISH_S: r['flat'] = math.sin(math.pi * ba / BOOP_SQUISH_S)
        return r
    if P['look'] is None or not 0 <= age < POKE_LOOK_S: return r
    bump = math.sin(math.pi * age / POKE_LOOK_S); look = P['look']
    if look == 'sigh': r.update(active=True, close=0.9 * bump, flat=bump)
    elif look == 'dizzy':
        a = age * 2 * math.pi * POKE_DIZZY_HZ; r.update(active=True, w=1.0, lh=0.8 * math.cos(a), lv=0.5 * math.sin(a))
    elif look == 'away': r.update(active=True, w=min(1.0, 2 * bump), lh=-0.8, lv=0.5)
    return r
# ---------- the toast: a small boxed line over the graph and the face, above the subtitle; one at a time
def toast_show(text, tm):
    TOAST['text'] = text; TOAST['t0'] = tm; TOAST['step'] = -1
    atomic_json(TOAST_OUT, {'text': text, 'at': round(time.time(), 3)})
    if TOUCH_TEST: log('toast', text)
def toast_tick(tm):
    """True when the toast's look changed this tick (appeared, a fade step, left): the screen is redrawn."""
    T = TOAST
    if T['text'] is None: return False
    dur = (POKE['cfg'] or {}).get('toast_s', 2.5); age = tm - T['t0']
    step = 0 if age >= dur else (1 if (age < TOAST_FADE or age >= dur - TOAST_FADE) else 2)
    if step != T['step']:
        T['step'] = step
        if step == 0: T['text'] = None
        return True
    return False
def mute_overlay(g):
    """the mic button floats over everything else (docs/console-face.md 5f); drawn last"""
    tm = time.monotonic(); MIC['pend'] = mute.settle(MIC['pend'], MIC['muted'], tm)
    pt = TOUCH['pt']; pressed = bool(TOUCH['down'] and pt and mute.hit(pt[0], pt[1], S['cols'], S['rows'], CELL_W, CELL_H))
    mute.draw(g[0], g[1], S['cols'], S['rows'], mute.shown(MIC['muted'], MIC['pend'], tm), pressed)
    volume.draw(g[0], g[1], S['cols'], S['rows'], VOL, tm); return g
VOL = volume.Volume(volume.amixer(os.environ.get('FACE_MIXER_CARD', volume.CARD))); PRIV = volume.Privacy(); PRIV.seed(VOL.level())   # the volume keys (docs/console-face.md 5w): the system volume, and volume 0 as the privacy screen
def key_thread(path):
    fd = os.open(path, os.O_RDONLY); log('keys', path)
    while True:
        for code in volume.keys(os.read(fd, 24 * 64)):
            tm = time.monotonic(); VOL.key(code, tm); S['dirty'] = True
            if PRIV.ask(VOL.level(), MIC['muted']) is not None:                 # volume 0 mutes the mic, a raise from 0 unmutes what the screen muted: both through the button's own channel (touch.json kind mute); the seat flips it
                MIC['pend'] = mute.tap_pending(MIC['muted'], tm); touch_out('mute', 0, 0)
def key_devs():
    try: blocks = open('/proc/bus/input/devices').read().split('\n\n')
    except OSError: return                                    # no input devices to read (a test machine)
    for b in blocks:
        if any('Name="%s"' % n in b for n in volume.KEYBOARDS):
            for t in b.split():
                if t.startswith('event'): yield '/dev/input/' + t
for _p in key_devs(): threading.Thread(target=key_thread, args=(_p,), daemon=True).start()
def toast_overlay(g):
    ch, st = g; T = TOAST
    if T['text'] is None or T['step'] not in (1, 2): return g
    cols, rows = S['cols'], S['rows']; txt = T['text'][:cols - 4]; w = len(txt) + 4; x0 = (cols - w) // 2; y0 = rows - 6
    lines = ['+' + '-' * (w - 2) + '+', '| ' + txt + ' |', '+' + '-' * (w - 2) + '+']
    for r, line in enumerate(lines):
        for k, c in enumerate(line): ch[y0 + r][x0 + k] = c; st[y0 + r][x0 + k] = T['step']       # style 1 = dim, 2 = normal: the fade
    return ch, st
def touch_test():
    """--test-touch: a synthetic touch sequence through the same functions the touch thread calls (move, tap on the face, two fingers, rapid pokes)."""
    while S['faces'] is None or S.get('lens') is None: time.sleep(0.5)
    time.sleep(3)
    while True:
        W = S['cols'] * CELL_W; H = S['rows'] * CELL_H
        for i in range(46): f = i / 45; touch_report({0: (W * (0.2 + 0.6 * f), H * (0.35 + 0.15 * f))}); time.sleep(0.033)
        touch_report({}); time.sleep(3.0)
        cx, cy = S['lens'][0] + 0.35 * S['faces']['fw'] / 2 * CELL_W, S['lens'][1]       # a cheek: a normal poke (the face's centre is the nose)
        nx = S['lens'][0]
        touch_report({0: (cx, cy)}); time.sleep(0.08); touch_tap(cx, cy); touch_report({}); time.sleep(10.0)      # one poke, then quiet past reset_s
        for i in range(30): touch_report({0: (W * 0.3, H * 0.4), 1: (W * 0.7, H * 0.6)}); time.sleep(0.033)
        touch_report({}); time.sleep(3.0)
        for i in range(16): touch_report({0: (cx, cy)}); time.sleep(0.05); touch_tap(cx, cy); touch_report({}); time.sleep(0.3)   # rapid pokes: the lines, the toast at 7
        time.sleep(10.0)
        hw = S['faces']['fw'] / 2 * CELL_W; hh = S['faces']['fh'] / 2 * CELL_H; ny = cy + (faceparam.NOSE_BOX[1] + faceparam.NOSE_BOX[2]) / 2 * hh
        for i in range(3): touch_report({0: (nx, ny)}); time.sleep(0.05); touch_tap(nx, ny); touch_report({}); time.sleep(1.0)      # boops on the nose
        touch_tap(nx + faceparam.NOSE_BOX[0] * hw + (NOSE_MARGIN + 3) * CELL_W, ny); time.sleep(6.0)                                          # just beside it: a normal poke
def mood_read(tm):
    try:
        age = time.time() - os.stat(MOOD_FILE).st_mtime; d = json.load(open(MOOD_FILE))
        if age > MOOD_STALE or not isinstance(d, dict): raise ValueError
        w = d.get('weights') if isinstance(d.get('weights'), dict) else {}
        w = {k: float(v) for k, v in w.items() if k in POSES and float(v) > 0}
        word = d.get('word') if d.get('word') in POSES else 'neutral'
        if not w: w = {word: 1.0}
        top = sorted(w.items(), key=lambda kv: -kv[1])[:3]; tot = sum(v for _, v in top) or 1.0
        p = [sum(POSES[k][i] * v for k, v in top) / tot for i in range(5)]
        blink = sum(POSES[k][6] * v for k, v in top) / tot
        di = d.get('dials') if isinstance(d.get('dials'), dict) else {}
        bright = float(di.get('bright', .7)); pace = max(0.2, min(3.0, float(di.get('pace', 1.0)))); tint = float(di.get('tint', .2))
        if all(k in di for k in 'rgb'): rgb = [float(di[k]) for k in 'rgb']
        else: rgb = [MOOD_COOL[i] + (MOOD_WARM[i] - MOOD_COOL[i]) * tint for i in range(3)]
        s = MOOD_COL_MIN + (1 - MOOD_COL_MIN) * max(0.0, min(1.0, bright))
        MOOD['tgt'] = {'p': p, 'mode': POSES[top[0][0]][5], 'blink': blink, 'pace': pace, 'rgb': [c * s for c in rgb], 'word': word}
        fa = bool(d.get('fault')); pz = d.get('paused') is True        # (the seat's pause: the head turns its back)
    except Exception:
        MOOD['tgt'] = None; fa = False; pz = False
    if fa != MOOD['fault']: MOOD['fault'] = fa
    if pz != MOOD['paused']: MOOD['paused'] = pz; log('paused' if pz else 'running'); S['dirty'] = True
def mood_look(mode, tm, pace):
    M = MOOD
    if mode in ('glance', 'fast'):
        if tm >= M['gnext']:
            M['gl'] = (random.uniform(-1, 1), random.uniform(-.3, .3)); M['gnext'] = tm + (random.uniform(1.2, 3.0) if mode == 'glance' else random.uniform(.4, 1.0)) / pace
        return M['gl']
    if mode == 'scan': return math.sin(tm * pace * 2.1), 0.0
    if mode == 'down': return 0.3 * math.sin(tm * pace * 0.5), 0.8
    if mode == 'up': return 0.3 * math.sin(tm * pace * 0.5), -0.7
    if mode == 'drift': return 0.4 * math.sin(tm * pace * 0.8), 0.0
    if mode == 'away': return -0.8, 0.5
    return 0.0, 0.0
CHAR_FILE = os.environ.get('FACE_CHARACTER_FILE', D + '/character.json')   # {"name": "tux"}; (the env override is for test runs only)
CHAR_IN_FILE = os.environ.get('FACE_CHARACTER_IN_FILE', IN + '/character.json')   # the seat's (Face:main.character_file, docs/console-face.md 5g): {"name": "tux"}, the character that is drawn; when it is there it is the only one read, the folder's file is for a seat that writes none
CHAR_POLL = 1.0          # proposal: s between two reads of character.json
CHAR = {'name': 'vulcan', 'key': ('vulcan', None), 'chk': -9.0}
AGE_FILE = os.environ.get('FACE_AGE_FILE', IN + '/age.json')   # Memo's age: {"age": 0..1, "at": epoch} written by Face:main into the fs peer's root (FEED.md); read while the character is `aging` (AGING.md)
AGE_OWN_FILE = D + '/age.json'   # the player's own age file (AGING.md; it may carry "reset": true): used when Memo's is missing, half-written or too old
AGE_FRESH_S = 600.0   # proposal: s, how old Memo's age.json may be and still be trusted (he rewrites it every 5 s: ten minutes of silence means he is down)
AGE = {'shown': 0.0}
def age_read():
    """(target, reset) from Memo's age.json when it is there and not older than AGE_FRESH_S, else from the player's own file; (None, None) when neither can be read"""
    for path, memo in ((AGE_FILE, True), (AGE_OWN_FILE, False)):
        try:
            j = json.load(open(path))
            if memo and 'at' in j and time.time() - float(j['at']) > AGE_FRESH_S: continue
            return min(1.0, max(0.0, float(j['age']))), bool(j.get('reset'))
        except Exception: continue
    return None, None
def age_next():
    """the age to show, rounded to the recipe's step: it moves toward age.json's age by at most `rate` per poll, never back by more than `back` (age only grows) unless the file says reset; no file, or a half-written one: the age stays"""
    rec = faceparam.aging_rec()
    tgt, reset = age_read()
    s = AGE['shown']
    if tgt is not None:
        if reset: s = tgt
        elif tgt > s: s = min(tgt, s + rec['rate'])
    AGE['shown'] = s
    return round(s / rec['step']) * rec['step']
def char_tick(tm):
    """About once a second: a new name in character.json (or FACE_CHARACTER, for tests) switches the renderer's constants and drops the built faces; the next render builds the new character at the front, so the screen keeps the old frame until the new one is ready"""
    if GAG.active or tm - CHAR['chk'] < CHAR_POLL: return      # (the sheep sequence owns the character while it runs)
    CHAR['chk'] = tm; name = os.environ.get('FACE_CHARACTER')
    if not name:
        try: name = json.load(open(CHAR_IN_FILE if os.path.exists(CHAR_IN_FILE) else CHAR_FILE)).get('name')
        except Exception: return                       # no file (yet) or a half-written one: keep the character
    if not name: return
    try: q = age_next() if name == 'aging' else None
    except Exception as e: log('age not read:', e); return
    if (name, q) == CHAR['key']: return
    try: faceparam.set_character(name, q or 0.0)
    except Exception as e: log('character', name, 'not applied:', e); CHAR['name'] = name; CHAR['key'] = (name, q); return     # (named once: it is tried again when the name or the age changes)
    new = name != CHAR['name']; CHAR['name'] = name; CHAR['key'] = (name, q); MOOD['fr'].clear(); HEAD['r'].clear(); MOOD['pose'] = None
    if new: HEAD['yaw'] = HEAD['pitch'] = 0.0; log('character', name)      # (an age step keeps the head's turn: only the faces are built again, at the next render)
    if q is not None: log('age', q)
def mood_face_rows(pose, hq=(0.0, 0.0), sw=(0.0, 0.0), rq=0, back=False, bob=0.0):
    key = (S['faces']['fw'], S['faces']['fh'])
    sc = getattr(faceparam, 'SCALE', 1.0); sk = key if sc == 1.0 else (max(8, int(round(key[0] * sc))), max(4, int(round(key[1] * sc))))
    if key not in MOOD['fr']: MOOD['fr'][key] = faceparam.FaceR(*sk); HEAD['r'][key] = headrender.Head3D(MOOD['fr'][key])
    t0 = time.perf_counter()
    if back:                                                          # the head seen from behind (docs/console-face.md 5f): it follows the graph and nods as the front does
        dx, dy = rear.back_shift(sk[0], sk[1], hq[0], hq[1]); rows = rear.shift_rows(rear.head_back(MOOD['fr'][key]), dx, dy + int(round(bob * rear.BOB_ROWS)))
    else:
      try: rows = HEAD['r'][key].render(pose, hq[0], hq[1], swing=sw[0], tm=sw[1], roll_deg=rq * headrender.ROLL_STEP)
      except Exception:
          if not rq: raise                                         # not the roll: as before
          roll_fail('the rolled head'); rows = HEAD['r'][key].render(pose, hq[0], hq[1], swing=sw[0], tm=sw[1])
    pr = BORED.prop(time.monotonic())
    if pr: rows = bored.draw_prop(rows, *pr)                         # the prop of a bored activity (5v), beside the head
    if HEAD_TEST:
        HEAD['ms'].append((time.perf_counter() - t0) * 1000)
        if time.monotonic() - HEAD['log'] >= 2.0 and HEAD['ms']:
            HEAD['log'] = time.monotonic(); m = HEAD['ms']; HEAD['ms'] = []
            log('head yaw %.1f pitch %.1f | face render ms mean %.2f max %.2f (n %d)' % (HEAD['yaw'], HEAD['pitch'], sum(m) / len(m), max(m), len(m)))
    if sk != key:
        ox, oy = (key[0] - sk[0]) // 2, (key[1] - sk[1]) // 2; out = [' ' * key[0] for _ in range(key[1])]
        for j, r in enumerate(rows): out[j + oy] = ' ' * ox + r + ' ' * (key[0] - ox - sk[0])
        rows = out
    return GAG.inflate(rows)
BAT = battery.Battery(); BAT_FILE = os.environ.get('FACE_BATTERY_FILE'); BAT_POLL = 1.0     # Butters' battery behaviour (docs/console-face.md 5i): FACE_BATTERY_FILE = a test file "<percent> <charging|discharging>" replacing the real read
BATS = {'rd': None, 'chk': -9.0, 'name': None}
MUTE_FILE = os.environ.get('FACE_MUTE_FILE', D + '/mute')       # a file there silences every cue's sound (docs/console-face.md 5j); the animation and the line still show
SPK = voice.Speaker(mute=MUTE_FILE)                             # off unless FACE_SOUND=1 in the environment; one wav at a time through aplay (the system's volume)
BORED = bored.Bored(); QUIET = bored.Quiet(); OWN_CUE = [None]; QUIET_EXT = [0.0]     # the bored activities and the player's own cues (docs/console-face.md 5v): the time of the player's last own cue and of the last cue from outside
CUES = cue.Cues(); CUE_FILE = os.environ.get('FACE_CUE_FILE', IN + '/cue.json'); CUE_POLL = 0.25   # the seat's cue (Face:main.cue -> face/cue.json, 5j) read this often (s); CUE_SQ = the squash of the cue in play
CS = {'name': None, 'chk': -9.0}; CUE_SQ = [1.0]
def cue_tick(tm):
    """the cues of the heard character (re-read when it changes), the seat's cue file read four times a second, the sounds of a new cue started"""
    v = boops_voice()
    if v != CS['name']:
        CS['name'] = v
        try: rec = json.load(open(faceparam.CHAR_FILE)).get(v) or {}; CUES.configure(rec.get('cues')); BORED.configure(rec.get('bored'))
        except Exception: CUES.configure(None); BORED.configure(None)
    if tm - CS['chk'] >= CUE_POLL:
        CS['chk'] = tm
        try: txt = open(CUE_FILE).read()
        except FileNotFoundError: txt = ''
        except Exception: txt = None
        if txt is not None: CUES.feed(txt, tm)
    if CUES.cur is not CS.get('cur'):
        CS['cur'] = CUES.cur
        if CUES.cur: log('cue', CUES.cur['name'])
        if CUES.cur and CUES.cur['t0'] != OWN_CUE[0]: QUIET_EXT[0] = CUES.cur['t0']        # a cue from outside ends the quiet; the player's own do not
    for e in CUES.pop_events() + BORED.pop_events(): SPK.play_recipe(e)
PLUG = plug.Plug(); PLUGS = {'chk': -9.0}; PLUG_POLL = 1.0     # the power cues (docs/console-face.md 5j): the charger and the charge read this often (s)
def plug_tick(tm):
    """the player's own cues played on the head shown, for every character: a change of the charger or the charge (plugged, unplugged, low_battery), `startup` at the start and `idle` after a long quiet; Butters' own battery reactions are left to him; a head turned away plays them too"""
    names = QUIET.poll(tm, quiet_s(tm))
    if tm - PLUGS['chk'] >= PLUG_POLL:
        PLUGS['chk'] = tm; skip = plug.skip_for_battery(BAT.state) if BAT.on else ()
        names += [n for n in PLUG.poll() if n not in skip]
    if names: OWN_CUE[0] = tm; CUES.play(names[-1], tm)         # (the newest of them; cue_tick logs a cue that starts)
def quiet_s(tm):
    """s since the last touch, tap, poke, boop or cue from outside (or the player's start); 0 while a finger is down. The graph's activity does not count: the head watching it is what gets boring"""
    if TOUCH['down']: return 0.0
    return tm - max(TOUCH['up_t'], TOUCH['tap_t'], POKE['last'], POKE['boop_t'], QUIET_EXT[0], HEAD['t0'])
def bored_tick(tm):
    """a bored activity (bored.py) starts when the head has been quiet and nothing else owns the face, and ends at once when something does"""
    owned = bool(CUES.look(tm) or CUES.line(tm) or tm < POKE['until'] or POKE.get('cl') or GAG.active or BAT.state != 'fine' or os.path.exists(MUTE_FILE) or ROLL['line'] is not None)
    BORED.tick(tm, quiet_s(tm), owned, time.localtime().tm_hour, back=BACK_TURN[0] > 0.0)
def bat_tick(tm):
    """the character's battery data (only `battery: "butters"` reacts), the battery read once a second (never when the character does not react), and the state machine"""
    B = BATS
    if CHAR['name'] != B['name']:
        B['name'] = CHAR['name']; B['chk'] = -9.0
        try: BAT.configure(json.load(open(faceparam.CHAR_FILE)).get(CHAR['name']))
        except Exception: BAT.configure(None)
    if BAT.on and tm - B['chk'] >= BAT_POLL: B['chk'] = tm; B['rd'] = battery.read_battery(override=BAT_FILE)
    old = BAT.state; BAT.update(tm, B['rd'] if BAT.on else None)
    if BAT.state != old: log('battery', BAT.state, B['rd'])
    for e in BAT.pop_events(): SPK.play(*e)
FLIPS = {'name': None}
def flip_tick(tm):
    """Bit's bit-flip (flip.py): configured from the active character's `flip_lines` when the character changes, then started and ended by the clock"""
    if CHAR['name'] != FLIPS['name']:
        FLIPS['name'] = CHAR['name']
        try: d = json.load(open(faceparam.CHAR_FILE)).get(CHAR['name'])
        except Exception: d = None
        ev = os.environ.get('FACE_FLIP_EVERY')           # a test run only: 'lo,hi' seconds between flips
        try: every = tuple(float(x) for x in ev.split(',')) if ev else None
        except Exception: every = None
        FLIP.configure(d, tm, every)
    FLIP.tick(tm)
def bat_rows(pose, hq, sw, rq, tm):
    """the face, or while he turns away (a squash in x through the centre line) and while he eats, his back"""
    p = max(BAT.turn, BACK_TURN[0])                                   # his own turn to the bowl, or the turn of a paused seat (rear.BACK_TURN_S): the larger one shows
    if p <= 0.0:
        rows = mood_face_rows(pose, hq, sw, rq); w = CUE_SQ[0]
        return rear.squash(rows, w) if w < 0.99 else rows           # a cue's squash (5j)
    if p < 0.5: return rear.turn_rows(p, mood_face_rows(pose, hq, sw, rq), None)
    rows = rear.turn_rows(p, None, mood_face_rows(pose, hq, sw, rq, back=True, bob=BAT.bob(tm) if BAT.state == 'eating' else 0.0)); w = CUE_SQ[0]
    return rear.squash(rows, w) if p >= 1.0 and w < 0.99 else rows
def mood_tick(tm):
    """True when the mood face is on. Eases the pose, the look, the blink, the colour; re-renders the face only when its quantised pose changed."""
    global EASE_T
    M = MOOD; char_tick(tm); GAG.tick(tm); cue_tick(tm); plug_tick(tm); bored_tick(tm); flip_tick(tm)
    if tm - M['read'] >= MOOD_POLL: M['read'] = tm; mood_read(tm)
    t = M['tgt']
    tg = touch_gaze(tm); pk = poke_look(tm); ag = act_gaze(tm, tg, pk)
    if t is None and (tg['active'] or pk['active'] or ag['active'] or HEAD_TEST or GAG.active): t = TOUCH_FALLBACK
    if t is None:
        if M['on']:
            M['on'] = False; HEAD['yaw'] = HEAD['pitch'] = 0.0; M['sent'] = None; M['rgb'] = None; M['cur'] = None; S['dirty'] = True; PREV[0] = None; tty_write('\033]PA55ff55')   # the console's own bright green
            EASE_T = 1 - (1 - EASE) ** (PERIOD / 0.12); M['pace'] = 1.0
        return False
    dt = min(0.25, tm - M['t']) if M['t'] else PERIOD; M['t'] = tm; pace = t['pace']
    a = 1 - math.exp(-dt * pace / MOOD_TAU)
    if M['cur'] is None: M['cur'] = list(t['p'])
    cur = M['cur']
    for k in range(5): cur[k] += (t['p'][k] - cur[k]) * a
    lh, lv = mood_look(t['mode'], tm, pace); b = 1 - math.exp(-dt / MOOD_LOOK_TAU)
    if tg['w'] > 0: lh += (tg['gx'] - lh) * tg['w']; lv += (tg['gy'] - lv) * tg['w']          # touch: the eyes turn toward the finger
    cx_, cy_ = head_comp()
    if ag['w'] > 0: lh += (ag['gx'] - cx_ - lh) * ag['w']; lv += (ag['gy'] - cy_ - lv) * ag['w']          # activity: the eyes toward the strongest recent pulse (nobody touching)
    if pk['w'] > 0: lh += (pk['lh'] - lh) * pk['w']; lv += (pk['lv'] - lv) * pk['w']          # a poke line's look (dizzy, away)
    M['lh'] += (lh - M['lh']) * b; M['lv'] += (lv - M['lv']) * b
    if TOUCH['tap_id'] != M.get('tap_seen', 0): M['tap_seen'] = TOUCH['tap_id']; M['bstart'] = tm          # a tap: one blink
    if tm >= M['nextblink']: M['bstart'] = tm; M['nextblink'] = tm + random.uniform(2.5, 6.0) / max(0.2, t['blink'] * pace)
    eyes = cur[0] * (1 - pk['close'])                              # a sigh closes the eyes slowly
    if 0 <= tm - M['bstart'] < MOOD_BLINK: eyes *= abs(2 * (tm - M['bstart']) / MOOD_BLINK - 1)
    q = lambda x, s: round(x / s) * s
    pose = (round(q(eyes, .04), 3), round(q(M['lh'], .1), 2), round(q(M['lv'], .1), 2), round(q(min(1.0, cur[1] + TOUCH_STARTLE * tg['k'] + ROLL_STARTLE * ROLL['fall']), .1), 2), round(q(cur[2], .1), 2), round(q(cur[3] * (1 - pk['flat']), .1), 2), round(q(cur[4] * (1 - pk['flat']), .08), 2), round(q(pk['cross'], .1), 2))
    hq = head_tick(tm); sw = swing_tick(tm); rq = ROLL['hq']
    mdt = min(0.25, tm - BACK_T[0]) if BACK_T[0] else PERIOD; BACK_T[0] = tm; BACK_TURN[0] = rear.back_turn(BACK_TURN[0], MOOD['paused'], mdt)
    bat_tick(tm); bl = BAT.look(tm); bk = (BAT.key(tm), FLIP.key(), round(BACK_TURN[0] * 20), BORED.prop(tm))
    if bl:                                                         # complaining: the eye squints, the mouth opens, the head shakes
        pose = (round(pose[0] * bl['eyes'], 3),) + pose[1:6] + (max(pose[6], bl['mopen']),) + pose[7:]; st = headrender.ANGLE_STEP; hq = (round((HEAD['yaw'] + bl['shake']) / st) * st, hq[1])
    cl = CUES.look(tm) or BORED.look(tm); CUE_SQ[0] = cl.get('squash', 1.0) if cl else 1.0; ck = None
    if cl:                                                         # a cue's animation: offsets of the eyes, the look, the mouth, the head's turn and the squash (cue.anim_at)
        clamp = lambda x: max(-1.0, min(1.0, x)); st = headrender.ANGLE_STEP
        pose = (round(round(min(1.0, max(pose[0] * cl.get('eyes', 1.0), cl.get('eyes_min', 0.0))) / .04) * .04, 3), round(clamp(pose[1] + cl.get('lh', 0.0)), 1), round(clamp(pose[2] + cl.get('lv', 0.0)), 1)) + pose[3:6] + (max(pose[6], round(cl.get('mopen', 0.0), 1)),) + pose[7:]
        hq = (round((hq[0] + cl.get('yaw', 0.0)) / st) * st, round((hq[1] + cl.get('pitch', 0.0)) / st) * st); ck = round(CUE_SQ[0], 1)
    if pose != M['pose'] or t['word'] != M['label'] or hq != M.get('hq') or sw != M.get('sw') or rq != M.get('rq') or bk != M.get('bk') or ck != M.get('ck'):
        M['pose'] = pose; M['label'] = t['word']; M['hq'] = hq; M['sw'] = sw; M['rq'] = rq; M['bk'] = bk; M['ck'] = ck; M['rows'] = FLIP.apply(bat_rows(pose, hq, sw, rq, tm)); M['changed'] = True
    pq = round(pace, 1)
    if pq != M['pace']: M['pace'] = pq; EASE_T = 1 - (1 - EASE) ** (PERIOD * min(pq, 3.0) / 0.12)
    if M['rgb'] is None: M['rgb'] = list(t['rgb'])
    c = 1 - math.exp(-dt / MOOD_COL_TAU)
    for k in range(3): M['rgb'][k] += (t['rgb'][k] - M['rgb'][k]) * c
    qc = tuple(max(0, min(255, int(x))) for x in M['rgb'])
    if (M['sent'] is None or max(abs(qc[k] - M['sent'][k]) for k in range(3)) >= MOOD_COL_STEP) and tm - M['csent'] >= MOOD_COL_EVERY:
        tty_write('\033]PA%02x%02x%02x' % qc); M['sent'] = qc; M['csent'] = tm; M['changed'] = True
        if PREV[0]:                                                 # the console repaints a changed palette slot: write the face's cells again
            fw = S['faces']['fw']; fh = S['faces']['fh']; x0 = (S['cols'] - fw) // 2; y0 = max(1, 1 + (S['rows'] - 5 - fh) // 2)
            for y in range(y0, min(S['rows'], y0 + fh + 2)): PREV[0][0][y][x0:x0 + fw] = [None] * fw
    M['on'] = True
    return True
def mood_grid():
    M = MOOD
    ch = [r[:] for r in S['bg'][0]]; st = [r[:] for r in S['bg'][1]]
    cols, rows = S['cols'], S['rows']; fw = S['faces']['fw']; fh = S['faces']['fh']; x0 = (cols - fw) // 2; y0 = max(1, 1 + (rows - 5 - fh) // 2)
    for r, row in enumerate(M['rows']):
        a = len(row) - len(row.lstrip()); b = len(row.rstrip()); y = y0 + r
        if b > a and 1 <= y < rows - 3:
            cells = row[a:b]; ch[y][x0 + a:x0 + b] = [faceparam.RAMP[ord(c) - faceparam.ACC0] if ord(c) >= faceparam.ACC0 else c for c in cells]
            st[y][x0 + a:x0 + b] = [5 if ord(c) >= faceparam.ACC0 else 8 for c in cells]      # an accent cell (a beak, cheeks) is the console's amber (style 5), the rest the face's tinted green
    ly = min(rows - 4, y0 + fh); lab = M['label']
    for k, c in enumerate(lab): ch[ly][x0 + k] = c; st[ly][x0 + k] = 1
    return ch, st
DISP = {}                                                    # per node: the cell it is shown at (eased)
def lens_set():
    """The hole: an ellipse round the face (px units, cells are 8x16); the lens maps every point radially, r -> sqrt(r^2 + 1) in rim units."""
    cols, rows = S['cols'], S['rows']; fw = S['faces']['fw']; fh = S['faces']['fh']
    x0 = (cols - fw) // 2; y0 = max(1, 1 + (rows - 5 - fh) // 2)
    S['lens'] = ((x0 + fw / 2) * CELL_W, (y0 + fh / 2) * CELL_H, fw / 2 * CELL_W + LENS_MARGIN, fh / 2 * CELL_H + LENS_MARGIN)
def lens(x, y):
    """(x, y) in cells -> (x', y') in cells and the lensed radius in rim units: the identity far away, nothing inside the rim, a ring at it."""
    cx, cy, a, b = S['lens']; u = (x * CELL_W - cx) / a; v = (y * CELL_H - cy) / b; r2 = u * u + v * v
    if r2 < 1e-6: u, v, r2 = 0.0, -1e-3, 1e-6
    rp = math.sqrt(r2 + 1.0); k = rp / math.sqrt(r2)
    return (cx + u * k * a) / CELL_W, (cy + v * k * b) / CELL_H, rp
def project():
    rz, rx, ry, zoom = cam['rz'], cam['rx'], cam['ry'], cam['zoom']
    cols, rows = S['cols'], S['rows']; sx = S['scale']; sy = sx / 2.0
    out = []; pl = []; pl0 = []; moving = False
    ds = [dot(rz, P[i]) for i in range(N)]; z0, z1 = min(ds), max(ds); span = (z1 - z0) or 1.0
    px_, py_ = PAR['q']; gq = ROLL['gq']; cg, sg = math.cos(math.radians(gq)), math.sin(math.radians(gq)); ccx = cols / 2; ccy = 1 + (rows - 5) / 2
    for i in range(N):
        d = ds[i]; k = zoom * FOCAL / (FOCAL + d)
        x = cols/2 + dot(rx, P[i]) * k * sx; y = 1 + (rows-5)/2 + dot(ry, P[i]) * k * sy
        px, py = DISP.get(i, (x, y))
        nx, ny = px + (x - px) * EASE_T, py + (y - py) * EASE_T
        if abs(x - nx) + abs(y - ny) < 0.5: nx, ny = x, y
        else: moving = True
        DISP[i] = (nx, ny)
        if gq:                                                       # the room's roll: the eased place turned about the canvas's centre (px: a cell is 8 x 16), exactly, before the parallax and the lens
            dx = (nx - ccx) * CELL_W; dy = (ny - ccy) * CELL_H; nx = ccx + (dx * cg - dy * sg) / CELL_W; ny = ccy + (dx * sg + dy * cg) / CELL_H
        w = PAR_FAR + (1.0 - PAR_FAR) * (1.0 - (d - z0) / span)      # near nodes shift more than far ones; the face is not in this layer
        if ROLL_TEST: pl0.append((px_ * w + DISP[i][0], py_ * w + DISP[i][1]))
        nx += px_ * w; ny += py_ * w; pl.append((nx, ny))
        lx, ly, rp = lens(nx, ny); out.append((int(lx), int(ly), d, rp))
    S['moving'] = moving; S['pl'] = pl
    if ROLL_TEST: S['plh'] = (len(pl), hash(tuple((round(a, 6), round(b, 6)) for a, b in pl)), hash(tuple((round(a, 6), round(b, 6)) for a, b in pl0)))     # (the nodes, the rolled places, the places without the roll)
    return out
def fit_scale():
    r = max(math.sqrt(dot(p, p)) for p in P) or 1.0
    S['scale'] = SPREAD * min(S['cols'], S['rows'] * 2) / r
def line(x0, y0, x1, y1, st, put):
    dx, dy = abs(x1-x0), -abs(y1-y0); sx = 1 if x0 < x1 else -1; sy = 1 if y0 < y1 else -1; e = dx + dy
    for _ in range(600):
        put(x0, y0, '.', st)
        if x0 == x1 and y0 == y1: break
        e2 = 2*e
        if e2 >= dy: e += dy; x0 += sx
        if e2 <= dx: e += dx; y0 += sy
def sgr(sv):
    if sv < 100: return SGR.get(sv, '\033[0m')
    c = sv % 100; dim = sv >= 200
    return ('\033[%s3%dm' % ('2;' if dim else '', c)) if c < 8 else '\033[9%dm' % (c - 8)
def grid(): return [[' '] * S['cols'] for _ in range(S['rows'])], [[0] * S['cols'] for _ in range(S['rows'])]
def build_bg(sub):
    """The layer that does not change with the face: graph, status bar, subtitle (rebuilt only when one of them moves)."""
    cols, rows = S['cols'], S['rows']
    ch, st = grid()
    def put(x, y, c, s):
        if 0 <= x < cols and 1 <= y < rows - 3: ch[y][x] = c; st[y][x] = s
    pr = project(); zs = [p[2] for p in pr]; z0, z1 = min(zs), max(zs); span = (z1 - z0) or 1.0
    near = lambda z: 1.0 - (z - z0) / span                  # 1 = nearest
    ec = {}
    for i, j in springs:
        cl = ec[(i, j)] = []; ecp = lambda x, y, c, s, cl=cl: (cl.append((x, y)), put(x, y, c, s))
        n = (near(pr[i][2]) + near(pr[j][2])) / 2
        c = SLOT[CHILD[(i, j)]]; stl = (100 if n > 0.5 else 200) + c; pa, pb = S['pl'][i], S['pl'][j]
        seg = max(4, min(8, int(math.hypot((pb[0]-pa[0]) * CELL_W, (pb[1]-pa[1]) * CELL_H) / EDGE_SEG_PX)))
        lx, ly = pr[i][0], pr[i][1]
        for q in range(1, seg + 1):                          # the edge is a polyline of lensed samples: it bends round the hole
            t = q / seg; mx, my, _ = lens(pa[0] + (pb[0]-pa[0]) * t, pa[1] + (pb[1]-pa[1]) * t)
            mx, my = (pr[j][0], pr[j][1]) if q == seg else (int(mx), int(my))
            line(lx, ly, mx, my, stl, ecp); lx, ly = mx, my
    for i in range(N):
        n = near(pr[i][2]); put(pr[i][0], pr[i][1], 'O' if MASS[i] >= 3 else 'o', (100 if n > 0.33 or pr[i][3] < RING else 200) + SLOT[i])
    for i in NAMED:
        for k, c in enumerate(NODES[i]['label']): put(pr[i][0] + 2 + k, pr[i][1], c, 200 + SLOT[i])
    s0 = (cols - len(sub[:cols])) // 2
    for k, c in enumerate(sub[:cols]): ch[rows-3][s0 + k] = c; st[rows-3][s0 + k] = S.get('subst', 3)
    left, right = S['bar']                                  # status bar: left text, right segments with generous gaps
    x = 2
    for t, w in left:
        for k, c in enumerate(t): ch[0][x + k] = c; st[0][x + k] = 109 if w == 'F' else (5 if w else 1)
        x += len(t) + 4
    x = cols - 2
    for t, w in reversed(right):
        x -= len(t)
        for k, c in enumerate(t): ch[0][x + k] = c; st[0][x + k] = 5 if w else (3 if k >= 0 and t[:1].isdigit() else 1)
        x -= 4
    S['bg'] = (ch, st); S['pr'] = pr; S['ec'] = ec
def face_ops(f):
    """A face frame as slice writes, built once per frame: (y, x, chars, style) rows, opaque between the first and last mark of a row."""
    F = S['faces']['frames'][f]
    if 'ops' not in F:
        cols, rows = S['cols'], S['rows']; fw = S['faces']['fw']; fh = S['faces']['fh']
        x0 = (cols - fw) // 2; y0 = max(1, 1 + (rows - 5 - fh) // 2); fs = 5 if F['col'] == 'A' else 4
        ops = []
        for r, row in enumerate(F['rows']):
            a = len(row) - len(row.lstrip()); b = len(row.rstrip()); y = y0 + r
            if b > a and 1 <= y < rows - 3: ops.append((y, x0 + a, list(row[a:b]), [fs] * (b - a)))
        ly = min(rows - 4, y0 + fh)
        ops.append((ly, x0, list(F['label']), [1] * len(F['label'])))
        F['ops'] = ops
    return F['ops']
def frame_grid(f):
    ch = [r[:] for r in S['bg'][0]]; st = [r[:] for r in S['bg'][1]]
    for y, x, c, s in face_ops(f): ch[y][x:x + len(c)] = c; st[y][x:x + len(c)] = s
    return ch, st
SG = {}
def sg(sv, dark):
    k = (sv, dark); v = SG.get(k)
    if v is None:
        if dark: sv = volume.faint(sv)
        v = SG[k] = sgr(sv)
    return v
TFD = [None]
def tty_write(s):
    b = s.encode()
    for _ in range(2):
        try:
            if TFD[0] is None: TFD[0] = os.open(TTY, os.O_WRONLY | os.O_APPEND | os.O_NOCTTY)
            os.write(TFD[0], b); return
        except OSError:
            try: os.close(TFD[0])
            except Exception: pass
            TFD[0] = None
PREV = [None]                                              # the grid on the screen; None = unknown, write every cell
def draw(ch, st):
    """Write only what differs from the screen: runs with a cursor move, a style only where it changes, ONE write; returns the bytes."""
    cols, rows = S['cols'], S['rows']; dark = S['dark']; pch, pst = PREV[0] or (None, None); full = pch is None
    out = ['\033[?25l']; cur = None
    for y in range(rows):
        a = ch[y]; s = st[y]
        if not full and a == pch[y] and s == pst[y]: continue
        pa = None if full else pch[y]; ps = None if full else pst[y]
        end = cols - 1 if y == rows - 1 else cols            # never write the last cell: no scroll
        x = 0
        while x < end:
            if not full and a[x] == pa[x] and s[x] == ps[x]: x += 1; continue
            x0 = x; last = x; x += 1
            while x < end and x - last <= MERGE:
                if full or a[x] != pa[x] or s[x] != ps[x]: last = x
                x += 1
            out.append('\033[%d;%dH' % (y + 1, x0 + 1))
            for k in range(x0, last + 1):
                sv = s[k]
                if sv != cur: out.append(sg(sv, dark)); cur = sv
                out.append(a[k])
            x = last + 1
    PREV[0] = (ch, st)
    data = ''.join(out); tty_write(data); return len(data)

# ---------- touch: raw evdev, native portrait panel mapped through the console rotation and the 8x16 cell
def touch_dev():
    for b in open('/proc/bus/input/devices').read().split('\n\n'):
        if TOUCH_NAME in b:
            for t in b.split():
                if t.startswith('event'): return '/dev/input/' + t
def absrange(fd, code):
    buf = bytearray(24); fcntl.ioctl(fd, 0x80184540 + code, buf)
    v, mn, mx = struct.unpack('iiiiii', bytes(buf))[:3]; return mn, mx
def to_px(tx, ty, W, H):                                    # panel point -> console px (u right, v down) for the rotation in force
    rot = S['rot']; fx, fy = tx / W, ty / H; cols, rows = S['cols'], S['rows']
    if rot == 0: u, v = fx, fy
    elif rot == 2: u, v = 1 - fx, 1 - fy
    elif rot == 1: u, v = fy, 1 - fx
    else: u, v = 1 - fy, fx
    return u * cols * CELL_W, v * rows * CELL_H
def touch_thread():
    path = touch_dev()
    if not path: log('touch: no device'); return
    fd = os.open(path, os.O_RDONLY)
    (x0, x1), (y0, y1) = absrange(fd, 0x35), absrange(fd, 0x36)
    W, H = max(1, x1 - x0), max(1, y1 - y0)
    log('touch', path, 'range', x1, y1)
    slot = 0; fing = {}; prev = {}; start = {}; t_down = {}; pdist = None
    while True:
        data = os.read(fd, 24 * 64)
        for o in range(0, len(data) - 23, 24):
            _, _, typ, code, val = struct.unpack('llHHi', data[o:o+24])
            if typ == 3:
                if code == 0x2f: slot = val
                elif code == 0x39:
                    if val < 0:
                        fing.pop(slot, None)
                        if slot in start:
                            u, v = prev.get(slot, (0, 0)); a, b = start.pop(slot)
                            if abs(u-a) + abs(v-b) <= DRAG_PX and time.time() - t_down.get(slot, 0) < 0.5 and len(fing) == 0:
                                row = int(v // CELL_H); col = int(u // CELL_W)
                                touch_tap(u, v)
                                log('tap', col, row)
                        prev.pop(slot, None); pdist = None
                    else: fing[slot] = fing.get(slot, [0, 0]); t_down[slot] = time.time()
                elif code == 0x35: fing.setdefault(slot, [0, 0])[0] = val - x0
                elif code == 0x36: fing.setdefault(slot, [0, 0])[1] = val - y0
            elif typ == 0 and code == 0:                    # SYN_REPORT: apply the new positions
                pts = {s: to_px(f[0], f[1], W, H) for s, f in fing.items()}
                touch_report(pts)
                for s, p in pts.items():
                    if s not in start: start[s] = p
                if len(pts) == 1:
                    (s, p), = pts.items()
                    if s in prev and not (face_hit(*start[s]) and abs(p[0] - start[s][0]) + abs(p[1] - start[s][1]) <= DRAG_PX): turn(*roll_drag(p[0] - prev[s][0], p[1] - prev[s][1])); S['dirty'] = True   # a poke on the face does not turn the graph
                elif len(pts) >= 2:
                    (a, b) = list(pts.values())[:2]; d = math.hypot(a[0]-b[0], a[1]-b[1])
                    if pdist: zoomby(d / pdist); S['dirty'] = True
                    pdist = d
                prev.update(pts)
threading.Thread(target=touch_thread, daemon=True).start()
if TOUCH_TEST: threading.Thread(target=touch_test, daemon=True).start()

# ---------- the loop: a fixed tick (monotonic); a late tick is skipped, not drawn late
# ---------- parallax: the change of the accelerometer from its resting value, as a shift of the graph layer (it only reads: it never turns the console)
TEST_PAR = '--test-parallax' in sys.argv                      # a test run: a synthetic sway is added to the readings, so the cost can be measured with the device still
UPAXES = {3: (0, 1.0, 1, 1.0), 1: (0, -1.0, 1, -1.0), 2: (1, 1.0, 0, -1.0), 0: (1, -1.0, 0, 1.0)}   # console rot: (up axis, its sign, right axis, its sign): up is what the verified orientation rule says; right = up x (the screen normal, taken as the sensor's -z: a guess PAR_FLIP undoes)
PAR = {'rest': None, 'fast': None, 't': None, 'cur': (0.0, 0.0), 'q': (0.0, 0.0), 'tc': 0, 'max': 0.0}
def par_reset():
    PAR.update(rest=None, fast=None, t=None, cur=(0.0, 0.0), q=(0.0, 0.0))
def par_tick(tm):
    PAR['tc'] += 1
    if PAR['tc'] % PAR_EVERY: return
    x, y = accel_xy()
    if x is None or y is None: return
    if TEST_PAR: x += 4.0 * math.sin(tm * 2.1); y += 3.0 * math.sin(tm * 1.3)
    dt = 0.0 if PAR['t'] is None else min(tm - PAR['t'], 1.0); PAR['t'] = tm
    v = (x, y)
    if PAR['rest'] is None: PAR['rest'] = v; PAR['fast'] = v
    af = 1 - math.exp(-dt / PAR_TAU_FAST) if dt else 1.0; ar = 1 - math.exp(-dt / PAR_TAU_REST) if dt else 1.0
    PAR['fast'] = tuple(f + (c - f) * af for f, c in zip(PAR['fast'], v)); PAR['rest'] = tuple(r + (f - r) * ar for r, f in zip(PAR['rest'], PAR['fast']))
    dev = [f - r for f, r in zip(PAR['fast'], PAR['rest'])]
    dev = [0.0 if abs(d) < PAR_DEAD else d - math.copysign(PAR_DEAD, d) for d in dev]
    ua, us, ra, rs = UPAXES[S['rot']]
    sh = dev[ra] * rs; su = dev[ua] * us                        # the change along the screen's right and up
    tx = max(-PAR_MAX, min(PAR_MAX, -PAR_GAIN * sh * PAR_FLIP)); ty = max(-PAR_MAX / 2, min(PAR_MAX / 2, PAR_GAIN * su * PAR_FLIP / 2))   # near nodes move away from the raised side
    cx, cy = PAR['cur']; cx += (tx - cx) * PAR_EASE; cy += (ty - cy) * PAR_EASE; PAR['cur'] = (cx, cy)
    PAR['max'] = max(PAR['max'], abs(cx))
    q = (round(cx / PAR_STEP) * PAR_STEP, round(cy / PAR_STEP) * PAR_STEP)
    if q != PAR['q']: PAR['q'] = q; S['dirty'] = True
# ---------- the roll (ROLL.md): the head hangs from gravity and the graph stays where it is in the room; the screen itself still turns by the console's rotation, at once
# ONE number says how far the room is turned from the screen: phi = the angle of the accelerometer's in-plane vector from the screen's up (clockwise on the screen = positive). It is taken from a smoothed vector in the SENSOR's axes,
# so it is continuous through a change of the screen's orientation except for the frame change itself (+-90 or 180, which the head's state is shifted by, and the graph's phi shows by itself).
ROLL_FLIP = -1.0         # the sign of the roll: -1.0 reverses it (it follows the accelerometer's handedness, the same unverified guess as PAR_FLIP: the first thing to judge by turning the device)
ROLL_K, ROLL_C = 55.0, 5.5    # proposal: the head's spring (1/s^2) and damping (1/s): about 1.2 Hz, damping ratio 0.37: a fall of 90 degrees settles in about 1.4 s through one overshoot of about a quarter
ROLL_DEAD = 8.0         # proposal: degrees of tilt the head ignores (the sensor's whole-unit steps and a device resting a little off level must not tilt it)
ROLL_G_TAU = 0.15       # proposal: s, the smoothing of the accelerometer's vector: the graph follows the room with this lag (the head's own spring comes on top)
ROLL_G_STEP = 0.5       # proposal: degrees, the graph's roll is applied in these steps (the layer is drawn again when it moves a step)
ROLL_G_FPS = 20.0       # proposal: the graph layer is redrawn for its roll at most this often (a redraw of the layer is about 10 ms on a quiet box, 40 and more when the box is busy)
ROLL_FLAT_LO, ROLL_FLAT_HI = 2.0, 4.0    # proposal: raw units of the in-plane pull (about 10 is one g): below LO the device lies flat and says nothing about the room (the graph holds, the head's target is 0), above HI it is trusted
ROLL_SWING = 0.3        # proposal: the lock's and the arms' swing feel the head's roll rate as this share of a yaw rate
ROLL_STARTLE = 0.8      # proposal: how far the brows lift (0..1) at a displacement of ROLL_STARTLE_FULL degrees from the head's target
ROLL_STARTLE_FULL = 45.0
ROLL_LINE_S = 2.2       # proposal: s the character's roll line stays in the subtitle row after a flip
ROLL_FALL_FPS = 15.0    # proposal: while the head moves faster than ROLL_FALL_DPS the face is drawn at most this often (a table and a face per frame is more than a frame's budget)
ROLL_FALL_DPS = 30.0
ROLL_TEST = '--test-roll' in sys.argv     # a test run: the roll's state is logged ten times a second (check_roll.py)
ROLL = {'sx': None, 'sy': None, 't': None, 'beta': 0.0, 'phi': 0.0, 'w': 0.0, 'head': 0.0, 'hv': 0.0, 'hq': 0, 'hq_t': -9.0, 'g': 0.0, 'gq': 0.0, 'fall': 0.0, 'g_t': -9.0, 'line': None, 'line_until': 0.0, 'n': 0, 'logt': 0.0, 'flips': 0}
def wrap180(a): return (a + 180.0) % 360.0 - 180.0
def screen_up_deg(rot):
    """the angle (sensor-plane degrees) of the screen's up for the console rotation `rot`: what UPAXES says (rot 3 up = +x, rot 2 up = +y, rot 1 up = -x, rot 0 up = -y)"""
    ua, us, _, _ = UPAXES[rot]
    return math.degrees(math.atan2(us if ua == 1 else 0.0, us if ua == 0 else 0.0))
def roll_flip(old, new, tm):
    """the screen turned from console rotation `old` to `new`: the head keeps its place in the room (its roll is shifted by the frame change: +-90 or 180), looks straight, and starts to fall to its target"""
    R = ROLL; d = wrap180(ROLL_FLIP * (screen_up_deg(old) - screen_up_deg(new)))
    R['head'] = wrap180(R['head'] + d); HEAD['yaw'] = HEAD['pitch'] = 0.0; R['hq_t'] = R['g_t'] = -9.0; R['flips'] += 1      # (the new frame's first frame takes its graph roll and head roll at once)
    try: lines = (json.load(open(faceparam.CHAR_FILE)).get(boops_voice()) or {}).get('roll_lines') or ['...whoa.']
    except Exception as e: log('roll: characters.json not read:', e); lines = ['...whoa.']        # (a half-written file: the fallback line)
    R['line'] = lines[R['n'] % len(lines)]; R['n'] += 1; R['line_until'] = tm + ROLL_LINE_S
    if ROLL_TEST: log('roll flip', old, '->', new, 'frame shift %.1f' % d, 'head now %.1f' % R['head'], 'line', R['line'])
def roll_fail(what):
    """an exception in the roll path: the traceback is logged (at most every 5 s), the roll goes back to 0 (head upright, graph unrolled) and the screen is drawn again; the loop goes on"""
    import traceback
    R = ROLL
    if time.monotonic() - R.get('err_t', -99.0) >= 5.0: R['err_t'] = time.monotonic(); log('roll fault in', what); traceback.print_exc(file=sys.stdout); sys.stdout.flush()
    R.update(head=0.0, hv=0.0, hq=0, g=0.0, gq=0.0, fall=0.0, line=None); S['dirty'] = True; MOOD['pose'] = None
def roll_tick(tm):
    try: _roll_tick(tm)
    except Exception: roll_fail('roll_tick')
def _roll_tick(tm):
    """once a tick: the room's angle from the accelerometer, the graph's roll, and the head's spring"""
    R = ROLL
    if ROLL_TEST:                                                          # test hooks (check_roll.py): a toast to show, and a fault to raise
        t = D + '/roll_test_toast.txt'
        if os.path.exists(t): txt = open(t).read().strip(); os.remove(t); toast_show(txt, tm)
        if os.path.exists(D + '/roll_test_fault'): os.remove(D + '/roll_test_fault'); raise RuntimeError('roll fault test')
    dt = min(0.25, tm - R['t']) if R['t'] is not None else PERIOD; R['t'] = tm
    x, y = accel_xy()
    if x is None or y is None: return
    if R['sx'] is None: R['sx'], R['sy'] = x, y
    a = 1 - math.exp(-dt / ROLL_G_TAU); R['sx'] += (x - R['sx']) * a; R['sy'] += (y - R['sy']) * a
    mag = math.hypot(R['sx'], R['sy'])
    if mag >= ROLL_FLAT_LO: R['beta'] = math.degrees(math.atan2(R['sy'], R['sx']))      # a device lying flat holds the last angle
    R['w'] = max(0.0, min(1.0, (mag - ROLL_FLAT_LO) / (ROLL_FLAT_HI - ROLL_FLAT_LO)))
    phi = wrap180(ROLL_FLIP * (R['beta'] - screen_up_deg(S['rot']))); R['phi'] = phi; R['g'] = phi
    gq = round(phi / ROLL_G_STEP) * ROLL_G_STEP
    if gq != R['gq'] and tm - R['g_t'] >= 1.0 / ROLL_G_FPS: R['gq'] = gq; R['g_t'] = tm; S['dirty'] = True
    tgt = R['w'] * math.copysign(max(0.0, abs(phi) - ROLL_DEAD), phi)               # the head's target: hang from gravity, with a dead zone; a flat device = upright
    n = max(1, int(math.ceil(dt * 60.0))); h = dt / n
    for _ in range(n):
        R['hv'] += (ROLL_K * (tgt - R['head']) - ROLL_C * R['hv']) * h; R['head'] += R['hv'] * h
    R['head'] = wrap180(R['head'])
    if abs(R['head'] - tgt) < 0.05 and abs(R['hv']) < 0.5: R['head'] = tgt; R['hv'] = 0.0
    R['fall'] = min(1.0, abs(R['head'] - tgt) / ROLL_STARTLE_FULL)
    hq = int(round(R['head'] / headrender.ROLL_STEP))
    if hq != R['hq'] and (abs(R['hv']) < ROLL_FALL_DPS or tm - R['hq_t'] >= 1.0 / ROLL_FALL_FPS): R['hq'] = hq; R['hq_t'] = tm
    if R['line'] is not None and tm >= R['line_until']: R['line'] = None; S['dirty'] = True
    if ROLL_TEST and tm - R['logt'] >= 0.1:
        R['logt'] = tm; log('roll t %.2f rot %d head %.2f hv %.1f hq %d g %.3f gq %.1f phi %.3f tgt %.2f fall %.2f plh %s' % (tm, S['rot'], R['head'], R['hv'], R['hq'], R['g'], R['gq'], phi, tgt, R['fall'], '%d,%d,%d' % S.get('plh', (0, 0, 0))))
def roll_drag(dx, dy):
    """a drag in screen px as the graph's own (before its roll): the finger stays under the graph it moves"""
    g = math.radians(ROLL['gq'])
    if not g: return dx, dy
    c, s = math.cos(g), math.sin(g); return dx * c + dy * s, -dx * s + dy * c
# ---------- activity: REAL activity pulses on the graph's nodes, and the gaze follows it when nobody touches (the operator: "without touch Memo should be looking at active changes on the graph")
# activity.json = {"at": epoch s, "window_s": 1, "rows": [{"kind": "getter"|"setter"|"write", "eid": "Chat:main", "prop": "...", "n": 3}]}: what the FUTURE feed writes once a second
# (the seat's GET /ui/fieldvm/activity rows of Activity:main and the /writes feed). NOTHING real feeds it yet; activity_demo.py writes FAKE data to have a look.
# A row's eid is mapped to a node: (1) 'id': the exact id, with or without its ns:: prefix; (2) 'owner': the nearest owner prefix (the ':'-segments dropped from the right);
# (3) 'class': the heaviest node of its class; else it is not drawn (counted, logged every ACT_LOG_EVERY s). ACT['last'] (monotonic) and ACT['last_epoch'] are the time of the last
# activity (any row), and act_idle(tm) the seconds since: other code (the head turn) reads those.
ACT_FILE = os.environ.get('FACE_ACTIVITY_FILE', D + '/activity.json')   # (the env override is for test runs only)
ACT_POLL = 1.0          # proposal: the file is read this often (s)
ACT_STALE = 5.0         # proposal: an activity.json whose `at` is older than this many s is ignored
ACT_DECAY = 1.0         # proposal: a pulse fades out over this many s
ACT_GETTER = 0.45       # proposal: the start strength of a getter's glow (0..1)
ACT_SETTER = 0.8        # proposal: ... of a setter's flash (brighter than a getter)
ACT_WRITE = 1.0         # proposal: ... of a write's flash
ACT_N_GAIN = 0.05       # proposal: strength grows by this per extra run in the row (capped at 1)
ACT_TRAVEL_S = 0.5      # proposal: a write's pulse runs from the owner node to the written one in this many s
ACT_GAZE_MEM = 2.0      # proposal: the eyes still count a pulse as 'recent' for this many s (linear fade of its weight)
ACT_GAZE_SPAN = 0.25    # proposal: a pulse this share of the screen side away from the eyes turns them all the way (as the touch gaze)
ACT_GAZE_TAU = 0.2      # proposal: seconds in which the eyes turn toward a pulse
ACT_GAZE_OUT_TAU = 0.8  # proposal: seconds in which the eyes return to the mood's own look
ACT_DWELL = 0.6         # proposal: the eyes stay on a target at least this long before they switch (no darting)
ACT_IDLE = 4.0          # proposal: this many s without any pulse and the eyes go back to the mood's look
ACT_LOG_EVERY = 10.0    # the mapping counts are logged this often (s)
ACT_TEST = '--test-activity' in sys.argv   # a scripted activity sequence instead of the file (a test run only)
ACT = {'read': -9.0, 'at': None, 'pulses': {}, 'gz': {}, 'travel': [], 'last': None, 'last_epoch': None, 'prev_vis': False, 'rules': {'id': 0, 'owner': 0, 'class': 0, 'none': 0},
       'logt': 0.0, 'g': {'t': 0.0, 'w': 0.0, 'gx': 0.0, 'gy': 0.0}, 'tgt': None, 'tgt_t': 0.0, 'seq': 0, 'tlog': 0.0}
ALIAS = {}
for _i, _n in enumerate(NODES):
    for _a in {_n['k'], _n['k'].split('::', 1)[-1]}:
        if _a not in ALIAS or MASS[_i] > MASS[ALIAS[_a]]: ALIAS[_a] = _i
BYCLS = {}
for _i, _n in enumerate(NODES):
    if _n['cls'] not in BYCLS or MASS[_i] > MASS[BYCLS[_n['cls']]]: BYCLS[_n['cls']] = _i
OWNER = {}                                                   # node -> (the edge, its owner) where the node is the owned end
for (_a, _b), _c in CHILD.items(): OWNER.setdefault(_c, ((_a, _b), _b if _c == _a else _a))
def act_node(eid):
    """eid -> (node index, rule) with rule 'id' | 'owner' | 'class', or (None, 'none')."""
    s = str(eid or ''); cands = [s, s.split('::', 1)[-1]]
    for c in cands:
        if c in ALIAS: return ALIAS[c], 'id'
    for c in cands:
        while ':' in c:
            c = c.rsplit(':', 1)[0]
            if c in ALIAS: return ALIAS[c], 'owner'
    c = cands[1].split(':', 1)[0]
    if c in BYCLS: return BYCLS[c], 'class'
    return None, 'none'
def act_idle(tm): return None if ACT['last'] is None else tm - ACT['last']
def act_rows(tm):
    """The rows of this second: the file's (or the test's scripted ones); None when there is nothing new."""
    A = ACT
    if ACT_TEST:
        A['seq'] += 1; r = random.Random(A['seq']); kinds = ['write', 'setter', 'getter', 'setter', 'write', 'getter']
        if A['seq'] % 7 in (5, 6): return []                          # a quiet stretch
        rows = [{'kind': kinds[(A['seq'] + k) % 6], 'eid': NODES[r.randrange(N)]['k'], 'n': 1 + r.randrange(6)} for k in range(1 + r.randrange(3))]
        if A['seq'] % 9 == 0: rows.append({'kind': 'getter', 'eid': 'Nothing:known', 'n': 2})      # one that maps nowhere
        if A['seq'] % 5 == 0: rows.append({'kind': 'write', 'eid': NODES[r.randrange(N)]['k'] + ':extra:part', 'n': 1})   # one that maps to an owner
        return rows
    try:
        j = json.load(open(ACT_FILE))
        at = float(j['at']); rows = j.get('rows') or []
    except Exception: return None
    if at == A['at'] or time.time() - at > ACT_STALE: return None
    A['at'] = at
    return rows if isinstance(rows, list) else None
def act_read(tm):
    A = ACT; rows = act_rows(tm)
    if rows is None: return
    if rows: A['last'] = tm; A['last_epoch'] = time.time()
    for r in rows:
        try: kind = r.get('kind'); n = max(1, int(r.get('n') or 1))
        except Exception: continue
        i, rule = act_node(r.get('eid')); A['rules'][rule] += 1
        if i is None: continue
        base = ACT_WRITE if kind == 'write' else (ACT_SETTER if kind == 'setter' else ACT_GETTER)
        s = min(1.0, base + ACT_N_GAIN * (n - 1)); p = A['pulses'].get(i); now = p[1] * max(0.0, 1 - (tm - p[0]) / ACT_DECAY) if p else 0.0
        A['pulses'][i] = [tm, max(s, now)]
        g = A['gz'].get(i); gn = g[1] * max(0.0, 1 - (tm - g[0]) / ACT_GAZE_MEM) if g else 0.0
        A['gz'][i] = [tm, max(s, gn)]
        if kind == 'write' and i in OWNER: A['travel'].append((i, tm))
def act_tick(tm):
    """Reads the activity this often and drops the faded; True while a pulse is on the screen (and once more when it has gone: the screen is redrawn)."""
    A = ACT
    if tm - A['read'] >= ACT_POLL: A['read'] = tm; act_read(tm)
    for i in [i for i, p in A['pulses'].items() if tm - p[0] >= ACT_DECAY]: del A['pulses'][i]
    for i in [i for i, p in A['gz'].items() if tm - p[0] >= ACT_GAZE_MEM]: del A['gz'][i]
    A['travel'] = [t for t in A['travel'] if tm - t[1] < ACT_TRAVEL_S]
    if tm - A['logt'] >= ACT_LOG_EVERY:
        A['logt'] = tm; ru = A['rules']
        if sum(ru.values()): log('activity rows: id %d owner %d class %d unmapped %d' % (ru['id'], ru['owner'], ru['class'], ru['none'])); A['rules'] = {'id': 0, 'owner': 0, 'class': 0, 'none': 0}
    vis = bool(A['pulses'] or A['travel']); was = A['prev_vis']; A['prev_vis'] = vis
    return vis or was
def act_overlay(g):
    """The pulses on a frame's grids (a node flashes, a write's pulse runs along the edge from its owner); real activity only. Returns the grids."""
    ch, st = g; A = ACT; pr = S.get('pr'); ec = S.get('ec')
    if pr is None or not (A['pulses'] or A['travel']): return ch, st
    tm = time.monotonic(); rows = S['rows']
    for i, i_t in A['travel']:
        edge, own = OWNER[i]; cl = ec.get(edge) if ec else None
        if not cl: continue
        cl = cl if edge[0] == own else cl[::-1]                 # from the owner's end to the written node
        k = int((tm - i_t) / ACT_TRAVEL_S * (len(cl) - 1))
        for d, c in ((0, '*'), (1, '+'), (2, '+')):
            if 0 <= k - d < len(cl):
                x, y = cl[k - d]
                if 1 <= y < rows - 3 and 0 <= x < S['cols'] and ch[y][x] == '.' and st[y][x] >= 100: ch[y][x] = c; st[y][x] = 9 if d == 0 else 100 + SLOT[i]
    for i, (t0, s) in A['pulses'].items():
        v = s * max(0.0, 1 - (tm - t0) / ACT_DECAY); x, y = pr[i][0], pr[i][1]
        if v > 0 and 1 <= y < rows - 3 and 0 <= x < S['cols']:
            if v > 0.66: ch[y][x] = '@'; st[y][x] = 9
            else: ch[y][x] = 'O'; st[y][x] = 100 + SLOT[i]
    return ch, st
def act_gaze(tm, tg, pk):
    """The eyes toward the strongest recent pulse when nobody touches: {'active', 'w', 'gx', 'gy'}; the touch and a poke line's look come first."""
    A = ACT; g = A['g']; lens = S.get('lens'); fa = S.get('faces'); pr = S.get('pr')
    dt = min(0.25, tm - g['t']) if g['t'] else PERIOD; g['t'] = tm
    off = {'active': False, 'w': 0.0, 'gx': 0.0, 'gy': 0.0}
    if lens is None or fa is None or pr is None: return off
    sc = {i: v[1] * max(0.0, 1 - (tm - v[0]) / ACT_GAZE_MEM) for i, v in A['gz'].items()}
    best = max(sc, key=sc.get) if sc and max(sc.values()) > 0 else None
    if best is None: A['tgt'] = None
    elif A['tgt'] is None or A['tgt'] not in sc: A['tgt'] = best; A['tgt_t'] = tm
    elif best != A['tgt'] and tm - A['tgt_t'] >= ACT_DWELL: A['tgt'] = best; A['tgt_t'] = tm      # no darting: a target is kept for ACT_DWELL
    recent = A['last'] is not None and tm - A['last'] < ACT_IDLE
    tgt = 1.0 if A['tgt'] is not None and recent else 0.0
    g['w'] += (tgt - g['w']) * (1 - math.exp(-dt / (ACT_GAZE_TAU if tgt > g['w'] else ACT_GAZE_OUT_TAU)))
    if g['w'] < 0.01 and tgt == 0.0: g['w'] = 0.0
    if A['tgt'] is not None:
        px, py = pr[A['tgt']][0] * CELL_W, pr[A['tgt']][1] * CELL_H; ex = lens[0]; ey = lens[1] - 0.14 * fa['fh'] / 2 * CELL_H     # the eye line, as the touch gaze
        g['gx'] = max(-1.0, min(1.0, (px - ex) / (S['cols'] * CELL_W * ACT_GAZE_SPAN))); g['gy'] = max(-1.0, min(1.0, (py - ey) / (S['rows'] * CELL_H * ACT_GAZE_SPAN)))
    w = g['w'] * (1 - tg['w']) * (1 - pk['w'])
    if ACT_TEST and tm - A['tlog'] >= 1.0: A['tlog'] = tm; log('activity gaze w %.2f gx %.2f gy %.2f tgt %s pulses %d idle %s' % (w, g['gx'], g['gy'], A['tgt'], len(A['pulses']), None if act_idle(tm) is None else round(act_idle(tm), 1)))
    return {'active': w > 0.01, 'w': w, 'gx': g['gx'], 'gy': g['gy']}
GAG = gag.Gag(globals())
FLIP = flip.Flip(globals())
SUB = D + '/subtitle.txt'
if not os.path.exists(SUB): open(SUB, 'w').write('I am here. Touch to turn the field.\n')
os.makedirs(IN, exist_ok=True)
if not os.path.exists(IN + '/status.txt'): open(IN + '/status.txt', 'w').write('memo: idle\n')
cur = None; dark = False; last = -POLL; lastbar = -BAR_POLL; lastsub = -SUB_POLL; sub = ''; fstart = 0.0; lastf = -1
tc = 0; nxt = time.monotonic(); rep = nxt; st_ms = []; st_b = []; st_ticks = 0; st_drop = 0
log('start accel', acc, 'als', als, 'fps', FPS)
while True:
    tm = time.monotonic()
    if tm - last >= POLL:
        last = tm; new = orient(cur)
        if new != cur:
            log('orientation', new)
            if new:
                if cur and cur[1] != new[1]: roll_flip(cur[1], new[1], tm)
                S['kind'] = new[0]; S['faces'] = FACES[new[0]]; S['cols'] = S['faces']['cols']; S['rows'] = S['faces']['rows']; S['rot'] = new[1]
                settty('\033[0m\033[2J\033[?25l\033[?7l'); open(ROT, 'w').write(str(new[1])); settty('\033[0m\033[2J\033[?25l\033[?7l'); palette_set(); DISP.clear()
                fit_scale(); lens_set(); par_reset(); MOOD['pose'] = None; MOOD['sent'] = None; PREV[0] = None; fstart = tm; lastf = -1; S['dirty'] = True
            cur = new
        lx = rd(als + '/in_illuminance_raw') if als else None       # (no light sensor: the face is drawn all the same)
        if lx is not None:
            nd = True if lx < DARK_BELOW else (False if lx > LIGHT_ABOVE else dark)
            if nd != dark: log('dark' if nd else 'light', lx); dark = nd; PREV[0] = None; S['dirty'] = True
    if (VOL.shown_at is not None and 0 <= tm - VOL.shown_at <= volume.BAR_S + 0.3) or MIC['pend'] is not None or TOUCH['down']: S['dirty'] = True      # the bar and the button's feedback come and go on their own times
    if tm - lastbar >= BAR_POLL:
        lastbar = tm; b = bar_read()
        if b != S['bar']: S['bar'] = b; S['dirty'] = True
    if tm - lastsub >= SUB_POLL:
        lastsub = tm
        mm = mute.read_muted(MIC_FILE, time.time())
        if mm != MIC['muted']: MIC['muted'] = mm; S['dirty'] = True
        try: ns = open(SUB).read().strip().split('\n')[0]
        except Exception: ns = ''
        if ns != sub: sub = ns; S['dirty'] = True
    if S['faces'] is not None:
        dd = volume.dim(VOL.level(), dark)                       # the faint step: the room is dark OR the volume is low, one step (docs/console-face.md 5w)
        if dd != S['dark']: PREV[0] = None; S['dirty'] = True
        S['dark'] = dd; tc += 1; t0 = time.monotonic()
        par_tick(tm); roll_tick(tm)
        if poke_tick(tm): S['dirty'] = True
        tt = toast_tick(tm); ap = act_tick(tm)
        if heat > 0.0 and tc % STEP_EVERY == 0: step(); fit_scale(); S['dirty'] = True
        if S.get('moving'): S['dirty'] = True
        fq = S['faces']['seq']; fi = int((tm - fstart) * S['faces']['fps']) % len(fq)
        was = MOOD['on']; mo = mood_tick(tm) if 'bg' in S else False
        if was != MOOD['on']: lastf = -1; MOOD['changed'] = True
        if S['dirty'] or tt or ap or (MOOD['changed'] if mo else fi != lastf):
            if S['dirty'] or 'bg' not in S: S['dirty'] = False; build_bg(poke_sub(tm, sub))
            if mo and MOOD['rows'] is not None: MOOD['changed'] = False; nb = draw(*mute_overlay(toast_overlay(act_overlay(GAG.overlay(mood_grid(), tm)))))
            else: lastf = fi; nb = draw(*mute_overlay(toast_overlay(act_overlay(frame_grid(fq[fi])))))
            st_ms.append((time.monotonic() - t0) * 1000); st_b.append(nb)
        st_ticks += 1
    nxt += PERIOD; d = nxt - time.monotonic()
    if d > 0: time.sleep(d)
    elif -d > PERIOD: k = int(-d / PERIOD); st_drop += k; nxt += k * PERIOD       # behind: skip those ticks
    if time.monotonic() - rep >= REPORT and st_ms:
        el = time.monotonic() - rep; rep = time.monotonic()
        log('frames %.1f/s ticks %d dropped %d | ms mean %.1f max %.1f | bytes mean %d max %d | heat %.3f zoom %.2f' % (
            len(st_ms) / el, st_ticks, st_drop, sum(st_ms) / len(st_ms), max(st_ms), sum(st_b) / len(st_b), max(st_b), heat, cam['zoom']))
        st_ms = []; st_b = []; st_ticks = 0; st_drop = 0
