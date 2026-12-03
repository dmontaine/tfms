#!/bin/bash
# Fetch the pinned third-party packages in packages.txt into downloads/ and check each against its sha512 integrity value.
# Prints OK or MISMATCH per package; exits 1 on any mismatch (the bad file is deleted). No npm.
set -u
here=$(cd "$(dirname "$0")" && pwd)
list=${1:-$here/packages.txt}    # a pinned list: packages.txt (default), packages-docs.txt, packages-sheets.txt, packages-diagram.txt
mkdir -p "$here/downloads"
bad=0; n=0
while read -r name ver url integ; do
    case "$name" in ''|'#'*) continue ;; esac
    n=$((n+1))
    file="$here/downloads/$(echo "$name" | tr '/@' '__')-$ver.tgz"
    [ -s "$file" ] || curl -sfL -o "$file" "$url" || { echo "FETCH FAILED $name $ver"; bad=1; continue; }
    case "$integ" in sha512-*) ;; *) echo "NO-SHA512 $name $ver (refused)"; rm -f "$file"; bad=1; continue ;; esac
    want=${integ#sha512-}
    got=$(openssl dgst -sha512 -binary "$file" | base64 -w0)
    if [ "$got" = "$want" ]; then echo "OK       $name $ver"; else echo "MISMATCH $name $ver"; rm -f "$file"; bad=1; fi
done < "$list"
echo "$n packages checked"
[ "$n" -gt 0 ] || { echo "REFUSED: no packages read"; exit 1; }
exit $bad
