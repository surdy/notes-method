#!/usr/bin/env bash
# Bring the captures of the vaults in test-fixtures/obsidian-parity/vaults.txt up to date.
#
#     tools/obsidian-parity/refresh.sh [--full] [VAULT...]
#
# VAULT is a line of that file; the default is all of them. Obsidian captures what is new or
# could have changed, and a sample of the rest; see partial.py. With --full it captures
# everything. Nothing is replaced unless it captured every document it had to, in every
# vault. Needs what tools/obsidian-capture needs.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
fixtures=$root/test-fixtures/obsidian-parity
full=
if [ "${1-}" = --full ]; then
    full=yes
    shift
fi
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
    if [ -n "$full" ]; then
        # Reading view is not compared.
        "$root/tools/obsidian-capture/capture.py" --reading-view 0 \
            --vault "$root/$vault" --out "$new/${vault##*/}"
    else
        "$root/tools/obsidian-parity/partial.py" --work "$new/work/${vault##*/}" \
            --out "$new/${vault##*/}" "$vault"
    fi
done
for vault in "$@"; do
    [ -e "$new/${vault##*/}" ] || continue # nothing to capture
    rm -rf "$fixtures/captures/${vault##*/}"
    mv "$new/${vault##*/}" "$fixtures/captures/"
done

echo "Now see what changed: cargo run -p notesmith-parity -- check" >&2
