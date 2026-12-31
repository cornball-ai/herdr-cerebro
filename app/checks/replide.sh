#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Exercise the actual archive with no desktop profile or running Herdr Core.
set -eu
umask 077
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
sh app/scripts/package-replide.sh "$tmp"
tar -xzf "$tmp"/replide-*.tar.gz -C "$tmp"
kit=$(echo "$tmp"/replide-*/)
mod="$kit/mods/replide"
test -x "$mod/helper"
test -s "$kit/rust-notices"
test "$(find "$kit/mods" -mindepth 1 -maxdepth 1 -printf '%f')" = replide
test ! -e "$kit/layouts" && test ! -e "$kit/keys.json" || exit 1
for path in app/mods/replide/*.js app/mods/replide/mod.json; do
    cmp "$path" "$mod/${path##*/}"
done
jq -e '.palette[] | .command=="mod.open" and .args.name=="replide"' "$mod/mod.json" >/dev/null
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/rt" HC_SESSION=replide-check
mkdir "$HOME" "$XDG_RUNTIME_DIR"
unset HC_SOCKET HC_TERMINAL_ID HERDR_APP_HOME
for action in --thread --panel --share --compose --dictate; do
    "$mod/helper" "$action" | jq -e '.error == "Unknown replide command."' >/dev/null
done
# A missing hc must fail closed. Never connect to a running console in this test.
ticket=$("$mod/helper" --ticket)
id=$(printf '%s' "$ticket" | jq -er .id)
file=$(printf '%s' "$ticket" | jq -er .dir)/$id.draft
printf '%s\n' '{"pin":{"address":"t1","program":"R","created":1,"pid":2,"foreground":3},"text":"1+1"}' >"$file"
PATH="$tmp" "$mod/helper" --script "$id" | jq -e '.refused and .error' >/dev/null
test ! -e "$file"
test ! -e "$HOME/.config"
echo "Verified standalone replide"
