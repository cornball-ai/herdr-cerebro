#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Use the caller's system tools or an unpacked Linux x86-64 toolchain.
set -euo pipefail
if [[ -n ${CEREBRO_TOOLCHAIN:-} ]]; then
  tools=$(realpath -e -- "$CEREBRO_TOOLCHAIN")
  clang=$tools/herdr-clang-21/root/usr
  native=$tools/herdr-twayblade-native-deps/root/usr
  export ZIG="$tools/zig-x86_64-linux-0.16.0/zig"
  export CC="$clang/bin/clang-21" CXX="$clang/bin/clang++-21"
  for f in "$ZIG" "$CC" "$CXX"; do
    [[ -x $f ]] || { echo "Missing compiler $f" >&2; exit 1; }
  done
  libs="$clang/lib/x86_64-linux-gnu:$clang/lib/llvm-21/lib"
  export LD_LIBRARY_PATH="$libs${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  export CPATH="$native/include${CPATH:+:$CPATH}"
  lib=$native/lib/x86_64-linux-gnu
  export LIBRARY_PATH="$lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
  pc=$lib/pkgconfig:$native/share/pkgconfig
  export PKG_CONFIG_PATH="$pc${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
  export CXX_x86_64_unknown_linux_gnu="$CXX"
fi
exec cargo "$@"
