# The mic button of the face (docs/console-face.md 5f "The microphone button"). Pure drawing and a hit box: it decides nothing. The label sits at the bottom left, in the empty row above the views strip; what it shows is
# `mic.json` ({"muted": <bool>, "at": <epoch>}, written by the seat), muted unless a fresh file says false. A tap inside the box is reported by the player as `kind: "mute"` in touch.json; the seat flips the microphone.
# Every number is a PROPOSAL, not approved.
import json
MUTED, LISTENING = '[ mic: muted ]', '[ mic: listening ]'
FRESH_S = 20.0      # proposal: s, how old mic.json may be and still be believed (as the mood file); older = muted
MARGIN = 1          # proposal: cells round the label that count as the button
STYLE = 1           # the console style of the plain text (the status line's)
def read_muted(path, now):
    """True (muted) unless the file is there, whole, fresh and says `muted: false`."""
    try:
        j = json.load(open(path))
        return not (j.get('muted') is False and 0 <= now - float(j['at']) <= FRESH_S)
    except Exception: return True
def label(muted): return MUTED if muted else LISTENING
def draw(ch, st, cols, rows, muted):
    y = rows - 2
    for k, c in enumerate(label(muted)):
        if 1 + k < cols: ch[y][1 + k] = c; st[y][1 + k] = STYLE
def hit(u, v, cols, rows, cell_w, cell_h):
    """a point in console px: inside the label of the wider state and the margin round it (the row above too)"""
    x, y = u / cell_w, v / cell_h
    return 1 - MARGIN <= x < 1 + len(LISTENING) + MARGIN and rows - 2 - MARGIN <= y < rows - 1
