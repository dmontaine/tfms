# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
"""Checks the console's QR encoder (console/assets/qr.js) against the `qrcode` package.

Reads one JSON object on standard input: {"text": ..., "rows": ["0101...", ...]}, the module
matrix the browser produced. Prints OK when the matrix equals what the package makes for the
same text (byte mode, level M, the version the size implies) with some mask - any of the eight,
since both encoders pick the best mask by their own scoring - else prints what differs.
Exit 0 for OK, 1 for a difference, 2 when the package is missing (the test then says so)."""
import json
import sys

try:
    import qrcode
    from qrcode import constants, util
except ImportError:
    print("the qrcode package is not installed")
    sys.exit(2)

d = json.load(sys.stdin)
rows = d["rows"]
size = len(rows)
version = (size - 17) // 4
assert size == version * 4 + 17, "size %d is not a QR size" % size
mine = [[c == "1" for c in r] for r in rows]
best = None
for mask in range(8):
    q = qrcode.QRCode(version=version, error_correction=constants.ERROR_CORRECT_M, mask_pattern=mask, border=0)
    q.add_data(util.QRData(d["text"].encode("utf-8"), mode=util.MODE_8BIT_BYTE))
    q.make(fit=False)
    theirs = q.get_matrix()
    diff = sum(1 for y in range(size) for x in range(size) if bool(theirs[y][x]) != mine[y][x])
    if diff == 0:
        print("OK version %d mask %d" % (version, mask))
        sys.exit(0)
    if best is None or diff < best[0]:
        best = (diff, mask)
print("DIFFERENT: closest is mask %d with %d modules differing (version %d)" % (best[1], best[0], version))
sys.exit(1)
