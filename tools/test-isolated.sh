#!/usr/bin/env bash
# Run the tests of the workspace with an empty home folder, and fail when they leave
# anything in it: a test that does would write to the real data, config or cache folder of
# whoever runs plain `cargo test`.
#
#     tools/test-isolated.sh [arguments for cargo test]
#
# A test that only reads one of these folders goes unnoticed.
set -euo pipefail

# Cargo and rustup look for their own files in the home folder.
export CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}
export RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}

home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
mkdir "$home"/{config,data,cache,state,run}
chmod 700 "$home/run"
export HOME=$home
export XDG_CONFIG_HOME=$home/config XDG_DATA_HOME=$home/data XDG_CACHE_HOME=$home/cache
export XDG_STATE_HOME=$home/state XDG_RUNTIME_DIR=$home/run

status=0
cargo test --workspace "$@" || status=$?

left=$(cd "$home" && find . -mindepth 1 ! -path ./config ! -path ./data ! -path ./cache ! -path ./state ! -path ./run | sort)
if [ -n "$left" ]; then
    echo "The tests wrote to the home folder. Give them a temporary one, for example with" >&2
    echo "StorageDirs::under, or common::notesmith for the command line:" >&2
    echo "$left" >&2
    exit 1
fi
exit "$status"
