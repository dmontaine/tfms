# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# mknotices.py META_DIR NODE_MODULES OUT - collect the LICENSE text of every package an esbuild metafile says was bundled.
# Deterministic: packages sorted by name, texts verbatim. A bundled package with no licence file is listed and flagged on stderr.
import json
import os
import sys

meta_dir, nm, out = sys.argv[1:4]
# Further META_DIR NODE_MODULES pairs may follow (a second package tree, e.g. ECharts' own tslib 2.3.0).
pairs = [(meta_dir, nm)] + [(sys.argv[i], sys.argv[i + 1]) for i in range(4, len(sys.argv) - 1, 2)]
pkgs = {}
for meta_dir, nm in pairs:
    for f in sorted(os.listdir(meta_dir)):
        with open(os.path.join(meta_dir, f)) as fh:
            meta = json.load(fh)
        for path in meta["inputs"]:
            parts = path.split("node_modules/")
            if len(parts) < 2:
                continue
            rest = parts[-1].split("/")
            name = "/".join(rest[:2]) if rest[0].startswith("@") else rest[0]
            pkgs.setdefault((name, nm), set()).add(f)

# A package whose prebuilt module inlines another one: esbuild's metafile lists only the first, the licence of the second goes
# along with it (dagre's ES module holds graphlib, MIT).
INLINED = {"@dagrejs/dagre": ["@dagrejs/graphlib"]}
for (name, nm), files in list(pkgs.items()):
    for extra in INLINED.get(name, []):
        pkgs.setdefault((extra, nm), set()).update(files)

lines = ["Third-party software bundled into the WebMV studio's vendor files (thirdparty/dist/).", ""]
missing = []
for name, nm in sorted(pkgs):
    d = os.path.join(nm, name)
    with open(os.path.join(d, "package.json")) as fh:
        pj = json.load(fh)
    lic = None
    for cand in sorted(os.listdir(d)):
        if cand.upper().startswith(("LICENSE", "LICENCE", "COPYING")) and os.path.isfile(os.path.join(d, cand)):
            lic = cand
            break
    lines.append("=" * 78)
    lines.append("%s %s - licence: %s - bundled in: %s" % (name, pj.get("version"), pj.get("license"), ", ".join(sorted(pkgs[(name, nm)]))))
    lines.append("=" * 78)
    extra = os.path.join(os.path.dirname(os.path.abspath(__file__)), "notices-extra", name.replace("/", "__") + ".LICENSE")
    if lic:
        with open(os.path.join(d, lic), encoding="utf-8", errors="replace") as fh:
            lines.append(fh.read().strip())
    elif os.path.isfile(extra):   # the package ships none: the upstream text, read by the verifier (notices-extra/SOURCES.txt)
        lines.append("(the package ships no licence file; this text is from its upstream repository - see notices-extra/SOURCES.txt)")
        with open(extra, encoding="utf-8") as fh:
            lines.append(fh.read().strip())
    else:
        lines.append("(the package ships no licence file; declared licence: %s)" % pj.get("license"))
        missing.append(name)
    if os.path.isfile(os.path.join(d, "NOTICE")):   # Apache-2.0 section 4(d): a NOTICE file is carried along
        with open(os.path.join(d, "NOTICE"), encoding="utf-8", errors="replace") as fh:
            lines.append("")
            lines.append("NOTICE:")
            lines.append(fh.read().strip())
    lines.append("")
with open(out, "w", encoding="utf-8") as fh:
    fh.write("\n".join(lines))
print("NOTICES: %d packages%s" % (len(pkgs), "; no licence file: " + ", ".join(missing) if missing else ""))
