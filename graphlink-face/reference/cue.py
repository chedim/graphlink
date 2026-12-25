# SCRATCH: the cues of a head (docs/console-face.md 5j): the schema of a character's `cues`, the animations as offsets of the head, and the state that turns the seat's cue file into events.
# Pure logic: no I/O but the reading of the text it is handed. Every number is a PROPOSAL, not approved.
import json, math
CUE_NAMES = ("startup", "notify", "done", "error", "question", "thinking", "plugged", "unplugged", "low_battery", "idle")
ANIMS = {"nod": 600, "shake": 700, "tilt": 900, "bounce": 500, "blink": 400, "squash": 500, "spin-eyes": 1200, "shiver": 600, "pop": 400, "dance": 2400}      # name -> the default length, ms
KINDS = ("beep", "chirp", "noise", "tone", "formant", "seq", "builtin")
WAVES = ("square", "sine", "triangle"); BANDS = ("low", "band", "high"); ENVS = ("decay", "swell", "flat"); VOICES = ("bell", "hoot", "whistle"); VOWELS = ("m", "e", "o", "w", "a", "i", "u"); BUILTINS = ("meow", "flat", "zap", "done")
DANCE_HZ, DANCE_YAW_DEG, DANCE_PITCH_DEG = 1.5, 6.0, 3.0   # proposal: the dance's sways a second, its sway of the head (degrees of yaw) and its bounce (degrees of pitch)
HZ_LO, HZ_HI = 20, 7999          # a frequency the synth can make (its sample rate is 16,000: below half of it)
CUE_GAP_S = 2.0                  # proposal: a cue that arrives sooner than this after the last one played is dropped
MIN_LINE_S = 2.0                 # proposal: a cue's line is shown at least this long
def _num(x): return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)
def _hz(x, zero=False): return _num(x) and ((zero and x == 0) or HZ_LO <= x <= HZ_HI)
def validate_recipe(r, inner=False):
    """[the reasons a sound recipe is refused]; [] when it is valid"""
    if not isinstance(r, dict): return ["a recipe is an object, not %s" % type(r).__name__]
    k = r.get("kind"); e = []
    if k not in KINDS: return ["unknown kind %r (one of %s)" % (k, ", ".join(KINDS))]
    allowed = {"kind", "gain"} | {"beep": {"notes", "ms", "wave", "gap_ms"}, "chirp": {"f0", "f1", "ms", "wave"}, "noise": {"band", "ms", "env"}, "tone": {"voice", "hz", "ms"}, "formant": {"vowels", "hz", "ms", "breath", "sigh"}, "seq": {"parts", "gap_ms"}, "builtin": {"name", "level"}}[k]
    for key in r:
        if key not in allowed: e.append("%s: unknown key %r" % (k, key))
    if "gain" in r and not (_num(r["gain"]) and 0 < r["gain"] <= 1): e.append("gain is a number above 0 and at most 1")
    def ms(key="ms", need=True):
        if key in r:
            if not (_num(r[key]) and r[key] > 0 if key == "ms" else _num(r[key]) and r[key] >= 0): e.append("%s is a number of milliseconds above 0" % key if key == "ms" else "%s is a number of milliseconds, 0 or more" % key)
        elif need: e.append("%s needs %s" % (k, key))
    if k == "beep":
        n = r.get("notes")
        if not (isinstance(n, list) and n and all(_hz(x, True) for x in n)): e.append("notes is a list of frequencies (%d to %d Hz, 0 is a rest)" % (HZ_LO, HZ_HI))
        ms(); ms("gap_ms", False)
        if "wave" in r and r["wave"] not in WAVES: e.append("wave is one of %s" % ", ".join(WAVES))
    elif k == "chirp":
        for f in ("f0", "f1"):
            if not _hz(r.get(f)): e.append("%s is a frequency (%d to %d Hz)" % (f, HZ_LO, HZ_HI))
        ms()
        if "wave" in r and r["wave"] not in WAVES: e.append("wave is one of %s" % ", ".join(WAVES))
    elif k == "noise":
        if r.get("band") not in BANDS: e.append("band is one of %s" % ", ".join(BANDS))
        ms()
        if "env" in r and r["env"] not in ENVS: e.append("env is one of %s" % ", ".join(ENVS))
    elif k == "tone":
        if r.get("voice") not in VOICES: e.append("voice is one of %s" % ", ".join(VOICES))
        if not _hz(r.get("hz")): e.append("hz is a frequency (%d to %d Hz)" % (HZ_LO, HZ_HI))
        ms()
    elif k == "formant":
        v = r.get("vowels")
        if not (isinstance(v, list) and v and all(x in VOWELS for x in v)): e.append("vowels is a list of %s" % " ".join(VOWELS))
        h = r.get("hz")
        if not (isinstance(h, list) and h and all(_hz(x) for x in h)): e.append("hz is a list of pitches (%d to %d Hz), the voice goes from the first to the last" % (HZ_LO, HZ_HI))
        ms()
        if "breath" in r and not (_num(r["breath"]) and 0 <= r["breath"] <= 1): e.append("breath is a number from 0 to 1")
        if "sigh" in r and not isinstance(r["sigh"], bool): e.append("sigh is true or false")
    elif k == "seq":
        p = r.get("parts")
        if inner: e.append("a seq is not a part of a seq")
        if not (isinstance(p, list) and p): e.append("parts is a list of recipes")
        else:
            for i, x in enumerate(p):
                if isinstance(x, dict) and x.get("kind") == "seq": e.append("part %d: a seq is not a part of a seq" % i)
                else: e += ["part %d: %s" % (i, m) for m in validate_recipe(x, True)]
        ms("gap_ms", False)
    elif k == "builtin":
        if r.get("name") not in BUILTINS: e.append("name is one of %s" % ", ".join(BUILTINS))
        if "level" in r and not (_num(r["level"]) and 0 <= r["level"] <= 1): e.append("level is a number from 0 to 1")
    return e
