#!/usr/bin/env bash
# Builds and runs the bake-off in containers. Everything it makes is in target/.
#
#     run.sh               all of it, as in FINDINGS.md
#     run.sh COMMAND...    one command of the program, e.g. `diff CASE`
#     run.sh trial COMMAND...   the same with the changed copies of trials/
#     run.sh more-trial COMMAND...   the same with those of trials/more/ on top
#
#     run.sh look-ahead    the emphasis rules in linear time
#     run.sh reference-slow    what is slow in remark-parse 8
#
# `held-back` scores the cases outside the repository, and prints only totals. Its container has
# no network, and can write nowhere.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd "$here/../.." && pwd -P)
spike=/repo/spikes/parser-bakeoff
engine=${ENGINE:-docker}
rust=docker.io/library/rust:1.97.1-bookworm
node=docker.io/library/node:22-bookworm-slim@sha256:c88745c2d38bc82ba20d2bdfdb18423b1d2b8968dbcfc6dbae140044ed14b31e

in_container() {
    local image=$1
    shift
    "$engine" run --rm --user "$(id -u):$(id -g)" --security-opt label=disable \
        --volume "$repo:/repo" --workdir "$spike" \
        --env RUSTUP_TOOLCHAIN=1.97.1 --env HOME=/tmp --env CARGO_HOME="$spike/target/cargo" \
        --env BAKEOFF_REFERENCE="$spike/target/reference/trees.json" "$image" "$@"
}

mkdir -p "$here/target/reference"
if [ "${1:-}" = look-ahead ]; then
    in_container "$rust" sh -c 'rustc -O --edition 2024 -o target/look-ahead look-ahead/poc.rs && target/look-ahead'
    exit
fi
if [ ! -s "$here/target/reference/trees.json" ]; then
    cp "$here"/reference/* "$here/target/reference/"
    in_container "$node" sh -c 'cd target/reference && npm ci --silent --ignore-scripts && node dump.mjs /repo/test-fixtures/obsidian-parity/corpus trees.json'
fi
if [ "${1:-}" = reference-slow ]; then
    cp "$here/reference/slow.mjs" "$here/target/reference/"
    in_container "$node" node target/reference/slow.mjs
    exit
fi

patches=()
target=target/plain
mode=${1:-}
if [ "$mode" = trial ] || [ "$mode" = more-trial ]; then
    shift
    target=target/$mode
    in_container "$rust" cargo fetch --locked --quiet
    rm -rf "$here/target/changed"
    mkdir -p "$here/target/changed"
    for patch in "$here"/trials/*.patch; do
        name=$(basename "$patch" .patch)
        cp -r "$here"/target/cargo/registry/src/*/"$name" "$here/target/changed/"
        patch --silent --strip 1 --directory "$here/target/changed/$name" < "$patch"
        if [ "$mode" = more-trial ] && [ -e "$here/trials/more/$name.patch" ]; then
            patch --silent --strip 1 --directory "$here/target/changed/$name" < "$here/trials/more/$name.patch"
        fi
        patches+=(--config "patch.crates-io.${name%-*}.path=\"$spike/target/changed/$name\"")
    done
else
    patches+=(--locked)
fi

cp "$here/Cargo.lock" "$here/target/Cargo.lock"
trap 'cp "$here/target/Cargo.lock" "$here/Cargo.lock"' EXIT
in_container "$rust" cargo build --release --quiet --target-dir "$target" "${patches[@]}"
if [ "${1:-}" = held-back ]; then
    # Only this folder, not its siblings. The node image has what the reference parser needs.
    folder=${NOTESMITH_PARITY_HELD_BACK:-${XDG_DATA_HOME:-$HOME/.local/share}/notesmith-parity-held-back}
    "$engine" run --rm --user "$(id -u):$(id -g)" --security-opt label=disable \
        --network none --read-only --log-driver none --ulimit core=0 --workdir "$spike" \
        --mount "type=bind,source=$repo,target=/repo,readonly" \
        --mount "type=bind,source=$folder,target=/held-back,readonly" \
        --env NOTESMITH_PARITY_HELD_BACK=/held-back \
        --env BAKEOFF_REPOSITORY="${BAKEOFF_REPOSITORY:-/repo}" \
        --env BAKEOFF_REFERENCE_PROGRAM="$spike/target/reference/dump.mjs" \
        "$node" "$target/release/parser-bakeoff" held-back
elif [ $# -gt 0 ]; then
    in_container "$rust" "$target/release/parser-bakeoff" "$@"
else
    for command in score causes positions adapters speed nesting random; do
        echo "##### $command"
        in_container "$rust" "$target/release/parser-bakeoff" "$command"
    done
fi
