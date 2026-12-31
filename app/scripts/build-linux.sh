#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Build the exact desktop variant and any helpers that ship alongside it.
set -euo pipefail
umask 077
cd "$(dirname "$0")/../.."
case "${1-both}" in
    both) packages=(-p cerebro -p agent-chat -p cerebro-media) ;;
    both-nvenc) packages=(-p cerebro -p agent-chat -p cerebro-media --features cerebro/nvenc) ;;
    matrix-nvenc) packages=(-p cerebro -p cerebro-media --no-default-features --features cerebro/nvenc) ;;
    replide) packages=(-p replide) ;;
    matrix) packages=(-p cerebro -p cerebro-media --no-default-features --features cerebro/matrix) ;;
    agent-chat) packages=(-p cerebro -p agent-chat --no-default-features --features cerebro/agent-chat) ;;
    *) echo 'Usage: build-linux.sh [both|matrix|both-nvenc|matrix-nvenc|agent-chat|replide]' >&2; exit 2 ;;
esac

if [[ ${1-both} == *-nvenc ]]; then
    # Always generate bindings from the locked crate's minimal declarations.
    # An installed CUDA toolkit must not change the release inputs.
    manifest=$(cargo metadata --locked --format-version 1 --features cerebro/nvenc \
        --filter-platform x86_64-unknown-linux-gnu |
        jq -er '[.packages[] | select(.name=="shiguredo_nvcodec") | .manifest_path]
                | if length == 1 then .[0] else error("Expected one NVENC package") end')
    export CUDA_INCLUDE_PATH="${manifest%/*}/third_party/cuda/include"
    test -s "$CUDA_INCLUDE_PATH/cuda.h" || { echo 'Missing CUDA stub.' >&2; exit 1; }
fi

# Use Cargo's encoded form so a home or checkout with spaces works too.
# rustc resolves conflicting remaps from last to first.
flags=${CARGO_ENCODED_RUSTFLAGS-${RUSTFLAGS-}}
if [[ ! -v CARGO_ENCODED_RUSTFLAGS ]]; then flags=${flags// /$'\x1f'}; fi
for prefix in "$HOME" "${CARGO_HOME:-$HOME/.cargo}" "${CARGO_TARGET_DIR:-$PWD/target}" "$PWD"; do
    flags+=${flags:+$'\x1f'}"--remap-path-prefix=$prefix=/build"
done
export CARGO_ENCODED_RUSTFLAGS="$flags"
unset RUSTFLAGS
build=(cargo build --release --locked --bins "${packages[@]}")
if [[ ${1-both} == agent-chat || ${1-both} == replide ]]; then
    exec "${build[@]}"
fi

if [[ -v LK_CUSTOM_WEBRTC ]]; then
    # Cargo runs crate build scripts from other directories. Include a content
    # fingerprint because unpacking an SDK can preserve old file timestamps.
    LK_CUSTOM_WEBRTC=$(realpath -e -- "$LK_CUSTOM_WEBRTC")
    CEREBRO_WEBRTC_INPUTS=$(bash app/scripts/webrtc-inputs.sh "$LK_CUSTOM_WEBRTC" | sha256sum)
    export LK_CUSTOM_WEBRTC CEREBRO_WEBRTC_INPUTS
fi

# Record the SDK Cargo actually linked, even when multiple versions are cached.
release=${CARGO_TARGET_DIR:-target}/release
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
"${build[@]}" --message-format=json-render-diagnostics |
    jq -r 'select(.reason=="build-script-executed" and (.package_id|contains("#webrtc-sys@")))
           | .linked_paths[] | select(startswith("native=") and endswith("/lib"))
           | ltrimstr("native=") | rtrimstr("/lib")' > "$tmp/paths"
mapfile -t sdk < "$tmp/paths"
[[ ${#sdk[@]} == 1 ]] || { echo 'Expected one linked WebRTC SDK.' >&2; exit 1; }
(cd "$release" && sha256sum cerebro) > "$tmp/inputs"
bash app/scripts/webrtc-inputs.sh "${sdk[0]}" >> "$tmp/inputs"
mv "$tmp/inputs" "$release/cerebro.webrtc.sha256"
