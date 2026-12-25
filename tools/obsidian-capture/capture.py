#!/usr/bin/env python3
"""Save what a pinned, headless Obsidian makes of a folder of Markdown files.

    tools/obsidian-capture/capture.py --out DIR
    tools/obsidian-capture/capture.py --out DIR --vault FOLDER [DOCUMENT...]
    tools/obsidian-capture/capture.py --out DIR --vault FOLDER --work WORK [--resume]

See README.md next to this file. Needs Python 3.12+ and rootless podman, nothing else.
"""

import argparse
import contextlib
import fcntl
import hashlib
import html.parser
import json
import os
import pathlib
import platform
import re
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.request
import uuid

HERE = pathlib.Path(__file__).resolve().parent
FIXTURE_VAULT = HERE.parent.parent / "test-fixtures/obsidian-export-vault"
PLUGINS = {"notesmith-capture": HERE / "plugin"}
# Every document is rendered with each of these as app.json. All else is Obsidian's default.
SETTINGS = {
    "strict-off": {"strictLineBreaks": False},
    "strict-on": {"strictLineBreaks": True},
}
# Every capture is made twice, in two launches that share nothing. The seeds differ so
# that output which depends on random numbers shows up as unstable. The first is saved.
SEEDS = {"1": 0x6E6F7465, "2": 0x736D6974}
# Diagrams wrap their text to the element they are rendered in. 700 px is about what
# Obsidian's readable line length gives a note. The viewport is not known to change
# anything, and is set so that it cannot vary unnoticed.
RENDER_WIDTH = 700
VIEWPORT = [1280, 800]
NETWORK = "none"
# The driver enforces --timeout itself and explains what it was waiting for. The
# host only steps in when the container does not stop by itself.
GRACE_SECONDS = 15
# For one launch of Obsidian. More than the plugin allows for a document that never settles.
LAUNCH_SECONDS = 60
# In the vault, notes that git or another system could not carry as files. See README.md.
MADE_NOTES = ".made-notes.json"
RUN_PREFIX = "run-"
# Only names this tool makes itself: the cache may be pointed at a shared folder.
RUN_NAME = re.compile(RUN_PREFIX + r"([0-9a-f]{32}|unpack-[a-z0-9_]{8})")
# Image and attachment URLs contain the file's modification time.
FIXED_MTIME = 946684800
# Where Obsidian declares an id with a random part, and how the page then refers to it.
RANDOM_IDS = (
    # All footnotes of one render end with the same random number.
    ("footnote-ids", re.compile(rb'data-footnote-id="fn(?:ref)?-[^"]*-([0-9a-f]{16})"'), b'-%s"'),
    # Gradients in sankey diagrams.
    ("sankey-ids", re.compile(rb' id="pele-([0-9a-z]+)-[0-9]+-sankey-'), b"pele-%s-"),
)
# Reading view notes the height it has measured so far, to size its scroll bar. With
# embeds that depends on which one loaded first.
MEASURED_HEIGHT = re.compile(rb'(<div class="markdown-preview-sizer markdown-preview-section" '
                             rb'style="padding-bottom: [^;"]*; min-height: )[0-9.]+px')
# The viewer draws the visible part of a PDF page once more, sharply. Whether a scroll bar
# is there yet when it measures that part, and hides 12 px of it, is a matter of timing.
PDF_CANVAS_HEIGHT = re.compile(rb'(<canvas aria-hidden="true" width="[0-9]+" height=")[0-9]+'
                               rb'(" style="width: [0-9.]+%; height: )[0-9.]+(%; top: [0-9.]+%; left: [0-9.]+%;">)')
# The viewer sets these two attributes of a page in either order.
PDF_PAGE_ATTRIBUTES = re.compile(
    rb'(<div class="page" data-page-number="[0-9]+" role="region" data-l10n-id="pdfjs-page-landmark" '
    rb'data-l10n-args="[^"]*")(?: data-loaded="true"( style="[^"]*")|( style="[^"]*") data-loaded="true")>')
EXIT_FAILED = 1
EXIT_REJECTED = 3
EXIT_PAUSED = 4
PROGRESS_SECONDS = 60


class CaptureError(Exception):
    pass


class Paused(Exception):
    pass


def default_documents():
    return (HERE / "formatting-fixtures.txt").read_text().splitlines()


def cache_dir():
    override = os.environ.get("NOTESMITH_CAPTURE_CACHE")
    base = pathlib.Path(os.environ.get("XDG_CACHE_HOME") or pathlib.Path.home() / ".cache")
    path = pathlib.Path(override) if override else base / "notesmith-obsidian-capture"
    path.mkdir(parents=True, exist_ok=True)
    return path.resolve()


