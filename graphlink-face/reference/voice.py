# SCRATCH: Butters' sounds (docs/console-face.md 5i): a small formant synthesiser of our own (no recorded sound, no download, no licence). An annoyed PERSON saying "meow", not a cat:
# a glottal buzz shaped by three vowel-formant filters through m - e - o - w, a falling sulky pitch, a breath sigh at the end; louder and longer the lower the charge. Plus a zap (a crunch and an electric buzz) and a satisfied hum.
# It will sound robotic. Every number is a PROPOSAL, not approved.
import math, os, re, sys, wave, struct, shutil, subprocess, json, hashlib
SR = 16000                  # proposal: samples per second
PEAK = 0.7                  # proposal: the highest sample, of 1.0: no clipping, no software gain beyond it (the volume is the system mixer's)
M_FORM = ((250, 110), (1000, 160), (2200, 220))     # proposal: (centre Hz, bandwidth Hz) of the three formants of m (a nasal murmur)
E_FORM = ((530, 70), (1840, 110), (2480, 160))      # ... of e
O_FORM = ((570, 80), (840, 90), (2410, 150))        # ... of o
W_FORM = ((300, 60), (610, 80), (2300, 150))        # ... of w
def level_for(pct): return max(0.0, min(1.0, (15.0 - pct) / 10.0))      # the loudness level 0..1 of a meow at a charge: 0 at 15%, 1 at 5% and below (the same ramp as the battery's)
class _Rnd:
    def __init__(self, seed): self.s = seed & 0x7fffffff
    def __call__(self):
        self.s = (self.s * 1103515245 + 12345) & 0x7fffffff; return self.s / 0x3fffffff - 1.0       # -1..1, the same every run
def _res(f, bw):
    c = -math.exp(-2.0 * math.pi * bw / SR); b = 2.0 * math.exp(-math.pi * bw / SR) * math.cos(2.0 * math.pi * f / SR); return 1.0 - b - c, b, c
def _lerp(a, b, t): return a + (b - a) * t
def _sm(a, b, x): t = max(0.0, min(1.0, (x - a) / (b - a))); return t * t * (3 - 2 * t)
def _core(n, f0, forms, amp, breath, seed):
    """n samples: a falling sawtooth glottal source (f0(i) Hz) with `breath` (0..1) of noise, through three resonators with formants forms(i), times amp(i)"""
    rnd = _Rnd(seed); ph = 0.0; y1 = [0.0] * 3; y2 = [0.0] * 3; co = None; out = []
    for i in range(n):
        if i % 32 == 0: co = [_res(f, bw) for f, bw in forms(i)]
        ph += f0(i) / SR; ph -= math.floor(ph)
        br = breath(i); x = (1.0 - 2.0 * ph) * (1.0 - br) + rnd() * br
        for j in range(3):
            a, b, c = co[j]; y = a * x + b * y1[j] + c * y2[j]; y2[j] = y1[j]; y1[j] = y; x = y
        out.append(x * amp(i))
    return out
def _norm(x, peak):
    m = max((abs(v) for v in x), default=0.0)
    return x if m == 0 else [v * peak / m for v in x]
def _synth(k, flat=False, peak=None):
    """one 'meow': k 0..1 (the louder and longer, the more exasperated)"""
    dur = 0.55 + 0.45 * k; n = int(round(dur * SR)); base = 130.0 + 60.0 * k if not flat else 118.0; fall = 0.0 if flat else 0.30 + 0.20 * k
    keys = [(0.06, M_FORM), (0.23, E_FORM), (0.48, O_FORM), (0.68, W_FORM), (0.74, W_FORM)]
    def forms(i):
        t = i / n
        for a in range(len(keys) - 1):
            if t <= keys[a + 1][0]: u = max(0.0, (t - keys[a][0]) / (keys[a + 1][0] - keys[a][0])); return [(_lerp(f1, f2, u), _lerp(b1, b2, u)) for (f1, b1), (f2, b2) in zip(keys[a][1], keys[a + 1][1])]
        return list(keys[-1][1])
    def f0(i):
        t = i / n; vib = 0.0 if flat else 0.015 * math.sin(2.0 * math.pi * 5.0 * i / SR)
        return base * (1.0 + 0.06 * math.sin(math.pi * min(1.0, t / 0.3)) * (0.0 if flat else 1.0) - fall * _sm(0.25, 0.74, t) + vib)
    def amp(i):
        t = i / n; a = min(1.0, i / (0.02 * SR))
        if t < 0.12: a *= 0.35 + 0.65 * _sm(0.06, 0.12, t)            # m: a quiet murmur
        if t > 0.62: a *= 1.0 - _sm(0.62, 0.74, t)                   # w: the voice fades into the sigh
        return 0.0 if t >= 0.74 else a
    def breath(i): return 0.10 if i / n < 0.74 else 1.0
    v = _core(n, f0, forms, amp, lambda i: 0.08, 11)
    # the sigh: breath noise through the o formants, decaying, the last quarter
    sg = _core(n, lambda i: 100.0, lambda i: O_FORM, lambda i: 0.0 if i / n < 0.70 else 0.5 * (1.0 - _sm(0.70, 1.0, i / n)) * _sm(0.70, 0.76, i / n), lambda i: 1.0, 5)
    x = [a + b * 0.6 for a, b in zip(v, sg)]
    return _norm(x, (0.25 + 0.45 * k) if peak is None else peak)
