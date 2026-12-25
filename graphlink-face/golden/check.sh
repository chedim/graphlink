#!/bin/sh
# Regenerates the goldens from ../reference in a scratch folder and compares them with the committed ones: the reference and the goldens must say the same.
set -e
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp "$here"/gen_*.py "$tmp"/
for g in gen_golden gen_golden3d gen_base; do FACEDIR="$here/../reference" python3 -I "$tmp/$g.py" >/dev/null; done
for f in golden.json golden3d.json base.json; do cmp "$tmp/$f" "$here/$f" || { echo "$f differs from the reference's output"; exit 1; }; done
echo "goldens equal the reference's output"
python3 -I "$here/check_butters_voice.py"