@contextlib.contextmanager
def setup_lock(cache):
    """Serialise first-time setup, so that concurrent captures do not race."""
    with (cache / "setup.lock").open("w") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        yield


@contextlib.contextmanager
def run_directory(cache):
    """A private directory for one run. Its lock is held for as long as this process lives."""
    with setup_lock(cache):
        remove_stale_runs(cache)
        work = cache / f"{RUN_PREFIX}{uuid.uuid4().hex}"
        work.mkdir()
        lock = (work / "lock").open("w")
        fcntl.flock(lock, fcntl.LOCK_EX)
    try:
        yield work
    finally:
        shutil.rmtree(work, ignore_errors=True)
        lock.close()


def remove_stale_runs(cache):
    """Clear up after runs that were killed outright. Call with the setup lock held."""
    for work in cache.iterdir():
        if not RUN_NAME.fullmatch(work.name) or work.is_symlink() or not work.is_dir():
            continue
        with contextlib.ExitStack() as stack:
            try:
                lock = stack.enter_context((work / "lock").open())
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                continue  # still running
            except FileNotFoundError:
                pass  # killed during set-up, which happens under the lock we hold
            remove_containers(work)
            shutil.rmtree(work, ignore_errors=True)


def container_name(worker):
    return f"notesmith-capture-{worker.parent.name.removeprefix(RUN_PREFIX)}-{worker.name}"


def remove_containers(work):
    names = [container_name(worker) for worker in sorted(work.glob("worker-*"))]
    if names:
        subprocess.run(["podman", "rm", "--force", "--time=0", "--ignore", *names], stdout=subprocess.DEVNULL)


