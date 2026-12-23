#!/usr/bin/env python3
"""Make the corpus in test-fixtures/obsidian-parity/corpus, and hold back a part of it.

    tools/obsidian-parity/corpus.py specs FOLDER     write the examples of the specifications to FOLDER
    tools/obsidian-parity/corpus.py split FOLDER     move the new cases in FOLDER to the corpus, except
                                                     about a fifth, which go to the held-back cases
    tools/obsidian-parity/corpus.py capture          capture the held-back cases with Obsidian
    tools/obsidian-parity/corpus.py check            OK or not OK: whether the held-back folder fits the
                                                     hash here, and has the cases that the rule chooses

FOLDER has a new case as <set>/<feature>/<case>.md. It must be outside the repository, so that what
is held back never gets into its history. See test-fixtures/obsidian-parity/corpus/README.md.
"""

import argparse
import collections
import contextlib
import fcntl
import hashlib
import hmac
import json
import math
import os
import pathlib
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[2]
CAPTURE = ROOT / "tools/obsidian-capture/capture.py"
CORPUS = "test-fixtures/obsidian-parity/corpus"
SEAL = "test-fixtures/obsidian-parity/held-back.sha256"
VARIABLE = "NOTESMITH_PARITY_HELD_BACK"
SHARED = "shared"
KINDS = ("minimal", "boundary", "malformed", "unicode")
RECOVERY = f"see 'Recovery' in {CORPUS}/README.md"
# From how many new cases of a feature on some are held back. It was 2 for the first batch.
SMALLEST = 5

# In this order: an example that an earlier one has already is left out.
SPECS = {
    "commonmark": ("https://raw.githubusercontent.com/commonmark/commonmark-spec/0.31.2/spec.txt",
                   "257c41ad946f7a1414a499aca402a1aa8fdac3678532266611348c1cf54f4b80"),
    "gfm": ("https://raw.githubusercontent.com/github/cmark-gfm/0.29.0.gfm.13/test/spec.txt",
            "7d8e5814befec287ac116786d81ff14e0adc9b13295b4494649e995408fd871c"),
}

README = """The held-back cases of the Obsidian parity corpus.

Do not read, list or search this folder if you work on the parser, and do not let an agent do so.
Only its score may be known: cargo run -p notesmith-parity -- held-back
Do not edit it either, or the score is refused. Next to it is only the version before the last
change, so back it up.
"""


class CorpusError(Exception):
    pass


def tree_sha256(folder):
    """As notesmith-parity does it: hidden files and empty folders do not count."""
    entries = []
    for parent, folders, files in os.walk(folder):
        folders[:] = [name for name in folders if not name.startswith(".")]
        files = [name for name in files if not name.startswith(".")]
        if any(pathlib.Path(parent, name).is_symlink() for name in (*folders, *files)):
            raise CorpusError("there must be no links among the held-back cases")
        for name in files:
            path = pathlib.Path(parent, name)
            mode = "executable" if path.stat().st_mode & 0o111 else "file"
            entries.append([path.relative_to(folder).as_posix(), mode, hashlib.sha256(path.read_bytes()).hexdigest()])
    return hashlib.sha256(json.dumps(sorted(entries)).encode()).hexdigest()


def held_back_folder(environment=os.environ):
    if folder := environment.get(VARIABLE):
        return pathlib.Path(folder)
    data = environment.get("XDG_DATA_HOME") or pathlib.Path.home() / ".local/share"
    return pathlib.Path(data) / "notesmith-parity-held-back"


# --- The specifications -------------------------------------------------------------------------

def examples(text):
    """The section and the Markdown of every example in a spec.txt."""
    section, lines, in_markdown = None, None, False
    for line in text.split("\n"):
        if lines is None:
            if re.fullmatch(r"`{32} example.*", line):
                lines, in_markdown = [], True
            elif heading := re.fullmatch(r"#+ (.*)", line):
                section = heading[1]
        elif line == "`" * 32:
            yield section, "".join(lines).replace("→", "\t")
            lines = None
        elif line == ".":
            in_markdown = False
        elif in_markdown:
            lines.append(line + "\n")


def feature(section):
    """`Tables (extension)` is `tables`."""
    name = section.lower().removesuffix("(extension)").removeprefix("disallowed ")
    return re.sub(r"[^a-z0-9]+", "-", name).strip("-")


def case_name(markdown):
    """Not the example's number: numbers change from version to version, and gaps in them would tell
    what is held back."""
    return hashlib.sha256(markdown.encode()).hexdigest()[:10]


def spec_cases(specs):
    """The file and the text of every case, given the text of each specification."""
    known, cases = set(), {}
    for name, text in specs.items():
        for section, markdown in examples(text):
            if markdown not in known:
                known.add(markdown)
                path = f"{name}/{feature(section)}/{case_name(markdown)}.md"
                if path in cases:
                    raise CorpusError(f"two examples are called {path}")
                cases[path] = markdown.encode()
    return cases


