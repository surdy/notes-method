"""What Obsidian and a parser make of many notes, quickly.

`Look` writes the notes into vaults, has one Obsidian render each of these (see batch.js), and
asks notesmith-parity, in a process of its own, what the parser does differently. An answer is
for one note: `{"failures": […]}`, as `notesmith-parity failures` prints them, or
`{"no_answer": …}` with the reason why nothing can be said. With `"embeds"`, the page has an embed,
and this is how much differs on it and is left out. `"approved"` names what the maintainer has approved
to be different and is so in this note. It is not among the failures, but whatever else differs is.
"""

import concurrent.futures
import contextlib
import json
import pathlib
import queue
import re
import resource
import shutil
import subprocess
import sys
import tempfile
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT / "tools/obsidian-capture"))
import capture  # noqa: E402

FIXTURES = pathlib.PurePosixPath("test-fixtures/obsidian-parity")
VAULT = FIXTURES / "corpus/fuzz"
SHARED = ROOT / VAULT / "shared"
CANDIDATE = "ofm"
PAGES = {f"html/{name}": settings for name, settings in capture.SETTINGS.items()}

A_LAUNCH = 2000  # notes
AT_ONCE = 50
SETTLE_MS = 5000
# For notes that did not settle among many others.
AT_ONCE_AGAIN, SETTLE_AGAIN_MS = 10, 20000
# No note has been finished for so long. Reading the vault takes longer.
STILL, STILL_AT_FIRST = 60, 180  # seconds
LONGEST_LAUNCH = 1500
HALVINGS = 11
# For the parser. Obsidian's side of the comparison is in it, too, but takes no time.
A_NOTE = 2
START_OF_JUDGE = 300


EMBED = re.compile(rb"class=\"[^\"]*\binternal-embed\b")


def to_fix(failures):
    """Without those of which nothing is left once what the maintainer has approved is taken away."""
    return [entry for entry in failures if "feature" in entry]


class Stopped(Exception):
    pass


class LookError(Exception):
    pass


# --- Obsidian -----------------------------------------------------------------------------------

class Obsidian:
    """Starts Obsidians, one for each call of `launch`."""

    def __init__(self, stop):
        self.stop, self.cache = stop, capture.cache_dir()
        pins = json.loads((capture.HERE / "pins.json").read_text())
        with capture.setup_lock(self.cache):
            self.app, self.image = capture.ensure_obsidian(self.cache, pins), capture.ensure_image()
        self.folder = tempfile.TemporaryDirectory()
        plugin = pathlib.Path(self.folder.name) / "plugin"
        shutil.copytree(capture.HERE / "plugin", plugin)
        with (plugin / "main.js").open("a") as script:
            script.write((HERE / "batch.js").read_text())
        capture.PLUGINS = {"notesmith-capture": plugin}

    def close(self):
        self.folder.cleanup()

    def launch(self, vault, turns, out):
        """Fails with a CaptureError if this comes to no end. `out` then has `drawing`, the notes that
        Obsidian was at, and the batch.json of the turns that were finished, but no pages."""
        with capture.run_directory(self.cache) as work:
            worker, begun = work / "worker-0", time.monotonic()
            capture.prepare_worker(worker, vault, capture.read_made_notes(vault)[0], {
                "turns": turns, "timeout": LONGEST_LAUNCH * len(turns), "launch_seconds": LONGEST_LAUNCH,
                "render_width": capture.RENDER_WIDTH, "viewport": capture.VIEWPORT})
            sign, last = worker / "out/drawing", [None, begun]

            def watch():
                if self.stop.is_set():
                    raise Stopped
                with contextlib.suppress(FileNotFoundError):
                    if (now := sign.stat().st_mtime_ns) != last[0]:
                        last[:] = now, time.monotonic()
                if time.monotonic() - last[1] > (STILL if last[0] and json_or(sign, []) else STILL_AT_FIRST):
                    raise capture.CaptureError("Obsidian does not get any further")

            out.mkdir(parents=True)
            try:
                capture.run_containers(self.image, self.app, work, [worker], LONGEST_LAUNCH * len(turns), watch)
            except BaseException:
                for path in [*sign.parent.glob("drawing"), *sign.parent.glob("*/batch.json")]:
                    to = out / path.relative_to(sign.parent)
                    to.parent.mkdir(exist_ok=True)
                    shutil.copy(path, to)
                raise
            shutil.copytree(worker / "out", out, dirs_exist_ok=True)


