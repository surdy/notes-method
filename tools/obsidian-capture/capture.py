#!/usr/bin/env python3
"""Render Markdown files with a pinned, headless Obsidian and save the raw HTML.

    tools/obsidian-capture/capture.py --out DIR
    tools/obsidian-capture/capture.py --out DIR --vault FOLDER DOCUMENT...

See README.md next to this file. Needs Python 3.12+ and rootless podman, nothing else.
"""

import argparse
import contextlib
import fcntl
import hashlib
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
import urllib.request
import uuid

HERE = pathlib.Path(__file__).resolve().parent
FIXTURE_VAULT = HERE.parent.parent / "test-fixtures/obsidian-export-vault"
PLUGIN_ID = "notesmith-capture"
# The fixture vault keeps Obsidian's defaults, so nothing is overridden.
APP_SETTINGS = {}
# Diagrams wrap their text to the element they are rendered in. 700 px is about what
# Obsidian's readable line length gives a note. The viewport is not known to change
# anything, and is set so that it cannot vary unnoticed.
RENDER_WIDTH = 700
VIEWPORT = [1280, 800]
NETWORK = "none"
# The driver enforces --timeout itself and explains what it was waiting for. The
# host only steps in when the container does not stop by itself.
GRACE_SECONDS = 15
RUN_PREFIX = "run-"
# Only names this tool makes itself: the cache may be pointed at a shared folder.
RUN_NAME = re.compile(RUN_PREFIX + r"([0-9a-f]{32}|unpack-[a-z0-9_]{8})")
# Image and attachment URLs contain the file's modification time.
FIXED_MTIME = 946684800


class CaptureError(Exception):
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
            remove_container(work)
            shutil.rmtree(work, ignore_errors=True)


def container_name(work):
    return f"notesmith-capture-{work.name.removeprefix(RUN_PREFIX)}"


def remove_container(work):
    subprocess.run(["podman", "rm", "--force", "--time=0", "--ignore", container_name(work)], stdout=subprocess.DEVNULL)


def file_sha256(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def tree_sha256(root):
    """Hash of every path below root with its kind, contents, executable bit or link target."""
    entries = []
    for path in root.rglob("*"):
        mode = path.lstat().st_mode
        if stat.S_ISLNK(mode):
            entry = ["link", os.readlink(path)]
        elif stat.S_ISDIR(mode):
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


def check_documents(vault, documents):
    for document in documents:
        path = pathlib.PurePosixPath(document)
        if (path.is_absolute() or path.suffix != ".md" or any(part.startswith(".") for part in path.parts)
                or not (vault / path).is_file()):
            raise CaptureError(f"{document}: not a Markdown file inside {vault}")


def without_hidden(_, names):
    return [name for name in names if name.startswith(".")]


def check_vault(vault):
    """Refuse anything a copy would have to follow out of the vault."""
    if not vault.is_dir():
        raise CaptureError(f"{vault} is not a folder")
    for folder, folders, files in os.walk(vault):
        for name in without_hidden(folder, folders):
            folders.remove(name)
        for name in folders + [name for name in files if not name.startswith(".")]:
            path = pathlib.Path(folder) / name
            mode = path.lstat().st_mode
            if stat.S_ISLNK(mode):
                raise CaptureError(f"{path.relative_to(vault)}: symbolic links are not supported, copy the target instead")
            if not (stat.S_ISREG(mode) or stat.S_ISDIR(mode)):
                raise CaptureError(f"{path.relative_to(vault)}: not a regular file")


def prepare_vault(source, target):
    """Copy the documents, but none of the source vault's settings, plugins or timestamps."""
    shutil.copytree(source, target, ignore=without_hidden, symlinks=True)
    config = target / ".obsidian"
    shutil.copytree(HERE / "plugin", config / "plugins" / PLUGIN_ID)
    (config / "app.json").write_text(json.dumps(APP_SETTINGS))
    (config / "community-plugins.json").write_text(json.dumps([PLUGIN_ID]))
    for path in target.rglob("*"):
        os.utime(path, (FIXED_MTIME, FIXED_MTIME))


def run_container(image, app, work, timeout):
    command = [
        "podman", "run", "--rm", "--init=false", f"--name={container_name(work)}", "--pull=never",
        f"--network={NETWORK}", "--http-proxy=false", "--hostname=capture",
        # podman's seccomp filter allows chroot only with SYS_CHROOT, and Chromium's
        # own sandbox needs chroot. The process is unprivileged either way.
        "--userns=keep-id", "--cap-drop=all", "--cap-add=SYS_CHROOT", "--security-opt=no-new-privileges",
        "--read-only", "--tmpfs=/tmp:rw,mode=1777", "--shm-size=512m",
        "--env=HOME=/tmp/home", "--env=LANG=C.UTF-8", "--env=TZ=UTC",
        "--volume", f"{app}:/opt/obsidian:ro,z",
        "--volume", f"{work / 'vault'}:/vault:z",
        "--volume", f"{work / 'job'}:/job:ro,z",
        "--volume", f"{work / 'out'}:/out:z",
        image, "python3", "/job/driver.py",
    ]
    try:
        status = subprocess.run(command, stdout=sys.__stderr__, timeout=timeout + GRACE_SECONDS).returncode
    except subprocess.TimeoutExpired as error:
        raise CaptureError(f"timed out after {error.timeout} s") from error
    finally:
        remove_container(work)
    if status != 0:
        raise CaptureError(f"the container failed with status {status}")


def check_output(out, documents, version, allow_empty):
    runtime = json.loads((out / "runtime.json").read_text())
    for part in ("installer", "app"):
        if runtime["obsidian"][part] != version:
            raise CaptureError(f"running {part} version is {runtime['obsidian'][part]}, expected {version}")
    for document in documents:
        page = (out / "html" / document).with_suffix(".html")
        report = runtime["documents"].get(document)
        # Only the plugin can say that a render finished and really came out empty.
        if report is None or not page.is_file() or report["empty"] != (not page.read_text().strip()):
            raise CaptureError(f"{document}: no output was captured")
        if report["empty"] and not allow_empty:
            raise CaptureError(f"{document}: rendered to nothing")
    return runtime


def publish(work_out, out, record):
    """Make the finished capture appear at `out` in one step."""
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out.parent, prefix=f".{out.name}-") as staging:
        staged = pathlib.Path(staging) / "capture"
        staged.mkdir()
        shutil.copytree(work_out / "html", staged / "html", copy_function=shutil.copyfile)
        (staged / "capture.json").write_text(json.dumps(record, indent=2, ensure_ascii=False) + "\n")
        staged.rename(out)