def fetch(url, sha256):
    with urllib.request.urlopen(url) as answer:
        text = answer.read()
    if hashlib.sha256(text).hexdigest() != sha256:
        raise CorpusError(f"{url} is not what it was")
    return text.decode()


# --- Which cases are held back ------------------------------------------------------------------

def kind(case):
    name = case.rsplit("/", 1)[1].split("-")[0]
    return name if name in KINDS else None


def choose(cases, key, smallest=SMALLEST):
    """A fifth of the new cases of each feature in each set, if there are at least `smallest`.

    They are those with the lowest HMAC-SHA256 of their path. The last case of a kind stays.
    """
    groups = collections.defaultdict(list)
    for case in cases:
        groups[case.rsplit("/", 1)[0]].append(case)
    chosen = set()
    for group in groups.values():
        left = collections.Counter(map(kind, group))
        wanted = max(1, math.floor(len(group) / 5 + 0.5)) if len(group) >= smallest else 0
        for case in sorted(group, key=lambda case: hmac.digest(key, case.encode(), "sha256")):
            if wanted and left[kind(case)] > 1:
                chosen.add(case)
                left[kind(case)] -= 1
                wanted -= 1
    return chosen


# --- The folder of held-back cases --------------------------------------------------------------

class HeldBack:
    """The folder has the `key`, `batches.json`, `vaults` and `captures`.

    It is never changed in place. The next version is made beside it as `.partial`, and is `.new`
    once it is complete. Then the seal is renewed, and it takes the place of the folder. So at any
    moment one of them is what the seal says, and `open` finishes what was interrupted. The version
    before stays, as `.previous`.

    Another checkout may have another seal. So a complete version is never deleted unless all its
    cases are in the next one. Each has its own hash in `.seal`, which is hidden and does not count.
    """

    def __init__(self, folder, root):
        self.folder, self.seal_file = folder.resolve(), root / SEAL
        self.partial, self.new, self.previous = map(self.beside, (".partial", ".new", ".previous"))

    def beside(self, end):
        return self.folder.with_name(self.folder.name + end)

    def is_sealed(self, folder):
        return folder.is_dir() and tree_sha256(folder) == self.seal_file.read_text().strip()

    @contextlib.contextmanager
    def lock(self):
        self.folder.parent.mkdir(parents=True, exist_ok=True)
        with self.beside(".lock").open("w") as file:
            try:
                fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise CorpusError("another run is changing the held-back cases") from None
            yield

    def open(self):
        """Check that it is as it was left, or make it if there never was one. Needs the lock."""
        if not self.seal_file.exists():
            if self.folder.exists():
                raise CorpusError(f"{self.folder} is there, but {SEAL} is not")
            with self.change() as new:
                (new / "key").write_text(secrets.token_hex(32))
                (new / "README").write_text(README)
                (new / "batches.json").write_text("[]")
                (new / "vaults").mkdir()
        elif self.is_sealed(self.folder):
            pass
        elif self.is_sealed(self.new):
            self.replace()
        elif self.is_sealed(self.previous):
            raise CorpusError(f"the held-back cases are newer than this checkout; {RECOVERY}")
        elif not self.folder.is_dir():
            raise CorpusError(f"the held-back cases are not at {self.folder}; "
                              f"set {VARIABLE} if they are elsewhere")
        else:
            raise CorpusError(f"the held-back cases are not those of this checkout; {RECOVERY}")

    @contextlib.contextmanager
    def change(self):
        """A copy to change, which then takes the place of the folder. Needs `open`."""
        if self.new.exists():
            raise CorpusError(f"{self.new} is complete, but not what {SEAL} says; {RECOVERY}")
        remove(self.partial)
        self.partial.mkdir(mode=0o700)
        try:
            if self.folder.exists():
                shutil.copytree(self.folder, self.partial, dirs_exist_ok=True)
            yield self.partial
            text = tree_sha256(self.partial) + "\n"
            (self.partial / ".seal").write_text(text)
        except BaseException:
            remove(self.partial)
            raise
        os.sync()
        self.partial.rename(self.new)
        seal = self.seal_file.with_name(self.seal_file.name + ".new")
        seal.write_text(text)
        seal.replace(self.seal_file)
        self.replace()

    def replace(self):
        if self.folder.exists():
            if self.previous.exists():
                if has_all_cases(self.folder, self.previous):
                    remove(self.previous)
                else:
                    self.previous.rename(self.beside(f".kept-{tree_sha256(self.previous)[:16]}"))
            self.folder.rename(self.previous)
        self.new.rename(self.folder)

    def key(self):
        return bytes.fromhex((self.folder / "key").read_text())

    def batches(self):
        """For each split, its cases on both sides, and what SMALLEST was."""
        return json.loads((self.folder / "batches.json").read_text())

    def cases(self):
        return {path.relative_to(self.folder / "vaults").as_posix()
                for path in notes(self.folder) if path.parent.name != SHARED}


def notes(folder):
    paths = (folder / "vaults").glob("*/*/*.md")
    return [path for path in paths if not any(part.startswith(".") for part in path.parts[-3:])]


