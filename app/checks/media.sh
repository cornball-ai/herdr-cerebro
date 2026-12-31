#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Run against a completed Linux bundle. Never use a real speaker or profile.
set -euo pipefail
umask 077
bundle=$(realpath "${1:?Pass the bundle directory}")
test -x "$bundle/cerebro-media"
test ! -e "$bundle/media-libs"
test -s "$bundle/alsa.conf"
if find "$bundle" \( -name '*.so' -o -name '*.so.*' \) -print -quit | grep -q .; then
    echo 'Unexpected shared library in the Linux package.' >&2
    exit 1
fi
test -s "$bundle/WebRTC-NOTICES"
test -s "$bundle/COPYRIGHT-library.html"
grep -Fq 'LiveKit, Inc.' "$bundle/rust-notices"
grep -q '^matrix-sdk[[:space:]]' "$bundle/rust-packages.tsv"
grep -q '^cerebro-media[[:space:]]' "$bundle/rust-packages.tsv"
files=("$bundle"/{cerebro,cerebro-media,open,rust-packages.tsv,rust-notices})
if [[ -d "$bundle/bin" ]]; then
    files+=("$bundle/bin/chat-observer" "$bundle/bin/chat-branch")
    grep -q '^agent-chat[[:space:]]' "$bundle/rust-packages.tsv"
elif grep -q '^agent-chat[[:space:]]' "$bundle/rust-packages.tsv"; then
    echo 'Agent Chat tools missing.' >&2
    exit 1
fi
for file in "${files[@]}"; do test -s "$file"; done
if LC_ALL=C grep -aEq '/(home|Users)/[[:alnum:]._-]+/' "${files[@]}" ||
    LC_ALL=C grep -aFq "$HOME/" "${files[@]}"; then
    echo 'Home directory in a Cerebro binary or notice. Use app/scripts/build-linux.sh.' >&2
    exit 1
fi
cd "$(dirname "$0")/../.."
clips=$(mktemp -d)
trap 'rm -rf -- "$clips"' EXIT
ff() { ffmpeg -nostdin -loglevel error "$@"; }
ff -f lavfi -i 'sine=frequency=330:sample_rate=16000:duration=14' "$clips/test.wav"
for format in flac m4a mp3 ogg; do
    ff -i "$clips/test.wav" "$clips/test.$format"
done
ff -i "$clips/test.wav" -ac 2 -c:a libopus "$clips/opus.ogg"
ff -f lavfi -i 'testsrc2=size=720x400:duration=14:rate=10' \
    -threads 2 -c:v libx264 -preset ultrafast "$clips/test.mp4"
ff -i "$clips/test.mp4" -i "$clips/test.m4a" -c copy "$clips/av.mp4"
ff -i "$clips/test.mp4" -threads 2 -c:v libvpx -deadline realtime "$clips/test.webm"
printf '%s\n' 'pcm.!default { type null }' > "$clips/output.conf"
export CEREBRO_TEST_BUNDLE="$bundle" CEREBRO_TEST_CLIPS="$clips"
export ALSA_CONFIG_PATH="$clips/output.conf"
cargo test --locked -p cerebro-media --test sandbox -- --ignored --nocapture
cargo test --locked -p cerebro-matrix --features mirror --lib \
    play_pause_seek_and_clean_up -- --ignored --nocapture