def meow(k): return _synth(max(0.0, min(1.0, k)))
def flat():
    """4% and below: '...meow. MEOW. Meow.' in one level voice: soft, loud, soft"""
    gap = [0.0] * int(0.18 * SR)
    return _synth(0.3, True, 0.25) + gap + _synth(1.0, True, PEAK) + gap + _synth(0.4, True, 0.3)
def zap():
    """a crunch (three bursts of filtered noise) and an electric buzz with crackles, 0.5 s"""
    n = int(0.5 * SR); rnd = _Rnd(7); x = [0.0] * n; prev = 0.0
    for i in range(n):
        t = i / SR; env = 0.0
        for c in (0.0, 0.07, 0.15): env += math.exp(-max(0.0, t - c) / 0.007) if t >= c else 0.0
        r = rnd(); hp = r - prev; prev = r
        buzz = (1.0 - 2.0 * ((t * 100.0) % 1.0)) * (0.45 + 0.25 * math.sin(2.0 * math.pi * 17.0 * t)) * math.exp(-t / 0.28)
        crack = 1.0 if abs(rnd()) > 0.992 else 0.0
        x[i] = 0.9 * hp * env + buzz + crack * 0.8 * math.exp(-t / 0.3)
    return _norm(x, 0.6)
def done():
    """a short satisfied 'mm-hm': two hummed notes, one rising and one falling, 0.45 s"""
    n = int(0.45 * SR)
    def f0(i):
        t = i / SR
        return 150.0 + 28.0 * _sm(0.0, 0.18, t) if t < 0.19 else 175.0 - 45.0 * _sm(0.23, 0.45, t)
    def amp(i):
        t = i / SR; a = min(1.0, i / (0.02 * SR)) * min(1.0, (n - i) / (0.05 * SR))
        return 0.0 if 0.19 <= t < 0.23 else a
    return _norm(_core(n, f0, lambda i: M_FORM, amp, lambda i: 0.05, 3), 0.45)
# ---- the recipes of a character's cues (docs/console-face.md 5j): beep, chirp, noise, tone, formant, seq and the builtin sounds of Butters (5i). Every number is a PROPOSAL, not approved.
A_FORM = ((730, 90), (1090, 110), (2440, 160)); I_FORM = ((270, 60), (2290, 100), (3010, 200)); U_FORM = ((300, 60), (870, 90), (2240, 150))
VOWEL_FORMS = {'m': M_FORM, 'e': E_FORM, 'o': O_FORM, 'w': W_FORM, 'a': A_FORM, 'i': I_FORM, 'u': U_FORM}
def _wave(kind, ph):
    if kind == 'sine': return math.sin(2.0 * math.pi * ph)
    if kind == 'triangle': return 4.0 * abs(ph - 0.5) - 1.0
    return 1.0 if ph < 0.5 else -1.0
def _ad(i, n, a=0.005, r=0.008): return max(0.0, min(1.0, i / (a * SR), (n - i) / (r * SR)))        # a click-free attack and release
def _ms(ms): return int(round(ms * SR / 1000.0))
def _r_beep(r):
    n = _ms(r['ms']); gap = _ms(r.get('gap_ms', 0)); w = r.get('wave', 'square'); out = []
    for j, f in enumerate(r['notes']):
        ph = 0.0
        for i in range(n):
            if f: ph += f / SR; ph -= math.floor(ph); out.append(_wave(w, ph) * _ad(i, n))
            else: out.append(0.0)
        if j < len(r['notes']) - 1: out += [0.0] * gap
    return out
def _r_chirp(r):
    n = _ms(r['ms']); w = r.get('wave', 'sine'); f0, f1 = r['f0'], r['f1']; ph = 0.0; out = []
    for i in range(n): ph += (f0 + (f1 - f0) * i / n) / SR; ph -= math.floor(ph); out.append(_wave(w, ph) * _ad(i, n))
    return out
