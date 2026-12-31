#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Build a private Linux Agent Chat kit without a Matrix worker or profile.
set -eu
umask 077
if [ "$#" -ne 3 ] || [ ! -x "$1" ] || [ ! -x "$2" ] || [ ! -d "$3" ]; then
    echo 'Usage: package-agent.sh READER OBSERVER OUTPUT_DIRECTORY' >&2
    exit 2
fi
reader=$(realpath "$1")
observer=$(realpath "$2")
branch=$(dirname "$observer")/chat-branch
test -x "$branch" || { echo 'Missing sibling chat-branch binary.' >&2; exit 2; }
out=$(realpath "$3")
cd "$(dirname "$0")/.."
version=$(awk -F '"' '/^version =/ {print $2; exit}' Cargo.toml)
test -n "$version"
host=$(awk -F '"' '/^version =/ {print $2; exit}' ../crates/agent-chat/Cargo.toml)
test "$("$reader" --host-version)" = "\"$host\"" &&
    test "$("$observer" --version)" = "chat-observer $host" &&
    test "$("$branch" --version)" = "chat-branch $host" ||
    { echo 'Rebuild the Agent Chat reader and host tools together.' >&2; exit 2; }
name="cerebro-agent-$version-linux-x86_64"
test ! -e "$out/$name.tar.gz"
stage=$(mktemp -d "$out/stage-XXXXXXXX")
root="$stage/$name"
views="$root/mods/cerebro-views"
agent="$root/mods/cerebro-agent"
mkdir -p "$agent" "$views" "$root/layouts"
install -m600 standalone/keys.json standalone/RECIPE.md standalone/HERDR-LICENSE LICENSE "$root/"
install -m600 standalone/layouts/cerebro-agent.json "$root/layouts/"
install -m600 agent-preview.png "$root/preview.png"
install -m600 scripts/cerebro-transcribe.R "$root/cerebro-transcribe.R"
for mod in cerebro-views cerebro-agent; do
    install -m600 "mods/$mod/main.js" "mods/$mod/mod.json" shared/modes.js "$root/mods/$mod/"
done
install -m600 mods/cerebro-views/agents.js mods/cerebro-views/panel.js \
    mods/cerebro-views/recent.js shared/title.js shared/avatar.js standalone/HERDR-LICENSE \
    assets/emoji-?.png assets/EMOJI-NOTICE assets/EMOJI-NAMES-NOTICE "$views/"
install -m600 assets/attach.svg assets/smile.svg assets/mic.svg assets/dismiss.svg assets/stop-recording.svg "$views/"
install -m600 shared/shortcodes.js assets/names.js mods/cerebro-agent/pending.js mods/cerebro-agent/history.js "$agent/"
install -m600 shared/composer.js shared/conversation.js shared/emoji.js assets/glyphs.js "$agent/"
install -s -m700 "$reader" "$agent/reader"
install -m700 "$observer" "$agent/chat-observer"
install -m700 "$branch" "$agent/chat-branch"
bash scripts/notices.sh "$root" agent-chat
tar --owner=0 --group=0 --sort=name -C "$stage" -czf "$stage/$name.tar.gz" "$name"
ln "$stage/$name.tar.gz" "$out/$name.tar.gz"
printf 'Unpacked kit in %s\n' "$root"
sha256sum "$out/$name.tar.gz"
