#!/usr/bin/env bash
# What CI checks about a change as a whole, from BASE to HEAD:
#
# 1. It does not touch both the parser and what judges it.
# 2. If it touches either, every case that passed at BASE still passes, or the change
#    itself says in demoted.txt why not. The lists of known failures cannot tell: a case
#    that a parser change fixed stays on them until it is promoted in the next change, and
#    a change of the judge can put a case on them or take it away altogether.
#
#     tools/obsidian-parity/check-change.sh BASE
set -euo pipefail

base=${1:?usage: check-change.sh BASE}
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"

parity() {
    cargo run --quiet --package notesmith-parity -- "$@"
}

touched=$(parity guard --base "$base") || { echo "$touched"; exit 1; }
echo "$touched"
if ! grep --quiet --extended-regexp '^(parser|judge): ' <<< "$touched"; then
    echo "Neither the parser nor what judges it has changed."
    exit 0
fi

work=$(mktemp -d)
trap 'git worktree remove --force "$work/base" 2> /dev/null; rm -rf "$work"' EXIT
git worktree add --quiet --detach "$work/base" "$(git merge-base "$base" HEAD)"
if [ ! -e "$work/base/crates/notesmith-parity/Cargo.toml" ]; then
    echo "There was no comparison before this change."
    exit 0
fi
# Two checkouts that share a target directory would overwrite each other's crates.
(cd "$work/base" && CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$root/target}/parity-base parity passing) > "$work/passing"
echo "$(wc -l < "$work/passing") cases passed before this change, those with nothing in them included."
cp "$work/base/test-fixtures/obsidian-parity/demoted.txt" "$work/demoted"
parity check --must-pass "$work/passing" --demoted-before "$work/demoted"