def json_or(path, other):
    try:
        return json.loads(path.read_text())
    except (FileNotFoundError, ValueError):
        return other


# --- The judge ----------------------------------------------------------------------------------

class Judge:
    """`notesmith-parity failures`, which may crash or never end because of a note."""

    def __init__(self, command, stop, seconds=A_NOTE):
        self.command, self.stop, self.seconds = command, stop, seconds

    def failures(self, root, notes):
        """What differs in each of the notes, by its path in the vaults of `root`. For a note at
        which the parser crashes or takes too long, that is the only failure."""
        found, waiting = {}, list(notes)
        while waiting:
            answers, at, reason = self.run(root, waiting)
            found |= answers
            if at is None:
                if missing := [note for note in waiting if note not in found]:
                    raise LookError(f"notesmith-parity says nothing about {missing[:3]}")
                break
            if reason is None:  # Maybe the machine was only busy. See whether it is so without others.
                answers, again, reason = self.run(root, [at])
                found |= answers
                if again and reason is None:
                    reason = f"more than {self.seconds} s"
            if reason:
                found[at] = [{"kind": "all", "feature": "no answer", "group": reason, "path": "", "obsidian": "", "candidate": ""}]
            waiting = [note for note in waiting if note not in found]
        return found

    def run(self, root, notes):
        """The answers up to where it ends. If that was too early, also the note it was at, and how it
        ended, or no reason if it was stopped here because it took too long."""
        found, at = {}, None
        with tempfile.TemporaryDirectory() as folder:
            listed, errors = pathlib.Path(folder) / "notes", pathlib.Path(folder) / "errors"
            listed.write_text("".join(f"{note}\n" for note in notes))
            with errors.open("w") as stderr:
                # Which cases a note has depends on what Obsidian uses anywhere, so not on this batch.
                like = [] if root == ROOT else ["--like", ROOT]
                process = subprocess.Popen([*self.command, "--root", root, "failures", "--candidate", CANDIDATE, *like, "--notes", listed],
                                           cwd=ROOT, stdout=subprocess.PIPE, stderr=stderr, stdin=subprocess.DEVNULL, text=True)
            # No core dumps, which 0 does not say if the system pipes them to a program. A crash would
            # last as long as writing one, and on a busy machine look like a note that takes too long.
            resource.prlimit(process.pid, resource.RLIMIT_CORE, (1, 1))
            lines = queue.Queue()

            def read():
                for line in process.stdout:
                    lines.put(line)
                lines.put(None)

            reader = threading.Thread(target=read, daemon=True)
            reader.start()
            deadline = time.monotonic() + START_OF_JUDGE
            try:
                while True:
                    try:
                        line = lines.get(timeout=min(0.5, max(0, deadline - time.monotonic())))
                    except queue.Empty:
                        if self.stop.is_set():
                            raise Stopped from None
                        if time.monotonic() < deadline:
                            continue
                        if at is None:
                            raise LookError("notesmith-parity does not begin") from None
                        return found, at, None
                    if line is None:
                        break
                    said = json.loads(line)
                    if "begin" in said:
                        at = said["begin"]
                        deadline = time.monotonic() + self.seconds
                    else:
                        found[said["note"]], at = said["failures"], None
                        deadline = time.monotonic() + START_OF_JUDGE
                status = process.wait()
            finally:
                process.kill()
                process.wait()
                reader.join()
                process.stdout.close()
            if status == 0:
                return found, None, None
            if at is None:
                raise LookError(f"notesmith-parity ended with status {status}: {errors.read_text(errors='replace')[-1000:]}")
            return found, at, f"signal {-status}" if status < 0 else f"status {status}"


