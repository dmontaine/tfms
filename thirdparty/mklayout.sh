#!/bin/bash
# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# mklayout.sh - assemble build/node_modules/ from the pinned lists and the already-downloaded tarballs, with no npm and no network.
# Deletes and recreates build/ each run; missing extracted/ directories are unpacked from downloads/ first.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
nm=$here/build/node_modules
rm -rf "$here/build"
mkdir -p "$nm"
n=0
for list in packages.txt packages-sheets.txt packages-docs.txt packages-diagram.txt; do
    while read -r name ver rest; do
        case "$name" in ''|'#'*) continue ;; esac
        case "$name" in @esbuild/*) continue ;; esac     # the build tool itself, not a bundled library
        case "$name" in @types/*) continue ;; esac       # type declarations only (their tarballs have no package/ root)
        base=$(echo "$name" | tr '/@' '__')-$ver
        if [ ! -d "$here/extracted/$base/package" ]; then
            [ -f "$here/downloads/$base.tgz" ] || { echo "MISSING tarball $base.tgz"; exit 1; }
            mkdir -p "$here/extracted/$base/package"
            tar -xzf "$here/downloads/$base.tgz" -C "$here/extracted/$base/package" --strip-components=1
        fi
        mkdir -p "$nm/$name"
        cp -a "$here/extracted/$base/package/." "$nm/$name/"
        n=$((n+1))
    done < "$here/$list"
done
# SheetJS CE (not on the registry lists): downloads/xlsx-0.20.3.tgz
if [ ! -d "$here/extracted/xlsx-0.20.3/package" ]; then
    mkdir -p "$here/extracted/xlsx-0.20.3/package"
    tar -xzf "$here/downloads/xlsx-0.20.3.tgz" -C "$here/extracted/xlsx-0.20.3/package" --strip-components=1
fi
mkdir -p "$nm/xlsx"
cp -a "$here/extracted/xlsx-0.20.3/package/." "$nm/xlsx/"
n=$((n+1))
echo "mklayout: $n packages in $nm"
