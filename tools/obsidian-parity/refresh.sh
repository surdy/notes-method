#!/usr/bin/env bash
# Bring the captures of the vaults in test-fixtures/obsidian-parity/vaults.txt up to date.
#
#     tools/obsidian-parity/refresh.sh [--full] [--jobs N] [--work DIR] [VAULT...]
#
# VAULT is a line of that file; the default is all of them. Obsidian captures what is new or
# could have changed, and a sample of the rest; see partial.py. With --full it captures
# everything. Nothing is replaced unless it captured every document it had to, in every
# vault. Needs what tools/obsidian-capture needs.
#
# --jobs is how many Obsidians to run at a time. With --work, DIR keeps what is done if this
# is stopped or fails, and the same command goes on from there. It is outside the vaults, and only
# one refresh.sh can use it at a time. DIR belongs to this script, so keep nothing of your own there:
# what is in the folders that it makes in DIR is deleted in the end, whoever put it there.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
fixtures=$root/test-fixtures/obsidian-parity
full=
jobs=()
work=
while [ $# -gt 0 ]; do
    case $1 in
        --full) full=yes ;;
        --jobs) jobs=(--jobs "${2:?--jobs needs a number}"); shift ;;
        --work) work=$(realpath --canonicalize-missing -- "${2:?--work needs a folder}"); shift ;;
        -*) echo "there is no option $1" >&2; exit 2 ;;
        *) break ;;
    esac
    shift
done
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

# Obsidian would see what is written to WORK, or what is captured would be deleted with it.
if [ -n "$work" ]; then
    mapfile -t all < "$fixtures/vaults.txt"
    for name in "${fixtures#"$root/"}/captures" "${all[@]}"; do
        [ -n "$name" ] || continue
        folder=$(realpath --canonicalize-missing -- "$root/$name")
        if [[ $work/ == "$folder"/* || $folder/ == "${work%/}"/* ]]; then
            echo "the work folder $work must be apart from $folder" >&2
            exit 2
        fi
    done
fi

# What is behind a link is not of this, and would be written to or deleted.
no_link() {
    if [ -L "$1" ]; then
        echo "$1 is a symbolic link" >&2
        exit 2
    fi
}

mkdir -p "$fixtures/captures"
new=$(mktemp -d "$fixtures/.refresh-XXXXXX")
trap 'rm -rf "$new"' EXIT
[ -n "$work" ] || work=$new/work
no_link "$work/refresh"
no_link "$work/full"
if [ -e "$work" ] && [ ! -e "$work/refresh" ] && [ -n "$(ls -A "$work")" ]; then
    echo "$work has something else in it" >&2
    exit 2
fi
mkdir -p "$work"

# WORK/refresh is the lock, and lists the folders in WORK that were made here.
title="made by tools/obsidian-parity/refresh.sh"
exec {lock}>> "$work/refresh"
# The one before may have deleted it in the meantime.
if ! flock --nonblock "$lock" || [ ! "$work/refresh" -ef "/dev/fd/$lock" ]; then
    echo "another refresh.sh uses $work" >&2
    exit 2
fi
if [ ! -s "$work/refresh" ]; then
    echo "$title" >&"$lock"
elif [ "$(head -n 1 "$work/refresh")" != "$title" ]; then
    echo "$work has something else in it" >&2
    exit 2
fi
made=()
for vault in "$@"; do
    made+=("${full:+full/}${vault##*/}")
done
while read -r folder; do
    no_link "$work/$folder"
    for stage in new alone old; do
        no_link "$work/$folder/$stage"
        no_link "$work/$folder/$stage-work"
    done
done < <(tail -n +2 "$work/refresh"; printf '%s\n' "${made[@]}")
for vault in "$@"; do
    folder=${full:+full/}${vault##*/}
    if ! grep --quiet --line-regexp --fixed-strings -e "$folder" "$work/refresh"; then
        if [ -e "$work/$folder" ]; then
            echo "$work/$folder is not of refresh.sh" >&2
            exit 2
        fi
        echo "$folder" >&"$lock"
    fi
done

for vault in "$@"; do
    echo "== $vault" >&2
    if [ -n "$full" ]; then
        # Reading view is not compared.
        resume=()
        [ ! -e "$work/full/${vault##*/}/fingerprint.json" ] || resume=(--resume)
        mkdir -p "$work/full"
        "$root/tools/obsidian-capture/capture.py" --reading-view 0 "${jobs[@]}" "${resume[@]}" \
            --work "$work/full/${vault##*/}" --vault "$root/$vault" --out "$new/${vault##*/}"
    else
        "$root/tools/obsidian-parity/partial.py" "${jobs[@]}" --work "$work/${vault##*/}" \
            --out "$new/${vault##*/}" "$vault"
    fi
done
for vault in "$@"; do
    [ -e "$new/${vault##*/}" ] || continue # nothing to capture
    rm -rf "$fixtures/captures/${vault##*/}"
    mv "$new/${vault##*/}" "$fixtures/captures/"
done

for vault in "$@"; do
    folder=$work/${full:+full/}${vault##*/}
    # What partial.py makes. capture.py deletes its work folder itself.
    for stage in new alone old; do
        rm -rf "${folder:?}/$stage" "${folder:?}/$stage-work"
    done
    [ ! -d "$folder" ] || rmdir --ignore-fail-on-non-empty "$folder"
done
[ ! -d "$work/full" ] || rmdir --ignore-fail-on-non-empty "$work/full"
if [ "$(ls -A "$work")" = refresh ]; then
    rm "$work/refresh"
    rmdir "$work"
else
    echo "$work stays, because something else is in it" >&2
fi

echo "Now see what changed: cargo run -p notesmith-parity -- check" >&2
