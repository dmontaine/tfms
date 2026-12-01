#!/usr/bin/env bash
# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under CC BY-SA 4.0 (the plugin's text, like tfmd's documentation).
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# Regenerates skills/tfmd-basic/reference.md from the compiler's machine-readable reference.
#
#   tools/refresh-reference.sh                          uses `tfmd basic describe --format json` (the same data, no server needed)
#   TFMD_URL=http://127.0.0.1:8080 tools/refresh-reference.sh
#                                                       fetches GET $TFMD_URL/api/v1/basic/reference.json (no sign-in needed)
#   TFMD_BIN=/path/to/tfmd tools/refresh-reference.sh   names the program when it is not on PATH
#
# Needs python3 (standard library only).  Run it after every tfmd upgrade and commit the result.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
dest="$here/../skills/tfmd-basic/reference.md"
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

if [ -n "${TFMD_URL:-}" ]; then
  curl -fsS "${TFMD_URL%/}/api/v1/basic/reference.json" > "$tmp"
else
  "${TFMD_BIN:-tfmd}" basic describe --json > "$tmp"
fi

# refuse the null case out loud: an empty or non-JSON answer must not replace the reference
python3 -I - "$tmp" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
n = len(d.get("statements", [])), len(d.get("functions", [])), len(d.get("diagnostics", []))
if min(n) == 0:
    sys.exit("refresh-reference: the reference has no statements, functions or diagnostics: refusing to write")
print("reference: %d statements, %d functions, %d diagnostic codes" % n)
PY

python3 -I "$here/render-reference.py" < "$tmp" > "$dest.new"
mv "$dest.new" "$dest"
echo "wrote $dest"
