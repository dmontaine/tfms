#!/usr/bin/env python3
# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
#
# run-cases.py - run a module's cases.md against one program and record
# everything it did.
#
#   python3 -I run-cases.py <module-dir> <program> <label> [case-id ...]
#
# <module-dir>/cases.md holds "## Input files" (a `name` line, then a fenced
# block: plain = the file's bytes, ```sh = a command that makes it, run with
# $CASES set) and "## Cases" (table rows | Cnn | `command` | proves |).
# Each case runs with cwd $OUT, LC_ALL=C, SD_CONFIG unset, and $SDTIC pointing at
# a wrapper that records each run of <program>.  $OUT and $CASES are FIXED paths
# (messages print them, so old and new runs must use the same ones).
#
# Results go to <module-dir>/results/<label>/<case>/:
#   run<N>.cmd .stdout .stderr .status   one set per run of the program
#   tree.txt                             every path under $OUT: type, mode, size, sha256
#   tree/                                a copy of $OUT
# It refuses the null case: no cases parsed, or a case whose program never ran.
import hashlib
import os
import re
import shutil
import stat
import subprocess
import sys

BASE = "/tmp/claude-1000/sdx"          # short and fixed: printed paths must match
CASES = BASE + "/cases"
OUT = BASE + "/out"
LOG = BASE + "/log"


def parse(md):
    text = open(md, encoding="utf-8").read()
    inputs_part = text.split("## Input files", 1)[1].split("## Cases", 1)[0]
    cases_part = text.split("## Cases", 1)[1]
    # Line by line: a line starting with `name.ext` declares an input; its
    # content is the next fenced block (the description may run over several
    # lines), or, when the declaring line itself holds a backticked command
    # that names $CASES/<name>, that command.
    inputs = []
    pending = None
    lines = inputs_part.split("\n")
    i = 0
    while i < len(lines):
        ln = lines[i]
        m = re.match(r"^`([A-Za-z0-9_.-]+\.[A-Za-z0-9]+)`", ln)
        if m:
            pending = m.group(1)
            inline = [c for c in re.findall(r"`([^`]+)`", ln[m.end():]) if "$CASES/" + pending in c]
            if inline:
                inputs.append((pending, True, inline[0] + "\n"))
                pending = None
        elif ln.startswith("```") and pending:
            is_sh = ln.strip() == "```sh"
            body = []
            i += 1
            while i < len(lines) and not lines[i].startswith("```"):
                body.append(lines[i])
                i += 1
            inputs.append((pending, is_sh, "\n".join(body) + "\n"))
            pending = None
        i += 1
    cases = []
    for m in re.finditer(r"^\| ([A-Z]\d\w*) \| `(.*)` \| (.*) \|\s*$", cases_part, re.M):
        cases.append((m.group(1), m.group(2).replace("\\|", "|")))
    return inputs, cases


def load_renames(mod, kind):
    path = os.path.join(mod, "renames.txt")
    if not os.path.exists(path):
        return []
    out = []
    for ln in open(path, encoding="utf-8").read().split("\n"):
        if ln.startswith(kind + "\t"):
            _k, old_t, new_t = ln.split("\t")
            out.append((old_t, new_t))
    return out


def wrapper(program, var):
    # var is None for a single program: the .cmd record keeps its old form, so
    # results captured before multi-program runs still compare.
    label = f'"{var}" ' if var else ""
    fmt = "'%s %s\\n'" if var else "'%s\\n'"
    return f"""#!/bin/bash
n=$(( $(cat {LOG}/n 2>/dev/null || echo 0) + 1 )); echo $n > {LOG}/n
printf {fmt} {label}"$*" > {LOG}/run$n.cmd
{program} "$@" > {LOG}/run$n.stdout 2> {LOG}/run$n.stderr
s=$?; echo $s > {LOG}/run$n.status; exit $s
"""


def manifest(root):
    lines = []
    for dirpath, dirs, files in os.walk(root):
        dirs.sort()
        for name in sorted(dirs) + sorted(files):
            p = os.path.join(dirpath, name)
            st = os.lstat(p)
            rel = os.path.relpath(p, root)
            mode = oct(stat.S_IMODE(st.st_mode))
            if stat.S_ISDIR(st.st_mode):
                lines.append(f"d {mode} {rel}")
            elif stat.S_ISLNK(st.st_mode):
                lines.append(f"l {mode} {rel} -> {os.readlink(p)}")
            else:
                h = hashlib.sha256(open(p, "rb").read()).hexdigest()
                lines.append(f"f {mode} {st.st_size} {h} {rel}")
    return "\n".join(sorted(lines)) + "\n"


