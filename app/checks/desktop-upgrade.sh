#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Exercise two full Linux bundles on a virtual display, including a local
# transport to a second, disposable Core. Never use the caller's Core or SSH.
set -eu
umask 077
if [ "$#" = 2 ]; then
    old=$(realpath "$1")
    new=$(realpath "$2")
    for pkg in "$old" "$new"; do
        for file in cerebro open herdr-app/herdr-app core/hc; do
            test -x "$pkg/$file" || { echo "Missing $pkg/$file" >&2; exit 1; }
        done
    done
    lab=$(mktemp -d /tmp/cb.XXXXXXXX)
    trap 'rm -rf -- "$lab"' EXIT
    mkdir "$lab/home" "$lab/run" "$lab/peer" "$lab/remote-run"
    env -i HOME="$lab/home" XDG_RUNTIME_DIR="$lab/run" SHELL=/bin/sh USER="$(id -un)" \
        PATH=/usr/bin:/bin LIBGL_ALWAYS_SOFTWARE=1 \
        xvfb-run -a sh "$0" --isolated "$lab" "$old" "$new"
    exit
fi
test "$#" = 4 && test "$1" = --isolated || {
    echo 'Usage: sh app/checks/desktop-upgrade.sh OLD_FULL_BUNDLE NEW_FULL_BUNDLE' >&2
    exit 2
}
lab=$2
old=$3
new=$4
case "$lab" in /tmp/cb.????????) ;; *) exit 2 ;; esac
test "$HOME" = "$lab/home" && test "$XDG_RUNTIME_DIR" = "$lab/run" || exit 2
cd "$lab"
local_core() { HC_SESSION=work "$old/core/hc" "$@"; }
remote_core() {
    env -i HOME="$lab/peer" XDG_RUNTIME_DIR="$lab/remote-run" PATH=/usr/bin:/bin \
        SHELL=/bin/sh USER="$USER" "$old/core/hc" "$@"
}
active=$old
test_root=$HOME/.local/share/cerebro-development
development() {
    env HOME="$test_root/home" XDG_CONFIG_HOME="$test_root/config" \
        XDG_STATE_HOME="$test_root/state" XDG_DATA_HOME="$test_root/data" \
        XDG_RUNTIME_DIR="$lab/run/cerebro-dev" "$@"
}
finish() {
    if [ -d "$test_root/config/cerebro/herdr" ]; then
        development "$new/open" do app.quit '{}' >/dev/null 2>&1 || :
        development HC_SESSION=cerebro "$new/core/hc" server stop >/dev/null || :
    fi
    "$active/open" do app.quit '{}' >/dev/null 2>&1 || :
    local_core server stop >/dev/null || :
    remote_core server stop >/dev/null || :
}
trap finish EXIT
mkdir -p peer/.local/bin
ln -s "$old/core/hc" peer/.local/bin/hc
ln -s "$old/core/hc" peer/.local/bin/herdr-core
remote_core server start >/dev/null
local_core server start >/dev/null
via="env -i HOME=$lab/peer XDG_RUNTIME_DIR=$lab/remote-run USER=$USER"
via="$via SHELL=/bin/sh PATH=$lab/peer/.local/bin:/usr/bin:/bin sh -c"
local_core machine add --name peer --via "$via" >/dev/null
connected() {
    for attempt in $(seq 1 60); do
        if local_core machine ls | jq -e 'any(.machines[];
            .name=="peer" and .state=="connected")' >/dev/null; then return 0; fi
        sleep 0.2
    done
    return 1
}
connected
"$old/cerebro" --install
profile=$HOME/.config/cerebro/herdr
echo work > "$profile/core-session"
"$old/cerebro"
"$old/open" do space.new '{"name":"Local"}' > local.json
"$old/open" do space.new '{"name":"Remote","machine":"peer"}' > remote.json
verify() {
    "$active/open" status | jq -e --slurpfile expected remote.json '
        .layout=="cerebro" and .errors==[] and .space==$expected[0].space and
        .tab==$expected[0].tab' >/dev/null || return 1
    "$active/open" ls > spaces.json || return 1
    local_core ls > terminals.json || return 1
    for row in local.json remote.json; do
        jq -e --slurpfile e "$row" 'any(.spaces[]; .id==$e[0].space and
            any(.tabs[]; .id==$e[0].tab))' spaces.json >/dev/null || return 1
        jq -e --slurpfile e "$row" 'any(.terminals[]; .address==$e[0].terminal and
            .state=="live")' terminals.json >/dev/null || return 1
    done
}
settle() {
    for attempt in $(seq 1 50); do
        if verify; then return 0; fi
        sleep 0.2
    done
    echo 'Missing Space, focused tab or running terminal' >&2
    return 1
}
settle
"$old/open" do app.quit '{}' >/dev/null
for attempt in $(seq 1 40); do
    if ! "$old/open" status >/dev/null 2>&1; then break; fi
    sleep 0.2
done
if "$old/open" status >/dev/null 2>&1; then exit 1; fi
active=$new
"$new/cerebro"
cmp "$new/cerebro" "$profile/private-room/helper"
connected
settle
echo "Verified the existing machine, both live terminals, Spaces and focused remote tab."

# Run both windows together. Inspect only the workers installed inside this lab.
# An existing non-private folder must not prevent the Matrix sidebar from starting.
runtime="$lab/run/cerebro-dev"
mkdir -m700 "$runtime" "$runtime/cerebro"
chmod 0775 "$runtime/cerebro"
"$new/cerebro" --dev
development "$new/open" do space.new '{"name":"Development"}' >/dev/null
development "$new/open" ls | jq -e 'any(.spaces[]; .name=="Development") and
    all(.spaces[]; .name!="Local" and .name!="Remote")' >/dev/null
settle
jq -e 'all(.spaces[]; .name!="Development")' spaces.json >/dev/null
worker() {
    helper="$1/cerebro/herdr/private-room/helper"
    pid=$(pgrep -f "^$helper --worker$") || return 1
    test "$(readlink "/proc/$pid/exe")" = "$helper" || return 1
    grep -zFxq "TWAYBLADE_HERDR_KEYRING=$2" "/proc/$pid/environ"
}
for attempt in $(seq 1 50); do
    if test -S "$lab/run/cerebro/reader-v2.sock" &&
       test -S "$runtime/cerebro-private/reader-v2.sock" &&
       worker "$HOME/.config" 1ee8712d-9619-4213-952f-afcff701fe8b &&
       worker "$test_root/config" 7014e295-ef80-4273-9b3d-463de639f4a0; then
        test "$(stat -c %a "$runtime/cerebro")" = 775
        test "$(stat -c %a "$runtime/cerebro-private")" = 700
        test -z "$(ls -A "$runtime/cerebro")"
        echo "Verified separate Spaces, Matrix workers, sockets and keyring namespaces."
        exit 0
    fi
    sleep 0.2
done
echo 'Missing or misconfigured Matrix worker in the simultaneous desktop test.' >&2
exit 1
