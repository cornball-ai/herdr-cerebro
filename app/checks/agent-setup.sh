#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later

# Pass the build directory and optionally a packaged standalone reader.
# Two disposable Cores, only local command transport, no user profile or SSH.
set -eu
umask 077
build=$(realpath "$1")
entry=
if test "$#" = 2; then entry=$(realpath "$2"); fi
installer=$(realpath "$(dirname "$0")/../../crates/agent-chat/src/install-agent.sh")
hc=$(realpath "$(command -v hc)")
lab=$(mktemp -d /tmp/cb.XXXXXXXX)
mkdir "$lab/client" "$lab/agent" "$lab/left" "$lab/right" "$lab/bundle" "$lab/bundle/bin"
cd "$lab"
isolated() {
    env -i USER="$(id -un)" SHELL=/bin/sh PATH=/usr/bin:/bin "$@"
}
desktop() { isolated HOME="$lab/client" XDG_RUNTIME_DIR="$lab/left" "$hc" "$@"; }
reader() {
    isolated HOME="$lab/client" XDG_RUNTIME_DIR="$lab/left" PATH="$lab/bundle:/usr/bin:/bin" \
        "${entry:-$lab/helper}" "$@"
}
worker() {
    isolated HOME="$lab/agent" XDG_RUNTIME_DIR="$lab/right" \
        PATH="$lab/agent/.local/bin:/usr/bin:/bin" "$hc" "$@"
}
cleanup() {
    desktop server stop >/dev/null || :
    worker server stop >/dev/null || :
    rm -rf -- "$lab"
}
trap cleanup EXIT
mkdir -p agent/.local/bin
ln -s "$hc" agent/.local/bin/hc
ln -s "$hc" agent/.local/bin/herdr-core
ln -s "$hc" bundle/hc
cp "$build/cerebro" ./helper
cp "$build/chat-observer" "$build/chat-branch" bundle/bin/
printf '"%s/bundle/open"\n' "$lab" > launcher.json
worker server start >/dev/null
desktop server start >/dev/null
via="env -i HOME=$lab/agent XDG_RUNTIME_DIR=$lab/right USER=$(id -un)"
via="$via SHELL=/bin/sh PATH=$lab/agent/.local/bin:/usr/bin:/bin sh -c"
desktop machine add --name peer --via "$via" >/dev/null
for attempt in $(seq 1 60); do
    if desktop machine ls | jq -e 'any(.machines[]; .name=="peer" and .state=="connected")' >/dev/null; then break; fi
    sleep 0.2
done
test "$(desktop exec --on peer -- /usr/bin/printenv HOME)" = "$lab/agent"
bin=agent/.local/bin
# An ordinary read may offer setup, but cannot create either helper.
reader --thread peer claude 1 "" | jq -e '.setup==true'
test ! -e "$bin/chat-observer"
test ! -e "$bin/chat-branch"
test "$(isolated HOME="$lab/agent" PATH="$lab/$bin:/usr/bin:/bin" sh "$installer" \
    24 wrong wrong bad </dev/null)" = transfer
test ! -e "$bin/chat-observer" && test ! -e "$bin/chat-branch"
reader --install-agent "" |jq -e '.error != null'
printf keep >"$bin/chat-branch"
reader --install-agent peer |jq -e '.error | contains("conflicts")'
test "$(cat "$bin/chat-branch")" = keep
test ! -e "$bin/chat-observer"
mv "$bin/chat-branch" ./keep
ln -s "$lab/keep" "$bin/chat-branch"
reader --install-agent peer |jq -e '.error | contains("conflicts")'
test "$(cat keep)" = keep
test ! -e "$bin/chat-observer"
unlink "$bin/chat-branch"
if test -z "$entry"; then
    cp bundle/bin/chat-branch "$bin/chat-branch"
    before=$(stat -c %i "$bin/chat-branch")
    reader --install-agent peer |jq -e '.ready==true'
    test "$before" = "$(stat -c %i "$bin/chat-branch")"
else
    test "$(basename "$entry")" = reader
    reader --install-agent peer |jq -e '.ready==true'
fi
reader --install-agent peer |jq -e '.ready==true'
for tool in chat-observer chat-branch; do
    cmp "bundle/bin/$tool" "$bin/$tool"
    test "$(stat -c %a "$bin/$tool")" = 700
    test "$(desktop exec --on peer -- "$tool" --version)" = "$(bundle/bin/"$tool" --version)"
done
test -z "$(find "$bin" -name '.cerebro-*')"
echo 'Isolated agent setup passed.'
