# Writes base.json: every renderer constant at the default (the vulcan) that a character of characters.json overrides; the Rust kernel starts from it.
# Run: python3 -I graphlink-face/golden/gen_base.py  (FACEDIR overrides the folder with faceparam.py and characters.json)
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
d = os.environ.get('FACEDIR', os.path.join(here, '..', 'reference')); sys.path.insert(0, d); os.environ['FACE_CHARACTERS'] = os.path.join(d, 'characters.json')
import faceparam as F
json.dump({k: v for k, v in F._BASE.items() if k not in ('RAMP', 'CHAR_FILE')}, open(os.path.join(here, 'base.json'), 'w'), indent=0)
print('ok', len(F._BASE) - 2)
