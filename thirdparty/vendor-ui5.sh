#!/bin/bash
# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
#
# vendor-ui5.sh - the UI5 Web Components and ECharts spike bundles into dist-ui5/ with the pinned esbuild (CSP spike, 24 Nov 2026).
# Separate from vendor.sh: its own node_modules tree (build-ui5/, see mklayout-ui5.sh) and its own output directory, so the
# shipped dist/ and its SHA256SUMS are untouched. Minified ES modules, no source maps; UI5 with code splitting.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
esb=$here/extracted/_esbuild_linux-x64-0.28.2/package/bin/esbuild
bash "$here/mklayout-ui5.sh"
rm -rf "$here/dist-ui5" "$here/build-ui5/meta"
mkdir -p "$here/dist-ui5" "$here/build-ui5/meta"
cd "$here"
export NODE_PATH=$here/build-ui5/node_modules
common=(--bundle --minify --format=esm --target=es2022 --legal-comments=none --log-level=warning
        --define:process.env.NODE_ENV='"production"' --define:global=globalThis)

# UI5 with code splitting: every theme, CLDR and i18n JSON is a dynamic import and becomes its own chunk.
"$esb" entries/ui5.js "${common[@]}" --platform=browser --splitting --metafile=build-ui5/meta/ui5.json \
    --outdir=dist-ui5 --entry-names=ui5 --chunk-names='ui5-[name]-[hash]'
# The same entry as ONE file (no splitting: every dynamic import inlined), only to measure what splitting saves.
"$esb" entries/ui5.js "${common[@]}" --platform=browser --metafile=build-ui5/meta/ui5-single.json --outfile=build-ui5/ui5-single.js
# ECharts tree-shaken (served) and whole (measured only).
"$esb" entries/echarts.js "${common[@]}" --platform=browser --metafile=build-ui5/meta/echarts.json --outfile=dist-ui5/echarts.js
"$esb" entries/echarts-full.js "${common[@]}" --platform=browser --outfile=build-ui5/echarts-full.js

# Every bundled package's licence text (what the metafiles say went in; lit-html is in the tree but not bundled).
python3 -I "$here/mknotices.py" "$here/build-ui5/meta" "$here/build-ui5/node_modules" "$here/dist-ui5/NOTICES.txt"

# The 72 font (UI5 would fetch it from a CDN): the faces entries/ui5-fonts.css names, copied beside it.
mkdir -p dist-ui5/fonts
fd=build-ui5/node_modules/@sap-theming/theming-base-content/content/Base/baseLib/baseTheme/fonts
for f in 72-Light 72-Regular 72-Italic 72-Semibold 72-Bold 72Mono-Regular; do cp "$fd/$f.woff2" dist-ui5/fonts/; done
cp entries/ui5-fonts.css dist-ui5/ui5-fonts.css

printf '%-28s %10s %10s\n' file bytes gzip
for f in dist-ui5/ui5.js dist-ui5/echarts.js build-ui5/ui5-single.js build-ui5/echarts-full.js; do
    printf '%-28s %10d %10d\n' "$(basename "$f")" "$(stat -c %s "$f")" "$(gzip -9 -n -c "$f" | wc -c)"
done
n=$(ls dist-ui5 | wc -l)
tot=$(cat dist-ui5/*.js | wc -c)
echo "dist-ui5: $n files, $tot bytes in all"
(cd dist-ui5 && sha256sum -- *.js *.css NOTICES.txt fonts/*.woff2 > SHA256SUMS)
echo "sha256 of the manifest: $(sha256sum dist-ui5/SHA256SUMS | cut -c1-64)"
