#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
umask 077
scripts=$(cd "$(dirname "$0")/../scripts" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
unset CEREBRO_RELEASE_PATTERNS GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git init -q -b fixture "$tmp/repo"
cd "$tmp/repo"
git config user.name Fixture
git config user.email fixture@example.invalid
dirs=(.cargo .github LICENSES app crates desktop docs layouts matrix mods qa scripts vendor)
for dir in "${dirs[@]}"; do
    mkdir "$dir"
    touch "$dir/.keep"
done
files=(BUILD.md Cargo.lock Cargo.toml LICENSE README.md RECIPE.md keys.json preview.png)
touch "${files[@]}"
printf 'private-only\n' > .gitignore
printf 'private instructions\n' > AGENTS.md
mkdir -p vendor/ghostty/src/crash/testdata
touch vendor/ghostty/src/crash/testdata/macos.dmp
mkdir app/assets
touch app/assets/server_cornball.png app/assets/server_cornball.png.license
printf 'historic-only\n' > app/message
git add -- "${dirs[@]}" "${files[@]}" AGENTS.md .gitignore
git commit -qm history
printf 'reviewed\n' > app/message
git commit -qm candidate -- app/message
printf 'dirty\n' > app/message
touch private-only untracked
exporter=(bash "$scripts/export-source.sh")
"${exporter[@]}" "$tmp/first.tar.gz"
"${exporter[@]}" "$tmp/second.tar.gz"
cmp "$tmp/first.tar.gz" "$tmp/second.tar.gz"
gzip -dc "$tmp/first.tar.gz" > "$tmp/first.tar"
if git get-tar-commit-id < "$tmp/first.tar"; then exit 1; fi
tar -xf "$tmp/first.tar" -C "$tmp"
[[ $(cat "$tmp/cerebro/app/message") = reviewed ]]
test -f "$tmp/cerebro/LICENSES/.keep"
for name in BUILD.md RECIPE.md keys.json preview.png mods/.keep layouts/.keep; do
    test -f "$tmp/cerebro/$name"
done
for name in .git AGENTS.md private-only untracked vendor/ghostty/src/crash/testdata/macos.dmp \
        app/assets/server_cornball.png app/assets/server_cornball.png.license; do
    [[ ! -e $tmp/cerebro/$name ]]
done
if "${exporter[@]}" "$tmp/first.tar.gz" 2>/dev/null; then exit 1; fi
cmp "$tmp/first.tar.gz" "$tmp/second.tar.gz"

reject() {
    if "${exporter[@]}" "$tmp/rejected.tar.gz" >"$tmp/log" 2>&1; then
        echo "Export unexpectedly succeeded at $1" >&2
        exit 1
    fi
    [[ ! -e $tmp/rejected.tar.gz ]]
}
printf 'binary\0ghp_%040d' 1 > app/.hidden
git add -- app/.hidden
git commit -qm binary
reject binary
grep -q 'app/.hidden' "$tmp/log"
if grep -q 'ghp_' "$tmp/log"; then exit 1; fi
printf 'local-fixture\n' > app/.hidden
git commit -qm private -- app/.hidden
printf 'local-fixture\n' > "$tmp/private"
export CEREBRO_RELEASE_PATTERNS=$tmp/private
reject private
git mv app/.hidden app/local-fixture
printf 'clean\n' > app/local-fixture
git add -- app/local-fixture
git commit -qm filename
reject filename
export CEREBRO_RELEASE_PATTERNS=$tmp/missing
reject missing
grep -q 'Missing or empty' "$tmp/log"
unset CEREBRO_RELEASE_PATTERNS
"${exporter[@]}" "$tmp/clean.tar.gz"
touch unexpected
git add -- unexpected
git commit -qm unexpected
reject top-level
git rm -q -- unexpected
printf '.keep export-ignore\n' > app/.gitattributes
git add -- app/.gitattributes
git commit -qm ignored
reject export-ignore
git rm -q -- app/.gitattributes
ln -s ../README.md app/link
git add -- app/link
git commit -qm symlink
reject symlink
grep -q 'non-regular' "$tmp/log"
git rm -q -- app/link
mkdir -p matrix/vendor/test/src/nvidia/NvCodec
touch matrix/vendor/test/src/nvidia/NvCodec/NvEncoder.cpp
git add -- matrix/vendor/test/src/nvidia/NvCodec/NvEncoder.cpp
git commit -qm sample-path
reject sample-path
grep -q NvCodec "$tmp/log"
git mv matrix/vendor/test/src/nvidia/NvCodec/NvEncoder.cpp matrix/renamed.cpp
printf '%s%s\n' 'NVIDIA end user ' 'license agreement' > matrix/renamed.cpp
git add -- matrix/renamed.cpp
git commit -qm sample-header
reject sample-header
grep -q renamed.cpp "$tmp/log"

check=(bash "$scripts/check-webrtc.sh")
printf '%s\n' 'int main() {}' | c++ -x c++ - -o "$tmp/plain"
"${check[@]}" "$tmp/plain"
strip "$tmp/plain"
if "${check[@]}" "$tmp/plain" 2>/dev/null; then exit 1; fi
printf '%s\n' 'struct NvEncoder { void EncodeFrame(); };' \
    'void NvEncoder::EncodeFrame() {}' 'int main() {}' | c++ -x c++ - -o "$tmp/wrapper"
if "${check[@]}" "$tmp/wrapper" 2>"$tmp/log"; then exit 1; fi
grep -q 'sample backend' "$tmp/log"
for name in WelsCreateSVCEncoder LK_ff_h264_decoder LK_ff_aac_decoder ff_hevc_decoder; do
    printf 'extern "C" void %s() {}\nint main() {}\n' "$name" |
        c++ -x c++ - -o "$tmp/codec"
    if "${check[@]}" "$tmp/codec" 2>"$tmp/log"; then exit 1; fi
    grep -q 'bundled H.264' "$tmp/log"
done

mkdir -p "$tmp/bundle"
cd "$tmp/bundle"
screen=(bash "$scripts/release-screen.sh" .)
block() {
    if "${screen[@]}" > "$tmp/log" 2>&1; then
        echo "Screen missed $1" >&2
        exit 1
    fi
}
touch server_cornball.png
block artwork
mv server_cornball.png "$tmp/placeholder"
if [[ -f $scripts/../assets/server_cornball.png ]]; then
    cp "$scripts/../assets/server_cornball.png" renamed.png
    block renamed-artwork
    mv renamed.png server_cornball.png
    cp "$tmp/plain" cerebro
    mkdir licenses
    cp "$scripts/../../LICENSES/LicenseRef-Cornball-Logo.txt" licenses/
    bash "$scripts/release-screen.sh" --official .
    mv server_cornball.png "$tmp/verified-logo"
fi
printf 'syt_%030d' 1 > sample
block matrix
printf 'eyJ%010d.eyJ%05d.%010d' 1 2 3 > sample
block jwt
mv sample id_ecdsa
truncate -s 0 id_ecdsa
block filename
mv id_ecdsa player.so.2
block versioned-library
mv player.so.2 player.so
block library
mv player.so player.so.init.c
"${screen[@]}"
printf '%s%s\n' '-----BEGIN ' 'PRIVATE KEY-----' > player.so.init.c
block header
mv player.so.init.c "$tmp/placeholder"
mkdir media-libs
block media-directory
echo 'Source export checks passed.'
