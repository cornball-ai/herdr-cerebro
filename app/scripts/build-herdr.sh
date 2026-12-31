#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Build only the upstream mod host, separate from the native preview.
set -euo pipefail
umask 077
if [[ $# != 2 || $(uname -sm) != 'Linux x86_64' ]]; then
    echo 'Usage on Linux x86-64: bash app/scripts/build-herdr.sh HERDR_CHECKOUT NEW_DIRECTORY' >&2
    exit 2
fi
upstream=$(realpath -e "$1")
out=$(realpath -m "$2")
[[ ! -e $out ]] || { echo 'Choose a new output directory.' >&2; exit 1; }
root=$(cd "$(dirname "$0")/../.." && pwd)
rev=4e6c8b3b3a146925aeae9069d4c06d328c2c44a1
ghostty=$upstream/vendor/ghostty
if [[ $(git -C "$ghostty" rev-parse HEAD) != "$(git -C "$upstream" rev-parse "$rev:vendor/ghostty")" ]] ||
    [[ -n $(git -C "$ghostty" status --porcelain) ]]; then
    echo 'Initialize the unmodified Ghostty submodule from Herdr v0.1.21.' >&2
    exit 1
fi

# Zig caches downloads inside the upstream Ghostty submodule. Apply the
# Herdr patch only to a fresh archive, separate from the native preview.
CARGO_TARGET_DIR=$(realpath -m "${HERDR_TARGET_DIR:-$root/target/herdr-linux}")
export CARGO_TARGET_DIR
mkdir -p "$CARGO_TARGET_DIR"
# The stage name appears in compiler diagnostics embedded in the binary.
# Reserve it atomically and only remove a directory created by this build.
stage=$CARGO_TARGET_DIR/herdr-source
mkdir -m700 "$stage"
trap 'rm -rf -- "$stage"' EXIT
mkdir "$stage/herdr"
git -C "$upstream" archive "$rev" | tar -x -C "$stage/herdr"
ln -s "$root/vendor/llrt_crypto" "$stage/llrt_crypto"
cd "$stage/herdr"
rmdir vendor/ghostty
ln -s "$ghostty" vendor/ghostty
GIT_CEILING_DIRECTORIES="$stage" git apply "$root/app/patches/herdr-0.1.21.patch"
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$CARGO_TARGET_DIR=/build"
# QuickJS also embeds C source filenames. Rust's path mapping does not cover them.
export CFLAGS="${CFLAGS:+$CFLAGS }-ffile-prefix-map=$CARGO_TARGET_DIR=/build"
cargo tree --locked -p herdr-app --edges normal --prefix none -i zbus@5.19.2 | grep -Fx 'zbus v5.19.2'
tree=$(cargo tree --locked -p herdr-app --edges normal --prefix none -i rsa)
grep -Fxq 'rsa v0.10.0' <<< "$tree"
grep -Fq 'llrt_crypto v0.9.0-beta (' <<< "$tree"
features=$(cargo tree --locked -p herdr-app --edges normal,features -i rsa)
grep -Fq 'rsa feature "getrandom"' <<< "$features"
cargo tree --locked -p herdr-app --edges normal --prefix none -i p521 | grep -Fx 'p521 v0.14.1'
bash "$root/scripts/linux-cargo.sh" build --locked --release -p herdr-app
mkdir -m700 "$out"
install -m700 -s "$CARGO_TARGET_DIR/release/herdr-app" "$out/herdr-app"
if grep -aFq -e "$HOME/" -e "$CARGO_TARGET_DIR/" "$out/herdr-app"; then
    echo 'The desktop binary includes a local build path.' >&2
    exit 1
fi
install -m600 LICENSE THIRD-PARTY-NOTICES "$out/"
install -m600 assets/icons/herdr-ui-icon-clean.svg "$out/herdr-app.svg"
HERDR_APP="$out/herdr-app" sh "$root/app/checks/quickjs.sh"
cd "$out"
sha256sum herdr-app THIRD-PARTY-NOTICES LICENSE > build.sha256
