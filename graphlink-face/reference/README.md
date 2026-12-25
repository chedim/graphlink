# The reference renderer (the frozen spec)

These files are the Python renderer that the Legion's console runs, copied here read-only on 2026-12-24 from `/home/chedim/face/` (the live tree of `face-live.service`), so that the specification of the faces lives in version control and not only on one disk. The Rust kernel of this crate (`src/`) is the port of it; its tests equal the reference's output cell for cell (`golden/`).

- `faceparam.py`: the parametric head, 2D (`FaceR`), and every constant a character overrides. `headrender.py`: the 3D turn (`Head3D`). `fx.py`, `rear.py`, `scaled.py`, `flip.py`: the effects, the rear view, the scale and the flip. `battery.py`, `cue.py`, `voice.py`: the battery looks, the cues and their sounds. `mute.py` (test: `python3 test_mute.py`): the floating mic button (a bordered, padded box with an icon), the state it shows (`mic.json`) and its hit box. `rear.py` also draws the muted head from behind (`head_back`) and its turn (`mute_turn`, `turn_rows`; test: `python3 test_rear_mute.py`). `plug.py` (test: `python3 test_plug.py`): the power cues, `plugged`, `unplugged` and `low_battery`, raised by the player on a change of the charger or the charge, for every character. `live_player.py`: the console player (read for the sensors and the animator, which are not the kernel's).
- `characters.json`: the 32 characters (constants and each one's data: boops, cues, lines).

Nothing here is edited to change a face. A change of a face is made in the Rust kernel and `characters.json` (the data, shared with the page); this folder stays as it was copied, and goes when slice 6 of docs/face-renderer.md (membrane) removes the Python.

`golden/` regenerates the goldens from this folder: `golden/check.sh` does it and compares with the committed ones.
