#!/usr/bin/env python3
"""Make the corpus in test-fixtures/obsidian-parity/corpus, and hold back a part of it.

    tools/obsidian-parity/corpus.py specs FOLDER     write the examples of the specifications to FOLDER
    tools/obsidian-parity/corpus.py split FOLDER     move the new cases in FOLDER to the corpus, except
                                                     about a fifth, which go to the held-back cases
    tools/obsidian-parity/corpus.py capture          capture the held-back cases with Obsidian, and say
                                                     how many notes it rejected
    tools/obsidian-parity/corpus.py check            OK or not OK: whether the held-back folder fits the
                                                     hash here, and has the cases that the rule chooses

FOLDER has a new case as <set>/<feature>/<case>.md, what cases link to in <set>/shared, and in
`sources` what the cases were made from, which only goes to the held-back folder. It must be outside
the repository, so that what is held back never gets into its history. See
test-fixtures/obsidian-parity/corpus/README.md.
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
import unicodedata
import urllib.parse
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[2]
CAPTURE = ROOT / "tools/obsidian-capture/capture.py"
sys.path.append(str(CAPTURE.parent))
import capture as capture_tool  # noqa: E402
CORPUS = "test-fixtures/obsidian-parity/corpus"
SEAL = "test-fixtures/obsidian-parity/held-back.sha256"
VARIABLE = "NOTESMITH_PARITY_HELD_BACK"
SHARED = "shared"
# Notes that git cannot carry to every system. See tools/obsidian-capture/README.md.
MADE_NOTES = ".made-notes.json"
SOURCES = "sources"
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


def is_shared(path):
    """Whether it is there for cases to link to: all in `<set>/shared`, and `<feature>/<feature>.md`,
    which is for the cases in the same folder. As notesmith-parity does it."""
    _, feature, *rest = path.split("/")
    return feature == SHARED or rest == [f"{feature}.md"]


def folded(text):
    return unicodedata.normalize("NFC", urllib.parse.unquote(text)).casefold()


def traits(case, text, shared):
    """What nobody may miss in the corpus: the kind of the case, or the pair of features that its
    name starts with, as in `in-tables/tag--first-cell.md`, and every shared file that it names."""
    group, name = case.rsplit("/", 1)
    pair, dashes, _ = name.partition("--")
    found = {f"{group} {pair if dashes else kind(case)}"}
    text = folded(text)
    for path in shared:
        name = re.escape(folded(pathlib.PurePosixPath(path).stem))
        if path.split("/")[0] == case.split("/")[0] and re.search(rf"(?<!\w){name}(?!\w)", text):
            found.add(path)
    return sorted(found)


def choose(cases, key, smallest=SMALLEST, traits=None):
    """A fifth of the new cases of each feature in each set, if there are at least `smallest`.

    They are those with the lowest HMAC-SHA256 of their path. The last case with a trait stays.
    Batches from before there were traits have only the kind.
    """
    if traits is None:
        traits = {case: [f"{case.rsplit('/', 1)[0]} {kind(case)}"] for case in cases}
    groups = collections.defaultdict(list)
    for case in cases:
        groups[case.rsplit("/", 1)[0]].append(case)
    chosen = set()
    left = collections.Counter(trait for case in cases for trait in traits[case])
    # Sorted, because groups can have a trait in common.
    for _, group in sorted(groups.items()):
        wanted = max(1, math.floor(len(group) / 5 + 0.5)) if len(group) >= smallest else 0
        for case in sorted(group, key=lambda case: hmac.digest(key, case.encode(), "sha256")):
            if wanted and all(left[trait] > 1 for trait in traits[case]):
                chosen.add(case)
                left.subtract(traits[case])
                wanted -= 1
    return chosen


LINK = re.compile(r"""
      \[\[ ([^\[\]|\#]+)                                                            # [[note]]
    | \]\(\s* (?: <([^<>\n]+) | ((?: [^\s()<>] | \([^\s()<>]*\) )+) )               # [text](note.md)
    | \[(?!\^) (?: [^\[\]\\] | \\. )+ \]:\s* (?: <([^<>\n]+) | ([^\s<>]+) )        # [label]: note.md
    | \b((?: obsidian | file ): [^\s<>"')\]]+)                                       # <obsidian://…>
    | \b(?: href | src )\s*=\s* (?: "([^"]+) | '([^']+) | ([^\s"'>]+) )            # <a href=note.md>
    """, re.VERBOSE | re.IGNORECASE)


def linked(path, text):
    """What a note, canvas or base may link to. Rather too much than too little."""
    if path.lower().endswith(".canvas"):
        pairs = []
        with contextlib.suppress(ValueError):
            json.loads(text, object_pairs_hook=pairs.extend)
        pairs = [(name, value) for name, value in pairs if isinstance(value, str)]
        yield from (value for name, value in pairs if name == "file")
        text = "\n\n".join(value for _, value in pairs)
    elif path.lower().endswith(".base"):
        yield from (one or other for one, other in re.findall(r""""([^"\n]+)"|'([^'\n]+)'""", text))
    for found in LINK.findall(text):
        target = next(filter(None, found))
        if target.lower().startswith("obsidian:"):
            yield from re.findall(r"[?&](?:file|path)=([^&]+)", target)
        if not re.match(r"(?i)(https?|mailto):", target):
            yield target


def check_links(texts, shared, cases, new):
    """No note may link to a case. It could be held back, and the link would lead nowhere and tell.
    And a case with the name of a shared file could be found in its place. Of those, `new` has to have
    one: what is wrong with old files is not for a split to say."""
    def key(path, name):
        name = folded(name).strip().rstrip("\\").rsplit("/", 1)[-1]
        return path.split("/")[0], name.removesuffix(".md")

    names = collections.defaultdict(set)
    for case in cases:
        names[key(case, case)].add(case)
    for path in shared:
        if ({path} | names.get(key(path, path), set())) & new and key(path, path) in names:
            raise CorpusError(f"{path} has the name of a case")
    for path, text in texts.items():
        for target in linked(path, text):
            if names.get(key(path, urllib.parse.unquote(target).split("#")[0]), set()) - {path}:
                raise CorpusError(f"{path} links to a case. Link to a shared note instead")


def made_notes(folders):
    """The notes to make in a set, whose files are in several folders. Checked by the capture tool, which
    would otherwise fail when they are split already."""
    listed = [folder / MADE_NOTES for folder in folders if (folder / MADE_NOTES).is_file()]
    if not listed:
        return {}
    there = {path.relative_to(folder) for folder in folders for path in folder.rglob("*")}
    # Only the made notes, which are in the repository, get into the temporary folder. A kill would
    # leave it, and the names of held-back cases with it.
    with tempfile.TemporaryDirectory() as empty:
        try:
            notes, _ = capture_tool.read_made_notes(listed[-1].parent)
            for path in map(pathlib.PurePath, notes):
                if path in there or any((folder / parent).is_file() for folder in folders for parent in path.parents):
                    raise CorpusError(f"{MADE_NOTES}: {str(path)!a} is there already")
            capture_tool.make_notes(pathlib.Path(empty), notes)
        except capture_tool.CaptureError as error:
            raise CorpusError(str(error)) from None
        except OSError:
            raise CorpusError(f"{MADE_NOTES}: a path cannot be made") from None
    return notes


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
        """For each split, its cases on both sides, their traits, and what SMALLEST was."""
        return json.loads((self.folder / "batches.json").read_text())

    def cases(self):
        return {path.relative_to(self.folder / "vaults").as_posix()
                for path in notes(self.folder) if not is_shared("/".join(path.parts[-3:]))}


def notes(folder):
    paths = (folder / "vaults").glob("*/*/*.md")
    return [path for path in paths if not any(part.startswith(".") for part in path.parts[-3:])]


def has_all_cases(folder, other):
    """Whether nothing is lost that cannot be made again if `other` goes."""
    def files(folder):
        sources = (path for path in (folder / SOURCES).rglob("*") if path.is_file())
        return {path.relative_to(folder): path.read_bytes() for path in (folder / "key", *notes(folder), *sources)}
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
    sources = [path for path in files if path.startswith(SOURCES + "/")]
    files = [path for path in files if path not in sources]
    name = r"[^/.][^/]*"
    for path in files:
        if not re.fullmatch(rf"{name}/({name}/{name}\.md|{SHARED}(/{name})+|{re.escape(MADE_NOTES)})", path):
            raise CorpusError(f"{path} is not <set>/<feature>/<case>.md")
    shared = [path for path in files if path.endswith("/" + MADE_NOTES) or is_shared(path)]
    with held.lock():
        held.open()
        corpus, vaults = root / CORPUS, held.folder / "vaults"
        for path, folder in [*((path, folder) for path in files for folder in (corpus, vaults)),
                             *((path, held.folder) for path in sources)]:
            if (folder / path).exists() and (folder / path).read_bytes() != (staging / path).read_bytes():
                raise CorpusError("a case is there already, with another text")
        # Those that were split before, or are in the corpus, stay where they are, and nobody is
        # told where that is.
        old = {case for batch in held.batches() for case in batch["cases"]}
        new = [path for path in files if path not in shared and path not in old and not (corpus / path).exists()]
        sets = sorted({path.split("/")[0] for path in files})
        made = {f"{name}/{note}": text for name in sets
                for note, text in made_notes([folder / name for folder in (vaults, corpus, staging)]).items()}
        texts = made | {path: (staging / path).read_bytes().decode(errors="replace")
                        for path in files if path.lower().endswith((".md", ".canvas", ".base"))}
        there = [path.relative_to(corpus).as_posix() for name in sets
                 for path in (corpus / name).rglob("*") if path.is_file()]
        targets = {*shared, *made, *filter(is_shared, there)}
        cases = {path for path in (*files, *there) if path.endswith(".md") and not is_shared(path)}
        check_links(texts, targets, cases | old, {*files, *made})
        found = {case: traits(case, texts[case], targets) for case in new}
        chosen = choose(new, held.key(), traits=found)
        only_hidden = [path for path in sources if not (held.folder / path).exists()]
        with_shared = [path for path in shared if not (vaults / path).exists()]
        if new or with_shared or only_hidden:
            with held.change() as changed:
                for path in (*chosen, *with_shared):
                    copy(staging / path, changed / "vaults" / path)
                for path in only_hidden:
                    copy(staging / path, changed / path)
                if new:
                    batches = [*held.batches(), {"smallest": SMALLEST, "cases": sorted(new), "traits": found}]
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
    """Returns how many cases Obsidian cannot do, and says nothing else about them. They stay."""
    rejected = 0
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
                try:
                    record = json.loads((changed / "captures" / vault.name / "capture.json").read_text())
                    rejected += len(record["rejected"])
                except (OSError, ValueError, TypeError, KeyError):
                    raise CorpusError("a capture has no record of what was rejected") from None
    return rejected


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
        chosen |= choose(cases, held.key(), batch["smallest"], batch.get("traits"))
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
            print(f"{capture(held)} held-back notes were rejected")
        else:
            is_ok = is_as_chosen(held.folder)
            print("OK" if is_ok else "not OK")
            sys.exit(not is_ok)
    except (CorpusError, OSError) as error:
        # The name of a file could be that of a case.
        sys.exit(str(error) if isinstance(error, CorpusError) else f"failed: {error.strerror}")


if __name__ == "__main__":
    main()
