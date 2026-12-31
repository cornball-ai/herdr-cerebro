#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Exercise the shipped installer without starting a worker or opening an account.
set -eu
umask 077
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/package/bin" "$work/home"
cp "${1:?Pass the combined cerebro binary}" "$work/package/cerebro"
bin=$work/package/cerebro
for stub in open cerebro-media bin/chat-observer bin/chat-branch; do
    cp /bin/false "$work/package/$stub"
done
export HOME="$work/home" XDG_CONFIG_HOME="$work/home/config"
profile="$work/existing profile"
export HERDR_APP_HOME="$profile"
mkdir -p "$profile"/layouts "$profile"/themes "$profile"/mods/personal
cp desktop/defaults/layouts/main.json "$profile/layouts/main.json"
printf '%s\n' '{"global": { "ctrl-f": "app.palette" }, "layout:main":{}}' >"$profile/keys.json"
printf '%s\n' 'personal' >"$profile/themes/local.json"
printf '%s\n' '{}' >"$profile/mods/personal/mod.json"
printf '%s\n' '{"theme":"local"}' >"$profile/settings.json"
snapshot() {
    (cd "$profile"; find . -type f ! -path './cerebro-backup-*/*' -print0 |
        sort -z | xargs -0 sha256sum)
}
refuse() {
    if "$@" >"$work/output" 2>&1; then echo "Unexpected success: $*" >&2; exit 1; fi
}
# A stock profile made with umask 002 is protected by the private parent.
# Only the private-room data directory must be owner-only itself.
export XDG_RUNTIME_DIR="$work/runtime" HC_SESSION=test-gallery-install
mkdir "$XDG_RUNTIME_DIR"
(
    umask 002
    stock="$work/home/.config/herdr-app"
    mkdir -p "$stock/layouts" "$stock/mods/cerebro-direct"
    cp "$profile/layouts/main.json" "$stock/layouts/"
    mode=$(stat -c %a "$stock")
    "$bin" --install-herdr --home "$stock" --dry-run
    test ! -e "$stock/private-room"
    "$bin" --install-herdr --home "$stock"
    test "$(stat -c %a "$stock")" = "$mode"
    test "$(stat -c %a "$stock/private-room")" = 700
    "$stock/private-room/helper" --ticket | jq -e '.id != null' >/dev/null
    "$bin" --uninstall-herdr --home "$stock"
    echo "Protected stock profile ($mode) passed."
)
(
    umask 000
    mkdir -p "$work/unsafe/layouts"
    cp "$profile/layouts/main.json" "$work/unsafe/layouts/"
    if [ "$(stat -c %a "$work/unsafe")" = 777 ]; then
        refuse "$bin" --install-herdr --home "$work/unsafe"
        grep -F 'mode 777' "$work/output"
        test ! -e "$work/unsafe/private-room"
        # A writable intermediate directory invalidates the private ancestor.
        umask 002
        mkdir -p "$work/unsafe/stock/layouts"
        cp "$profile/layouts/main.json" "$work/unsafe/stock/layouts/"
        refuse "$bin" --install-herdr --home "$work/unsafe/stock"
        grep -F 'mode 775' "$work/output"
        test ! -e "$work/unsafe/stock/private-room"
    fi
)
(
    umask 022
    mkdir "$profile/private-room"
    refuse "$bin" --install-herdr
    grep -F 'private-room directory with mode 700' "$work/output"
    test ! -e "$profile/private-room/helper"
    rmdir "$profile/private-room"
)
snapshot >"$work/start"
"$bin" --export-herdr "$work/layout"
refuse "$bin" --export-herdr "$work/layout"
# The public checkout also serves as the Gallery layout. The root README
# has additional source instructions. All installable files must match.
for item in LICENSE RECIPE.md keys.json layouts mods preview.png; do
    diff -qr "$item" "$work/layout/$item" || {
        echo "Refresh $item from the helper export. See BUILD.md." >&2
        exit 1
    }
done
test -s "$work/layout/preview.png"
test -s "$work/layout/RECIPE.md"
version=$("$bin" --version | cut -d' ' -f2)
guide="$work/layout/README.md"
grep -F "releases/tag/v$version)" "$guide" >/dev/null
grep -Fx "pkg=herdr-cerebro-$version-linux-x86_64.tar.gz" "$guide" >/dev/null
if grep -Fq '@VERSION@' "$guide"; then exit 1; fi
test -s "$work/layout/LICENSE"
test -s "$work/layout/layouts/cerebro.json"
test ! -e "$work/layout/layouts/main.json"
for mod in agent direct matrix tabs views; do
    test -s "$work/layout/mods/cerebro-$mod/mod.json"
    test -s "$work/layout/mods/cerebro-$mod/main.js"
