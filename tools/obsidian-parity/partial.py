#!/usr/bin/env python3
"""Capture only the notes of a vault that are new or could have changed, and a sample of the others.

    tools/obsidian-parity/partial.py --out DIR --work WORK VAULT

VAULT is a line of vaults.txt. DIR gets a whole capture: what Obsidian made now, and the rest from
the committed capture. It is not written if there is nothing to capture. WORK keeps what is done, so
the same command goes on after a stop. Delete it in the end. refresh.sh does all this for you.

capture.py does the capturing. crates/notesmith-parity/README.md says which notes are captured and
why; crates/notesmith-parity/src/corpus.rs checks the result, and has to choose the same sample.
"""

import argparse
import hashlib
import io
import json
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unicodedata
import urllib.parse

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
CAPTURES = "test-fixtures/obsidian-parity/captures"
sys.path.insert(0, str(ROOT / "tools/obsidian-capture"))
import capture  # noqa: E402

# What capture.py records about a run. The rest is about single documents.
RUN = ("obsidian", "tool_sha256", "corpus_sha256", "made_notes_sha256", "environment", "settings")
SAMPLE = 2  # notes of each folder
# Whatever could show a base, which can select from the whole vault: a block or a file. What
# stands around it does not matter, so this also finds some that are none.
BASE = re.compile(rb"(?:`{3}|~{3})\s*base|\.base", re.IGNORECASE)


class PartialError(Exception):
    pass


def in_full(reason):
    return PartialError(f"{reason}. Capture everything: tools/obsidian-parity/refresh.sh --full")


def obsidian(vault, documents, out, jobs):
    """One run of capture.py. It goes on if `out` or its work folder is there from before."""
    work = out.with_name(f"{out.name}-work")
    if not (out / "capture.json").exists():
        command = [ROOT / "tools/obsidian-capture/capture.py", "--reading-view", "0", "--vault", vault,
                   "--out", out, "--work", work, *(["--jobs", str(jobs)] if jobs else [])]
        if (work / "fingerprint.json").exists():
            command.append("--resume")
        done = subprocess.run([*command, "--", *documents])
        if done.returncode:
            raise PartialError(f"capture.py ended with status {done.returncode}, nothing is replaced")
    return read(out)


def read(folder):
    """The record of a capture, whose files must be as they were written."""
    record = json.loads((folder / "capture.json").read_text())
    files = {path.relative_to(folder).as_posix(): capture.file_sha256(path)
             for path in folder.rglob("*") if path.is_file()}
    del files["capture.json"]
    if files != record["files"]:
        raise PartialError(f"{folder}: the files are not what the capture tool wrote")
    return record


def runs_of(record):
    """A capture of all notes at once has no list of runs, but is one."""
    return record.get("runs") or [{key: record[key] for key in RUN if key in record}]


def tree(vault):
    """What capture.py records of a vault: the hash of its files, and of the list of made notes."""
    with tempfile.TemporaryDirectory() as folder:
        copy = pathlib.Path(folder) / "vault"
        shutil.copytree(vault, copy, ignore=capture.without_hidden, symlinks=True)
        return capture.tree_sha256(copy, folders=False), capture.read_made_notes(vault)[1]


def seen_by(run):
    return run["corpus_sha256"], run.get("made_notes_sha256")


def contents(vault):
    """Every file that Obsidian sees, with its hash. Also those that capture.py makes."""
    files = {}
    for path in vault.rglob("*"):
        relative = path.relative_to(vault)
        if path.is_file() and not any(part.startswith(".") for part in relative.parts):
            files[relative.as_posix()] = capture.file_sha256(path)
    made = capture.read_made_notes(vault)[0]
    return files | {path: hashlib.sha256(text.encode()).hexdigest() for path, text in made.items()}


def captured_vault(root, name, run, target):
    """The vault as it was when the committed capture was made, from git."""
    def git(*command):
        return subprocess.run(["git", "-C", root, *command], check=True, stdout=subprocess.PIPE).stdout

    record = f"{CAPTURES}/{pathlib.Path(name).name}/capture.json"
    commit = git("log", "-1", "--format=%H", "--", record).decode().strip()
    if commit:
        with tarfile.open(fileobj=io.BytesIO(git("archive", commit, "--", name))) as archive:
            archive.extractall(target, filter="data")
    vault = target / name
    if not commit or tree(vault) != seen_by(run):
        raise in_full(f"{name}: the last commit of its capture does not have the notes that were captured")
    return vault


