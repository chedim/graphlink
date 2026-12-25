# The mic button of the face (docs/console-face.md 5f "The microphone button"). Pure drawing and a hit box: it decides nothing. A bordered, padded box with a three-row microphone icon floats over the graph at the bottom
# left (drawn last, over whatever is under it); the whole box is the tap area. What it shows is `mic.json` ({"muted": <bool>, "at": <epoch>}, written by the seat), muted unless a fresh file says false. A tap inside the
# box is reported by the player as `kind: "mute"` in touch.json; the seat flips the microphone. Every number and glyph below is a PROPOSAL, not approved.
import json
LISTENING = ['  .-.  ', ' |   | ', ' | O | ', "  '-'  ", '   |   ']      # proposal: the microphone while it listens (5 rows by 7 columns: bigger, the operator 2026-12-25: 'still too small')
MUTED     = ['  .-.  ', ' |   | ', ' | X | ', "  '-'  ", '   |   ']      # proposal: the microphone while it is muted
BORDER = ('+', '-', '|')               # proposal: the corner, the horizontal and the vertical of the box
PAD_ROWS = 1        # proposal: blank rows above and below the icon (the operator's rule: at least one line)
PAD_COLS = 3        # proposal: blank columns at each side of the icon
MARGIN_COLS = 2     # proposal: cells between the left edge of the screen and the box
MARGIN_ROWS = 1     # proposal: rows between the bottom edge of the screen and the box
BORDER_PRESSED = ('#', '=', '#')   # proposal: the border while a finger is down inside the box
PENDING_S = 3.0     # proposal: s a tap's new state is shown before the file is believed again (the seat answers in well under a second)
STYLE = 2           # the console style of the box (normal; 1 is dim)
FRESH_S = 20.0      # proposal: s, how old mic.json may be and still be believed (as the mood file); older = muted
def read_muted(path, now):
    """True (muted) unless the file is there, whole, fresh and says `muted: false`."""
    try:
        j = json.load(open(path))
        return not (j.get('muted') is False and 0 <= now - float(j['at']) <= FRESH_S)
    except Exception: return True
def box(cols, rows):
    """(x, y, width, height) in cells: the drawn box and the tap area, the same."""
    w = 2 + 2 * PAD_COLS + len(LISTENING[0]); h = 2 + 2 * PAD_ROWS + len(LISTENING)
    return MARGIN_COLS, rows - MARGIN_ROWS - h, w, h
def tap_pending(muted, now):
    """a tap was reported: the state it asks for (the flip of what the file says)"""
    return {'want': not muted, 'at': now}
def settle(pend, muted, now):
    """the pending state, or None once the file says it or the time is up"""
    if pend is None or now - pend['at'] > PENDING_S or muted == pend['want']: return None
    return pend
def shown(muted, pend, now):
    """the state the button shows: the asked one while a tap is pending, else the file's"""
    return pend['want'] if pend is not None and now - pend['at'] <= PENDING_S else muted
def draw(ch, st, cols, rows, muted, pressed=False):
    x0, y0, w, h = box(cols, rows); icon = MUTED if muted else LISTENING; c, hz, vt = BORDER_PRESSED if pressed else BORDER
    lines = [c + hz * (w - 2) + c] + [vt + ' ' * (w - 2) + vt for _ in range(h - 2)] + [c + hz * (w - 2) + c]
    for k, line in enumerate(icon):
        r = 1 + PAD_ROWS + k; lines[r] = vt + ' ' * PAD_COLS + line + ' ' * PAD_COLS + vt
    for j, line in enumerate(lines):
        for i, g in enumerate(line):
            if 0 <= y0 + j < rows and 0 <= x0 + i < cols: ch[y0 + j][x0 + i] = g; st[y0 + j][x0 + i] = STYLE
def hit(u, v, cols, rows, cell_w, cell_h):
    """a point in console px: anywhere inside the box"""
    x0, y0, w, h = box(cols, rows)
    return x0 * cell_w <= u < (x0 + w) * cell_w and y0 * cell_h <= v < (y0 + h) * cell_h
