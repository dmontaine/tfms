#!/usr/bin/env python3
# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
#
# resolve.py - walk the npm registry (no npm) from root packages through dependencies and non-optional peer dependencies,
# choose for each range the highest released version that satisfies it, and check every package's declared licence
# against the allow-list. Writes the pinned list (fetch.sh's format) ONLY if every package passes; otherwise prints the
# refused ones and exits 1. Run with: python3 -I resolve.py OUT.txt root[@range] ...
import json
import re
import sys
import urllib.request

ALLOWED = {"MIT", "ISC", "BSD-2-Clause", "BSD-3-Clause", "Apache-2.0", "0BSD", "Unlicense", "CC0-1.0", "BlueOak-1.0.0", "Zlib"}
# Packages whose declared licence is vague but whose LICENSE file was read and is on the allow-list: exact version only.
REVIEWED = {"duck@0.1.12": "BSD-2-Clause (declares 'BSD'; LICENSE file is the 2-clause text, read 23 Nov 2026)"}
cache = {}


def packument(name):
    if name not in cache:
        url = "https://registry.npmjs.org/" + name.replace("/", "%2F")
        with urllib.request.urlopen(url, timeout=60) as r:
            cache[name] = json.load(r)
    return cache[name]


def vkey(v):
    m = re.match(r"^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?", v)
    if not m:
        return None
    return (int(m[1]), int(m[2]), int(m[3])), m[4]


def cmp_ok(v, op, t):
    a, b = vkey(v)[0], t
    return {"=": a == b, ">": a > b, ">=": a >= b, "<": a < b, "<=": a <= b}[op]


def parse_partial(s):
    s = s.lstrip("v=")
    parts = [p for p in s.split(".") if p != ""]
    nums = []
    for p in parts[:3]:
        p = p.split("-")[0]
        if p in ("x", "X", "*"):
            break
        nums.append(int(p))
    return nums


def comparators(r):
    out = []
    r = r.strip()
    if r in ("", "*", "latest", "x"):
        return [(">=", (0, 0, 0))]
    m = re.match(r"^(\S+)\s+-\s+(\S+)$", r)
    if m:
        lo, hi = parse_partial(m[1]), parse_partial(m[2])
        out.append((">=", tuple(lo + [0] * (3 - len(lo)))))
        if len(hi) == 3:
            out.append(("<=", tuple(hi)))
        else:
            h = hi + [0] * (3 - len(hi)); h[len(hi) - 1] += 1
            out.append(("<", tuple(h)))
        return out
    for tok in r.split():
        m = re.match(r"^(\^|~|>=|<=|>|<|=)?(.*)$", tok)
        op, rest = m[1] or "", m[2]
        n = parse_partial(rest)
        full = tuple(n + [0] * (3 - len(n)))
        if op == "^":
            out.append((">=", full))
            if n and n[0] > 0:
                out.append(("<", (n[0] + 1, 0, 0)))
            elif len(n) > 1 and n[1] > 0:
                out.append(("<", (0, n[1] + 1, 0)))
            elif len(n) > 2:
                out.append(("<", (0, 0, n[2] + 1)))
            else:
                out.append(("<", (1, 0, 0) if not n else (0, 1, 0)))
        elif op == "~":
            out.append((">=", full))
            out.append(("<", (n[0] + 1, 0, 0) if len(n) == 1 else (n[0], n[1] + 1, 0)))
        elif op in (">", ">=", "<", "<="):
            out.append((op, full))
        else:  # exact or partial (1.x, 1.2)
            if len(n) == 3:
                out.append(("=", full))
            elif len(n) == 0:
                out.append((">=", (0, 0, 0)))
            else:
                h = list(n); h[-1] += 1
                out.append((">=", full)); out.append(("<", tuple(h + [0] * (3 - len(h)))))
    return out


def satisfies(v, rng):
    k = vkey(v)
    if not k or k[1]:  # skip prereleases
        return False
    for alt in rng.split("||"):
        if all(cmp_ok(v, op, t) for op, t in comparators(alt)):
            return True
    return False


def choose(name, rng):
    p = packument(name)
    if rng.startswith(("npm:", "file:", "git", "http", "workspace:")):
        raise SystemExit(f"REFUSED: {name}@{rng} is not a registry range")
    if rng in p.get("dist-tags", {}):
        return p["dist-tags"][rng]
    ok = [v for v in p["versions"] if satisfies(v, rng)]
    if not ok:
        raise SystemExit(f"REFUSED: no released version of {name} satisfies {rng!r}")
    return max(ok, key=lambda v: vkey(v)[0])


def licence_ok(lic):
    if isinstance(lic, dict):
        lic = lic.get("type", "")
    if isinstance(lic, list):
        return any(licence_ok(x) for x in lic)
    if not isinstance(lic, str) or not lic:
        return False
    lic = lic.strip("() ")
    for alt in re.split(r"\s+OR\s+", lic):
        terms = [t.strip("() ") for t in re.split(r"\s+AND\s+", alt)]
        if all(t in ALLOWED for t in terms):
            return True
    return False


out, roots = sys.argv[1], sys.argv[2:]
chosen, queue, refused = {}, [], []
for r in roots:
    name, _, rng = r.rpartition("@") if r.count("@") > (1 if r.startswith("@") else 0) else (r, "", "latest")
    queue.append((name, rng or "latest", "(root)"))
while queue:
    name, rng, why = queue.pop()
    v = choose(name, rng)
    if (name, v) in chosen:
        continue
    meta = packument(name)["versions"][v]
    chosen[(name, v)] = (meta, why)
    if f"{name}@{v}" in REVIEWED:
        print(f"REVIEWED {name}@{v}: {REVIEWED[name + '@' + v]}")
    elif not licence_ok(meta.get("license", meta.get("licenses"))):
        refused.append(f"{name}@{v} licence={meta.get('license', meta.get('licenses'))!r} (needed by {why})")
    opt_peers = {k for k, m in (meta.get("peerDependenciesMeta") or {}).items() if m.get("optional")}
    for d, dr in (meta.get("dependencies") or {}).items():
        queue.append((d, dr, f"{name}@{v}"))
    for d, dr in (meta.get("peerDependencies") or {}).items():
        if d not in opt_peers:
            queue.append((d, dr, f"{name}@{v} (peer)"))

lines = []
for (name, v), (meta, why) in sorted(chosen.items()):
    lic = meta.get("license", meta.get("licenses"))
    print(f"{name}@{v}  {lic}  <- {why}")
    lines.append(f"{name} {v} {meta['dist']['tarball']} {meta['dist'].get('integrity', '')}")
print(f"{len(chosen)} packages")
if refused:
    print("REFUSED (licence not on the allow-list):")
    for x in refused:
        print("  " + x)
    sys.exit(1)
with open(out, "w") as f:
    f.write("# Resolved by resolve.py from: " + " ".join(roots) + "\n")
    f.write("\n".join(lines) + "\n")
print("WROTE " + out)
