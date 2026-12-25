#!/usr/bin/env bash
# Compares the trees of notesmith-ofm with those of remark-parse 8 on random texts, and its pages and
# sections with the committed captures of Obsidian. Then its properties with those of the npm package `yaml`. A help for whoever ports a rule. CI does not run it: what
# decides is Obsidian, through notesmith-parity.
#
#     tools/ofm-compare/run.sh [COUNT [SEED]]
#
# Needs Docker, or ENGINE=podman, and the network. Writes only to target/ofm-compare.
set -euo pipefail

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
engine=${ENGINE:-docker}
node=docker.io/library/node:22-bookworm-slim@sha256:c88745c2d38bc82ba20d2bdfdb18423b1d2b8968dbcfc6dbae140044ed14b31e
work=target/ofm-compare
in_container() {
    "$engine" run --rm --user "$(id -u):$(id -g)" --security-opt label=disable \
        --volume "$repo:/repo" --workdir /repo --env HOME=/tmp \
        --env RUSTUP_TOOLCHAIN=1.97.1 --env CARGO_HOME="/repo/$work/cargo" "$@"
}

mkdir -p "$repo/$work/yaml"
# The locked versions that ADR 0027 allows.
cp "$repo"/spikes/parser-bakeoff/reference/package*.json "$repo/tools/ofm-compare/compare.mjs" \
    "$repo/tools/ofm-entities/names.mjs" "$repo/$work"
# This one only runs. Its version is that with which all notes of the corpus have what they have in Obsidian.
cp "$repo"/tools/ofm-compare/yaml/* "$repo/$work/yaml"
in_container docker.io/library/rust:1.97.1-bookworm \
    cargo build --quiet --release --locked -p notesmith-ofm --example tree --target-dir "$work/build"
in_container "$node" \
    sh -c "cd $work && npm ci --silent --ignore-scripts && node --max-old-space-size=4096 compare.mjs \
        build/release/examples/tree /repo/test-fixtures/obsidian-parity ${1:-200000} ${2:-1}"
in_container "$node" \
    sh -c "cd $work/yaml && npm ci --silent --ignore-scripts && node compare.mjs \
        ../build/release/examples/tree /repo/test-fixtures/obsidian-parity ${1:-200000} ${2:-1}"