done
test ! -e "$work/layout/mods/replide"
if command -v "${HERDR_APP:-herdr-app}" >/dev/null; then
    # Herdr check generates editor support files inside each mod.
    cp -R "$work/layout" "$work/check"
    for mod in "$work/check"/mods/*; do
        HERDR_APP_HOME="$work/check" HERDR_APP_NO_UPDATE=1 HERDR_TELEMETRY=0 \
            "${HERDR_APP:-herdr-app}" check "$mod"
    done
fi
test ! -e "$work/layout/private-room"
test -z "$(find "$work/layout" \( -type l -o -name server_cornball.png -o -perm /111 -type f \))"
jq -e 'keys==["layout:cerebro"] and (."layout:cerebro" |
    .["ctrl-f"]=="mod.open:cerebro-direct" and .["ctrl-1"]=="cerebro-views.space1")' \
    "$work/layout/keys.json" >/dev/null
"$bin" --install-herdr --dry-run --backup
test ! -e "$profile/private-room"
test -z "$(find "$profile" -name 'cerebro-backup-*')"
snapshot | cmp - "$work/start"
mv "$profile/keys.json" "$work/keys"
ln -s "$work/keys" "$profile/keys.json"
refuse "$bin" --install-herdr
test ! -e "$profile/private-room"
unlink "$profile/keys.json"
mv "$work/keys" "$profile/keys.json"
ln -s "$work/home" "$profile/mods/cerebro-direct"
refuse "$bin" --install-herdr
unlink "$profile/mods/cerebro-direct"
test ! -e "$work/home/main.js"
mkdir "$profile/mods/cerebro-tabs"
printf '%s\n' 'edited' >"$profile/mods/cerebro-tabs/main.js"
refuse "$bin" --install-herdr
grep -qx edited "$profile/mods/cerebro-tabs/main.js"
mv "$profile/mods/cerebro-tabs/main.js" "$work/edited"
snapshot | cmp - "$work/start"
# Explicit home beats the environment. Install and remove without starting Herdr.
HERDR_APP_HOME="$work/invalid" "$bin" --install-herdr --home "$profile" --backup
(cd "$profile"/cerebro-backup-*/; grep ' ./keys.json$' "$work/start" | sha256sum -c --quiet)
grep -v ' ./keys.json$' "$work/start" >"$work/personal"
(cd "$profile"; sha256sum -c --quiet "$work/personal")
diff -qr "$profile/mods/cerebro-agent" "$work/layout/mods/cerebro-agent"
cmp "$profile/layouts/cerebro.json" "$work/layout/layouts/cerebro.json"
jq -e '.global["ctrl-f"] == "app.palette" and
    ."layout:cerebro"["ctrl-f"] == "mod.open:cerebro-direct"' "$profile/keys.json" >/dev/null
helper=$profile/private-room/helper
"$helper" --gallery-check "$version" "$profile" | grep -Fx "$version"
refuse "$helper" --gallery-check "older" "$profile"
refuse "$helper" --gallery-check "$version" "$work/home"
# Interrupt an upgrade between deactivation and the final marker write.
marker=$profile/private-room/gallery.json
mv "$marker" "$work/marker"
for action in --ticket --compose --branch --install-agent --thread --panel --share; do
    "$helper" "$action" | jq -e \
        '.error == "Could not read or save the private settings."' >/dev/null
