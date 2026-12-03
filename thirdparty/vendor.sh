#!/bin/bash
# WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# vendor.sh - bundle the studio's third-party libraries into dist/ with the pinned esbuild. No npm, no network.
# Minified ES modules, no source maps. Run mklayout.sh first (this script runs it if build/node_modules is missing).
# Prints each output's size and gzip size, and a sha256 manifest (dist/SHA256SUMS) to prove a rebuild is byte-identical.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
esb=$here/extracted/_esbuild_linux-x64-0.28.2/package/bin/esbuild
[ -d "$here/build/node_modules" ] || bash "$here/mklayout.sh"
rm -rf "$here/dist" "$here/build/meta" "$here/build/meta-echarts"
mkdir -p "$here/dist" "$here/build/meta"
cd "$here"
export NODE_PATH=$here/build/node_modules
common=(--bundle --minify --format=esm --target=es2022 --legal-comments=none --log-level=warning
        --define:process.env.NODE_ENV='"production"' --define:global=globalThis)

js() {   # js <entry> <output-name>
    "$esb" "entries/$1" "${common[@]}" --platform=browser --metafile="build/meta/$2.json" --outfile="dist/$2"
}
jssplit() {   # jssplit <entry> <output-name>: code splitting - every dynamic import() becomes its own content-hashed chunk, dist/<stem>-<name>-<hash>.js
    local stem=${2%.js}
    "$esb" "entries/$1" "${common[@]}" --platform=browser --splitting --metafile="build/meta/$2.json" \
        --outdir=dist --entry-names="$stem" --chunk-names="$stem-[name]-[hash]"
}
css() {  # css <entry> <output-name>
    "$esb" "entries/$1" --bundle --minify --log-level=warning --metafile="build/meta/$2.json" --outfile="dist/$2"
}

js codemirror.js   codemirror.js
js cspstyle.js     cspstyle.js
jssplit univer.js  univer.js
css univer.css     univer.css
js pdf.js          pdf.js
js pdf.worker.js   pdf.worker.js
js prosemirror.js  prosemirror.js
css prosemirror.css prosemirror.css
js mammoth.js      mammoth.js
js docx.js         docx.js
js xlsx.js         xlsx.js
js diagram.js      diagram.js

# ECharts (the studio's charts): its own package tree (zrender needs tslib 2.3.0, the lists above carry 2.9.1), the same entry and flags
# as vendor-ui5.sh, so the file is byte-identical to dist-ui5/echarts.js.
[ -d "$here/build-ui5/node_modules" ] || bash "$here/mklayout-ui5.sh"
mkdir -p "$here/build/meta-echarts"
NODE_PATH=$here/build-ui5/node_modules "$esb" entries/echarts.js "${common[@]}" --platform=browser \
    --metafile=build/meta-echarts/echarts.js.json --outfile=dist/echarts.js

# Splitting emits a chunk for a dynamic import whose caller tree shaking removed: drop what the entry cannot reach.
python3 -I "$here/pruneorphans.py" "$here/dist" univer.js univer

# Every bundled package's licence text.
python3 -I "$here/mknotices.py" "$here/build/meta" "$here/build/node_modules" "$here/dist/NOTICES.txt" \
    "$here/build/meta-echarts" "$here/build-ui5/node_modules"

printf '%-18s %10s %10s\n' file bytes gzip
for f in dist/*.js dist/*.css dist/NOTICES.txt; do
    printf '%-18s %10d %10d\n' "$(basename "$f")" "$(stat -c %s "$f")" "$(gzip -9 -n -c "$f" | wc -c)"
done
(cd dist && sha256sum -- *.js *.css NOTICES.txt > SHA256SUMS)
echo "sha256 of the manifest: $(sha256sum dist/SHA256SUMS | cut -c1-64)"
