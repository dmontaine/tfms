#!/bin/bash
# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# mklayout-ui5.sh - assemble build-ui5/node_modules/ from packages-ui5.txt and the already-downloaded tarballs, with no npm and
# no network. A separate tree from mklayout.sh's build/ because zrender needs tslib 2.3.0 while the other lists carry 2.9.1.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
nm=$here/build-ui5/node_modules
rm -rf "$here/build-ui5"
mkdir -p "$nm"
n=0
while read -r name ver rest; do
    case "$name" in ''|'#'*) continue ;; esac
    case "$name" in @types/*) continue ;; esac       # type declarations only
    base=$(echo "$name" | tr '/@' '__')-$ver
    if [ ! -d "$here/extracted/$base/package" ]; then
        [ -f "$here/downloads/$base.tgz" ] || { echo "MISSING tarball $base.tgz"; exit 1; }
        mkdir -p "$here/extracted/$base/package"
        tar -xzf "$here/downloads/$base.tgz" -C "$here/extracted/$base/package" --strip-components=1
    fi
    mkdir -p "$nm/$name"
    cp -a "$here/extracted/$base/package/." "$nm/$name/"
    n=$((n+1))
done < "$here/packages-ui5.txt"
echo "mklayout-ui5: $n packages in $nm"
