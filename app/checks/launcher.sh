#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Check both packages without a graphical session or a running Core.
set -eu
umask 077
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
home="$tmp/home"
export CARGO_TARGET_DIR="$tmp/target"
mkdir -p "$home/.local/bin" "$tmp/target/release" "$tmp/app" "$tmp/bin" "$tmp/licenses"
version=$(awk -F '"' '/^version =/ {print $2; exit}' ../crates/agent-chat/Cargo.toml)
export APP_VERSION
APP_VERSION=$(awk -F '"' '/^version =/ {print $2; exit}' Cargo.toml)
# The packager requires real executables for strip. Keep this test independent
# of the large Matrix build and check both launcher combinations.
rustc --edition 2024 -o "$tmp/target/release/cerebro" - <<'RS'
fn main() {
    let path = std::env::current_exe().unwrap();
    let name = path.file_name().unwrap().to_str().unwrap();
    if std::env::args().nth(1).as_deref() == Some("--host-version") {
        println!("{:?}",std::env::var("READER").unwrap());
    } else if name == "cerebro" && std::env::args().nth(1).as_deref() == Some("--version") {
        println!("cerebro {}",std::env::var("APP_VERSION").unwrap());
    } else if std::env::args().nth(1).as_deref() == Some("--export-herdr") {
        if std::env::var("OMIT_LAYOUT").is_ok() { return; }
        let out = std::path::PathBuf::from(std::env::args_os().nth(2).unwrap());
        std::fs::create_dir_all(out.join("layouts")).unwrap();
        std::fs::write(out.join("layouts/cerebro.json"), "{}").unwrap();
        std::fs::write(out.join("README.md"), std::env::var("APP_VERSION").unwrap()).unwrap();
    } else if name == "cerebro" {
        let agent = std::env::var("AGENT").unwrap();
        let editor = std::env::var("EDITOR_TEST").is_ok();
        let matrix = std::env::var("PAIR_TEST").is_ok();
        println!("{{\"matrix\":{matrix},\"agent-chat\":{agent},\"replide\":{editor},\"nvenc\":false}}");
    } else {
        println!("{} {}",name,std::env::var("VERSION").unwrap());
    }
}
RS
export VERSION="$version" READER="$version" AGENT=false
ln -s /bin/sh "$home/.local/bin/herdr-app"
ln -s /bin/true "$home/.local/bin/hc"
ln -s /bin/sh "$tmp/app/herdr-app"
ln -s /bin/true "$tmp/bin/hc"
touch "$tmp/app/LICENSE" "$tmp/app/THIRD-PARTY-NOTICES" "$tmp/licenses/Herdr-Core-NOTICES"

if sh scripts/package-linux.sh "$tmp/empty" 2>/dev/null; then exit 1; fi
export AGENT=true
if sh scripts/package-linux.sh "$tmp/missing" 2>/dev/null; then exit 1; fi
for name in chat-observer chat-branch; do
    cp "$tmp/target/release/cerebro" "$tmp/target/release/$name"
done
if READER=stale sh scripts/package-linux.sh "$tmp/old" 2>/dev/null; then exit 1; fi
if VERSION=stale sh scripts/package-linux.sh "$tmp/stale" 2>/dev/null; then exit 1; fi
if APP_VERSION=stale sh scripts/package-linux.sh "$tmp/wrong" 2>/dev/null; then exit 1; fi
if EDITOR_TEST=true sh scripts/package-linux.sh "$tmp/editor" 2>"$tmp/rejection"; then exit 1; fi
grep -q 'Replide' "$tmp/rejection"
test ! -e "$tmp/editor"
sh scripts/package-linux.sh "$tmp/small"
test -s "$tmp/small/rust-notices"
test -s "$tmp/small/COPYRIGHT-library.html"
test -s "$tmp/small/licenses/MIT.txt"
grep -q '^agent-chat[[:space:]]' "$tmp/small/rust-packages.tsv"
if grep -q '^matrix-sdk' "$tmp/small/rust-packages.tsv"; then exit 1; fi
test ! -e "$tmp/small/WebRTC-NOTICES"
# A package must include the rebuilt runtime and its matching inventory.
if sh scripts/package-linux.sh "$tmp/no-build" "$tmp/app" "$tmp" 2>/dev/null; then exit 1; fi
printf '  rsa 0.10.0-rc.18 — RSA\n  p521 0.14.1 — P-521\n' > "$tmp/app/THIRD-PARTY-NOTICES"
(cd "$tmp/app" && sha256sum herdr-app THIRD-PARTY-NOTICES LICENSE > build.sha256)
if sh scripts/package-linux.sh "$tmp/unpatched" "$tmp/app" "$tmp" 2>/dev/null; then exit 1; fi
printf '  rsa 0.10.0 — RSA\n  p521 0.14.0 — P-521\n' > "$tmp/app/THIRD-PARTY-NOTICES"
(cd "$tmp/app" && sha256sum herdr-app THIRD-PARTY-NOTICES LICENSE > build.sha256)
if sh scripts/package-linux.sh "$tmp/old-p521" "$tmp/app" "$tmp" 2>/dev/null; then exit 1; fi
printf '  rsa 0.10.0 — RSA\n  p521 0.14.1 — P-521\n' > "$tmp/app/THIRD-PARTY-NOTICES"
if sh scripts/package-linux.sh "$tmp/mixed" "$tmp/app" "$tmp" 2>/dev/null; then exit 1; fi
(cd "$tmp/app" && sha256sum herdr-app THIRD-PARTY-NOTICES LICENSE > build.sha256)
sh scripts/package-linux.sh "$tmp/full" "$tmp/app" "$tmp"
cmp "$tmp/app/build.sha256" "$tmp/full/herdr-app/build.sha256"
test ! -e "$tmp/small/herdr-app"
test -f "$tmp/full/core/Herdr-Core-NOTICES"

