#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Pass a built desktop bundle. Keep the real launcher and replace only Herdr.
set -eu
umask 077
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir -p "$tmp/pkg/herdr-app" "$tmp/home" "$tmp/run"
cp "$1/cerebro" "$1/open" "$1/keys.json" "$tmp/pkg/"
install -m700 "$(dirname "$0")/fixtures/first-run.sh" "$tmp/pkg/herdr-app/herdr-app"
app="$tmp/pkg/cerebro"
config="$tmp/config"
state="$tmp/state/herdr-core"
for name in default cerebro; do
    mkdir -p "$state/$name"
    printf '%s\n' '{"id":"0123456789abcdef0123456789abcdef"}' > "$state/$name/core.json"
done
mkdir "$state/broken"
ln -s "$state/default" "$state/link"
run() {
    env -i HOME="$tmp/home" XDG_STATE_HOME="$tmp/state" XDG_CONFIG_HOME="$config" \
        XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data" PATH=/usr/bin:/bin \
        HC_SESSION=untrusted TEST_ROOT="$tmp" RESPONSE="$response" "$app" "$@"
}
response=cancel
pin="$config/cerebro/herdr/core-session"
run --install
test ! -e "$pin"
test ! -e "$tmp/menu"
run
test ! -e "$pin"
test ! -e "$tmp/launched"
jq -e '.children[0].content.props.cores==["cerebro","default"]' "$tmp/menu" >/dev/null
response=bogus
if run; then exit 1; fi
test ! -e "$pin"
response=replace
if run; then exit 1; fi
test ! -e "$pin"
response=existing
run
test "$(cat "$pin")" = default
test "$(cat "$tmp/launched")" = default
response=fail
run
if run --install --separate; then exit 1; fi
test "$(cat "$pin")" = default
run --dev --install
run --dev
root="$tmp/data/cerebro-development"
test -x "$root/config/cerebro/herdr/private-room/helper"
test "$(cat "$root/config/cerebro/herdr/core-session")" = cerebro
test "$(cat "$pin")" = default
test -e "$tmp/dev"
config="$tmp/separate"
response=separate
run
test "$(cat "$config/cerebro/herdr/core-session")" = cerebro-2
test "$(cat "$tmp/launched")" = cerebro-2
config="$tmp/cli"
response=fail
for name in ../outside broken link absent; do
    if run --install --core "$name"; then exit 1; fi
done
run --install --core default
run
test "$(cat "$tmp/launched")" = default
config="$tmp/fresh"
mv "$state" "$tmp/other"
run
test "$(cat "$tmp/launched")" = cerebro
echo "Verified first-run choices, cancellation, changed identity, upgrades and development isolation."
