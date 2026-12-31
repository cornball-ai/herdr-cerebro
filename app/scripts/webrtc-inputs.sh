#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# All paths are relative to the SDK. Include headers without depending on
# permissions, timestamps or the location of the SDK.
set -euo pipefail
export LC_ALL=C
cd "$1"
sha256sum lib/libwebrtc.a webrtc.ninja desktop_capture.ninja LICENSE.md
if [[ -f args.gn ]]; then sha256sum args.gn; fi
(
    cd include
    # The source build uses header symlinks. The release zip stores their
    # contents and omits dangling links. Compare the readable files in both.
    find . -xtype f -print0 | sort -z | xargs -0 -r sha256sum
) | sha256sum | awk '{print "# include/ manifest SHA-256 " $1}'