def has_all_cases(folder, other):
    """Whether nothing is lost that cannot be made again if `other` goes."""
    def files(folder):
        return {path.relative_to(folder): path.read_bytes() for path in (folder / "key", *notes(folder))}
    return files(other).items() <= files(folder).items()


def remove(folder):
    if folder.exists():
        shutil.rmtree(folder)


def split(staging, held, root):
    """Returns for each set how many new cases went into the corpus, and how many were held back."""
    staging = staging.resolve()
    if staging.is_relative_to(root) or held.folder.is_relative_to(root):
        raise CorpusError("what is held back must not get into the repository")
    files = [path.relative_to(staging).as_posix() for path in staging.rglob("*") if not path.is_dir()]
    for path in files:
        if not re.fullmatch(r"[^/.][^/]*/[^/.][^/]*/[^/.][^/]*\.md", path):
            raise CorpusError(f"{path} is not <set>/<feature>/<case>.md")
    with held.lock():
        held.open()
        corpus, vaults = root / CORPUS, held.folder / "vaults"
        for path in files:
            for folder in (corpus, vaults):
                if (folder / path).exists() and (folder / path).read_bytes() != (staging / path).read_bytes():
                    raise CorpusError("a case is there already, with another text")
        # Those that were split before, or are in the corpus, stay where they are, and nobody is
        # told where that is.
        old = {case for batch in held.batches() for case in batch["cases"]}
        shared = [path for path in files if path.split("/")[1] == SHARED]
        new = [path for path in files if path not in shared and path not in old and not (corpus / path).exists()]
        chosen = choose(new, held.key())
        with_shared = [path for path in shared if not (vaults / path).exists()]
        if new or with_shared:
            with held.change() as changed:
                for path in (*chosen, *with_shared):
                    copy(staging / path, changed / "vaults" / path)
                if new:
                    batches = [*held.batches(), {"smallest": SMALLEST, "cases": sorted(new)}]
                    (changed / "batches.json").write_text(json.dumps(batches))
        # Last, so that after an interruption the batch says where each case belongs.
        hidden = held.cases()
        for path in files:
            if path not in hidden:
                copy(staging / path, corpus / path)
        shutil.rmtree(staging)
    counts = collections.defaultdict(lambda: [0, 0])
    for path in new:
        counts[path.split("/")[0]][path in chosen] += 1
    return dict(counts)


def copy(source, target):
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, target)


def capture(held):
    """Without a word about the cases. Those that Obsidian cannot do stay, and the score counts them."""
    with held.lock():
        held.open()
        with held.change() as changed:
            remove(changed / "captures")
            (changed / "captures").mkdir()
            for vault in sorted((changed / "vaults").glob("[!.]*")):
                done = subprocess.run([CAPTURE, "--reading-view", "0", "--vault", vault,
                                       "--out", changed / "captures" / vault.name],
                                      stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                if done.returncode not in (0, 3):  # 3: some were rejected
                    raise CorpusError("a capture failed. Does tools/obsidian-capture work with other vaults?")


def check(folder, root):
    """Whether the seal fits and the key chooses exactly these cases. Changes nothing.

    Whoever writes a new seal can still change the text of a case or a capture.
    """
    held = HeldBack(folder, root)
    # The seal may be that of another checkout, or a change was interrupted.
    fitting = [version for version in (held.folder, held.new, held.previous) if held.is_sealed(version)]
    if not fitting:
        return False
    held.folder = fitting[0]
    chosen, split_before = set(), set()
    for batch in held.batches():
        cases = set(batch["cases"])
        if cases & split_before:
            return False
        split_before |= cases
        chosen |= choose(cases, held.key(), batch["smallest"])
    return chosen == held.cases() and not any((root / CORPUS / case).exists() for case in chosen)


def is_as_chosen(folder):
    try:
        return check(folder, ROOT)
    except Exception:  # Whatever is wrong with the files, its message could name a case.
        return False


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("specs", "split", "capture", "check"))
    parser.add_argument("folder", type=pathlib.Path, nargs="?")
    args = parser.parse_args()
    if (args.command in ("capture", "check")) != (args.folder is None):
        parser.error("specs and split need a FOLDER, capture and check do not")
    held = HeldBack(held_back_folder(), ROOT)
    try:
        if args.command == "specs":
            for path, text in spec_cases({name: fetch(*spec) for name, spec in SPECS.items()}).items():
                (args.folder / path).parent.mkdir(parents=True, exist_ok=True)
                (args.folder / path).write_bytes(text)
        elif args.command == "split":
            for name, (visible, hidden) in sorted(split(args.folder, held, ROOT).items()):
                print(f"{name}: {visible} new cases in the corpus, {hidden} held back")
        elif args.command == "capture":
            capture(held)
        else:
            is_ok = is_as_chosen(held.folder)
            print("OK" if is_ok else "not OK")
            sys.exit(not is_ok)
    except (CorpusError, OSError) as error:
        # The name of a file could be that of a case.
        sys.exit(str(error) if isinstance(error, CorpusError) else f"failed: {error.strerror}")


if __name__ == "__main__":
    main()