def validate_cue(c):
    """[the reasons a cue ({sound, anim, line}) is refused]; [] when valid; each part is optional"""
    if not isinstance(c, dict): return ["a cue is an object, not %s" % type(c).__name__]
    e = ["unknown key %r (sound, anim, line)" % k for k in c if k not in ("sound", "anim", "line")]
    if "sound" in c: e += ["sound: " + m for m in validate_recipe(c["sound"])]
    if "anim" in c:
        a = c["anim"]
        if not isinstance(a, dict): e.append("anim is {\"name\": <one of %s>, \"ms\": <n>}" % ", ".join(ANIMS))
        else:
            if a.get("name") not in ANIMS: e.append("anim.name is one of %s" % ", ".join(ANIMS))
            if "ms" in a and not (_num(a["ms"]) and a["ms"] > 0): e.append("anim.ms is a number of milliseconds above 0")
            e += ["anim: unknown key %r" % k for k in a if k not in ("name", "ms")]
    if "line" in c and not isinstance(c["line"], str): e.append("line is text")
    return e
def validate_cues(cs):
    """[the reasons a character's `cues` are refused]: an unknown cue name, or a cue that is refused (named)"""
    if not isinstance(cs, dict): return ["cues is an object {<cue name>: {sound, anim, line}}"]
    e = []
    for n, c in cs.items():
        if n not in CUE_NAMES: e.append("%s: unknown cue name (one of %s)" % (n, ", ".join(CUE_NAMES))); continue
        e += ["%s: %s" % (n, m) for m in validate_cue(c)]
    return e
