#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Exercise the real binaries in one disposable profile without starting Herdr.
set -eu
umask 077
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
target=$(cargo metadata --locked --format-version 1 --no-deps | jq -er .target_directory)

build() {
    name=$1
    shift
    cargo tree --locked -p cerebro -e normal --prefix none "$@" >"$tmp/$name.tree"
    cargo build --locked -p cerebro --bin cerebro "$@"
    mkdir "$tmp/$name"
    cp "$target/debug/cerebro" "$tmp/$name/"
    cp app/launcher/keys.json "$tmp/$name/"
    # Simulate status/ls for fallback launches. Never start a desktop session.
    printf '%s\n' '#!/bin/sh' 'touch "$HOME/started"' 'echo "{\"spaces\":[]}"' >"$tmp/$name/open"
    chmod 700 "$tmp/$name/open"
}

build matrix --no-default-features --features matrix,calls
build agent-chat --no-default-features --features agent-chat
build replide --no-default-features --features replide
build both
for graph in matrix both; do
    grep -q '^webrtc-sys ' "$tmp/$graph.tree"
done
sh app/checks/gallery-install.sh "$tmp/both/cerebro"
# The private tree can also test official and generic packages in one profile.
if [ -f app/assets/server_cornball.png ]; then
    cp app/assets/server_cornball.png "$tmp/both/"
fi
if grep -E '^(agent-chat|cerebro-matrix|matrix-sdk) ' "$tmp/replide.tree" ||
   grep -hE '^replide ' "$tmp/matrix.tree" "$tmp/agent-chat.tree" "$tmp/both.tree"; then
    echo 'Unexpected link to a disabled feature.' >&2
    exit 1
fi
if grep -E '^chrono ' "$tmp/agent-chat.tree"; then
    echo 'Standalone Agent Chat pulled in unmaintained chrono.' >&2
    exit 1
fi
if grep -E '^agent-chat ' "$tmp/matrix.tree" ||
   grep -E '^(cerebro-matrix|matrix-sdk|keyring|livekit|webrtc-sys|twayblade-core) ' \
     "$tmp/agent-chat.tree"; then
    echo "A single-feature build linked the other feature." >&2
    exit 1
fi

run() {
    env -i HOME="$tmp" PATH=/usr/bin:/bin XDG_CONFIG_HOME="$tmp/config" \
        XDG_RUNTIME_DIR="$tmp" "$tmp/$mode/cerebro" "$@"
}

home="$tmp/config/cerebro/herdr"
mods="$home/mods"
layout="$home/layouts/cerebro.json"
mkdir -p "$home/layouts" "$home/private-room" "$mods/local"
touch "$mods/local/custom" "$home/private-room/active.json"
printf '%s\n' '{"children":[
    {"id":"sidebar-footer","content":{"mod":"sheet-side","props":{"part":"foot"}}},
    {"id":"cerebro-content","children":[
        {"content":{"mod":"cerebro-views","props":{}}},
        {"id":"main","content":{"tab":"active"},"size":{"px":712}}]}]}' >"$layout"

check_install() {
    mode=$1
    matrix=$2
    agent=$3
    editor=false
    if [ "$mode" = replide ]; then editor=true; fi
    run --features | jq -e ".replide == $editor" >/dev/null
    run --install
    run --install
    run --features | jq -e ".matrix == $matrix and .[\"agent-chat\"] == $agent" >/dev/null
    run --ticket | jq -e '.dir and .id' >/dev/null
    # This disposable package has no speech host. It must stop before recording.
    run --dictate 22222222-2222-4222-8222-222222222222 | grep -q 'speech-host'
    test -e "$mods/local/custom" && test -e "$home/private-room/active.json" || exit 1
    test "$(jq -r . "$home/private-room/launcher.json")" = "$tmp/$mode/open"
    jq -e --argjson m "$matrix" --argjson a "$agent" '
        (.global["ctrl-f"] == "mod.open:cerebro-direct") == $m and
        (.global["ctrl-shift-space"] == "cerebro-views.toggle") == $a
    ' "$home/keys.json" >/dev/null
    jq -e --argjson m "$matrix" --argjson a "$agent" --argjson r "$editor" '
        (.children[0].content.mod == "cerebro-matrix") == $m and
        .children[1].children[0].content.props == {matrix:$m,agent:$a,replide:$r} and
        (any(..|objects; .mod == "cerebro-agent") == $a) and
        (any(..|objects; .id == "main" and .size.px == 712))
    ' "$layout" >/dev/null
    test ! -e "$mods/cerebro-script/main.js"
    if [ "$editor" = true ]; then
        test -x "$mods/replide/helper"
        for path in app/mods/replide/*.js app/mods/replide/mod.json; do
            cmp "$path" "$mods/replide/${path##*/}"
        done
        run --script | grep -q 'Missing selection'
    else
        test ! -e "$mods/replide"
        run --script | grep -q unavailable
    fi
    if [ "$agent" = true ]; then
        test -x "$mods/cerebro-agent/reader"
        cmp app/shared/conversation.js "$mods/cerebro-agent/conversation.js"
        grep -q 'cerebro-views.chat' "$mods/cerebro-views/mod.json"
    else
        test ! -e "$mods/cerebro-agent"
        test "$(jq -r .palette "$mods/cerebro-views/mod.json")" = null
        run --thread | grep -q unavailable
    fi
    if [ "$matrix" = true ]; then
        test -f "$mods/cerebro-matrix/mod.json"
        cmp app/assets/NOTICE "$mods/cerebro-views/SERVER-ICONS"
        if [ -f "$tmp/$mode/server_cornball.png" ]; then
            cmp app/assets/server_cornball.png "$mods/cerebro-views/server_cornball.png"
            cmp LICENSES/LicenseRef-Cornball-Logo.txt "$mods/cerebro-views/LicenseRef-Cornball-Logo.txt"
        else
            test ! -e "$mods/cerebro-views/server_cornball.png"
            test ! -e "$mods/cerebro-views/LicenseRef-Cornball-Logo.txt"
        fi
        cmp app/mods/cerebro-direct/create.js "$mods/cerebro-direct/create.js"
        cmp app/mods/cerebro-direct/member.js "$mods/cerebro-direct/member.js"
        cmp app/shared/conversation.js "$mods/cerebro-direct/conversation.js"
    else
        test ! -e "$mods/cerebro-direct"
        test ! -e "$mods/cerebro-views/server_cornball.png"
        test ! -e "$mods/cerebro-views/LicenseRef-Cornball-Logo.txt"
        test ! -e "$mods/cerebro-matrix"
        run --panel | grep -q unavailable
    fi
    if [ "$mode" != both ]; then
        run --share | grep -q unavailable
    fi
    echo "Verified $mode"
}

