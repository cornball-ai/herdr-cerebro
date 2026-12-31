#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Exercise the actual static link without modifying a developer's SDK or target.
set -euo pipefail
umask 077
cd "$(dirname "$0")/../.."
source_sdk=$(realpath -e -- "${LK_CUSTOM_WEBRTC:?Set LK_CUSTOM_WEBRTC to a Linux x64 SDK}")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export CARGO_TARGET_DIR="$tmp/target" LK_CUSTOM_WEBRTC="$tmp/sdk"
mkdir -p "$tmp/sdk/lib"
for name in include webrtc.ninja desktop_capture.ninja; do
    ln -s "$source_sdk/$name" "$tmp/sdk/$name"
done
cp "$source_sdk/LICENSE.md" "$tmp/sdk/"
original="$source_sdk/lib/libwebrtc.a"
archive="$tmp/sdk/lib/libwebrtc.a"
member=create_modular_peer_connection_factory.o
marker=cerebro_webrtc_relink_probe
check_link() {
    bash app/scripts/build-linux.sh both
    nm "$CARGO_TARGET_DIR/release/cerebro" > "$tmp/symbols"
    local count
    count=$(awk -v marker="$marker" '$NF == marker {n++} END {print n+0}' "$tmp/symbols")
    if [[ $count != "$1" ]]; then
        echo "Expected $1 WebRTC link markers, found $count." >&2
        exit 1
    fi
}
cp "$original" "$archive"
check_link 0
(
    cd "$tmp"
    ar t "$archive" > members
    test "$(grep -Fxc "$member" members)" = 1
    ar x "$archive" "$member"
    objcopy --add-symbol "$marker=0,global" "$member"
    ar r "$archive" "$member"
    touch -r "$original" "$archive"
)
check_link 1
cp -p "$original" "$archive"
check_link 0
mkdir "$tmp/notices"
bash app/scripts/notices.sh "$tmp/notices" both
cmp "$source_sdk/LICENSE.md" "$tmp/notices/WebRTC-NOTICES"
bash app/scripts/webrtc-inputs.sh "$LK_CUSTOM_WEBRTC" | cmp - "$tmp/notices/WebRTC-SHA256SUMS"
(cd "$LK_CUSTOM_WEBRTC" && sha256sum --check --quiet "$tmp/notices/WebRTC-SHA256SUMS")
cp "$source_sdk/webrtc.ninja" "$tmp/sdk/LICENSE.md"
mkdir "$tmp/mismatch"
if bash app/scripts/notices.sh "$tmp/mismatch" both 2>"$tmp/error"; then
    echo 'Packaging accepted mismatched SDK notices.' >&2
    exit 1
fi
grep -Fq 'WebRTC inputs differ.' "$tmp/error"
echo 'WebRTC replacement and restoration both relinked Cerebro.'
