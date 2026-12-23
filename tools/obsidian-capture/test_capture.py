"""Tests for everything that does not need Obsidian: python3 -m unittest discover tools/obsidian-capture

`podman` is replaced by a stub on PATH, so these run in about a second with no
network, no image and no Obsidian download.
"""

import contextlib
import hashlib
import io
import json
import os
import pathlib
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import capture  # noqa: E402

VERSION = "9.9.9"

# Behaves like `podman`, as far as capture.py uses it. FAKE_MODE picks the outcome.
FAKE_PODMAN = '''#!%s
import json, os, pathlib, sys, time
args, mode = sys.argv[1:], os.environ.get("FAKE_MODE", "ok")
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write(json.dumps(args) + "\\n")
if args[0] != "run":
    sys.exit(0)
mounts = {a.split(":")[1]: pathlib.Path(a.split(":")[0]) for a in args if a.count(":/") == 1}
if mode == "hang":
    time.sleep(60)
if mode == "crash":
    sys.exit(3)
job = json.loads((mounts["/job"] / "job.json").read_text())
out = mounts["/out"]
version = os.environ.get("FAKE_VERSION", "%s")
for i, doc in enumerate(job["documents"]):
    if mode == "missing" and i == 0:
        continue
    page = (out / "html" / doc).with_suffix(".html")
    page.parent.mkdir(parents=True, exist_ok=True)
    page.write_text("" if mode == "empty" and i == 0 else "<p>%%s</p>" %% doc)
(out / "runtime.json").write_text(json.dumps(
    {"app": os.environ.get("FAKE_APP", version), "installer": version, "electron": "1", "chrome": "1"}))
''' % (sys.executable, VERSION)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


class CaptureTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = pathlib.Path(tmp.name)
        self.cache = self.tmp / "cache"
        self.cache.mkdir()

        self.vault = self.tmp / "vault"
        (self.vault / "Sub").mkdir(parents=True)
        (self.vault / "a.md").write_text("a")
        (self.vault / "Sub" / "b c.md").write_text("b")
        (self.vault / ".obsidian").mkdir()
        (self.vault / ".obsidian" / "app.json").write_text('{"strictLineBreaks": true}')

        files = {"obsidian": b"exe", "resources/app.asar": b"shell", "resources/obsidian.asar": b"payload"}
        tarball = self.cache / f"obsidian-{VERSION}.tar.gz"
        with tarfile.open(tarball, "w:gz") as tar:
            for name, data in files.items():
                info = tarfile.TarInfo(f"obsidian-{VERSION}/{name}")
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
        self.pins = {
            "version": VERSION,
            "installer": {"url": "http://127.0.0.1:9/unreachable", "sha256": sha256(tarball.read_bytes())},
            "files": {name: sha256(data) for name, data in files.items()},
        }

        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        (bin_dir / "podman").write_text(FAKE_PODMAN)
        (bin_dir / "podman").chmod(0o755)
        self.podman_log = self.tmp / "podman.log"
        self.env = {
            "PATH": f"{bin_dir}:{os.environ['PATH']}",
            "FAKE_LOG": str(self.podman_log),
            "NOTESMITH_CAPTURE_CACHE": str(self.cache),
        }
        saved = dict(os.environ)
        self.addCleanup(lambda: (os.environ.clear(), os.environ.update(saved)))
        os.environ.update(self.env)
        self.out = self.tmp / "out"

    def run_main(self, *extra, docs=("a.md", "Sub/b c.md"), **env):
        os.environ.update(env)
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr), contextlib.redirect_stdout(io.StringIO()):
            code = capture.main(["--out", str(self.out), "--vault", str(self.vault), *extra, *docs], self.pins)
        return code, stderr.getvalue()

    def assert_failed(self, result, message):
        code, stderr = result
        self.assertNotEqual(code, 0)
        self.assertIn(message, stderr)
        self.assertFalse(self.out.exists(), "a failed run must not leave output that looks like a capture")
        self.assertEqual(list(self.cache.glob("run-*")), [], "work directory left behind")

    def podman_calls(self):
        if not self.podman_log.exists():
            return []
        return [json.loads(line) for line in self.podman_log.read_text().splitlines()]

    def test_success_writes_html_and_record(self):
        code, stderr = self.run_main()
        self.assertEqual(code, 0, stderr)
        self.assertEqual((self.out / "html/Sub/b c.html").read_text(), "<p>Sub/b c.md</p>")
        record = json.loads((self.out / "capture.json").read_text())
        self.assertEqual(record["obsidian"]["app"], VERSION)
        self.assertEqual(record["documents"], ["a.md", "Sub/b c.md"])
        self.assertNotIn(str(self.tmp), (self.out / "capture.json").read_text())

    def test_container_has_no_network_and_a_private_name(self):
        self.run_main()
        run = next(c for c in self.podman_calls() if c[0] == "run")
        self.assertIn("--network=none", run)
        self.assertIn("--http-proxy=false", run)
        name = next(a for a in run if a.startswith("--name="))
        self.assertIn(["rm", "--force", "--ignore", name.split("=")[1]], self.podman_calls())

    def test_source_vault_is_not_touched_or_mounted(self):
        before = {p: p.stat().st_mtime_ns for p in self.vault.rglob("*")}
        self.run_main()
        self.assertEqual(before, {p: p.stat().st_mtime_ns for p in self.vault.rglob("*")})
        self.assertNotIn(str(self.vault) + ":", self.podman_log.read_text())

    def test_corrupt_installer_is_refused_before_anything_runs(self):
        (self.cache / f"obsidian-{VERSION}.tar.gz").write_bytes(b"tampered")
        self.assert_failed(self.run_main(), "sha256")
        self.assertEqual(self.podman_calls(), [])

    def test_replaced_payload_in_the_cache_is_refused(self):
        self.assertEqual(self.run_main()[0], 0)
        next(self.cache.glob("**/obsidian.asar")).write_bytes(b"self-updated")
        self.podman_log.unlink()
        self.out = self.tmp / "second"
        self.assert_failed(self.run_main(), "resources/obsidian.asar")
        self.assertEqual(self.podman_calls(), [])

    def test_failed_download_fails(self):
        (self.cache / f"obsidian-{VERSION}.tar.gz").unlink()
        self.assert_failed(self.run_main(), "download")

    def test_container_failure_fails(self):
        self.assert_failed(self.run_main(FAKE_MODE="crash"), "status 3")

    def test_missing_document_fails(self):
        self.assert_failed(self.run_main(FAKE_MODE="missing"), "a.md")

    def test_empty_document_fails(self):
        self.assert_failed(self.run_main(FAKE_MODE="empty"), "a.md")

    def test_wrong_app_version_fails(self):
        self.assert_failed(self.run_main(FAKE_APP="9.9.10"), "9.9.10")

    def test_wrong_installer_version_fails(self):
        self.assert_failed(self.run_main(FAKE_VERSION="9.9.8", FAKE_APP=VERSION), "9.9.8")

    def test_timeout_fails_and_removes_the_container(self):
        grace, capture.GRACE_SECONDS = capture.GRACE_SECONDS, 0
        self.addCleanup(setattr, capture, "GRACE_SECONDS", grace)
        started = time.monotonic()
        self.assert_failed(self.run_main("--timeout", "1", FAKE_MODE="hang"), "timed out")
        self.assertLess(time.monotonic() - started, 10)
        self.assertEqual(self.podman_calls()[-1][0], "rm")

    def test_terminated_run_cleans_up(self):
        script = (f"import sys, json; sys.path.insert(0, {str(HERE)!r}); import capture\n"
                  f"sys.exit(capture.main(sys.argv[1:], json.loads({json.dumps(self.pins)!r})))")
        child = subprocess.Popen(
            [sys.executable, "-c", script, "--out", str(self.out), "--vault", str(self.vault), "a.md"],
            env={**os.environ, "FAKE_MODE": "hang"}, stderr=subprocess.DEVNULL)
        deadline = time.monotonic() + 10
        while not any(c[0] == "run" for c in self.podman_calls()) and time.monotonic() < deadline:
            time.sleep(0.05)
        child.send_signal(signal.SIGTERM)
        self.assertNotEqual(child.wait(timeout=10), 0)
        self.assertEqual(self.podman_calls()[-1][0], "rm")
        self.assertEqual(list(self.cache.glob("run-*")), [])

    def test_bad_documents_are_refused(self):
        for doc in ("nope.md", "../a.md", "/etc/hostname", ".obsidian/app.json"):
            with self.subTest(doc=doc):
                self.assert_failed(self.run_main(docs=(doc,)), doc)
        self.assertEqual(self.podman_calls(), [])

    def test_existing_output_is_never_overwritten(self):
        self.out.mkdir()
        (self.out / "keep").write_text("mine")
        code, stderr = self.run_main()
        self.assertNotEqual(code, 0)
        self.assertIn("not empty", stderr)
        self.assertEqual([p.name for p in self.out.iterdir()], ["keep"])


class ShippedFilesTest(unittest.TestCase):
    def test_default_documents_are_the_fixtures_with_golden_html(self):
        golden = {p.stem for p in (capture.FIXTURE_VAULT / "golden-html").glob("*.html")}
        documents = capture.default_documents()
        self.assertEqual(len(documents), 20)
        self.assertEqual({pathlib.Path(d).stem for d in documents}, golden)
        for document in documents:
            self.assertTrue((capture.FIXTURE_VAULT / document).is_file(), document)


if __name__ == "__main__":
    unittest.main()