def _s(x): return math.sin(x)
def anim_at(name, t, ms=None):
    """the head's offsets t seconds into the animation `name` (ms long: its own length when None), or None before it begins and after it ends. Keys (all optional, absent = no offset): yaw, pitch (degrees),
    eyes (a factor of the openness), eyes_min (a floor of the openness), lh, lv (where the eyes look, added), mopen (a floor of the mouth), squash (the share of the width, 1 = none)"""
    if name not in ANIMS: return None
    ms = ANIMS[name] if ms is None else ms; T = ms / 1000.0
    if t < 0 or t >= T: return None
    u = t / T; pi = math.pi
    if name == "dance": w = _s(2 * pi * DANCE_HZ * t); return {"yaw": DANCE_YAW_DEG * w, "pitch": DANCE_PITCH_DEG * abs(w)}
    if name == "nod": return {"pitch": -12.0 * _s(pi * u)}
    if name == "shake": return {"yaw": 14.0 * _s(2 * pi * 3 * u) * (1.0 - u)}
    if name == "tilt": s = min(1.0, 2.2 * _s(pi * u)); return {"yaw": 10.0 * s, "pitch": -6.0 * s}
    if name == "bounce": return {"pitch": 6.0 * abs(_s(2 * pi * u))}
    if name == "blink": return {"eyes": abs(math.cos(2 * pi * u))}
    if name == "squash": return {"squash": 1.0 - 0.3 * _s(pi * u)}
    if name == "spin-eyes": return {"lh": 0.6 * math.cos(2 * pi * 2 * u), "lv": 0.6 * _s(2 * pi * 2 * u)}
    if name == "shiver": return {"yaw": 2.0 * _s(2 * pi * 20 * t) * _s(pi * u), "eyes": 1.0 - 0.15 * _s(pi * u)}
    if name == "pop": return {"eyes_min": min(1.0, 4.0 * _s(pi * u)), "mopen": 0.8 * _s(pi * u) ** 0.6, "pitch": 6.0 * _s(pi * u)}
class Cues:
    """the cues of the head that is shown: configure() with its `cues` (None = none), feed() with the text of face/cue.json and the time, then look(), line() and pop_events()"""
    def __init__(self): self.data = {}; self.seen = None; self.last = -1e9; self.cur = None; self.events = []
    def configure(self, cues):
        """only the cues that validate are kept (an invalid one in the data is skipped at run time, not raised)"""
        self.data = {n: c for n, c in cues.items() if n in CUE_NAMES and not validate_cue(c)} if isinstance(cues, dict) else {}
    def feed(self, text, tm):
        """the text of face/cue.json ({"cue", "at"}) read at tm: the first `at` seen (or an empty file) is the baseline and is not played; a new `at` plays the cue named"""
        try:
            if text is None or text.strip() == "":
                if self.seen is None: self.seen = 0
                return
            d = json.loads(text); at = d["at"]; name = d["cue"]
            if not (_num(at) and isinstance(name, str)): return
        except Exception: return
        if self.seen is None: self.seen = at; return
        if at == self.seen: return
        self.seen = at
        if name: self.play(name, tm)
    def play(self, name, tm):
        """play the cue `name` now if the head has it (and the gap since the last allows): True when it started"""
        return name in self.data and self.start(name, tm)
    def start(self, name, tm):
        if tm - self.last < CUE_GAP_S: return False
        c = self.data[name]; self.last = tm; a = c.get("anim") or {}
        import voice
        ams = (a.get("ms") or ANIMS[a["name"]]) if a else 0; sms = voice.recipe_ms(c["sound"]) if "sound" in c else 0
        self.cur = {"name": name, "t0": tm, "anim": a.get("name"), "ams": ams, "line": c.get("line"), "dur": max(ams, sms, MIN_LINE_S * 1000.0) / 1000.0}
        if "sound" in c: self.events.append(c["sound"])
        return True
    def look(self, tm):
        """the head's offsets now (anim_at) or None"""
        c = self.cur
        return anim_at(c["anim"], tm - c["t0"], c["ams"]) if c and c["anim"] else None
    def line(self, tm):
        """the subtitle of the cue while it lasts, or None"""
        c = self.cur
        return c["line"] if c and c["line"] and tm - c["t0"] < c["dur"] else None
    def pop_events(self): e = self.events; self.events = []; return e
