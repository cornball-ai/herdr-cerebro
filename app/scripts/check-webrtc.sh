#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Check the unstripped binary before install -s discards the evidence.
# RTP packetizers and format negotiation can still mention H.264 and H.265.
set -euo pipefail
export LC_ALL=C
nm -C --defined-only -- "${1:?expected a release executable}" | awk '
    /(^|[[:space:]])(NvEncoder(Cuda)?|NvDecoder|NVENCException|NVDECException)::/ ||
    /webrtc::Nvidia(H264|H265|AV1|VideoEncoderFactory|VideoDecoderFactory)/ {
        found = 1
    }
    /[[:space:]]WelsCreate(SVCEncoder|Decoder)/ ||
    /[[:space:]](LK_)?ff_(aac|h264|hevc)[[:alnum:]_]*_(decoder|encoder)/ ||
    /[[:space:]]x26[45]_encoder_open/ ||
    /webrtc::H26[45](Encoder|Decoder)Impl::/ {
        codec = 1
    }
    END {
        if (!NR) { print "Expected an unstripped executable." > "/dev/stderr"; exit 1 }
        if (found) { print "Found NVIDIA SDK sample backend." > "/dev/stderr"; exit 1 }
        if (codec) { print "Found a bundled H.264, H.265 or AAC codec." > "/dev/stderr"; exit 1 }
    }'
