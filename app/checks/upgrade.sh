#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Start with a real prior installer. CI supplies the base commit of the PR.
set -eu
umask 077
cd "$(dirname "$0")/../.."
test "$#" = 1 || { echo 'Usage: sh app/checks/upgrade.sh PREVIOUS_COMMIT' >&2; exit 2; }
ref=$(git rev-parse --verify --end-of-options "$1^{commit}")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/source" "$tmp/old" "$tmp/new" "$tmp/home" "$tmp/run" "$tmp/data"
touch "$tmp/.disposable"
git archive "$ref" | tar -x -C "$tmp/source"
# Backfill only the test module for releases that predate this fixture.
# Both binaries use their own production code and locked SDK.
fixture=crates/cerebro-matrix/src/history/receipts/tests
if [ ! -f "$tmp/source/$fixture/upgrade.rs" ]; then
    cp "$fixture/wire.rs" "$fixture/upgrade.rs" "$tmp/source/$fixture/"
fi
target=$(cargo metadata --locked --format-version 1 --no-deps | jq -er .target_directory)
build() (
    # The two trees can have different code under the same local crate
    # name and version. Never mix the old tree's artifacts into this one.
    target=$3
    export CARGO_TARGET_DIR="$target"
    cd "$1"
    cargo build --locked -p cerebro --bin cerebro
    install -m700 -s "$target/debug/cerebro" "$2/cerebro"
    rustc --edition 2024 app/launcher/open.rs -o "$2/open"
    cp app/launcher/keys.json "$2/"
    cargo test --locked -p cerebro-matrix --lib --no-run --message-format=json-render-diagnostics \
        > "$2/build"
    testbin=$(jq -er 'select(.executable and .target.name=="cerebro_matrix" and .profile.test)
        | .executable' "$2/build")
    install -m700 -s "$testbin" "$2/matrix-test"
)
build "$tmp/source" "$tmp/old" "$tmp/base-target"
build . "$tmp/new" "$target"
sh app/checks/onboarding.sh "$tmp/new"
echo "Upgrading $("$tmp/old/cerebro" --version) to $("$tmp/new/cerebro" --version)"
run() {
    env -i HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state" \
        XDG_DATA_HOME="$tmp/data" XDG_RUNTIME_DIR="$tmp/run" PATH=/usr/bin:/bin \
        CEREBRO_UPGRADE_ROOT="$tmp" "$@"
}
profile="$tmp/config/cerebro/herdr"
private="$profile/private-room"
core="$tmp/state/herdr-core/work"
slot=30000000-0000-4000-8000-000000000001
key=30000000-0000-4000-8000-000000000003
run "$tmp/old/cerebro" --install
cmp "$tmp/old/cerebro" "$private/helper"
mkdir -p "$core" "$profile/layouts" "$tmp/home/.local/bin"
printf '%s\n' work > "$profile/core-session"
printf '%s\n' '{"id":"00112233445566778899aabbccddeeff"}' > "$core/core.json"
printf '%s\n' '[{"name":"worker","target":"worker.invalid"}]' > "$core/machines.json"
printf '%s\n' '{"t1":{"state":"live","name":"running"}}' > "$core/terminals.json"
printf '%s\n' '{"herdr-app":{"version":1,"value":{"spaces":[{"id":"s1","name":"Work",
    "tabs":[{"id":"a","root":{"id":"p","type":"block","content":{"terminal":"t1"}}}]}]}}}' \
    > "$core/docs.json"
printf '%s\n' '{"active":"s1","tabs":{"a":{"focused":"p"}}}' > "$profile/view.json"
printf '%s\n' '{"layout":"cerebro","cerebro.list-pins":["s1"]}' > "$profile/shared.json"
printf '%s\n' '{"id":"root","type":"row","children":[{"id":"personal","size":{"px":337},
    "type":"block","content":{"tab":"active"}}]}' > "$profile/layouts/cerebro.json"
jq '.global["ctrl-shift-k"]="my-action" | del(.global["ctrl-f"])' "$profile/keys.json" \
    > "$tmp/keys"
cp "$tmp/keys" "$profile/keys.json"
printf '{"room":"!group:example.org","peer":"","owner":"@me:example.org",
    "slot":"%s","key":"%s","encrypted":true}\n' "$slot" "$key" > "$private/$key.binding"
printf '%s\n' '{"space":"s1","tab":"a"}' > "$private/$key.space"
printf '%s\n' '{"!group:example.org":{"count":3,"latest":53}}' > "$private/unread-$slot.json"
printf '%s\n' '{"!group:example.org":53}' > "$private/unread-$slot.dates.json"
snapshot() {
    sha256sum "$core"/*.json "$profile/core-session" "$profile/view.json" "$profile/shared.json" \
        "$private/$key.binding" "$private/$key.space" "$private"/unread-*.json
}
snapshot > "$tmp/before"
# Run both test binaries in separate processes with disposable paths.
history() {
    run env CEREBRO_UPGRADE_PHASE="$2" "$tmp/$1/matrix-test" --ignored \
        upgrade_keeps_encrypted_history > "$tmp/result" || { cat "$tmp/result"; exit 1; }
    grep 'test result: ok. 1 passed' "$tmp/result"
}
history old write
run "$tmp/new/cerebro" --install
history new read
run "$tmp/new/cerebro" --install
snapshot > "$tmp/after"
cmp "$tmp/before" "$tmp/after"
cmp "$tmp/new/cerebro" "$private/helper"
test "$(jq -r . "$private/launcher.json")" = "$tmp/new/open"
jq -e '.global["ctrl-shift-k"]=="my-action" and .global["ctrl-f"]==null' \
    "$profile/keys.json" >/dev/null
jq -e '.children[0].size.px==337' "$profile/layouts/cerebro.json" >/dev/null
# The actual launcher must pass both identities to Herdr after upgrading.
ln -s /bin/sh "$tmp/home/.local/bin/herdr-app"
run "$tmp/new/open" -ec '
    test "$HC_SESSION" = work
    test "$HERDR_APP_HOME" = "$XDG_CONFIG_HOME/cerebro/herdr"
'
echo 'Verified previous-build profile, Core, Matrix accounts, encrypted history and shortcuts.'