def main():
    if len(sys.argv) < 4:
        print("usage: run-cases.py <module-dir> <program> <label> [case-id ...]")
        return 2
    mod, program, label = sys.argv[1:4]
    only = set(sys.argv[4:])
    # <program> is either one program ("/path/tfmd idx": only the first word is a
    # path), bound to the variable named after the module, or several bindings
    # "VAR=/path/prog args;VAR2=..." (conv uses $CONV and $DUMP).
    def abs_prog(p):
        first, _sp, rest = p.partition(" ")
        return os.path.abspath(first) + (" " + rest if rest else "")
    if "=" in program.split(" ", 1)[0]:
        bindings = []
        for part in program.split(";"):
            var, _eq, p = part.partition("=")
            bindings.append((var.strip(), abs_prog(p.strip())))
    else:
        bindings = [(os.path.basename(os.path.normpath(mod)).upper(), abs_prog(program))]
    inputs, cases = parse(os.path.join(mod, "cases.md"))
    if not cases:
        print("RUN REFUSED: no cases parsed from cases.md")
        return 2
    shutil.rmtree(BASE, ignore_errors=True)
    os.makedirs(CASES)
    os.umask(0o022)
    # Fixed inputs: oracle/terminfo.src (sdtic) and everything in oracle/inputs/
    # (sdidx's hashed-file fixtures), copied keeping modes and links.
    if os.path.exists(os.path.join(mod, "oracle", "terminfo.src")):
        shutil.copy(os.path.join(mod, "oracle", "terminfo.src"), CASES)
    fixtures = os.path.join(mod, "oracle", "inputs")
    if os.path.isdir(fixtures):
        for name in os.listdir(fixtures):
            src = os.path.join(fixtures, name)
            dst = os.path.join(CASES, name)
            if os.path.isdir(src) and not os.path.islink(src):
                shutil.copytree(src, dst, symlinks=True)
            else:
                shutil.copy2(src, dst, follow_symlinks=False)
    env = {k: v for k, v in os.environ.items() if k != "SD_CONFIG"}
    env.update(LC_ALL="C", CASES=CASES, OUT=OUT)
    if os.path.isdir(os.path.join(mod, "oracle", "expected")):
        env["EXP"] = os.path.abspath(os.path.join(mod, "oracle", "expected"))
    for var, _p in bindings:
        env[var] = BASE + "/prog_" + var
    for name, is_sh, body in inputs:
        if is_sh:
            subprocess.run(["bash", "-c", body], env=env, check=True)
        else:
            with open(os.path.join(CASES, name), "w", encoding="utf-8", newline="\n") as fh:
                fh.write(body)
    # Every input cases.md declares must now exist: a declared file the parser
    # missed silently turns its case into a "cannot open" case (C35 and C47 did,
    # 23 Nov 2026).
    declared = set(re.findall(r"^`([A-Za-z0-9_.-]+\.[A-Za-z0-9]+)`", open(os.path.join(mod, "cases.md"), encoding="utf-8").read().split("## Cases", 1)[0], re.M))
    missing = sorted(n for n in declared if not os.path.exists(os.path.join(CASES, n)))
    if missing:
        print("RUN REFUSED: inputs declared in cases.md but not made: " + ", ".join(missing))
        return 2
    print(f"inputs: {len(declared)} declared, all made")
    # A renamed product (e.g. ruling R.5 of sdtic): for any label but "old", the
    # "in" lines of <module>/renames.txt are applied to every input file and to
    # every case command, so the new program reads its own names.
    in_map = load_renames(mod, "in") if label != "old" else []
    if in_map:
        for name in os.listdir(CASES):
            p = os.path.join(CASES, name)
            data = open(p, "rb").read()
            for old_t, new_t in in_map:
                data = data.replace(old_t.encode(), new_t.encode())
            open(p, "wb").write(data)
        renamed = []
        for cid, cmd in cases:
            for old_t, new_t in in_map:
                cmd = cmd.replace(old_t, new_t)
            renamed.append((cid, cmd))
        cases = renamed
        print(f"renames: {len(in_map)} input renames applied")
    for var, p in bindings:
        with open(BASE + "/prog_" + var, "w") as fh:
            fh.write(wrapper(p, var if len(bindings) > 1 else None))
        os.chmod(BASE + "/prog_" + var, 0o755)
    resdir = os.path.join(mod, "results", label)
    shutil.rmtree(resdir, ignore_errors=True)
    ran = 0
    for cid, cmd in cases:
        if only and cid not in only:
            continue
        for d in (OUT, LOG):
            shutil.rmtree(d, ignore_errors=True)
            os.makedirs(d)
        try:
            subprocess.run(["bash", "-c", cmd], cwd=OUT, env=env, timeout=60, stdin=subprocess.DEVNULL)
        except subprocess.TimeoutExpired:
            open(os.path.join(LOG, "TIMEOUT"), "w").close()
        cdir = os.path.join(resdir, cid)
        shutil.copytree(LOG, cdir)
        runs = len([f for f in os.listdir(cdir) if f.endswith(".status")])
        with open(os.path.join(cdir, "tree.txt"), "w") as fh:
            fh.write(manifest(OUT))
        shutil.copytree(OUT, os.path.join(cdir, "tree"), symlinks=True)
        print(f"{cid:6} runs={runs}  {cmd[:90]}")
        if runs == 0:
            print(f"RUN REFUSED: case {cid} never ran the program")
            return 2
        ran += 1
    print(f"RUN: {ran} cases, label {label}, results in {resdir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
