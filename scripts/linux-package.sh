#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
set -euo pipefail
umask 077

# Produce a new private directory. Runtime binaries and notices come from the caller.
if [[ $# != 2 || $(uname -sm) != 'Linux x86_64' ]]; then
  echo "Usage on Linux x86-64: bash scripts/linux-package.sh RUNTIME NEW_DIRECTORY" >&2
  exit 2
fi
runtime=$(realpath -e -- "$1")
out=$(realpath -m -- "$2")
[[ ! -e $out ]] || { echo "Choose a new output directory" >&2; exit 1; }
for f in bin/hc licenses/Herdr-Core-NOTICES licenses/libwebrtc-LICENSE.md; do
  [[ -f "$runtime/$f" ]] || { echo "Missing runtime file $f" >&2; exit 1; }
done
cd -- "$(dirname -- "$0")/.."
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
export CARGO_PROFILE_DEV_DEBUG=${CARGO_PROFILE_DEV_DEBUG:-0}
bash scripts/linux-cargo.sh build --locked -p herdr-app -p agent-chat -p cerebro-launcher
src="$CARGO_TARGET_DIR/debug"
mkdir -- "$out"
mkdir -- "$out/bin"
for pair in herdr-app:bin/chat chat-observer:bin/chat-observer \
  chat-branch:bin/chat-branch open-chat:open-chat; do
  strip -s -o "$out/${pair#*:}" "$src/${pair%:*}"
  chmod 700 "$out/${pair#*:}"
done
install -m 700 "$runtime/bin/hc" "$out/bin/hc"
if [[ -f $runtime/bin/cerebelo ]]; then
  install -m 700 "$runtime/bin/cerebelo" "$out/bin/cerebelo"
fi
cp -R -- "$runtime/licenses" "$out/licenses"
install -m 600 LICENSE "$out/licenses/Cerebro-AGPL-3.0-or-later"
install -m 600 desktop/LICENSE "$out/licenses/Herdr-LICENSE"
install -m 600 desktop/THIRD-PARTY-NOTICES "$out/licenses/Herdr-THIRD-PARTY-NOTICES"
install -m 600 matrix/LICENSE "$out/licenses/Twayblade-LICENSE"

# Agent catalog and accounts are local configuration, never package them.
cd "$out"
digest() {
  printf '%s SHA-256 %s\n' "$1" "$(sha256sum "$2" | cut -d' ' -f1)"
}
{
  cat "$OLDPWD/desktop/distribution/preview.txt"
  digest "Chat executable" bin/chat
  digest "Chat observer" bin/chat-observer
  digest "Chat branch" bin/chat-branch
  if [[ -f bin/cerebelo ]]; then digest "Session helper" bin/cerebelo; fi
  digest "Launcher" open-chat
  digest "Core" bin/hc
} > VERSION
printf 'Staged %s/open-chat\n' "$out"