# Reuse the fixture above as the prepared tree. The pair test needs no
# media libraries or real Matrix account, only the package layout.
if [ "$(uname -sm)" = 'Linux x86_64' ]; then
    mkdir "$tmp/scripts" "$tmp/extracted"
    cp scripts/package-pair.sh "$tmp/scripts/"
    printf '%s\n' 'cp -R "$2" "$1"' > "$tmp/scripts/package-linux.sh"
    pair() { bash "$tmp/scripts/package-pair.sh" "$tmp/out" "$tmp/full" "$tmp"; }
    if pair 2>"$tmp/error"; then exit 1; fi
    grep -q 'standard pair' "$tmp/error"
    test ! -e "$tmp/out"
    if OMIT_LAYOUT=1 PAIR_TEST=1 pair 2>"$tmp/error"; then exit 1; fi
    grep -q 'export the Herdr layout' "$tmp/error"
    test ! -e "$tmp/out"
    PAIR_TEST=1 pair
    test -s "$tmp/out/gallery/layouts/cerebro.json"
    grep -Fx "$APP_VERSION" "$tmp/out/gallery/README.md" >/dev/null
    if PAIR_TEST=1 pair 2>"$tmp/error"; then exit 1; fi
    grep -q 'NEW_DIRECTORY' "$tmp/error"
    (cd "$tmp/out" && sha256sum -c SHA256SUMS)
    for name in cerebro herdr-cerebro; do
        tar -xzf "$tmp/out/$name-$APP_VERSION-linux-x86_64.tar.gz" -C "$tmp/extracted"
        test -x "$tmp/extracted/$name/bin/chat-observer"
        test -x "$tmp/extracted/$name/bin/chat-branch"
        test -s "$tmp/extracted/$name/licenses/MIT.txt"
    done
    full="$tmp/extracted/cerebro"
    small="$tmp/extracted/herdr-cerebro"
    test -x "$full/herdr-app/herdr-app" && test -x "$full/core/hc" || exit 1
    test ! -e "$small/herdr-app" && test ! -e "$small/core" || exit 1
    diff -qr -x herdr-app -x core "$full" "$small"
fi

check() {
    test -x "$1/cerebro"
    env -i HOME="$home" PATH=/usr/bin:/bin HC_SESSION=unrelated "$1/open" -c '
        set -eu
        test "$HC_SESSION" = "$3"
        test "$HERDR_APP_HOME" = "$HOME/.config/cerebro/herdr"
        test "$(command -v hc)" = "$1/hc"
        if [ "${1%/core}" != "$1" ]; then
            test "$(command -v chat-observer)" = "${1%/core}/bin/chat-observer"
            test "$(command -v chat-branch)" = "${1%/core}/bin/chat-branch"
        fi
        test "$2" = "one argument"
    ' app "$2" "one argument" "${3:-cerebro}"
}
check "$tmp/small" "$home/.local/bin"
cmp launcher/keys.json "$home/.config/cerebro/herdr/keys.json"
mv "$home/.local/bin" "$home/disabled"
check "$tmp/full" "$tmp/full/core"
mv "$home/disabled" "$home/.local/bin"
ln -sfn /bin/false "$home/.local/bin/herdr-app"
check "$tmp/full" "$tmp/full/core"
session="$home/.config/cerebro/herdr/core-session"
printf 'prior-core\n' > "$session"
check "$tmp/full" "$tmp/full/core" prior-core
for bad in '' '..' '/other' 'two words'; do
    printf '%s\n' "$bad" > "$session"
    if env -i HOME="$home" "$tmp/full/open" -c 'exit 0'; then exit 1; fi
done
mv "$session" "$tmp/bad"
ln -s "$tmp/missing" "$session"
if env -i HOME="$home" "$tmp/full/open" -c 'exit 0'; then exit 1; fi
echo 'Installed and bundled Herdr launch checks passed.'