def names(target):
    """What a link or a file could be called, without what Obsidian may ignore. Rather too much
    than too little: folders are left out, so all files of the same name count as one."""
    found = set()
    for text in (target, urllib.parse.unquote(target)):
        for part in (text, text.partition("#")[0]):
            last = unicodedata.normalize("NFKD", part.rpartition("/")[2]).casefold()
            last = "".join(char for char in last if not unicodedata.combining(char))
            found.add(" ".join(last.split()).removesuffix(".md"))
    return found - {""}


def metadata(folder, note):
    return json.loads((folder / capture.file_name("metadata", note)).read_text())


def links(note, only=None):
    """The names that this metadata says the note links to, or only those it embeds."""
    lists = [note["cache"].get(only, [])] if only else note["cache"].values()
    targets = [entry["link"] for entries in lists if isinstance(entries, list)
               for entry in entries if isinstance(entry, dict) and "link" in entry]
    if not only:
        targets += [*note["resolvedLinks"], *note["unresolvedLinks"]]
    return set().union(*map(names, targets))


def aliases(note):
    found = set()
    for key, value in (note["cache"].get("frontmatter") or {}).items():
        if key.casefold() in ("alias", "aliases"):
            values = value if isinstance(value, list) else str(value).split(",")
            found.update(*(names(str(value)) for value in values))
    return found


def with_bases(vault, notes):
    """Those of the notes, by their metadata, whose page can depend on any other note."""
    return {path for path, note in notes.items() if BASE.search((vault / path).read_bytes())
            or any(name.endswith(".base") for name in links(note, "embeds"))}


def affected(vault, touched, old):
    """Those of the notes `old`, by their metadata, that link to one of the names `touched` or show
    a base, and all that embed those."""
    found = with_bases(vault, old) | {path for path, note in old.items() if links(note) & touched}
    more = found
    while more:
        embedded = set().union(*map(names, more))
        more = {path for path, note in old.items() if path not in found and links(note, "embeds") & embedded}
        found |= more
    return found


def small_vault(vault, fresh, known, target):
    """Copy the notes `fresh` with all they link to, and what that links to in turn, to a new folder."""
    files, wanted = contents(vault), set(fresh)
    more = wanted
    while more:
        linked = set().union(*(links(known[path]) for path in more if path in known))
        more = {path for path in files if path not in wanted and names(path) & linked}
        wanted |= more
    made = {path: text for path, text in capture.read_made_notes(vault)[0].items() if path in wanted}
    target.mkdir()
    for path in wanted - made.keys():
        (target / path).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(vault / path, target / path)
    if made:
        (target / capture.MADE_NOTES).write_text(json.dumps(made))


def sample(seed, notes):
    """The same notes for the same seed, which is the hash of the vault, so nobody can choose it."""
    folders = {}
    for note in notes:
        folders.setdefault(note.rpartition("/")[0].partition("/")[0], []).append(note)
    return sorted(note for members in folders.values()
                  for note in sorted(members, key=lambda note: hashlib.sha256(f"{seed}\n{note}".encode()).digest())[:SAMPLE])


def by_path(record):
    return {document["path"]: document["captures"] for document in record["documents"]}


def differing(notes, one, other):
    """The captures of these notes that differ by more than capture.py allows between its two
    launches. `one` and `other` are a folder with the documents of its record."""
    def seen(folder, documents, note, name):
        about = dict(documents[note][name])
        page = {"capture": name, "file": folder / capture.file_name(name, note), "vault_id": about.pop("vault_id", None)}
        return capture.comparable(page), about

    return [f"{note} ({name})" for note in notes for name in one[1][note]
            if seen(*one, note, name) != seen(*other, note, name)]


def check_same_kind(run, first):
    """capture.py itself may be another, because the sample shows whether that matters."""
    def kind(run):
        tool = {name: value for name, value in run["tool_sha256"].items() if name != "capture.py"}
        return {**{key: run[key] for key in ("obsidian", "environment", "settings")}, "tool_sha256": tool}

    changed = [key for key, value in kind(run).items() if value != kind(first)[key]]
    if changed:
        raise in_full(f"not the same as for the committed capture: {', '.join(changed)}")


def check_apart(**folders):
    """Refuse folders of which one is, or is in, another. What is written to one could change it."""
    found = {name: folder.resolve() for name, folder in folders.items()}
    for name, folder in found.items():
        for other, inside in found.items():
            if name != other and inside.is_relative_to(folder):
                raise PartialError(f"the {other} folder {inside} must be apart from the {name} folder {folder}")


