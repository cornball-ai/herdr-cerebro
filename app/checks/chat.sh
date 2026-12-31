#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
set -eu
cd "$(dirname "$0")/.."
for path in shared/*.js gallery/*.js mods/*/*.js assets/*.js checks/actions/*.js; do
    node --input-type=module --check < "$path"
done
# Use the same module paths as the installed mods.
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
cp checks/chat.test.mjs shared/shortcodes.js assets/names.js mods/cerebro-agent/pending.js mods/cerebro-agent/history.js "$stage"
cp mods/replide/lines.js mods/replide/document.js mods/cerebro-direct/pane.js "$stage"
cp mods/cerebro-direct/timeline.js "$stage"
printf '%s\n' '{"type":"module"}' > "$stage/package.json"
node --test "$stage/chat.test.mjs"