def _r_noise(r):
    n = _ms(r['ms']); b = r['band']; env = r.get('env', 'decay'); rnd = _Rnd(21); lo = lo2 = prev = 0.0; out = []
    for i in range(n):
        x = rnd(); lo += 0.08 * (x - lo); lo2 += 0.5 * (x - lo2)
        y = lo * 3.0 if b == 'low' else (x - prev if b == 'high' else lo2 - lo); prev = x
        e = math.exp(-5.0 * i / n) if env == 'decay' else (math.sin(math.pi * i / n) if env == 'swell' else 1.0)
        out.append(y * e * _ad(i, n, 0.002, 0.005))
    return out
def _r_tone(r):
    n = _ms(r['ms']); hz = r['hz']; v = r['voice']; T = r['ms'] / 1000.0; out = [0.0] * n
    if v == 'bell':
        for ratio, a, tau in ((1.0, 1.0, 1.0), (2.76, 0.6, 0.7), (5.40, 0.35, 0.5), (8.93, 0.2, 0.35)):
            f = hz * ratio
            if f >= SR / 2 - 100: continue
            for i in range(n): out[i] += a * math.exp(-i / (SR * 0.45 * T * tau)) * math.sin(2.0 * math.pi * f * i / SR) * min(1.0, i / (0.003 * SR))
    elif v == 'hoot':
        ph = 0.0
        for i in range(n):
            t = i / n; ph += hz * (1.0 - 0.06 * t) / SR; ph -= math.floor(ph); e = math.sin(math.pi * min(1.0, t / 0.3) * 0.5) * (1.0 - _sm(0.65, 1.0, t))
            out[i] = e * (math.sin(2.0 * math.pi * ph) + 0.25 * math.sin(4.0 * math.pi * ph) + 0.08 * math.sin(6.0 * math.pi * ph))
    else:
        ph = 0.0
        for i in range(n):
            t = i / n; f = hz * (0.97 + 0.03 * _sm(0.0, 0.2, t)) * (1.0 + 0.012 * math.sin(2.0 * math.pi * 6.0 * i / SR)); ph += f / SR; ph -= math.floor(ph)
            out[i] = math.sin(2.0 * math.pi * ph) * _ad(i, n, 0.03, 0.08)
    return out
def _lerp_list(xs, p):
    """the value of the list xs at p in 0..1, the entries equally spaced"""
    if len(xs) == 1: return xs[0]
    q = max(0.0, min(1.0, p)) * (len(xs) - 1); j = min(int(q), len(xs) - 2); return _lerp(xs[j], xs[j + 1], q - j)
def _r_formant(r):
    n = _ms(r['ms']); sigh = bool(r.get('sigh')); nv = int(n * 0.74) if sigh else n; vs = [VOWEL_FORMS[x] for x in r['vowels']]; hz = r['hz']; br = r.get('breath', 0.08)
    def forms(i):
        if len(vs) == 1: return list(vs[0])
        q = max(0.0, min(1.0, i / max(1, nv))) * (len(vs) - 1); j = min(int(q), len(vs) - 2); u = q - j
        return [(_lerp(f1, f2, u), _lerp(b1, b2, u)) for (f1, b1), (f2, b2) in zip(vs[j], vs[j + 1])]
    def amp(i):
        a = min(1.0, i / (0.02 * SR)); return a * (1.0 - _sm(0.85, 1.0, i / max(1, nv)) if sigh else min(1.0, (nv - i) / (0.04 * SR)))
    v = _core(nv, lambda i: _lerp_list(hz, i / max(1, nv)), forms, amp, lambda i: br, 11)
    if not sigh: return v
    ns = n - nv; last = list(vs[-1])
    return v + [x * 0.6 for x in _core(ns, lambda i: 100.0, lambda i: last, lambda i: 0.5 * (1.0 - i / max(1, ns)) * min(1.0, i / (0.02 * SR)), lambda i: 1.0, 5)]
BUILTIN_MS = {'zap': 500, 'done': 450, 'flat': 2775}
def recipe_ms(r):
    """the length of a recipe in ms (without rendering it)"""
    k = r['kind']
    if k == 'beep': return len(r['notes']) * r['ms'] + (len(r['notes']) - 1) * r.get('gap_ms', 0)
    if k == 'seq': return sum(recipe_ms(p) for p in r['parts']) + (len(r['parts']) - 1) * r.get('gap_ms', 0)
    if k == 'builtin': return 550 + 450 * r.get('level', 0.5) if r['name'] == 'meow' else BUILTIN_MS[r['name']]
    return r['ms']
def render(r):
    """the samples of a recipe (a list of floats, the peak at most PEAK times the recipe's gain, the same every run); ValueError for an invalid recipe"""
    import cue
    err = cue.validate_recipe(r)
    if err: raise ValueError(err[0])
    k = r['kind']; g = r.get('gain', 1.0)
    if k == 'builtin':
        x = meow(r.get('level', 0.5)) if r['name'] == 'meow' else {'flat': flat, 'zap': zap, 'done': done}[r['name']](); return [v * g for v in x]
    if k == 'seq':
        out = []; gap = [0.0] * _ms(r.get('gap_ms', 0))
        for j, p in enumerate(r['parts']):
            out += render(p)
            if j < len(r['parts']) - 1: out += gap
        return [v * g for v in out]
    x = {'beep': _r_beep, 'chirp': _r_chirp, 'noise': _r_noise, 'tone': _r_tone, 'formant': _r_formant}[k](r)
    return _norm(x, PEAK * g)