def recapture(root, name, out, work, jobs=None):
    """Returns whether there was anything to capture."""
    vault, committed = root / name, root / CAPTURES / pathlib.Path(name).name
    check_apart(vault=vault, captures=root / CAPTURES, work=work, output=out)
    if out.exists():
        raise PartialError(f"{out} is there already")
    if not (committed / "capture.json").exists():
        raise in_full(f"{name} has no capture")
    record = read(committed)
    runs, old = runs_of(record), by_path(record)
    if record["rejected"]:
        raise in_full(f"{name}: the committed capture is not complete")
    check_same_kind({**runs[0], "tool_sha256": capture.tool_hashes()}, runs[0])
    now = tree(vault)
    if now == seen_by(runs[-1]) and capture.tool_hashes() == runs[-1]["tool_sha256"]:
        print(f"{name}: nothing to capture", file=sys.stderr)
        return False

    def run(stage, vault, documents):
        """A capture by this name, as a folder with the documents of its record, and the run."""
        result = obsidian(vault, documents, work / stage, jobs)
        found = by_path(result)
        if found.keys() != set(documents):
            raise PartialError(f"{work / stage} is a capture of other notes")
        [this] = runs_of(result)
        check_same_kind(this, runs[0])
        if this["tool_sha256"] != capture.tool_hashes():
            raise PartialError(f"{work / stage} was captured with another version of capture.py")
        return (work / stage, found), this

    work.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as folder:
        before = contents(captured_vault(root, name, runs[-1], pathlib.Path(folder)))
    after, notes = contents(vault), capture.discover_documents(vault)
    touched = {path for path in before.keys() | after.keys() if before.get(path) != after.get(path)}
    kept = [note for note in notes if note in old and note not in touched]
    known = {note: metadata(committed, note) for note in old}
    called = set().union(*map(names, touched), *(aliases(known[note]) for note in touched & old.keys()))

    made = []  # captures and runs, in this vault
    if fresh := [note for note in notes if note not in kept]:
        new, this = run("new", vault, fresh)
        made.append((new, this))
        known |= {note: metadata(new[0], note) for note in fresh}
        called = called.union(*(aliases(known[note]) for note in fresh))
        with tempfile.TemporaryDirectory() as folder:
            small = pathlib.Path(folder) / "vault"
            small_vault(vault, fresh, known, small)
            alone, _ = run("alone", small, fresh)
        open_ended = affected(vault, set(), {note: known[note] for note in notes})
        if different := differing([note for note in fresh if note not in open_ended], new, alone):
            raise PartialError("not the same with only the notes that they link to: " + ", ".join(different))
    again = affected(vault, called, {note: known[note] for note in kept})
    chosen = sample(now[0], [note for note in kept if note not in again])
    if again or chosen:
        rest, this = run("old", vault, sorted([*again, *chosen]))
        made.append((rest, this))
        if different := differing(chosen, rest, (committed, old)):
            raise in_full("no longer the same as in the committed capture: " + ", ".join(different))
    if any(seen_by(this) != now for _, this in made) or tree(vault) != now:
        raise PartialError(f"{name} changed in the meantime")

    documents = {document["path"]: {"run": 0, **document} for document in record["documents"] if document["path"] in kept}
    source = dict.fromkeys(kept, committed)
    for (folder, found), _ in made:
        for note in found.keys() - set(chosen):
            documents[note] = {"path": note, "run": len(runs), "captures": found[note]}
            source[note] = folder
    files = {file: source[note] / file for note, document in documents.items()
             for file in (capture.file_name(capture_name, note) for capture_name in document["captures"])}
    capture.publish(files, out, {
        "runs": [*runs, {**made[0][1], "sample": {"seed": now[0], "same": chosen}}],
        "documents": [documents[note] for note in notes],
        "rejected": [],
    })
    print(f"{name}: {len(fresh)} new or changed notes, {len(again)} that these could change, "
          f"and a sample of {len(chosen)} others, which are the same as before", file=sys.stderr)
    return True


def main():
    parser = argparse.ArgumentParser(description="Capture the notes of a vault that are new or could have changed.")
    parser.add_argument("--out", type=pathlib.Path, required=True, help="new folder for the capture")
    parser.add_argument("--work", type=pathlib.Path, required=True, help="folder that keeps what is done")
    parser.add_argument("--jobs", type=int, help="how many Obsidians to run at a time")
    parser.add_argument("vault", metavar="VAULT", help="a line of vaults.txt")
    args = parser.parse_args()
    try:
        recapture(ROOT, args.vault, args.out.resolve(), args.work.resolve(), args.jobs)
    except (PartialError, capture.CaptureError, subprocess.CalledProcessError, OSError) as error:
        print(f"partial capture failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
