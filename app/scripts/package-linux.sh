#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Build a private desktop folder from the release binary and optional Herdr runtime.
set -eu
umask 077
if [ "$#" -ne 1 ] && [ "$#" -ne 3 ]; then
    echo 'Usage: package-linux.sh NEW_DIRECTORY [HERDR_APP_DIRECTORY CORE_RUNTIME]' >&2
    exit 2
fi
out=$1
release="${CARGO_TARGET_DIR:-target}/release"
app=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
test -r "$app/LICENSE" && test -r "$app/launcher/keys.json" && test -r "$app/launcher/open.rs" ||
    { echo 'Missing Cerebro sources or license.' >&2; exit 1; }
test -x "$release/cerebro" || { echo 'Build cerebro in release mode first.' >&2; exit 1; }
version=$(awk -F '"' '/^version =/ {print $2; exit}' "$app/Cargo.toml")
test "$("$release/cerebro" --version)" = "cerebro $version" ||
    { echo 'Rebuild Cerebro from the checkout used for packaging.' >&2; exit 1; }
if [ "$#" -eq 3 ]; then
    # Catch stale builds and mixed binaries/notices. This checks consistency,
    # not publisher identity. Only package a trusted local build.
    test -x "$2/herdr-app" && test -r "$2/build.sha256" &&
        grep -q '^  rsa 0\.10\.0 ' "$2/THIRD-PARTY-NOTICES" &&
        grep -q '^  p521 0\.14\.1 ' "$2/THIRD-PARTY-NOTICES" &&
        (cd "$2" && sha256sum herdr-app THIRD-PARTY-NOTICES LICENSE | cmp -s - build.sha256) ||
        { echo 'Rebuild the Herdr runtime with bash app/scripts/build-herdr.sh.' >&2; exit 1; }
    test -x "$3/bin/hc" && test -r "$3/licenses/Herdr-Core-NOTICES" ||
        { echo 'Expected bin/hc and licenses/Herdr-Core-NOTICES.' >&2; exit 1; }
fi
# Check the pair against the host crate used to build the desktop reader.
features=$("$release/cerebro" --features)
# Both desktop packages share one feature set. Refuse a stale editor build
# before generating notices from the default dependency graph.
case "$features" in
    *'"replide":false'*) ;;
    *) echo 'Rebuild without Replide before packaging Cerebro.' >&2; exit 1 ;;
esac
case "$features" in
    *'"agent-chat":true'*)
        version=$(awk -F '"' '/^version =/ {print $2; exit}' "$app/../crates/agent-chat/Cargo.toml")
        test "$("$release/cerebro" --host-version)" = "\"$version\"" ||
            { echo 'Rebuild Cerebro with the current Agent Chat crate.' >&2; exit 1; }
        for tool in chat-observer chat-branch; do
            test -x "$release/$tool" && test "$("$release/$tool" --version)" = "$tool $version" ||
                { echo "Run bash app/scripts/build-linux.sh with Agent Chat enabled." >&2; exit 1; }
        done
        host=yes ;;
    *'"agent-chat":false'*) host=no ;;
    *) echo "Could not identify the Cerebro build." >&2; exit 1 ;;
esac
case "$features" in
    *'"matrix":true'*)
        case "$features" in
            *'"calls":true'*) ;;
            *) echo 'Build Linux Matrix packages with calls enabled.' >&2; exit 1 ;;
        esac
        bash "$app/scripts/check-webrtc.sh" "$release/cerebro"
        test -x "$release/cerebro-media" ||
            { echo 'Run bash app/scripts/build-linux.sh with Matrix enabled.' >&2; exit 1; }
        if [ "$host" = yes ]; then flavor=both; else flavor=matrix; fi ;;
    *'"matrix":false'*) test "$host" = yes || exit 1; flavor=agent-chat ;;
    *) echo "Could not identify Matrix features." >&2; exit 1 ;;
esac
mkdir -m700 -- "$out"
case "$features" in
    *'"nvenc":true'*) flavor=$flavor-nvenc ;;
esac
bash "$app/scripts/notices.sh" "$out" "$flavor"
rustc --edition 2024 -O --remap-path-prefix="$app=/build/app" "$app/launcher/open.rs" -o "$out/open"
install -m600 "$app/launcher/keys.json" "$app/LICENSE" "$out/"
install -m700 -s "$release/cerebro" "$out/cerebro"
case "$features" in
    *'"matrix":true'*)
        install -m600 "$app/assets/NOTICE" "$out/licenses/SERVER-ICONS"
        if [ "${CEREBRO_OFFICIAL_BUILD:-0}" = 1 ]; then
            logo=$(jq -er '.["cerebro-views/server_cornball.png"]' "$app/dev25/mods.json")
            (cd "$app/assets" && printf '%s  server_cornball.png\n' "$logo" |
                sha256sum --check --quiet -) ||
                { echo 'Missing or modified official logo.' >&2; exit 1; }
            install -m600 "$app/assets/server_cornball.png" "$out/"
            install -m600 "$app/../LICENSES/LicenseRef-Cornball-Logo.txt" "$out/licenses/"
        fi
        install -m700 -s "$release/cerebro-media" "$out/"
        install -m600 "$app/../crates/cerebro-media/alsa.conf" "$out/"
        ;;
esac
if [ "$host" = yes ]; then
    mkdir -m700 "$out/bin"
    install -m700 -s "$release/chat-observer" "$release/chat-branch" "$out/bin/"
fi
if [ "$#" -eq 3 ]; then
    mkdir -m700 "$out/herdr-app" "$out/core"
    install -m700 "$2/herdr-app" "$out/herdr-app/"
    install -m600 "$2/LICENSE" "$2/THIRD-PARTY-NOTICES" "$2/build.sha256" "$out/herdr-app/"
    if [ -f "$2/herdr-app.svg" ]; then
        install -m600 "$2/herdr-app.svg" "$out/herdr-app/"
    fi
    install -m700 "$3/bin/hc" "$out/core/"
    install -m600 "$3/licenses/Herdr-Core-NOTICES" "$out/core/"
fi
