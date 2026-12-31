#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Check the actual rendered history under stock Herdr's QuickJS deadline.
set -eu
umask 077
cd "$(dirname "$0")/.."
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
mkdir "$stage/test" "$stage/home"
mkdir -p "$stage/home/profile/mods/cerebro-direct"
cp assets/audio-*.svg "$stage/home/profile/mods/cerebro-direct/"
cp checks/actions/*.js checks/actions/mod.json shared/*.js assets/glyphs.js assets/names.js \
    mods/cerebro-agent/pending.js mods/cerebro-direct/media.js mods/cerebro-views/recent.js \
    mods/cerebro-direct/create.js mods/cerebro-direct/member.js \
    mods/cerebro-direct/room.js mods/cerebro-direct/timeline.js \
    "$stage/test/"
HOME="$stage/home" HERDR_APP_HOME="$stage/home/profile" HERDR_APP_NO_UPDATE=1 \
    HERDR_TELEMETRY=0 "${HERDR_APP:-herdr-app}" check "$stage/test"
cp checks/scroll.js "$stage/test/main.js"
HOME="$stage/home" HERDR_APP_HOME="$stage/home/profile" HERDR_APP_NO_UPDATE=1 \
    HERDR_TELEMETRY=0 "${HERDR_APP:-herdr-app}" check "$stage/test"
mkdir "$stage/calls"
cp mods/cerebro-direct/*.js shared/*.js assets/glyphs.js assets/names.js \
    checks/actions/mod.json "$stage/calls/"
mv "$stage/calls/main.js" "$stage/calls/direct.js"
cp checks/calls.js "$stage/calls/main.js"
HOME="$stage/home" HERDR_APP_HOME="$stage/home/profile" HERDR_APP_NO_UPDATE=1 \
    HERDR_TELEMETRY=0 "${HERDR_APP:-herdr-app}" check "$stage/calls"
mkdir "$stage/matrix"
cp mods/cerebro-matrix/*.js shared/*.js assets/glyphs.js assets/names.js \
    checks/actions/mod.json "$stage/matrix/"
mv "$stage/matrix/main.js" "$stage/matrix/matrix.js"
cp checks/verification.js "$stage/matrix/main.js"
HOME="$stage/home" HERDR_APP_HOME="$stage/home/profile" HERDR_APP_NO_UPDATE=1 \
    HERDR_TELEMETRY=0 "${HERDR_APP:-herdr-app}" check "$stage/matrix"
mkdir "$stage/welcome"
cp mods/cerebro-welcome/main.js mods/cerebro-welcome/mod.json "$stage/welcome/"
HOME="$stage/home" HERDR_APP_HOME="$stage/home/profile" HERDR_APP_NO_UPDATE=1 \
    HERDR_TELEMETRY=0 "${HERDR_APP:-herdr-app}" check "$stage/welcome"
mkdir "$stage/replide"
cp mods/replide/*.js mods/replide/mod.json "$stage/replide/"
HOME="$stage/home" HERDR_APP_HOME="$stage/home/profile" HERDR_APP_NO_UPDATE=1 \
    HERDR_TELEMETRY=0 "${HERDR_APP:-herdr-app}" check "$stage/replide"
