#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Package one build twice. Only Cerebro carries Herdr App and Core.
set -euo pipefail
umask 077
if [[ $# != 3 || -e $1 || -L $1 ]]; then
    echo 'Usage: package-pair.sh NEW_DIRECTORY HERDR_APP_DIRECTORY CORE_RUNTIME' >&2
    exit 2
fi
if [[ $(uname -sm) != 'Linux x86_64' ]]; then
    echo 'Build this package pair on Linux x86-64.' >&2
    exit 1
fi
out=$(realpath -m -- "$1")
stage=$(mktemp -d -- "$(dirname -- "$out")/.pair.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
mkdir "$stage/dist"
sh "$(dirname -- "$0")/package-linux.sh" "$stage/cerebro" "$2" "$3"
cd "$stage"
./cerebro/cerebro --features | jq -e '
    .matrix == true and .["agent-chat"] == true and .replide == false and .nvenc == false
' >/dev/null || { echo 'Run build-linux.sh both for the standard pair.' >&2; exit 1; }
version=$(./cerebro/cerebro --version)
version=${version#cerebro }
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-dev[0-9]+)?$ ]]; then
    echo 'Unexpected Cerebro version. Check the release build.' >&2
    exit 1
fi
archive() {
    tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - "$1" |
        gzip -n >"dist/$1-$version-linux-x86_64.tar.gz"
}
# Export the shareable layout from the same executable as both installs.
# Keep it separate from the Linux downloads and the private build inputs.
./cerebro/cerebro --export-herdr dist/gallery
test -s dist/gallery/README.md && test -s dist/gallery/layouts/cerebro.json ||
    { echo 'Cerebro did not export the Herdr layout.' >&2; exit 1; }
archive cerebro
mv cerebro/herdr-app cerebro/core .
mv cerebro herdr-cerebro
archive herdr-cerebro
(cd dist && sha256sum -- *.tar.gz > SHA256SUMS)
mv -Tn -- dist "$out"
[[ ! -d dist ]] || { echo 'Output already exists.' >&2; exit 1; }
