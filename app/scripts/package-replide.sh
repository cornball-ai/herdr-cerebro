#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
set -eu
umask 077
if [ "$#" -ne 1 ] || [ ! -d "$1" ]; then
    echo 'Usage: sh app/scripts/package-replide.sh OUTPUT_DIRECTORY' >&2
    exit 2
fi
out=$(realpath "$1")
cd "$(dirname "$0")/../.."
version=$(awk -F '"' '/^version =/ {print $2; exit}' crates/replide/Cargo.toml)
name="replide-$version-linux-x86_64"
if [ -e "$out/$name.tar.gz" ] || [ -L "$out/$name.tar.gz" ]; then
    echo "Archive already exists. Choose a different directory for $name.tar.gz." >&2
    exit 1
fi
bash app/scripts/build-linux.sh replide
target=$(cargo metadata --locked --format-version 1 --no-deps | jq -er .target_directory)
bin="$target/release/replide"
test "$("$bin" --version)" = "replide $version"
stage=$(mktemp -d "$out/stage-XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
root="$stage/$name"
mod="$root/mods/replide"
mkdir -p "$mod"
install -m600 app/mods/replide/*.js app/mods/replide/mod.json "$mod/"
install -m700 -s "$bin" "$mod/helper"
install -m600 app/LICENSE crates/replide/README.md "$root/"
bash app/scripts/notices.sh "$root" replide
if grep -Eq '^(agent-chat|cerebro|cerebro-matrix|matrix-sdk|livekit|image|x11-clipboard)[[:space:]]' \
    "$root/rust-packages.tsv"; then
    echo 'Unexpected desktop dependency in standalone replide.' >&2
    exit 1
fi
tar --owner=0 --group=0 --sort=name -C "$stage" -czf "$stage/$name.tar.gz" "$name"
ln "$stage/$name.tar.gz" "$out/$name.tar.gz"
sha256sum "$out/$name.tar.gz"
