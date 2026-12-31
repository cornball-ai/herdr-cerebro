#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Generate an inventory for the selected binaries, excluding other
# workspace apps, development tools, build dependencies and proc macros.
set -euo pipefail
umask 077
export LC_ALL=C
out=$(realpath "$1")
cd "$(dirname "$0")/../.."
target=x86_64-unknown-linux-gnu
variant=${2:-both}
flavor=${variant%-nvenc}
case "$flavor" in
    both) args=(-p cerebro -p agent-chat -p cerebro-media) ;;
    matrix) args=(-p cerebro -p cerebro-media --no-default-features --features cerebro/calls) ;;
    agent-chat) args=(-p cerebro -p agent-chat --no-default-features --features cerebro/agent-chat) ;;
    replide) args=(-p replide) ;;
    aarch64-apple-darwin|x86_64-pc-windows-msvc)
        target=$flavor
        args=(-p cerebro -p agent-chat --no-default-features
              --features cerebro/matrix,cerebro/agent-chat) ;;
    *) echo 'Unknown package or target.' >&2; exit 2 ;;
esac
metadata=()
if [[ $flavor != "$variant" ]]; then
    [[ $flavor == matrix || $flavor == both ]] || exit 2
    metadata=(--features cerebro/nvenc)
    args+=("${metadata[@]}")
fi
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cargo tree --locked --target "$target" --edges normal,no-proc-macro --prefix none \
    "${args[@]}" | awk 'NF {print $1 " " $2}' | sort -u > "$tmp/selected"
cargo metadata --locked --format-version 1 --filter-platform "$target" "${metadata[@]}" |
    jq -r --rawfile selected "$tmp/selected" '
        ($selected | split("\n") | map(select(length>0)) | INDEX(.)) as $wanted |
        .packages[] | select($wanted[.name + " v" + .version]) |
        [.name,.version,(.license // "UNDECLARED"),.manifest_path] | @tsv
    ' | sort > "$tmp/packages"
# Do not guess at a manifest if two sources provide the same name/version.
cut -f1,2 "$tmp/packages" | awk '{print $1 " v" $2}' | sort | diff -u "$tmp/selected" -
test -s "$tmp/packages"
cut -f1-3 "$tmp/packages" > "$out/rust-packages.tsv"

# Collect actual notice files, grouping identical bytes across crates.
# File names and compiler paths stay out of the distributed inventory.
declare -A paths
shopt -s nullglob nocaseglob globstar
while IFS=$'\t' read -r name version license manifest; do
    dir=${manifest%/*}
    files=("$dir"/LICENSE* "$dir"/LICENCE* "$dir"/COPYING*)
    case "$name" in
        livekit-protocol) files+=("$dir/protocol/LICENSE") ;;
        cerebro|cerebro-core|cerebro-matrix|cerebro-media|agent-chat|replide) files+=(app/LICENSE) ;;
        twayblade-*) files+=(matrix/LICENSE) ;;
        block2|objc2|objc2-encode|objc2-foundation)
            [[ "$license" == MIT ]] || exit 1
            files+=(app/standalone/OBJC2-NOTICES) ;;
        libwebrtc|webrtc-sys) files+=(matrix/vendor/LICENSE-APACHE) ;;
        decancer|dasp_sample|oauth2-reqwest|pbjson|pbjson-types|ruma|ruma-*|v4l2-sys-mit)
            files+=(app/standalone/DEPENDENCY-NOTICES) ;;
    esac
    found=no
    # Some crates ship upstream NOTICE files inside a vendored source tree.
    # A NOTICE supplements the license, so it must not suppress the fallback.
    for file in "${files[@]}" "$dir"/**/NOTICE "$dir"/**/NOTICE.* "$dir"/**/NOTICE-*; do
        [[ -f "$file" && ! -L "$file" && -s "$file" ]] || continue
        hash=$(sha256sum < "$file")
        key=${hash%% *}
        paths[$key]=$file
        printf '%s\t%s %s\n' "$key" "$name" "$version"
        case "${file##*/}" in NOTICE*) ;; *) found=yes ;; esac
    done
    if [[ "$found" == no ]]; then
        # Some upstream crates omit the workspace's shared license file.
        case "$license" in
            Apache-2.0|MIT/Apache-2.0|'MIT OR Apache-2.0'|'Zlib OR Apache-2.0 OR MIT')
                file=app/standalone/HERDR-LICENSE ;;
            MPL-2.0) file=/usr/share/common-licenses/MPL-2.0 ;;
            *) echo "Missing notice for $name $version ($license)" >&2; exit 1 ;;
        esac
        hash=$(sha256sum < "$file")
        key=${hash%% *}
        paths[$key]=$file
        printf '%s\t%s %s\n' "$key" "$name" "$version"
    fi
