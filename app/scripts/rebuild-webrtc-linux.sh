#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Reconstruct the Linux x64 SDK outside the Cerebro tree. See docs/webrtc-linux.md.
set -euo pipefail
umask 077
if [[ $# != 1 || $(uname -sm) != "Linux x86_64" ]]; then
    echo 'Usage on Linux x86-64: rebuild-webrtc-linux.sh NEW_DIRECTORY' >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/../.." && pwd -P)
recipe="$root/matrix/vendor/webrtc-sys-0.3.53/libwebrtc"
out=$(realpath -m -- "$1")
if [[ -z "$1" || $out == *[[:space:]]* || $out == "$root"/* ]]; then
    echo 'Use a new directory outside Cerebro with no whitespace in its path.' >&2
    exit 2
fi
mkdir -- "$out"
cd "$out"
cp -R "$recipe"/{build_linux.sh,apply_patch.sh,boringssl_prefix_symbols.txt,patches} .

rtc=a6e44487fb2a1bf9d6e741fe25cb21d21d478215
deps=dcf605b64a79a0ea7808b13bd9373a57d3bb441cb00436292ab865485a5ffdd3
# Use the tools revision recorded by WebRTC itself. Upstream cloned HEAD.
tools=2f9bc10799af5aeb4a0ed903742ad69bb1d0ef75
git init -q depot_tools
git -C depot_tools fetch --no-tags --depth 1 \
    https://chromium.googlesource.com/chromium/tools/depot_tools.git "$tools"
git -C depot_tools checkout -q --detach "$tools"
export DEPOT_TOOLS_UPDATE=0 PATH="$out/depot_tools:$PATH"
# Disabling auto-update also skips the Python setup required by GN.
(source "$out/depot_tools/bootstrap_python3"; bootstrap_python3)
gclient config --spec="solutions = [{
    'name': 'src',
    'url': 'https://github.com/livekit/libwebrtc.git@$rtc',
    'managed': False,
    'custom_deps': {},
    'deps_file': 'DEPS'
}]
target_os = ['linux']"
gclient sync --no-history --revision "src@$rtc"
test "$(git -C src rev-parse HEAD)" = "$rtc"
printf '%s  src/DEPS\n' "$deps" | sha256sum --check -
gclient revinfo --actual > revisions.txt
bash ./build_linux.sh --arch x64 --profile release
cd linux-x64-release
test -s LICENSE.md
sha256sum args.gn webrtc.ninja desktop_capture.ninja LICENSE.md lib/libwebrtc.a > SHA256SUMS
printf 'Linux x64 WebRTC SDK built in %s\n' "$PWD"