def capture(args, pins):
    fixtures = args.vault is None
    vault, out = (args.vault or FIXTURE_VAULT).resolve(), args.out.resolve()
    documents = args.documents or default_documents()
    timeout = 60 + 5 * len(documents) if args.timeout is None else args.timeout
    if platform.machine() != "x86_64":
        raise CaptureError(f"the pinned Obsidian build is x86_64, this machine is {platform.machine()}")
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        raise CaptureError(f"{out} exists and is not empty")
    check_vault(vault)
    check_documents(vault, documents)

    cache = cache_dir()
    with setup_lock(cache):
        app = ensure_obsidian(cache, pins)
        image = ensure_image()

    with run_directory(cache) as work:
        prepare_vault(vault, work / "vault")
        (work / "out").mkdir()
        (work / "job").mkdir()
        shutil.copyfile(HERE / "driver.py", work / "job/driver.py")
        (work / "job/job.json").write_text(json.dumps({
            "documents": documents, "timeout": timeout, "render_width": RENDER_WIDTH, "viewport": VIEWPORT}))
        run_container(image, app, work, timeout)
        runtime = check_output(work / "out", documents, pins["version"], allow_empty=not fixtures)
        # Nothing here may differ between two runs of the same input, name this machine,
        # or claim a check that this run did not make.
        publish(work / "out", out, {
            "obsidian": {**runtime["obsidian"], "unpacked_sha256": pins["unpacked"]["sha256"]},
            "tool_sha256": tool_hashes(),
            "environment": {
                **runtime["environment"],
                "random": "seeded per document",
                "isolation": "new process, profile and settings for each document",
                "file_mtime": FIXED_MTIME,
                "updates": "disabled",
                "network": "none",
            },
            "settings": APP_SETTINGS,
            "documents": [{"path": document, **runtime["documents"][document]} for document in documents],
        })


def main(argv=None, pins=None):
    parser = argparse.ArgumentParser(description="Render Markdown files with a pinned, headless Obsidian.")
    parser.add_argument("--out", type=pathlib.Path, required=True, help="new or empty directory for the capture")
    parser.add_argument("--vault", type=pathlib.Path,
                        help="folder to capture from; it is copied, never opened (default: the formatting fixtures)")
    parser.add_argument("--timeout", type=int,
                        help="seconds allowed for the capture itself (default: 60, plus 5 per document)")
    parser.add_argument("documents", nargs="*", metavar="DOCUMENT",
                        help="paths inside the vault (default without --vault: the 20 formatting fixtures)")
    args = parser.parse_args(argv)
    if args.vault and not args.documents:
        parser.error("--vault needs at least one DOCUMENT")
    if args.timeout is not None and args.timeout < 1:
        parser.error("--timeout must be at least 1")
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, lambda received, _: sys.exit(128 + received))
    try:
        capture(args, pins or json.loads((HERE / "pins.json").read_text()))
    except (CaptureError, OSError) as error:
        print(f"capture failed: {error}", file=sys.stderr)
        return 1
    print(f"captured to {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
