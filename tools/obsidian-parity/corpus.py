#!/usr/bin/env python3
"""Make the corpus in test-fixtures/obsidian-parity/corpus, and hold back a part of it.

    tools/obsidian-parity/corpus.py specs FOLDER     write the examples of the specifications to FOLDER
    tools/obsidian-parity/corpus.py split FOLDER     move the new cases in FOLDER to the corpus, except
                                                     about a fifth, which go to the held-back cases
    tools/obsidian-parity/corpus.py capture          capture the held-back cases with Obsidian

FOLDER has a new case as <set>/<feature>/<case>.md. It must be outside the repository, so that what
is held back never gets into its history. See test-fixtures/obsidian-parity/corpus/README.md.
"""

import argparse
import collections
import hashlib
import hmac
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
Do not edit it either, or the score is refused. There is no other copy, so back it up.
"""


class CorpusError(Exception):
    pass


def tree_sha256(folder):
    # As the capture tool and notesmith-parity do it.
    sys.path.insert(0, str(CAPTURE.parent))
    sys.dont_write_bytecode = True
    import capture
    return capture.tree_sha256(folder, folders=False)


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


def choose(cases, key):
    """A fifth of the cases of each feature in each set, but at least one.

    They are those with the lowest HMAC-SHA256 of their path. The last case of a kind stays, and so
    does the only case of a feature.
    """
    groups = collections.defaultdict(list)
    for case in cases:
        groups[case.rsplit("/", 1)[0]].append(case)
    chosen = set()
    for group in groups.values():
        left = collections.Counter(map(kind, group))
        wanted = max(1, math.floor(len(group) / 5 + 0.5))
        for case in sorted(group, key=lambda case: hmac.digest(key, case.encode(), "sha256")):
            if wanted and left[kind(case)] > 1:
                chosen.add(case)
                left[kind(case)] -= 1
                wanted -= 1
    return chosen


# --- The folder of held-back cases --------------------------------------------------------------

class HeldBack:
    def __init__(self, folder, root):
        self.folder, self.seal_file = folder, root / SEAL

    def open(self):
        """Check that it is as it was left, or make it if there never was one."""
        if self.seal_file.exists():
            if not self.folder.is_dir():
                raise CorpusError(f"the held-back cases are not at {self.folder}; "
                                  f"set {VARIABLE} if they are elsewhere")
            if tree_sha256(self.folder) != self.seal_file.read_text().strip():
                raise CorpusError("the held-back cases have changed since they were sealed")
        elif self.folder.exists():
            raise CorpusError(f"{self.folder} is there, but {SEAL} is not")
        else:
            self.folder.mkdir(parents=True, mode=0o700)
            (self.folder / "key").write_text(secrets.token_hex(32))
            (self.folder / "README").write_text(README)

    def key(self):
        return bytes.fromhex((self.folder / "key").read_text())

    def seal(self):
        self.seal_file.write_text(tree_sha256(self.folder) + "\n")


def split(staging, held, root):
    """Returns for each set how many new cases went into the corpus, and how many were held back."""
    staging = staging.resolve()
    if staging.is_relative_to(root) or held.folder.resolve().is_relative_to(root):
        raise CorpusError("what is held back must not get into the repository")
    files = [path.relative_to(staging).as_posix() for path in staging.rglob("*") if not path.is_dir()]
    for path in files:
        if not re.fullmatch(r"[^/.][^/]*/[^/.][^/]*/[^/.][^/]*\.md", path):
            raise CorpusError(f"{path} is not <set>/<feature>/<case>.md")
    cases = [path for path in files if path.split("/")[1] != SHARED]
    corpus, vaults = root / CORPUS, held.folder / "vaults"
    held.open()
    new = []
    for path in files:
        there = [folder / path for folder in (corpus, vaults) if (folder / path).exists()]
        if any(file.read_bytes() != (staging / path).read_bytes() for file in there):
            raise CorpusError("a case is there already, with another text")
        if path in cases and not there:
            new.append(path)
    # Those that are there stay where they are, and nobody is told where that is.
    chosen = choose(new, held.key())
    counts = collections.defaultdict(lambda: [0, 0])
    for path in files:
        if path in new:
            targets = [vaults if path in chosen else corpus]
            counts[path.split("/")[0]][path in chosen] += 1
        elif path not in cases:
            targets = [corpus, vaults]
        else:
            targets = []
        for target in targets:
            (target / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(staging / path, target / path)
    held.seal()
    shutil.rmtree(staging)
    return dict(counts)


def capture(held):
    """Without a word about the cases. Those that Obsidian cannot do stay, and the score counts them."""
    held.open()
    with tempfile.TemporaryDirectory(dir=held.folder.parent, prefix=".notesmith-parity-") as work:
        new = pathlib.Path(work)
        for vault in sorted((held.folder / "vaults").iterdir()):
            done = subprocess.run([CAPTURE, "--reading-view", "0", "--vault", vault, "--out", new / vault.name],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            if done.returncode not in (0, 3):  # 3: some were rejected
                raise CorpusError("a capture failed. Does tools/obsidian-capture work with other vaults?")
        shutil.rmtree(held.folder / "captures", ignore_errors=True)
        shutil.copytree(new, held.folder / "captures")
    held.seal()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("specs", "split", "capture"))
    parser.add_argument("folder", type=pathlib.Path, nargs="?")
    args = parser.parse_args()
    if (args.command == "capture") != (args.folder is None):
        parser.error("specs and split need a FOLDER, and capture does not")
    held = HeldBack(held_back_folder(), ROOT)
    try:
        if args.command == "specs":
            for path, text in spec_cases({name: fetch(*spec) for name, spec in SPECS.items()}).items():
                (args.folder / path).parent.mkdir(parents=True, exist_ok=True)
                (args.folder / path).write_bytes(text)
        elif args.command == "split":
            for name, (visible, hidden) in sorted(split(args.folder, held, ROOT).items()):
                print(f"{name}: {visible} new cases in the corpus, {hidden} held back")
        else:
            capture(held)
    except (CorpusError, OSError) as error:
        # The name of a file could be that of a case.
        sys.exit(str(error) if isinstance(error, CorpusError) else f"failed: {error.strerror}")


if __name__ == "__main__":
    main()
