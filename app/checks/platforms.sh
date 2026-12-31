#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Inspect resolved runtime features, without an SDK or a cross linker.
set -eu
cd "$(dirname "$0")/../.."
for pair in x86_64-unknown-linux-gnu:sync-secret-service \
            aarch64-apple-darwin:apple-native x86_64-pc-windows-msvc:windows-native; do
    target=${pair%:*}
    backend=${pair#*:}
    features=$(cargo tree --locked -p cerebro-matrix --target "$target" \
        -e features --depth 1 -i keyring --prefix none)
    actual=$(printf '%s\n' "$features" |
        grep -E '^keyring feature "(sync-secret-service|apple-native|windows-native)"$')
    if [ "$actual" != "keyring feature \"$backend\"" ]; then
        echo "$target needs the $backend credential backend. Found $actual" >&2
        exit 1
    fi
    graph=$(cargo tree --locked -p cerebro --target "$target" -e normal --prefix none)
    case "$target" in
        *linux*) printf '%s\n' "$graph" | grep -q '^x11-clipboard ' ;;
        *) if printf '%s\n' "$graph" | grep -Eq '^(x11-clipboard|cerebro-media|rodio) '; then
               echo "$target must not require Linux clipboard or player dependencies." >&2
               exit 1
           fi ;;
    esac
    echo "$target uses $backend. Clipboard and player dependencies checked."
done