def file_sha256(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def tree_sha256(root, folders=True):
    """Hash of every path below root with its kind, contents, executable bit or link target."""
    entries = []
    for path in root.rglob("*"):
        mode = path.lstat().st_mode
        if stat.S_ISLNK(mode):
            entry = ["link", os.readlink(path)]
        elif stat.S_ISDIR(mode):
            if not folders:
                continue
            entry = ["directory"]
        elif stat.S_ISREG(mode):
            entry = ["executable" if mode & 0o111 else "file", file_sha256(path)]
        else:
            entry = ["other"]
        entries.append([path.relative_to(root).as_posix(), *entry])
    return hashlib.sha256(json.dumps(sorted(entries)).encode()).hexdigest()


def verify(actual, expected, path):
    if actual != expected:
        raise CaptureError(f"{path.name}: sha256 is {actual}, expected {expected} (delete {path} to fetch it again)")


def ensure_obsidian(cache, pins):
    """Return the unpacked installer. All of it is hashed on every run; the tarball only when it is unpacked."""
    app = cache / f"obsidian-{pins['version']}"
    if not app.exists():
        tarball = cache / f"obsidian-{pins['version']}.tar.gz"
        if not tarball.exists():
            print(f"downloading {pins['installer']['url']}", file=sys.stderr)
            partial = tarball.with_suffix(".partial")
            try:
                with urllib.request.urlopen(pins["installer"]["url"], timeout=60) as src, partial.open("wb") as dst:
                    shutil.copyfileobj(src, dst)
            except OSError as error:
                raise CaptureError(f"download failed: {error}") from error
            partial.rename(tarball)
        verify(file_sha256(tarball), pins["installer"]["sha256"], tarball)
        with tempfile.TemporaryDirectory(dir=cache, prefix=f"{RUN_PREFIX}unpack-") as unpacked:
            with tarfile.open(tarball) as tar:
                tar.extractall(unpacked, filter="data")
            (pathlib.Path(unpacked) / app.name).rename(app)
    verify(tree_sha256(app), pins["unpacked"]["sha256"], app)
    return app


def tool_hashes():
    names = ("capture.py", "driver.py", "plugin/main.js", "plugin/manifest.json", "pins.json", "Containerfile")
    return {name: file_sha256(HERE / name) for name in names}


def image_name():
    return f"localhost/notesmith-obsidian-capture:{file_sha256(HERE / 'Containerfile')[:16]}"


def ensure_image():
    image = image_name()
    if subprocess.run(["podman", "image", "exists", image]).returncode != 0:
        print(f"building {image}", file=sys.stderr)
        with tempfile.TemporaryDirectory() as empty_context:
            built = subprocess.run(["podman", "build", "--tag", image, "--file", HERE / "Containerfile",
                                    empty_context], stdout=sys.__stderr__)
        if built.returncode != 0:
            raise CaptureError(f"building the image failed with status {built.returncode}")
    return image


def discover_documents(vault):
    documents = []
    for path in vault.rglob("*"):
        relative = path.relative_to(vault)
        if path.suffix.lower() != ".md" or not path.is_file() or any(p.startswith(".") for p in relative.parts):
            continue
        if path.suffix != ".md":
            raise CaptureError(f"{relative}: the extension must be .md in lower case")
        documents.append(relative.as_posix())
    if not documents:
        raise CaptureError(f"{vault} holds no Markdown files")
    return sorted(documents)


def check_documents(vault, documents):
    for document in documents:
        path = pathlib.PurePosixPath(document)
        if (path.is_absolute() or path.suffix != ".md" or any(part.startswith(".") for part in path.parts)
                or not (vault / path).is_file()):
            raise CaptureError(f"{document}: not a Markdown file inside the vault")


def check_output_names(documents):
    """Refuse a note such as a.md next to a folder a.html that holds notes."""
    folders = {parent for document in documents for parent in pathlib.PurePosixPath(document).parents}
    for document in documents:
        for suffix in (".html", ".json"):
            output = pathlib.PurePosixPath(document).with_suffix(suffix)
            if output in folders:
                raise CaptureError(f"{document}: the capture needs a file and a folder named {output}, rename one")


def read_made_notes(vault):
    """The notes to make in the copy of the vault, and the hash of the file that lists them."""
    try:
        data = (vault / MADE_NOTES).read_bytes()
    except FileNotFoundError:
        return {}, None
    try:
        notes = json.loads(data)
        good = all(isinstance(text, str) and path.endswith(".md") and is_utf8(path) and is_utf8(text)
                   and not any(part == "" or part.startswith(".") for part in path.split("/"))
                   for path, text in notes.items())
    except (ValueError, AttributeError) as error:
        raise CaptureError(f"{MADE_NOTES}: {error}") from error
    if not good:
        raise CaptureError(f"{MADE_NOTES}: must be an object of paths ending in .md, and texts")
    return notes, hashlib.sha256(data).hexdigest()


def make_notes(vault, notes):
    for path, text in notes.items():
        note = vault / path
        note.parent.mkdir(parents=True, exist_ok=True)
        try:
            with note.open("x", encoding="utf-8", newline="") as file:
                file.write(text)
        except FileExistsError:
            raise CaptureError(f"{MADE_NOTES}: {path!a} is there already") from None


def without_hidden(_, names):
    return [name for name in names if name.startswith(".")]


def is_utf8(name):
    try:
        name.encode()
    except UnicodeEncodeError:
        return False
    return True


def check_vault(vault):
    """Refuse anything a copy would have to follow out of the vault."""
    if not vault.is_dir():
        raise CaptureError(f"{vault} is not a folder")
    for folder, folders, files in os.walk(vault):
        for name in without_hidden(folder, folders):
            folders.remove(name)
        for name in folders + [name for name in files if not name.startswith(".")]:
            path = pathlib.Path(folder) / name
            if not is_utf8(name):
                raise CaptureError(f"{os.fsencode(path.relative_to(vault))}: the name is not UTF-8")
            mode = path.lstat().st_mode
            if stat.S_ISLNK(mode):
                raise CaptureError(f"{path.relative_to(vault)}: symbolic links are not supported, copy the target instead")
            if not (stat.S_ISREG(mode) or stat.S_ISDIR(mode)):
                raise CaptureError(f"{path.relative_to(vault)}: not a regular file")


def prepare_vault(source, made_notes, target):
    """Copy the documents, but none of the source vault's settings, plugins or timestamps."""
    shutil.copytree(source, target, ignore=without_hidden, symlinks=True)
    make_notes(target, made_notes)
    config = target / ".obsidian"
    for name, folder in PLUGINS.items():
        shutil.copytree(folder, config / "plugins" / name)
    # driver.py adds app.json, which differs between launches.
    (config / "community-plugins.json").write_text(json.dumps(list(PLUGINS)))
    for path in target.rglob("*"):
        os.utime(path, (FIXED_MTIME, FIXED_MTIME))


def reading_view_sample(documents, count):
    """Chosen by the hash of the path, so that a growing corpus keeps most of its sample."""
    return sorted(documents, key=lambda document: hashlib.sha256(document.encode()).digest())[:count]


def plan(documents, reading_view):
    """Every launch of Obsidian that the capture needs. `output` is where the plugin saves what it sees."""
    # Metadata covers the whole vault at once. It should not depend on the settings, so
    # the two captures of it also show whether that is true.
    turns = [("metadata", settings, number, None)
             for settings, number in zip(SETTINGS.values(), SEEDS, strict=True)]
    # One document after the other, so that driver.py soon notices when none of them works.
    turns += [(f"html/{name}", settings, number, document)
              for name, settings in SETTINGS.items() for number in SEEDS for document in documents]
    turns += [("reading-view", SETTINGS["strict-off"], number, document)
              for number in SEEDS for document in reading_view_sample(documents, reading_view)]
    return [
        {"capture": name, "document": document, "settings": settings, "round": number, "seed": SEEDS[number],
         "output": f"{number}/{file_name(name, document) if document else name}"}
        for name, settings, number, document in turns
    ]


def file_name(capture_name, document):
    suffix = ".json" if capture_name == "metadata" else ".html"
    return f"{capture_name}/{pathlib.PurePosixPath(document).with_suffix(suffix)}"


def prepare_worker(worker, corpus, made_notes, job):
    prepare_vault(corpus, made_notes, worker / "vault")
    (worker / "out/outcomes").mkdir(parents=True)
    (worker / "job").mkdir()
    shutil.copyfile(HERE / "driver.py", worker / "job/driver.py")
    (worker / "job/job.json").write_text(json.dumps(job))


def container_command(image, app, worker):
    return [
        "podman", "run", "--rm", "--init=false", f"--name={container_name(worker)}", "--pull=never",
        f"--network={NETWORK}", "--http-proxy=false", "--hostname=capture",
        # podman's seccomp filter allows chroot only with SYS_CHROOT, and Chromium's
        # own sandbox needs chroot. The process is unprivileged either way.
        "--userns=keep-id", "--cap-drop=all", "--cap-add=SYS_CHROOT", "--security-opt=no-new-privileges",
        # With this limit, and not with 0, Linux does not start a handler for core dumps, such
        # as systemd-coredump on the host. See core(5).
        "--ulimit=core=1:1",
        "--read-only", "--tmpfs=/tmp:rw,mode=1777", "--shm-size=512m",
        "--env=HOME=/tmp/home", "--env=LANG=C.UTF-8", "--env=TZ=UTC",
        "--volume", f"{app}:/opt/obsidian:ro,z",
        "--volume", f"{worker / 'vault'}:/vault:z",
        "--volume", f"{worker / 'job'}:/job:ro,z",
        "--volume", f"{worker / 'out'}:/out:z",
        image, "python3", "/job/driver.py",
    ]


def run_containers(image, app, work, workers, timeout, watch):
    """Run one container per worker, and call `watch` all the time. The first failure stops all of them."""
    deadline = time.monotonic() + timeout + GRACE_SECONDS
    running = []
    try:
        for worker in workers:
            running.append(subprocess.Popen(container_command(image, app, worker), stdout=sys.__stderr__))
        while True:
            ended = all([process.poll() is not None for process in running])
            watch()  # after looking whether they ended, so that nothing is missed
            if ended or any(process.returncode for process in running) or time.monotonic() > deadline:
                break
            time.sleep(0.05)
        for worker, process in zip(workers, running):
            if process.returncode:
                raise CaptureError(reason_for_failure(worker) or f"a container failed with status {process.returncode}")
        if any(process.returncode is None for process in running):
            raise CaptureError(f"timed out after {timeout + GRACE_SECONDS} s")
    finally:
        # The clients first, so that none can still create a container.
        for process in running:
            process.kill()
            process.wait()
        remove_containers(work)


def reason_for_failure(worker):
    """What driver.py gave as the reason, without the stack trace that can follow, or None."""
    path = worker / "out/failure.txt"
    return path.read_text().partition("\n")[0] if path.exists() else None


def check_work_folder(folder, vault, out):
    """It is deleted in the end, and the vault must not change."""
    if folder == out or folder in out.parents or out in folder.parents:
        raise CaptureError(f"{folder}: the work folder and {out} must be apart")
    if folder == vault or folder in vault.parents or vault in folder.parents:
        raise CaptureError(f"{folder}: the work folder and the vault must be apart")


@contextlib.contextmanager
def locked(folder, resume, fingerprint):
    """Make the work folder, or with `resume` go on with it if it is for the same `fingerprint`.
    Only one run may use it."""
    name = "fingerprint.json"
    if not resume:
        if folder.exists() and (not folder.is_dir() or any(folder.iterdir())):
            raise CaptureError(f"{folder} exists and is not empty. Go on from there with --resume, or delete it")
        folder.mkdir(mode=0o700, parents=True, exist_ok=True)  # the notes may be private
    elif not (folder / name).is_file():
        raise CaptureError(f"{folder} holds nothing to go on from")
    with (folder / "lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise CaptureError(f"another run uses {folder}") from None
        if resume:
            before = json.loads((folder / name).read_text())
            changed = [key for key in fingerprint if before.get(key) != fingerprint[key]]
            if changed or before.keys() != fingerprint.keys():
                raise CaptureError(f"cannot go on from {folder}, not the same as then: {', '.join(changed) or 'the tool'}")
        else:
            (folder / f"{name}.tmp").write_text(json.dumps(fingerprint, indent=2))
            (folder / f"{name}.tmp").rename(folder / name)
        yield


def delete_work_folder(folder):
    """Everything in it is in the finished capture, which a problem here does not make worse."""
    try:
        shutil.rmtree(folder)
    except OSError as error:
        print(f"warning: {folder} is no longer needed, but could not be deleted: {error}", file=sys.stderr)


class Results:
    """What became of each launch that is done, by its number in `turns`. Each has a folder of its own
    in `folder`, which appears in one step when both the page and the record in it are complete."""

    def __init__(self, folder, turns, version, check):
        self.folder, self.turns, self.version, self.check = folder, turns, version, check
        self.runtime, self.done = None, {}
        folder.mkdir(exist_ok=True)
        for path in sorted(folder.iterdir()):
            if record := self.read(path):
                self.accept(int(path.name), record, path)
            elif path.is_dir() and not path.is_symlink():
                shutil.rmtree(path)  # it was cut off, so this launch is made again
            else:
                path.unlink()

    @staticmethod
    def read(path):
        """The record in this folder, or None if anything is missing or damaged, say by a power cut."""
        try:
            record = json.loads((path / "record.json").read_text())
            return record if path.name.isdecimal() and record["sha256"] == tree_sha256(path / "out") else None
        except (OSError, ValueError, KeyError, TypeError):
            return None

    def accept(self, number, record, path):
        turn, outcome, runtime = self.turns[number], record["outcome"], record["runtime"]
        if outcome["output"] != turn["output"]:
            raise CaptureError(f"a report on {outcome['output']} instead of {turn['output']}")
        if runtime is not None:  # otherwise Obsidian did not survive the document
            for part in ("installer", "app"):
                if runtime["obsidian"][part] != self.version:
                    raise CaptureError(f"running {part} version is {runtime['obsidian'][part]}, expected {self.version}")
            if self.runtime not in (None, runtime):
                raise CaptureError(f"the environment changed from {self.runtime} to {runtime}")
        self.check({**turn, **outcome, "file": path / "out/page"})
        self.runtime = runtime or self.runtime
        self.done[number] = {**turn, **outcome, "file": self.folder / str(number) / "out/page"}

    def collect(self, worker, numbers):
        """Take over what this worker has finished. `numbers` are those of its turns."""
        for report in (worker / "out/outcomes").glob("*.json"):
            number, record = numbers[int(report.stem)], json.loads(report.read_text())
            partial = self.folder / f"{number}.partial"
            (partial / "out").mkdir(parents=True)
            page = worker / "out" / self.turns[number]["output"]
            if page.exists():
                shutil.move(page, partial / "out/page")
            self.accept(number, record, partial)
            record["sha256"] = tree_sha256(partial / "out")
            (partial / "record.json").write_text(json.dumps(record))
            partial.rename(self.folder / str(number))
            report.unlink()

    def missing(self):
        return [number for number in range(len(self.turns)) if number not in self.done]

    def in_order(self):
        return [self.done[number] for number in sorted(self.done)]


def run_missing(args, results, image, app, work, prepare):
    """Make every launch that is not done yet. Returns how many there were at a time."""
    missing = results.missing()
    shares = [missing[i::args.jobs] for i in range(min(args.jobs, len(missing)))]
    if not shares:
        return 0
    timeout = args.timeout or default_timeout(len(shares[0]))
    workers = [work / f"worker-{i}" for i in range(len(shares))]
    for worker, share in zip(workers, shares):
        prepare(worker, {"turns": [results.turns[number] for number in share], "timeout": timeout,
                         "launch_seconds": LAUNCH_SECONDS, "render_width": RENDER_WIDTH, "viewport": VIEWPORT})
    started = said = time.monotonic()

    def watch():
        nonlocal said
        for worker, share in zip(workers, shares):
            results.collect(worker, share)
            if args.pause.is_set() and args.work:
                (worker / "job/pause").touch()
        if args.pause.is_set() and not args.work:
            args.pause.clear()
            print("cannot pause without --work", file=sys.stderr, flush=True)
        now = time.monotonic()
        if now - said >= PROGRESS_SECONDS:
            said, left = now, len(results.missing())
            launched = len(missing) - left
            rest = f", about {left * (now - started) / launched / 60:.0f} min left" if launched else ""
            print(f"{len(results.done)} of {len(results.turns)} launches are done{rest}", file=sys.stderr, flush=True)

    run_containers(image, app, work, workers, timeout, watch)
    if left := results.missing():
        if args.pause.is_set() and args.work:
            raise Paused(f"paused: {len(results.done)} of {len(results.turns)} launches are done, go on with --resume")
        raise CaptureError(f"no report on {', '.join(results.turns[number]['output'] for number in left)}")
    return len(workers)


def one_per_document(results, documents):
    """Split each capture of metadata, which holds the whole vault, into one result per document."""
    for result in results:
        if result["capture"] != "metadata":
            yield result
            continue
        for document in documents:
            single = {**result, "document": document, "output": f"{result['round']}/{file_name('metadata', document)}"}
            single["file"] = result["file"] / pathlib.PurePosixPath(document).with_suffix(".json")
            if document in result["errors"]:
                single["error"] = result["errors"][document]
            elif not single["file"].is_file():
                raise CaptureError(f"{document}: no metadata was captured")
            yield single


def check_setting(result):
    """The plugin looks at the effect of the setting before and after each capture."""
    strict = result["settings"]["strictLineBreaks"]
    if result["strict_line_breaks"] != [strict, strict]:
        raise CaptureError(f"{result['output']}: Obsidian did not apply strictLineBreaks={json.dumps(strict)}")


def check_page(result, allow_empty):
    document, page = result["document"], result["file"]
    # Only the plugin can say that a render finished and really came out empty.
    if not page.is_file() or result["empty"] != (not page.read_text().strip()):
        raise CaptureError(f"{document}: no output was captured")
    if result["empty"] and not allow_empty:
        raise CaptureError(f"{document}: rendered to nothing")


def comparable(result):
    """The page without what always differs between launches, and the names of the rules
    that applied: the id that this launch gave the vault, and the random ids that the
    page declares."""
    page, ignored = result["file"].read_bytes(), []
    if result["capture"] == "metadata":
        return page, ignored

    def ignore(rule, changed):
        nonlocal page
        if changed != page:
            page = changed
            ignored.append(rule)

    ignore("vault-id", page.replace(f"app://{result['vault_id']}/".encode(), b"app://VAULT/"))
    for rule, declaration, use in RANDOM_IDS:
        changed = page
        for number, value in enumerate(dict.fromkeys(declaration.findall(page))):
            changed = changed.replace(use % value, use % (b"RANDOM%d" % number))
        ignore(rule, changed)
    ignore("pdf-canvas-height", PDF_CANVAS_HEIGHT.sub(rb"\1MEASURED\2MEASURED\3", page))
    ignore("pdf-page-attribute-order", PDF_PAGE_ATTRIBUTES.sub(rb"\1\2\3 LOADED>", page))
    if result["capture"] == "reading-view":
        ignore("reading-view-height", MEASURED_HEIGHT.sub(rb"\1MEASURED", page))
    return page, ignored


class DiagramCounter(html.parser.HTMLParser):
    count = 0

    def handle_starttag(self, tag, attributes):
        self.count += "mermaid" in (dict(attributes).get("class") or "").split()


def count_diagrams(result):
    if result["capture"] == "metadata":
        return 0
    counter = DiagramCounter()
    counter.feed(result["file"].read_text())
    counter.close()
    return counter.count


def reason_to_reject(pair):
    """Why this pair of captures cannot be used, or None."""
    for result in pair:
        if "error" in result:
            return result["error"]
    for result in pair:
        diagrams = count_diagrams(result)
        if diagrams != len(result.get("mermaid", [])):
            return f"the page has {diagrams} diagrams, but {len(result['mermaid'])} sources were seen"
    # The rules leave their mark, so equal pages also had the same ones applied.
    first, second = (comparable(result)[0] for result in pair)
    if first == second:
        if pair[0].get("mermaid") != pair[1].get("mermaid"):
            return "unstable: two captures have different diagram sources"
        return None
    at = next((i for i, (a, b) in enumerate(zip(first, second)) if a != b), min(len(first), len(second)))
    return f"unstable: two captures differ from byte {at} on"


def check(result, documents, allow_empty):
    """Fail if this result cannot be what Obsidian made of the document."""
    for single in one_per_document([result], documents):
        if "error" not in single:
            check_setting(single)
            if single["capture"] != "metadata":
                check_page(single, allow_empty)


def judge(results, documents):
    """Split the results into {document: {capture: result to publish}} and a list of rejected pairs."""
    pairs = {}
    for result in one_per_document(results, documents):
        pairs.setdefault((result["document"], result["capture"]), []).append(result)
    accepted, rejected = {}, []
    for (document, name), pair in sorted(pairs.items()):
        pair.sort(key=lambda result: result["round"])
        if [result["round"] for result in pair] != list(SEEDS):
            raise CaptureError(f"{document}: {name} was not captured twice")
        if reason := reason_to_reject(pair):
            rejected.append({"path": document, "capture": name, "reason": reason, "pair": pair})
        else:
            accepted.setdefault(document, {})[name] = pair[0]
    for entry in rejected:
        # Half a document would be mistaken for all of it. Reading view is only there for
        # comparison, and not every document has one anyway.
        if entry["capture"] != "reading-view":
            accepted.pop(entry["path"], None)
    return accepted, rejected


def publish(files, out, record):
    """Make the finished capture appear at `out` in one step."""
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out.parent, prefix=f".{out.name}-") as staging:
        staged = pathlib.Path(staging) / "capture"
        staged.mkdir()
        for name, source in files.items():
            (staged / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, staged / name)
        record["files"] = {name: file_sha256(staged / name) for name in sorted(files)}
        (staged / "capture.json").write_text(json.dumps(record, indent=2, ensure_ascii=False) + "\n")
        staged.rename(out)


def files_to_publish(accepted, rejected):
    files = {file_name(name, document): result["file"]
             for document, captures in accepted.items() for name, result in captures.items()}
    # Both versions, so that the difference can be looked at.
    files |= {f"rejected/{result['output']}": result["file"]
              for entry in rejected for result in entry["pair"] if result["file"].is_file()}
    return files


def describe(result):
    if result["capture"] == "metadata":
        return {}
    ignored = comparable(result)[1]
    record = {"empty": result["empty"], "ignored": ignored}
    if "vault-id" in ignored:
        record["vault_id"] = result["vault_id"]
    if result["opened_pdfs"]:
        record["opened_pdfs"] = result["opened_pdfs"]
    if result["mermaid"]:
        record["mermaid"] = result["mermaid"]
    return record


def capture(args, pins):
    """Returns the list of rejected captures."""
    fixtures = args.vault is None
    vault, out = (args.vault or FIXTURE_VAULT).resolve(), args.out.resolve()
    if platform.machine() != "x86_64":
        raise CaptureError(f"the pinned Obsidian build is x86_64, this machine is {platform.machine()}")
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        raise CaptureError(f"{out} exists and is not empty")
    # Only once, so that what is deleted in the end is what was checked and locked.
    kept = args.work and args.work.resolve()
    if kept:
        check_work_folder(kept, vault, out)
    check_vault(vault)
    made_notes, made_notes_sha256 = read_made_notes(vault)
    cache = cache_dir()
    with contextlib.ExitStack() as stack:
        work = stack.enter_context(run_directory(cache))
        # The source may be edited while this runs, so everything from here on uses one copy.
        corpus = work / "corpus"
        shutil.copytree(vault, corpus, ignore=without_hidden, symlinks=True)
        notes = discover_documents(corpus)
        check_output_names(notes)
        named = [pathlib.PurePosixPath(document).as_posix() for document in args.documents]
        documents = list(dict.fromkeys(named)) or (default_documents() if fixtures else notes)
        check_documents(corpus, documents)
        with setup_lock(cache):
            app = ensure_obsidian(cache, pins)
            image = ensure_image()

        turns = plan(documents, args.reading_view)
        if kept:
            stack.enter_context(locked(kept, args.resume, {
                "tool": tool_hashes(),
                "Obsidian": pins["unpacked"]["sha256"],
                "vault": [tree_sha256(corpus), made_notes_sha256],
                "documents": documents,
                "Reading view": args.reading_view,
                "fixtures": fixtures,
            }))
        results = Results((kept or work) / "results", turns, pins["version"],
                          lambda result: check(result, documents, allow_empty=not fixtures))
        before = len(results.done)
        started = time.monotonic()
        jobs = run_missing(args, results, image, app, work,
                           lambda worker, job: prepare_worker(worker, corpus, made_notes, job))
        seconds = time.monotonic() - started
        runtime = results.runtime
        accepted, rejected = judge(results.in_order(), documents)
        if not accepted:
            raise CaptureError("every document was rejected:\n" + "\n".join(map(explain, rejected)))
        # Nothing here may differ between two runs of the same input, name this machine,
        # or claim a check that this run did not make. Two exceptions: a vault_id, which is
        # there to explain the same id in the HTML, and the reasons for rejection.
        publish(files_to_publish(accepted, rejected), out, {
            "obsidian": {**runtime["obsidian"], "unpacked_sha256": pins["unpacked"]["sha256"]},
            "tool_sha256": tool_hashes(),
            "corpus_sha256": tree_sha256(corpus, folders=False),  # git does not carry empty folders
            # Only then, so that all other records stay as they are.
            **({"made_notes_sha256": made_notes_sha256} if made_notes_sha256 else {}),
            "environment": {
                **runtime["environment"],
                "random": "seeded per document",
                "seeds": SEEDS,
                "isolation": "new process, profile and settings for each capture of each document; "
                             "metadata is captured for the whole vault at once",
                "file_mtime": FIXED_MTIME,
                "updates": "disabled",
                "network": "none",
            },
            "settings": SETTINGS,
            "documents": [{"path": document, "captures": {name: describe(result)
                                                          for name, result in accepted[document].items()}}
                          for document in documents if document in accepted],
            "rejected": [{key: entry[key] for key in ("path", "capture", "reason")} for entry in rejected],
        })
        if kept:
            delete_work_folder(kept)
    launched = len(turns) - before
    if launched:
        per_minute = len(documents) * launched / len(turns) * 60 / seconds
        print(f"{len(documents)} documents in {seconds:.0f} s, {per_minute:.0f} per minute ({len(turns)} launches, "
              + (f"{before} of them before, " if before else "") + f"{jobs} at a time)", file=sys.stderr)
    return rejected


def default_timeout(launches):
    """Enough for every launch to use up its own limit, so that bad documents cannot end the run."""
    return 60 + launches * LAUNCH_SECONDS


def explain(rejected):
    return f"rejected {rejected['path']} ({rejected['capture']}): {rejected['reason']}"


def default_jobs():
    return max(1, min(8, (os.cpu_count() or 1) // 2))


def main(argv=None, pins=None):
    parser = argparse.ArgumentParser(description="Save what a pinned, headless Obsidian makes of a folder of Markdown files.")
    parser.add_argument("--out", type=pathlib.Path, required=True, help="new or empty directory for the capture")
    parser.add_argument("--vault", type=pathlib.Path,
                        help="folder to capture from; it is copied, never opened (default: the formatting fixtures)")
    parser.add_argument("--timeout", type=int,
                        help="seconds allowed for the capture itself (default: ample for the number of launches)")
    parser.add_argument("--jobs", type=int, default=default_jobs(),
                        help="how many Obsidians to run at a time; does not change the output (default: %(default)s)")
    parser.add_argument("--reading-view", type=int, default=200, metavar="COUNT",
                        help="also capture this many of the documents from Reading view (default: %(default)s)")
    parser.add_argument("--work", type=pathlib.Path, metavar="WORK",
                        help="new or empty folder that keeps what is done, so that a run that was stopped can go on")
    parser.add_argument("--resume", action="store_true", help="go on with what is in WORK")
    parser.add_argument("documents", nargs="*", metavar="DOCUMENT",
                        help="paths inside the vault (default: every .md file, or the 20 formatting fixtures without --vault)")
    args = parser.parse_args(argv)
    if args.jobs < 1:
        parser.error("--jobs must be at least 1")
    if args.reading_view < 0:
        parser.error("--reading-view must not be negative")
    if args.timeout is not None and args.timeout < 1:
        parser.error("--timeout must be at least 1")
    if args.resume and not args.work:
        parser.error("--resume needs --work")
    args.pause = threading.Event()
    signal.signal(signal.SIGUSR1, lambda *_: args.pause.set())
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, lambda received, _: sys.exit(128 + received))
    try:
        rejected = capture(args, pins or json.loads((HERE / "pins.json").read_text()))
    except (CaptureError, OSError) as error:
        print(f"capture failed: {error}", file=sys.stderr)
        return EXIT_FAILED
    except Paused as paused:
        print(paused, file=sys.stderr)
        return EXIT_PAUSED
    print(f"captured to {args.out}")
    if rejected:
        print(*map(explain, rejected), sep="\n", file=sys.stderr)
        print(f"INCOMPLETE: {len(rejected)} captures were rejected", file=sys.stderr)
        return EXIT_REJECTED
    return 0


if __name__ == "__main__":
    sys.exit(main())