class Errors:
    """What Obsidian reported and what belongs to no note: how often, and some of it."""

    KEPT = 20

    def __init__(self):
        self.lock, self.count, self.examples = threading.Lock(), 0, []

    def add(self, count, examples):
        with self.lock:
            self.count += count
            self.examples = list(dict.fromkeys([*self.examples, *examples]))[:self.KEPT]

    @contextlib.contextmanager
    def of(self, out, turns):
        """Adds those of every turn that was finished, also if the launch in here fails after it."""
        try:
            yield
        finally:
            for turn in turns:
                # The file does not have the text of all of them.
                if record := json_or(out / turn["output"] / "batch.json", None):
                    self.add(record["errors_in_all"], record["errors"])

    def take(self):
        """All since the last time, as JSON."""
        with self.lock:
            taken = [self.count, self.examples]
            self.count, self.examples = 0, []
            return taken


# --- Both ---------------------------------------------------------------------------------------

class Look:
    def __init__(self, obsidian, judge, stop, jobs=1, embeds=False, folder=None, errors=None):
        self.obsidian, self.judge, self.stop, self.jobs = obsidian, judge, stop, jobs
        self.embeds, self.folder = embeds, folder
        self.errors = errors or Errors()

    def __call__(self, notes, kinds=None):
        """The answers for `notes`, which are texts by name. `kinds` says for each note which of its
        failures matter, if not all do, and the others are left out. Pages that are not
        needed for that are not rendered."""
        names = sorted(notes)
        kinds = kinds or {name: [*PAGES, "metadata"] for name in names}
        # Of equal size, so that all Obsidians have work to the end.
        parts = max(1, -(-len(names) // A_LAUNCH))
        if parts < self.jobs and len(names) > 200:
            parts = self.jobs
        found = {}
        with concurrent.futures.ThreadPoolExecutor(self.jobs) as pool:
            tasks = [pool.submit(self.part, {name: notes[name] for name in names[number::parts]}, kinds) for number in range(parts)]
            try:
                for task in concurrent.futures.as_completed(tasks):
                    found |= task.result()
            except BaseException:
                self.stop.set()
                for task in tasks:
                    task.cancel()
                raise
        return found

    def part(self, notes, kinds):
        found = self.render(notes, kinds, AT_ONCE, SETTLE_MS, HALVINGS)
        if again := {name: notes[name] for name, answer in found.items() if answer.get("again")}:
            found |= self.render(again, kinds, AT_ONCE_AGAIN, SETTLE_AGAIN_MS, HALVINGS)
        for answer in found.values():
            answer.pop("again", None)
        return found

    def render(self, notes, kinds, at_once, settle_ms, halvings):
        if self.stop.is_set():
            raise Stopped
        with tempfile.TemporaryDirectory(dir=self.folder) as folder:
            root = pathlib.Path(folder)
            vault = root / VAULT
            shutil.copytree(SHARED, vault / "shared")
            (vault / "notes").mkdir()
            for name, text in notes.items():
                (vault / f"notes/{name}.md").write_bytes(text.encode())
            turns = []
            for page, settings in PAGES.items():
                documents = [f"notes/{name}.md" for name in notes if {page, "all"} & {*kinds[name]}]
                if documents or (not turns and page == list(PAGES)[-1]):
                    turns.append({"capture": "batch", "document": page, "documents": documents, "settings": settings, "page": page,
                                  "seed": capture.SEEDS["1"], "output": page.replace("/", "-"), "metadata": not turns,
                                  "at_once": at_once, "settle_ms": settle_ms})
            out = root / "out"
            try:
                with self.errors.of(out, turns):
                    self.obsidian.launch(vault, turns, out)
                records = {turn["page"]: json.loads((out / turn["output"] / "batch.json").read_text()) for turn in turns}
            except (capture.CaptureError, FileNotFoundError) as error:
                return self.halves(notes, kinds, at_once, settle_ms, halvings, str(error), json_or(out / "drawing", []))
            return self.compare(root, notes, kinds, turns, records)

    def halves(self, notes, kinds, at_once, settle_ms, halvings, reason, drawing):
        """Obsidian went down, so find out over which notes."""
        if len(notes) == 1 or not halvings:
            return {name: {"no_answer": f"Obsidian went down: {reason[:300]}"} for name in notes}
        # It names the note that it could not index.
        named = {name for name in notes if f"notes/{name}.md" in reason}
        suspects = named or {name for name in notes if f"notes/{name}.md" in drawing}
        if not suspects or len(suspects) == len(notes):
            suspects = set(list(notes)[:len(notes) // 2])
        found = {}
        for half in (suspects, notes.keys() - suspects):
            found |= self.render({name: text for name, text in notes.items() if name in half}, kinds, at_once, settle_ms, halvings - 1)
        return found

    def compare(self, root, notes, kinds, turns, records):
        captures, documents, found = root / FIXTURES / "captures/fuzz", [], {}
        for turn in turns:
            output = root / "out" / turn["output"]
            for name in ("metadata", turn["page"]):
                if (output / name).exists():
                    (captures / name).parent.mkdir(parents=True, exist_ok=True)
                    (output / name).rename(captures / name)
        for name in notes:
            document, made = f"notes/{name}.md", {"metadata": {}}
            for page, record in records.items():
                about = record["notes"].get(document, {})
                if "error" in about:
                    found[name] = {"no_answer": about["error"], "again": True}
                elif about:
                    made[page] = {"vault_id": record["vault_id"], "mermaid": about["mermaid"]}
            if not (captures / capture.file_name("metadata", document)).exists():
                found[name] = {"no_answer": "Obsidian gave no metadata", "again": True}
            documents.append({"path": document, "captures": made})
        # A candidate finds the texts of embedded notes among the documents.
        helpers = sorted(path.relative_to(SHARED.parent).as_posix() for path in SHARED.rglob("*.md"))
        documents += [{"path": path, "captures": {}} for path in helpers]
        # Nothing asks whether the capture is of these notes, as it does for the corpus.
        captures.mkdir(parents=True, exist_ok=True)
        (captures / "capture.json").write_text(json.dumps({"corpus_sha256": "", "files": {}, "documents": documents}))
        (root / FIXTURES / "vaults.txt").write_text(f"{VAULT}\n")
        judged = self.judge.failures(root, [f"fuzz/notes/{name}.md" for name in notes if name not in found])
        for path, failures in judged.items():
            name = pathlib.PurePosixPath(path).stem
            failures = [entry for entry in failures if entry["kind"] == "all" or entry["kind"].partition("/")[0] in kinds[name]
                        or entry["kind"] in kinds[name]]
            pages = [captures / capture.file_name(page, f"notes/{name}.md") for page in PAGES]
            # `![a](Harbour.md)` is an embed, too, which only Obsidian can tell.
            if not self.embeds and any(page.exists() and EMBED.search(page.read_bytes()) for page in pages):
                kept = [entry for entry in failures if entry["kind"] not in PAGES]
                found[name] = {"failures": to_fix(kept), "embeds": len(to_fix(failures)) - len(to_fix(kept))}
                failures = kept
            else:
                found[name] = {"failures": to_fix(failures)}
            if approved := sorted({why for entry in failures for why in entry.get("approved", ())}):
                found[name]["approved"] = approved
        return found


# --- Whether the quick way can be believed ------------------------------------------------------

CHECKED = "handwritten"
CHECK_PAGES = 400

TAG = re.compile(rb"<!--.*?-->|<(/?)([a-zA-Z][^\s>/]*)((?:[^>\"]|\"[^\"]*\")*)>", re.DOTALL)
CLASS = re.compile(rb"\sclass=\"([^\"]*)\"")
LATEX = re.compile(rb"<mjx-container[^>]*><mjx-math[^>]*\sdata-latex=\"([^\"]*)\"")
# Chromium writes what is in these as it is, so a `<` in it begins nothing.
RAW = {b"iframe", b"noembed", b"noframes", b"noscript", b"plaintext", b"script", b"style", b"xmp"}


def end_of(page, tag):
    """Where the end tag begins that belongs to this start tag. Chromium wrote the page, so there is one."""
    depth, at = 1, tag.end()
    while found := TAG.search(page, at):
        at = found.end()
        if found[2] == tag[2]:
            depth += -1 if found[1] else 1
            if not depth:
                return found.start()
        elif found[2] in RAW and not found[1]:
            at = max(at, page.find(b"</" + found[2] + b">", at))
    return len(page)


def undrawn(page, mermaid):
    """The page with the text of formulas and diagrams instead of what was drawn, as the judge has it: see
    `undraw` in crates/notesmith-parity/src/rules.rs. `mermaid` are the recorded texts of the diagrams, without one
    for what the note wrote itself. All other drawings stay."""
    parts, copied, at, diagrams = [], 0, 0, iter(mermaid)
    while tag := TAG.search(page, at):
        at, source = tag.end(), None
        if not tag[2] or tag[1]:
            continue
        found = CLASS.search(tag[3])
        classes = found[1].split() if found else []
        if tag[2] in RAW:
            at = max(at, page.find(b"</" + tag[2] + b">", at))
        elif b"math" in classes and (formula := LATEX.match(page, at)):
            container, end = TAG.match(page, at), end_of(page, tag)
            if end_of(page, container) + len(b"</mjx-container>") == end:
                source = formula[1]
        elif b"mermaid" in classes and (drawn := next(diagrams, None)) is not None:
            source, end = json.dumps(drawn).encode(), end_of(page, tag)
        if source is not None:
            parts += page[copied:at], source
            copied = at = end
    return b"".join([*parts, page[copied:]])


def check(obsidian, folder=None, captures=ROOT / FIXTURES / "captures" / CHECKED, vault=ROOT / FIXTURES / "corpus" / CHECKED, errors=None):
    """Has one Obsidian render some hundred notes of the corpus and read all of that vault, and
    compares with the committed capture. Returns how much it compared and what is not the same.

    Formulas and diagrams are compared by their text, as the judge does it. MathJax numbers formulas
    through and keeps what the ones before defined."""
    recorded = {document["path"]: document["captures"] for document in json.loads((captures / "capture.json").read_text())["documents"]}
    every = sorted(recorded)
    some = every[::max(1, len(every) // CHECK_PAGES)]
    turns = [{"capture": "batch", "document": page, "documents": some[number::2], "settings": settings, "page": page, "metadata": not number,
              "seed": capture.SEEDS["1"], "output": page.replace("/", "-"), "at_once": AT_ONCE, "settle_ms": SETTLE_AGAIN_MS}
             for number, (page, settings) in enumerate(PAGES.items())]
    different = []
    with tempfile.TemporaryDirectory(dir=folder) as work:
        out = pathlib.Path(work) / "out"
        try:
            with (errors or Errors()).of(out, turns):
                obsidian.launch(vault, turns, out)
        except capture.CaptureError as error:
            raise LookError(f"the check of the quick way: {error}") from error
        for turn in turns:
            output, page = out / turn["output"], turn["page"]
            record = json_or(output / "batch.json", {"notes": {}, "vault_id": None})

            def seen(file, vault_id, about):
                return undrawn(capture.comparable({"capture": "html", "file": file, "vault_id": vault_id})[0], about.get("mermaid", ()))

            for note in turn["documents"]:
                file = capture.file_name(page, note)
                about = record["notes"].get(note, {"error": "nothing"})
                then = recorded[note][page]
                if "error" in about or seen(output / file, record["vault_id"], about) != seen(captures / file, then.get("vault_id"), then):
                    different.append(f"{note} ({page})")
        for note in every:
            file = capture.file_name("metadata", note)
            made = out / turns[0]["output"] / file
            if not made.exists() or made.read_bytes() != (captures / file).read_bytes():
                different.append(f"{note} (metadata)")
    return {"pages": len(some), "metadata": len(every)}, different