done < "$tmp/packages" > "$tmp/texts"
sort -u "$tmp/texts" > "$tmp/ordered"
while read -r key; do
    printf '\n===== %s =====\n' "$key"
    awk -F'\t' -v key="$key" '$1==key {print $2}' "$tmp/ordered"
    printf '\n'
    cat "${paths[$key]}"
done < <(cut -f1 "$tmp/ordered" | uniq) > "$out/rust-notices"
test -s "$out/rust-notices"

# cargo tree omits the standard library linked into each binary.
doc="$(rustc --print sysroot)/share/doc/rust"
test -s "$doc/COPYRIGHT-library.html" ||
    { echo 'Missing the Rust toolchain standard library notices.' >&2; exit 1; }
install -m600 "$doc/COPYRIGHT-library.html" "$out/"
mkdir -m700 "$out/licenses"
install -m600 "$doc"/licenses/*.txt "$out/licenses/"

if [[ $flavor == matrix || $flavor == both ]]; then
    grep -Fq 'LiveKit, Inc.' "$out/rust-notices" ||
        { echo 'Missing the LiveKit protocol notice.' >&2; exit 1; }
    if [[ -n "${LK_CUSTOM_WEBRTC:-}" ]]; then
        rtc=$LK_CUSTOM_WEBRTC/LICENSE.md
    else
        # The Rust LiveKit wrapper unpacks a versioned Linux SDK under
        # Cargo's scratch directory. Refuse ambiguous cached versions.
        root=${CARGO_TARGET_DIR:-target}
        mapfile -t options < <(find "$root" -type f \
            -path '*/livekit_webrtc/livekit/linux-x64-release-webrtc-*/linux-x64-release/LICENSE.md')
        if [[ ${#options[@]} != 1 ]]; then
            echo 'Set LK_CUSTOM_WEBRTC to the exact SDK used by this build.' >&2
            exit 1
        fi
        rtc=${options[0]}
    fi
    test -s "$rtc" && test -s "${rtc%/*}/lib/libwebrtc.a" ||
        { echo 'Missing the WebRTC SDK license or static library.' >&2; exit 1; }
    release=${CARGO_TARGET_DIR:-target}/release
    (cd "$release" && sha256sum cerebro) > "$tmp/inputs"
    bash app/scripts/webrtc-inputs.sh "${rtc%/*}" >> "$tmp/inputs"
    cmp -s "$release/cerebro.webrtc.sha256" "$tmp/inputs" || {
        echo 'WebRTC inputs differ. Rebuild with build-linux.sh and package with the same SDK.' >&2
        exit 1
    }
    for flag in 'proprietary_codecs = false' 'ffmpeg_branding = "Chromium"' \
        'rtc_use_h264 = false' 'rtc_use_h265 = false'; do
        grep -Fxq "$flag" "${rtc%/*}/args.gn" || {
            echo 'Use the Linux SDK from docs/webrtc-linux.md for distribution.' >&2
            exit 1
        }
    done
    install -m600 "$rtc" "$out/WebRTC-NOTICES"
    tail -n +2 "$tmp/inputs" > "$out/WebRTC-SHA256SUMS"
fi

if [[ $flavor != "$variant" ]]; then
    grep -q '^shiguredo_nvcodec[[:space:]]' "$out/rust-packages.tsv" ||
        { echo 'Missing the NVENC license inventory.' >&2; exit 1; }
    # The three API headers carry their own notices. Ship just their notices.
    dir=$(awk -F '\t' '$1=="shiguredo_nvcodec" {print $4}' "$tmp/packages")
    for file in nvEncodeAPI.h nvcuvid.h cuviddec.h; do
        header="${dir%/*}/third_party/nvcodec/include/$file"
        printf '\n===== %s =====\n' "$file" >> "$out/rust-notices"
        awk 'NR==1 && !/^\/\*/ {exit 1} {sub(/\r$/, ""); print}
             /\*\// {done=1;exit} END {if (!done) exit 1}' "$header" >> "$out/rust-notices"
    done
fi
