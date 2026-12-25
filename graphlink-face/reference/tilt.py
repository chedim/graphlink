# The screen's orientation from the accelerometer (docs/console-face.md 5s, "Going live"). Pure: the player reads the sensor, this decides.
DEFAULT = ('landscape', 3)   # proposal: what the screen is until the sensor says otherwise (the Legion Go is held landscape; this is the rotation the live seat found when it was picked up)
def decide(x, y, cur, ratio):
    """(kind, rotation) from the gravity components; a sensor with no dominant axis (the device lying flat) keeps `cur`, and with no `cur` yet (the first frame after a start) is DEFAULT: the face is never left undrawn waiting for a tilt"""
    x = x or 0; y = y or 0; kind = None
    if abs(x) > abs(y) * ratio: kind = 'landscape'
    elif abs(y) > abs(x) * ratio: kind = 'portrait'
    if kind is None: return cur if cur is not None else DEFAULT
    return (kind, (3 if x > 0 else 1) if kind == 'landscape' else (2 if y > 0 else 0))