def write_wav(path, pcm):
    w = wave.open(path, 'wb'); w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR)
    w.writeframes(b''.join(struct.pack('<h', int(max(-1.0, min(1.0, v)) * 32767)) for v in pcm)); w.close()
def pick_device(listing, env=None):
    """the playback device by NAME from the text of `aplay -l`: the first that is not HDMI or DisplayPort, one with 'Analog' in its name before any other, as 'plughw:<card>,<device>'; FACE_SOUND_DEVICE (a full device string) overrides; None when there is none (card numbers change between boots: none is written down)"""
    o = (os.environ if env is None else env).get('FACE_SOUND_DEVICE')
    if o: return o
    found = []
    for ln in (listing or '').splitlines():
        m = re.match(r'card (\d+): .*?, device (\d+): (.*)$', ln.strip())
        if m and not re.search(r'hdmi|displayport|display port', ln, re.I): found.append((0 if re.search(r'analog', ln, re.I) else 1, 'plughw:%s,%s' % (m.group(1), m.group(2))))
    return min(found, key=lambda x: x[0])[1] if found else None
class Speaker:
    """plays an event's wav through `aplay -D <the analog device>` (the system's own volume: no gain, the mixer is not touched), one at a time; renders a wav once into the cache folder; never raises; plays nothing unless FACE_SOUND=1 (or enabled=True), a sound device and aplay exist.
    The device is chosen once, at the first sound, by name (pick_device); with none it logs ONE line and stays silent; an aplay failure logs its error text once"""
    def __init__(self, cache=None, enabled=None, path=None, dev='/dev/snd', log=None, env=None, mute=None):
        self.cache = cache or os.path.join(os.path.dirname(os.path.abspath(__file__)), 'sounds_cache'); self.enabled = (os.environ.get('FACE_SOUND') == '1') if enabled is None else enabled
        self.path = path; self.dev = dev; self.proc = None; self.log = log or (lambda m: print(m, flush=True)); self.env = env; self.pcm = False; self.err = False; self.ap = None; self.mute = mute
    def _device(self, ap):
        if self.pcm is False:
            try: txt = subprocess.run([ap, '-l'], capture_output=True, text=True, timeout=5).stdout
            except Exception: txt = ''
            self.pcm = pick_device(txt, self.env)
            if self.pcm is None: self.log('no analog playback device')
        return self.pcm
    def _start(self, name, make):
        """plays the wav `name` (made once by make() into the cache) through aplay, one at a time; True when it was started; never raises"""
        try:
            if not self.enabled: return False
            if self.proc is not None:
                if self.proc.poll() is None: return False
                if self.proc.returncode != 0 and not self.err:
                    self.err = True; self.log('aplay failed (-D %s): %s' % (self.pcm, (self.proc.stderr.read() or b'').decode('utf-8', 'replace').strip()[:300]))
                self.proc = None
            ap = shutil.which('aplay', path=self.path)
            if not ap or not os.path.isdir(self.dev): return False
            dv = self._device(ap)
            if dv is None: return False
            f = os.path.join(self.cache, name)
            if not os.path.exists(f):
                os.makedirs(self.cache, exist_ok=True)
                write_wav(f + '.tmp', make()); os.replace(f + '.tmp', f)
            self.proc = subprocess.Popen([ap, '-q', '-D', dv, f], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            return True
        except Exception:
            return False
    def play(self, kind, level=0.0):
        """an event of Butters' battery (5i): meow at a level, flat, zap, done"""
        if kind not in ('meow', 'flat', 'zap', 'done'): return
        name = 'meow_%02d.wav' % int(round(max(0.0, min(1.0, level)) * 10)) if kind == 'meow' else kind + '.wav'
        self._start(name, lambda: meow(int(round(level * 10)) / 10.0) if kind == 'meow' else {'flat': flat, 'zap': zap, 'done': done}[kind]())
    def play_recipe(self, recipe):
        """a cue's sound (5j): a recipe played through aplay, unless the mute file is there; an invalid recipe plays nothing and raises nothing"""
        try:
            if self.mute and os.path.exists(self.mute): return False
            name = 'cue_' + hashlib.sha1(json.dumps(recipe, sort_keys=True).encode()).hexdigest()[:12] + '.wav'
            return self._start(name, lambda: render(recipe))
        except Exception:
            return False
