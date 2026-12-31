#!/bin/bash
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
# Run from the repository root. Only committed files enter the archive.
set -euo pipefail
umask 077
export LC_ALL=C
if [[ $# != 1 || $1 != *.tar.gz || -e $1 || -L $1 || -n $(git rev-parse --show-prefix) ]]; then
    echo 'Usage from the checkout root: export-source.sh NEW_ARCHIVE.tar.gz' >&2
    exit 2
fi
scripts=$(dirname -- "$0")
tmp=$(mktemp -d -- "$(dirname -- "$1")/.export.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
commit=$(git rev-parse --verify HEAD)
printf 'Exporting committed tree at %s\n' "$commit" >&2
if [[ -n $(git status --porcelain --untracked-files=normal) ]]; then
    echo 'Local working changes and untracked files are excluded.' >&2
fi
tree=$(git rev-parse "$commit^{tree}")
stamp=$(git show -s --format=%ct "$commit")
# Review new top-level entries explicitly. Omit local agent instructions and
# an upstream crash dump. Keep vendored source, licenses and credits together.
roots=(.cargo .github .gitignore BUILD.md Cargo.lock Cargo.toml LICENSE LICENSES
       README.md RECIPE.md app crates desktop docs keys.json layouts matrix mods
       preview.png qa scripts vendor)
omit=(vendor/ghostty/src/crash/testdata/macos.dmp
      app/assets/server_cornball.png app/assets/server_cornball.png.license)
exclusions=()
for path in "${omit[@]}"; do exclusions+=(":(exclude,top)$path"); done
git ls-tree --name-only "$tree" | sort > "$tmp/actual"
printf '%s\n' "${roots[@]}" | sort > "$tmp/expected"
grep -Fvx AGENTS.md "$tmp/actual" | diff -u "$tmp/expected" -
git ls-tree -r "$tree" | awk '$1 != "100644" && $1 != "100755" {
    print "Review non-regular Git entry:", $4 > "/dev/stderr"; bad = 1
} END { exit bad }'

# A tree object omits the commit ID that Git otherwise puts in the tar header.
git -c tar.umask=0022 archive --format=tar --mtime="@$stamp" --prefix=cerebro/ \
    "$tree" -- "${roots[@]}" "${exclusions[@]}" | gzip -n > "$tmp/source.tar.gz"
tar --extract --no-same-owner --gzip --file="$tmp/source.tar.gz" --directory="$tmp"
git ls-tree -r -z --name-only "$tree" -- "${roots[@]}" |
    grep -zFvx -f <(printf '%s\n' "${omit[@]}") | sort -z > "$tmp/files"
find "$tmp/cerebro" -type f -printf '%P\0' | sort -z | cmp "$tmp/files" -
bash "$scripts/release-screen.sh" "$tmp/cerebro"
# Never overwrite an existing archive, even if another export raced ours.
ln -T -- "$tmp/source.tar.gz" "$1"
sha256sum -- "$1"
