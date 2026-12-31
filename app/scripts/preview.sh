#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Prepare notices on Linux, then verify them on the actual target before packaging.
set -euo pipefail
export LC_ALL=C
cd "$(dirname "$0")/../.."
target=$2
case "$target" in
    aarch64-apple-darwin|x86_64-pc-windows-msvc) ;;
    *) echo 'Expected an Apple Silicon or Windows x64 target.' >&2; exit 2 ;;
esac
pkg=herdr-cerebro
inventory=${3:-inventory}
notices=$inventory/$target
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
flags=(--locked --no-default-features -p cerebro -p agent-chat
       --features cerebro/matrix,cerebro/agent-chat)
# Include build dependencies in the exclusion check. The shipped inventory
# below is limited to runtime dependencies, as in notices.sh.
cargo tree "${flags[@]}" --target "$target" -e normal,build --prefix none > "$tmp/tree"
excluded='livekit[^ ]*|libwebrtc|webrtc-sys|twayblade-media|cerebro-media|rodio|replide|shiguredo_nvcodec'
if grep -E "^($excluded) " "$tmp/tree"; then
    echo "Unexpected dependencies in $target preview." >&2
    exit 1
fi
revision=$(git rev-parse HEAD)
compiler=$(rustc -V | tr -d '\r')
case "$1" in
    notices)
        mkdir -p "$inventory"
        mkdir "$notices"
        bash app/scripts/notices.sh "$notices" "$target"
        cp app/LICENSE app/launcher/keys.json "$notices/"
        cp app/assets/NOTICE "$notices/licenses/SERVER-ICONS"
        cp app/assets/EMOJI*-NOTICE "$notices/licenses/"
        printf '%s\n' "$revision" "$compiler" "$target" > "$notices/BUILD.txt"
        bash app/scripts/release-screen.sh "$notices"
        ;;
    package)
        rustc -Vv | tr -d '\r' | grep -Fx "host: $target"
        printf '%s\n' "$revision" "$compiler" "$target" | diff -u "$notices/BUILD.txt" -
        cargo tree "${flags[@]}" --target "$target" --edges normal,no-proc-macro --prefix none |
            tr -d '\r' | awk 'NF {print $1 " " $2}' | sort -u > "$tmp/runtime"
        awk -F '\t' '{print $1 " v" $2}' "$notices/rust-packages.tsv" |
            sort | diff -u "$tmp/runtime" -
        export CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_INCREMENTAL=0
        cargo build "${flags[@]}" --release --target "$target" \
            --bin cerebro --bin chat-observer --bin chat-branch
        build="target/$target/release"
        CEREBRO_TEST_CHAT_ONLY=1 node app/checks/addon-port.mjs "$build"
        node app/scripts/stage-addon.mjs "$build" "$pkg"
        cp -R "$notices"/. "$pkg/"
        tar -czf "$target.tar.gz" "$pkg"
        ;;
    *) echo 'Expected notices or package.' >&2; exit 2 ;;
esac