check_install matrix true false
if [ -f "$tmp/both/server_cornball.png" ]; then
    mode=both
    mv "$tmp/both/server_cornball.png" "$tmp/official"
    ln -s "$tmp/official" "$tmp/both/server_cornball.png"
    if run --install 2>"$tmp/link-error"; then exit 1; fi
    grep -q 'Unexpected Cornball logo' "$tmp/link-error"
    test ! -e "$mods/cerebro-views/server_cornball.png"
    unlink "$tmp/both/server_cornball.png"
    mv "$tmp/official" "$tmp/both/server_cornball.png"
fi
check_install both true true
check_install matrix true false
check_install both true true
check_install agent-chat false true
check_install replide false false
# Switching back to the default package removes the editor, never personal files.
printf 'print(42)\n' > "$mods/replide/personal.R"
mode=both
run --install
test ! -e "$mods/replide/main.js"
test ! -L "$mods/replide/helper"
test "$(cat "$mods/replide/personal.R")" = 'print(42)'
mv "$mods/replide/personal.R" "$tmp/personal.R"
check_install matrix true false
check_install both true true
# Simulate a partial pre-inventory installation. Only retain actual
# unmodified dev25 files. Feature switches must also restore missing ones.
for single in matrix agent-chat; do
    mv "$home/private-room/installed.json" "$tmp/$single.json"
    jq -r --slurpfile stock app/dev25/mods.json '
        to_entries[] | select(.value != $stock[0][.key]) | .key
    ' "$tmp/$single.json" | while IFS= read -r path; do
        mv "$mods/$path" "$tmp/$single-$(echo "$path" | tr / -)"
    done
    if [ "$single" = matrix ]; then
        check_install matrix true false
    else
        check_install agent-chat false true
    fi
    check_install both true true
done

# Existing Matrix tabs have an inert explanation when Matrix is disabled.
touch "$home/private-room/room.space"
mode=agent-chat
run --install
cmp "$mods/cerebro-direct/main.js" app/mods/cerebro-direct/disabled.js
test ! -e "$mods/cerebro-direct/composer.js"
mode=both
run --install
cmp "$mods/cerebro-direct/main.js" app/mods/cerebro-direct/main.js

# Deleted defaults stay absent even after removing and reinstalling the feature.
jq -e '.["layout:cerebro"]["ctrl-shift-n"] == "cerebro-views.new-home"' "$home/keys.json" >/dev/null
jq 'del(.global["ctrl-f"], .global["ctrl-shift-space"], .["layout:cerebro"]["ctrl-shift-n"])' \
    "$home/keys.json" >"$tmp/modified"
mv "$tmp/modified" "$home/keys.json"
for mode in matrix replide both agent-chat replide both replide both; do
    run --install
    jq -e '.global["ctrl-f"] == null and .global["ctrl-shift-space"] == null and
        .["layout:cerebro"]["ctrl-shift-n"] == null' \
        "$home/keys.json" >/dev/null
done
# A normal launch can use an existing profile even when migration fails.
mode=matrix
fallback() {
    if run --install 2>"$tmp/error"; then exit 1; fi
    grep -q "$1" "$tmp/error"
    run 2>"$tmp/notice"
    grep -q 'Opening Herdr with the existing profile' "$tmp/notice"
    mv "$tmp/started" "$tmp/started-$1"
    cmp "$home/private-room/helper" "$tmp/both/cerebro"
}
for broken in "$layout" "$home/keys.json"; do
    mv "$broken" "$tmp/backup"
    printf '{' >"$broken"
    fallback "$(basename "$broken")"
    test "$(cat "$broken")" = '{'
    mv "$tmp/backup" "$broken"
done
printf '%s\n' '// local edit' >>"$mods/cerebro-agent/main.js"
fallback 'main.js'
grep -q 'cerebro-agent/main.js' "$tmp/error"
grep -q 'local Cerebro mod has edits' "$tmp/error"
grep -q 'local edit' "$mods/cerebro-agent/main.js"
cmp "$home/private-room/helper" "$tmp/both/cerebro"
