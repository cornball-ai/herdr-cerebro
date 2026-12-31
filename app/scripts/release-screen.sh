#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Scan an unpacked candidate, including hidden files and bytes after NUL.
set -euo pipefail
umask 077
export LC_ALL=C
official=no
if [[ ${1-} == --official ]]; then official=yes; shift; fi
if [[ $# != 1 || ! -d $1 || -L $1 ]]; then
    echo 'Usage: release-screen.sh [--official] UNPACKED_DIRECTORY' >&2
    exit 2
fi
root=$(realpath -- "$1")
bad=$(find "$root" \( ! -type d ! -type f -o -iname .git -o -name .netrc \
    -o -name media-libs -o -name '*.so' -o -name '*.so.[0-9]*' \
    -o -ipath '*/nvidia/NvCodec' \
    -o -name .env -o -name '.env.*' -o -name 'id_rsa' -o -name 'id_ed25519' \
    -o -name '*.sqlite*' -o -name '*.db' -o -name '*.bundle' -o -name '*.dmp' \
    -o -name 'id_ecdsa' -o -name 'id_dsa' -o -name '*.pfx' -o -name '*.jks' \
    -o -name '*.kdbx' -o -name '.npmrc' -o -name '.pypirc' -o -name '.Renviron' \
    -o -name 'credentials.json' -o -name '*.key' -o -name '*.pem' -o -name '*.p12' \
    \) -print -quit)
if [[ -n $bad ]]; then
    printf 'Review unexpected release path %q\n' "$bad" >&2
    exit 1
fi

# Only print filenames. Private patterns stay outside the repository.
patterns=(
    -e 'NVIDIA end user license [a]greement'
    -e 'github_pat_[a-zA-Z0-9_]{45,}|gh[pousr]_[A-Za-z0-9]{32,}'
    -e '(^|[^A-Za-z0-9_])AKIA[A-Z0-9]{16}([^A-Za-z0-9_]|$)'
    -e 'sk-(ant-|proj-)[A-Za-z0-9_-]{32,}|syt_[A-Za-z0-9_-]{30,}'
    -e 'eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{10,}'
    -e '[.]tail[[:xdigit:]]{5,}[.]ts[.]net'
)
if [[ -n ${CEREBRO_RELEASE_PATTERNS:-} ]]; then
    [[ -s $CEREBRO_RELEASE_PATTERNS && -f $CEREBRO_RELEASE_PATTERNS ]] ||
        { echo 'Missing or empty private pattern file.' >&2; exit 2; }
    patterns+=(-f "$CEREBRO_RELEASE_PATTERNS")
fi
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
# Only an official package may carry the standalone Cornball account badge.
app=$(cd "$(dirname "$0")/.." && pwd)
logo=$(jq -er '.["cerebro-views/server_cornball.png"]' "$app/dev25/mods.json")
if [[ $official == yes ]]; then
    test -x "$root/cerebro"
    cmp "$app/../LICENSES/LicenseRef-Cornball-Logo.txt" "$root/licenses/LicenseRef-Cornball-Logo.txt"
    (cd "$root" && printf '%s  server_cornball.png\n' "$logo" | sha256sum --check --quiet -)
fi
find "$root" -type f \( -iname 'server_cornball.png*' -o -size 64688c \) -print0 > "$tmp/art"
while IFS= read -r -d '' path; do
    if [[ $official == yes && $path == "$root/server_cornball.png" ]]; then continue; fi
    digest=$(sha256sum < "$path")
    if [[ ${path,,} == */server_cornball.png* || ${digest%% *} == "$logo" ]]; then
        printf 'Unexpected Cornball artwork at %q\n' "${path#"$root/"}" >&2
        exit 1
    fi
done < "$tmp/art"
find "$root" -mindepth 1 -printf '%P\0' > "$tmp/names"
header='-----BEGIN ([A-Z0-9]+ )*PRIVATE KEY-----'
if grep -azqE "${patterns[@]}" -e "$header" -- "$tmp/names"; then
    echo 'A release filename matched a restricted pattern.' >&2
    exit 1
else
    status=$?
    [[ $status = 1 ]] || exit "$status"
fi
if grep -r -a -l -E "${patterns[@]}" -- "$root" >&2; then
    echo 'Review these files before distribution.' >&2
    exit 1
else
    status=$?
    [[ $status = 1 ]] || exit "$status"
fi

if grep -ralE -e "$header" -- "$root" >&2; then
    echo 'Review private key headers before distribution.' >&2
    exit 1
else
    status=$?
    [[ $status = 1 ]] || exit "$status"
fi
