#!/usr/bin/env bash
# Capture the vaults in test-fixtures/obsidian-parity/vaults.txt with Obsidian again.
#
#     tools/obsidian-parity/refresh.sh [VAULT...]
#
# VAULT is a line of that file; the default is all of them. Nothing is replaced unless
# Obsidian captured every document of every vault. Needs what tools/obsidian-capture needs.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
fixtures=$root/test-fixtures/obsidian-parity
if [ $# -eq 0 ]; then
    mapfile -t all < "$fixtures/vaults.txt"
    set -- "${all[@]}"
fi

for vault in "$@"; do
    if ! grep --quiet --line-regexp --fixed-strings -e "$vault" "$fixtures/vaults.txt"; then
        echo "$vault is not in $fixtures/vaults.txt" >&2
        exit 2
    fi
done

mkdir -p "$fixtures/captures"
new=$(mktemp -d "$fixtures/.refresh-XXXXXX")
trap 'rm -rf "$new"' EXIT

for vault in "$@"; do
    echo "== $vault" >&2
    # Reading view is not compared.
    "$root/tools/obsidian-capture/capture.py" --reading-view 0 \
        --vault "$root/$vault" --out "$new/${vault##*/}"
done
for vault in "$@"; do
    rm -rf "$fixtures/captures/${vault##*/}"
    mv "$new/${vault##*/}" "$fixtures/captures/"
done

echo "Now see what changed: cargo run -p notesmith-parity -- check" >&2
