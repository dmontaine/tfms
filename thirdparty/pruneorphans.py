#!/usr/bin/env python3
# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# pruneorphans.py DIST ENTRY STEM - delete the chunks no file reaches.  esbuild's code splitting emits a chunk for every
# dynamic import() it meets, even one whose caller tree shaking then removes (Univer's drawing package has a never-reached
# `import("@noble/hashes/sha256")`).  Starting at ENTRY, follow every "./STEM-....js" it names, chunk by chunk; any
# DIST/STEM-*.js not reached is deleted and named on stdout.  Refuses (exit 1) when the entry names a chunk that is missing.
import os
import re
import sys

dist, entry, stem = sys.argv[1], sys.argv[2], sys.argv[3]
ref = re.compile(r'"\./(' + re.escape(stem) + r'-[A-Za-z0-9_.-]+\.js)"')
seen, todo = set(), [entry]
while todo:
    name = todo.pop()
    if name in seen:
        continue
    seen.add(name)
    path = os.path.join(dist, name)
    if not os.path.isfile(path):
        print("MISSING chunk %s" % name)
        sys.exit(1)
    with open(path, encoding="utf-8") as fh:
        todo.extend(ref.findall(fh.read()))
gone = sorted(f for f in os.listdir(dist) if f.startswith(stem + "-") and f.endswith(".js") and f not in seen)
for f in gone:
    os.remove(os.path.join(dist, f))
    print("pruned unreachable chunk %s" % f)
print("%s: %d files reachable, %d pruned" % (entry, len(seen), len(gone)))
