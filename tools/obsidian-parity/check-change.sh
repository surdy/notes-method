#!/usr/bin/env bash
# What CI checks about a change as a whole, from BASE to HEAD of the repository it is run in:
#
# 1. It does not touch both the parser and what judges it.
# 2. Every case that passed at BASE still passes, and if the parser is the same, every case
#    that failed still fails. Otherwise the change itself says why in acknowledged.txt.
#
# A change must not judge itself, so this script and the tool it asks are those of BASE. The
# copy in the working tree only starts that one. Of HEAD, only `notesmith-parity cases` runs.
#
#     tools/obsidian-parity/check-change.sh BASE
set -euo pipefail

revision=${1:?usage: check-change.sh BASE}
own=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
repo=$(cd "$(git rev-parse --show-toplevel)" && pwd -P)
base=$(git merge-base "$revision" HEAD)
work=$(mktemp -d)
trap 'git -C "$repo" worktree remove --force "$work/base" 2> /dev/null || true; rm -rf "$work"' EXIT

if [ "$own" = "$repo" ] || [ "$(git -C "$own" rev-parse HEAD)" != "$base" ]; then
    git worktree add --quiet --detach "$work/base" "$base"
    if [ ! -e "$work/base/tools/obsidian-parity/check-change.sh" ]; then
        echo "There was no comparison before this change."
        exit 0
    fi
    "$work/base/tools/obsidian-parity/check-change.sh" "$base"
    exit
fi

# Two checkouts that share a target directory would overwrite each other's crates.
# `--locked`, because the guard goes by Cargo.lock.
target=${CARGO_TARGET_DIR:-$repo/target}
before() {
    (cd "$own" && CARGO_TARGET_DIR=$target/parity-base cargo run --quiet --locked --package notesmith-parity -- "$@")
}
after() {
    (cd "$repo" && CARGO_TARGET_DIR=$target cargo run --quiet --locked --package notesmith-parity -- "$@")
}

touched=$(before --root "$repo" guard --base "$base") || { echo "$touched"; exit 1; }
echo "$touched"
if ! grep --quiet --extended-regexp '^(parser|judge): ' <<< "$touched"; then
    echo "Neither the parser nor what judges it has changed."
    exit 0
fi
options=()
if ! grep --quiet '^parser: ' <<< "$touched"; then
    options=(--same-parser)
fi
before cases > "$work/before"
after cases > "$work/after"
before --root "$repo" changes --base-root "$own" --before "$work/before" --after "$work/after" "${options[@]}"
