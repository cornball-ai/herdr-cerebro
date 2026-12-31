#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
umask 077

if [[ $# != 1 ]]; then
  echo "Usage: bash scripts/test-attached.sh BUNDLE_DIRECTORY" >&2
  exit 2
fi
bundle=$(realpath -e -- "$1")
export HC_BIN="$bundle/bin/hc"
export CODEX_BIN=${CODEX_BIN:-$(command -v codex)}
for file in "$bundle/bin/chat" "$bundle/bin/chat-observer" "$CODEX_BIN" "$HC_BIN"; do
  [[ -x $file ]] || { echo "Missing executable $file" >&2; exit 1; }
done
cd -- "$(dirname -- "$0")/.."
scratch=$(mktemp -d)
printf 'Logs in %s\n' "$scratch"
cc qa/window-input.c -lX11 -lXtst -o "$scratch/input"
for mode in --one-tab --four-tabs; do
  log="$scratch/${mode#--}.log"
  if ! xvfb-run -a -s "-screen 0 1440x940x24" dbus-run-session -- \
    node qa/attached-live.mjs "$bundle/bin/chat" "$scratch/input" "$mode" >"$log" 2>&1
  then
    tail -n 15 "$log" >&2
    exit 1
  fi
  grep -E '^(Isolated run|PASS )' "$log"
done

log="$scratch/room-panes.log"
extra=()
# The isolated fixture has a minimal PATH and never loads personal R profiles.
if [[ -x /usr/bin/R || -x /bin/R ]]; then
  extra+=(--r)
  if [[ -x /usr/bin/script ]]; then extra+=(--nested); fi
fi
if ! xvfb-run -a -s "-screen 0 1440x940x24" dbus-run-session -- \
  node qa/room-panes.mjs "$bundle/bin/chat" "$scratch/input" "${extra[@]}" >"$log" 2>&1
then
  tail -n 25 "$log" >&2
  exit 1
fi
grep -E '^(Fixture |PASS )' "$log"
