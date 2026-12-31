#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later

# Run via hc exec with one binary stream. The host name never enters this
# script. Stage both binaries before exposing either in the Core's PATH.
set -eu
umask 077
fail() { printf '%s\n' "$1"; exit 0; }
test "$(uname -sm)" = 'Linux x86_64' || fail platform
for command in head cat mkdir mktemp chmod ln rm sha256sum; do
    command -v "$command" >/dev/null || fail utilities
done
ln --version >/dev/null 2>&1 || fail utilities
case ${HOME:-} in /*) ;; *) fail path ;; esac
bin=$HOME/.local/bin
case ":$PATH:" in *":$bin:"*) ;; *) fail path ;; esac
for dir in "$HOME/.local" "$bin"; do
    test ! -L "$dir" || fail conflict
    if test ! -d "$dir"; then mkdir -- "$dir" || fail path; fi
done
for tool in chat-observer chat-branch; do
    resolved=$(command -v "$tool" || :)
    test -z "$resolved" || test "$resolved" = "$bin/$tool" || fail conflict
    test ! -L "$bin/$tool" || fail conflict
done

stage=$(mktemp -d "$bin/.cerebro-XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
trap 'exit 1' HUP INT TERM
head -c "$1" > "$stage/chat-observer"
cat > "$stage/chat-branch"
verify() {
    file=$1
    expected=$2
    test -f "$file" && test ! -L "$file" &&
        test "$(sha256sum < "$file")" = "$expected  -"
}
for tool in chat-observer chat-branch; do
    if test "$tool" = chat-observer; then hash=$2; else hash=$3; fi
    verify "$stage/$tool" "$hash" || fail transfer
    if test -e "$bin/$tool"; then
        verify "$bin/$tool" "$hash" && test -x "$bin/$tool" || fail conflict
    fi
    chmod 700 "$stage/$tool"
    test "$("$stage/$tool" --version)" = "$tool $4" || fail platform
done
# Create only. Expose the observer last so setup is still offered after
# an interruption, and a retry can reuse a matching branch tool.
for tool in chat-branch chat-observer; do
    if test "$tool" = chat-observer; then hash=$2; else hash=$3; fi
    if ! ln -T -- "$stage/$tool" "$bin/$tool" 2>/dev/null; then
        if ! verify "$bin/$tool" "$hash" || ! test -x "$bin/$tool"; then
            fail conflict
        fi
    fi
done
printf '%s\n' ready