done
refuse "$helper" --worker
ln -s "$work/marker" "$marker"
"$helper" --ticket | jq -e '.error != null' >/dev/null
unlink "$marker"
mv "$work/marker" "$marker"
"$helper" --ticket | jq -e '.id != null' >/dev/null
echo "Disabled helper refused composer, agent and Matrix commands."
"$bin" --install-herdr | grep '^0 file changes'
mv "$profile/mods/cerebro-tabs/main.js" "$work/owned"
cp "$work/edited" "$profile/mods/cerebro-tabs/main.js"
refuse "$bin" --install-herdr --backup
"$bin" --uninstall-herdr --dry-run >"$work/plan"
test -x "$helper"
printf '%s\n' 'saved' >"$profile/private-room/keep.binding"
"$bin" --uninstall-herdr >"$work/remove"
grep -F 'Kept mods/cerebro-tabs/main.js' "$work/remove"
test ! -e "$helper"
test ! -e "$profile/private-room/gallery.json"
test ! -e "$profile/private-room/gallery-files.json"
cmp "$profile/mods/cerebro-tabs/main.js" "$work/edited"
mv "$profile/mods/cerebro-tabs/main.js" "$work/kept"
grep -qx saved "$profile/private-room/keep.binding"
mv "$profile/private-room/keep.binding" "$work/keep"
snapshot | cmp - "$work/start"
# Simulate a Gallery copy, then adopt the exact matching views.
cp -R "$work/layout/mods/." "$profile/mods"
cp "$work/layout/layouts/cerebro.json" "$profile/layouts/"
"$bin" --install-herdr
printf '\n' >>"$profile/keys.json"
"$bin" --uninstall-herdr
{ cat "$profile"/cerebro-backup-*/keys.json; printf '\n'; } | cmp - "$profile/keys.json"
test ! -e "$XDG_CONFIG_HOME/cerebro"
# Matching Gallery files are adopted. Pre-existing keys stay the user's.
cp -R "$work/layout/mods/." "$profile/mods"
cp "$work/layout/layouts/cerebro.json" "$profile/layouts/"
cp "$profile/keys.json" "$work/before-merge"
jq -s '.[0]+.[1]' "$work/before-merge" "$work/layout/keys.json" >"$work/merged"
cp "$work/merged" "$profile/keys.json"
"$bin" --install-herdr
"$bin" --uninstall-herdr
test ! -e "$profile/layouts/cerebro.json"
test ! -e "$helper"
for view in "$work"/layout/mods/*; do
    test ! -e "$profile/mods/${view##*/}/main.js"
done
cmp "$work/merged" "$profile/keys.json"
cp "$work/before-merge" "$profile/keys.json"
# Deleting our shortcuts survives a move, another upgrade and removal.
"$bin" --install-herdr
jq 'del(."layout:cerebro")' "$profile/keys.json" >"$work/no-layout"
cp "$work/no-layout" "$profile/keys.json"
mv "$work/package" "$work/moved"
"$work/moved/cerebro" --install-herdr
cmp "$work/no-layout" "$profile/keys.json"
mv "$work/moved" "$work/package"
"$bin" --install-herdr
cmp "$work/no-layout" "$profile/keys.json"
# Even with a legacy 755 private directory we can revoke the helper.
mv "$profile/private-room" "$work/data"
(umask 022; mkdir "$profile/private-room")
mv "$work/data"/* "$profile/private-room/"
"$helper" --ticket | jq -e '.error | contains("mode 700")' >/dev/null
refuse "$bin" --install-herdr
"$bin" --uninstall-herdr
test ! -e "$helper"
cmp "$work/no-layout" "$profile/keys.json"
# Reformatting shortcuts or upgrading a copied view must not prevent revocation.
"$bin" --install-herdr >"$work/install"
grep -F 'other mods' "$work/install"
mv "$work/package" "$work/moved"
refuse "$helper" --gallery-check "$version" "$profile"
grep -F 'package moved or is incomplete' "$work/output"
"$work/moved/cerebro" --install-herdr
"$helper" --gallery-check "$version" "$profile" | grep -Fx "$version"
mv "$work/moved" "$work/package"
"$bin" --install-herdr
jq '.["layout:cerebro"]["ctrl-f"]="my.search"' "$profile/keys.json" >"$work/custom"
cp "$work/custom" "$profile/keys.json"
ln -s "$work/edited" "$profile/mods/cerebro-tabs/unrelated"
mv "$profile/mods/cerebro-views" "$work/views"
ln -s "$work/views" "$profile/mods/cerebro-views"
"$bin" --uninstall-herdr >"$work/removal"
grep -F 'Kept keys.json' "$work/removal" | grep 'Before reinstalling'
cmp "$profile/keys.json" "$work/custom"
test -f "$work/views/main.js"
test ! -e "$helper"
test ! -e "$profile/private-room/gallery.json"
test ! -e "$profile/layouts/cerebro.json"
test ! -e "$profile/mods/cerebro-direct/main.js"
test -L "$profile/mods/cerebro-tabs/unrelated"
echo "Gallery install, adoption, rollback guards and removal passed."
