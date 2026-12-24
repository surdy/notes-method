#!/usr/bin/env bash
# Writes crates/notesmith-ofm/src/entities.rs, the names of entities, from the two packages that ADR 0027
# allows for it. The result is committed, so this is only for a new version of them, or to check:
#
#     tools/ofm-entities/run.sh && git diff --exit-code crates/notesmith-ofm/src/entities.rs
#
# Needs Docker, or ENGINE=podman, and the network. Besides that file, writes only to target/ofm-entities.
set -euo pipefail

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)
engine=${ENGINE:-docker}
work=target/ofm-entities

mkdir -p "$repo/$work"
# `npm ci` checks the packages against the checksums in the lock file.
cp "$repo"/spikes/parser-bakeoff/reference/package*.json "$repo/tools/ofm-entities/generate.mjs" "$repo/$work"
"$engine" run --rm --user "$(id -u):$(id -g)" --security-opt label=disable \
    --volume "$repo:/repo" --workdir "/repo/$work" --env HOME=/tmp \
    docker.io/library/node:22-bookworm-slim@sha256:c88745c2d38bc82ba20d2bdfdb18423b1d2b8968dbcfc6dbae140044ed14b31e \
    sh -c "npm ci --silent --ignore-scripts && node generate.mjs > entities.rs"
mv "$repo/$work/entities.rs" "$repo/crates/notesmith-ofm/src/entities.rs"
