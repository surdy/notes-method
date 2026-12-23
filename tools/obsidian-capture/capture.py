#!/usr/bin/env python3
"""Render Markdown files with a pinned, headless Obsidian and save the raw HTML.

    tools/obsidian-capture/capture.py --out DIR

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
import shutil
import signal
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
# The driver enforces --timeout itself and explains what it was waiting for. The
# host only steps in when the container does not stop by itself.
GRACE_SECONDS = 15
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


def verify(path, expected, name):
    with path.open("rb") as handle:
        actual = hashlib.file_digest(handle, "sha256").hexdigest()
    if actual != expected:
        raise CaptureError(f"{name}: sha256 is {actual}, expected {expected} (delete {path} to fetch it again)")


def ensure_obsidian(cache, pins):
    """Return a directory holding the unpacked installer, with hashes checked on every run."""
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
        verify(tarball, pins["installer"]["sha256"], tarball.name)
        with tempfile.TemporaryDirectory(dir=cache, prefix="run-unpack-") as unpacked:
            with tarfile.open(tarball) as tar:
                tar.extractall(unpacked, filter="data")
            (pathlib.Path(unpacked) / app.name).rename(app)
    for name, expected in pins["files"].items():
        verify(app / name, expected, name)
    return app


def containerfile_sha256():
    return hashlib.sha256((HERE / "Containerfile").read_bytes()).hexdigest()


def ensure_image():
    image = f"localhost/notesmith-obsidian-capture:{containerfile_sha256()[:16]}"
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


def prepare_vault(source, target):
    """Copy the documents, but none of the source vault's settings, plugins or timestamps."""
    shutil.copytree(source, target, ignore=lambda _, names: [n for n in names if n.startswith(".")])
    config = target / ".obsidian"
    shutil.copytree(HERE / "plugin", config / "plugins" / PLUGIN_ID)
    (config / "app.json").write_text(json.dumps(APP_SETTINGS))
    (config / "community-plugins.json").write_text(json.dumps([PLUGIN_ID]))
    for path in target.rglob("*"):
        os.utime(path, (FIXED_MTIME, FIXED_MTIME))


def run_container(image, app, work, timeout):
    name = f"notesmith-capture-{uuid.uuid4().hex}"
    command = [
        "podman", "run", "--rm", f"--name={name}", "--pull=never",
        "--network=none", "--http-proxy=false", "--hostname=capture",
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
        subprocess.run(["podman", "rm", "--force", "--ignore", name], stdout=subprocess.DEVNULL)
    if status != 0:
        raise CaptureError(f"the container failed with status {status}")


def check_output(out, documents, version):
    runtime = json.loads((out / "runtime.json").read_text())
    for part in ("installer", "app"):
        if runtime[part] != version:
            raise CaptureError(f"running {part} version is {runtime[part]}, expected {version}")
    for document in documents:
        page = (out / "html" / document).with_suffix(".html")
        if not page.is_file() or not page.read_text().strip():
            raise CaptureError(f"{document}: no output was captured")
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
    vault, out, documents = args.vault.resolve(), args.out.resolve(), args.documents or default_documents()
    if platform.machine() != "x86_64":
        raise CaptureError(f"the pinned Obsidian build is x86_64, this machine is {platform.machine()}")
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        raise CaptureError(f"{out} exists and is not empty")
    check_documents(vault, documents)

    cache = cache_dir()
    with setup_lock(cache):
        app = ensure_obsidian(cache, pins)
        image = ensure_image()

    with tempfile.TemporaryDirectory(dir=cache, prefix="run-") as tmp:
        work = pathlib.Path(tmp)
        prepare_vault(vault, work / "vault")
        (work / "out").mkdir()
        (work / "job").mkdir()
        shutil.copyfile(HERE / "driver.py", work / "job/driver.py")
        (work / "job/job.json").write_text(json.dumps({"documents": documents, "timeout": args.timeout}))
        run_container(image, app, work, args.timeout)
        runtime = check_output(work / "out", documents, pins["version"])
        # Nothing here may differ between two runs of the same input.
        publish(work / "out", out, {
            "obsidian": runtime,
            "sha256": {"installer": pins["installer"]["sha256"], **pins["files"],
                       "Containerfile": containerfile_sha256()},
            "settings": APP_SETTINGS,
            "documents": documents,
        })


def main(argv=None, pins=None):
    parser = argparse.ArgumentParser(description="Render Markdown files with a pinned, headless Obsidian.")
    parser.add_argument("--out", type=pathlib.Path, required=True, help="new or empty directory for the capture")
    parser.add_argument("--vault", type=pathlib.Path, default=FIXTURE_VAULT,
                        help="folder to capture from; it is copied, never opened (default: the formatting fixtures)")
    parser.add_argument("--timeout", type=int, default=120, help="seconds allowed for the capture itself (default: 120)")
    parser.add_argument("documents", nargs="*", metavar="DOCUMENT",
                        help="paths inside the vault (default: the 20 formatting fixtures)")
    args = parser.parse_args(argv)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    try:
        capture(args, pins or json.loads((HERE / "pins.json").read_text()))
    except (CaptureError, OSError) as error:
        print(f"capture failed: {error}", file=sys.stderr)
        return 1
    print(f"captured to {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
