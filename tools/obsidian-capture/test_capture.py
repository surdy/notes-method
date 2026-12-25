"""Tests for everything that does not need Obsidian: python3 -m unittest discover tools/obsidian-capture

`podman` is replaced by a stub on PATH, so these run in a few seconds with no
network, no image and no Obsidian download.
"""

import contextlib
import copy
import fcntl
import hashlib
import io
import json
import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import capture  # noqa: E402
import driver  # noqa: E402

VERSION = "9.9.9"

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

        files = {"obsidian": b"exe", "resources.pak": b"pak", "resources/obsidian.asar": b"payload"}
        tarball = self.cache / f"obsidian-{VERSION}.tar.gz"
        with tarfile.open(tarball, "w:gz") as tar:
            for name, data in files.items():
                info = tarfile.TarInfo(f"obsidian-{VERSION}/{name}")
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
        tree = [["obsidian", "file", sha256(b"exe")], ["resources", "directory"],
                ["resources.pak", "file", sha256(b"pak")],
                ["resources/obsidian.asar", "file", sha256(b"payload")]]
        self.pins = {
            "version": VERSION,
            "installer": {"url": "http://127.0.0.1:9/unreachable", "sha256": sha256(tarball.read_bytes())},
            "unpacked": {"sha256": sha256(json.dumps(tree).encode())},
        }

        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        (bin_dir / "podman").write_text(f'#!/bin/sh\nexec {sys.executable} {HERE}/fake_podman.py "$@"\n')
        (bin_dir / "podman").chmod(0o755)
        self.podman_log = self.tmp / "podman.log"
        self.env = {
            "PATH": f"{bin_dir}:{os.environ['PATH']}",
            "FAKE_LOG": str(self.podman_log),
            "FAKE_VERSION": VERSION,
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
            code = capture.main(["--out", str(self.out), "--vault", str(self.vault), "--jobs=2", "--reading-view=0", *extra, *docs], self.pins)
        return code, stderr.getvalue()

    def assert_failed(self, result, message):
        code, stderr = result
        self.assertNotEqual(code, 0)
        self.assertIn(message, stderr)
        self.assertFalse(self.out.exists(), "a failed run must not leave output that looks like a capture")
        self.assertEqual(list(self.cache.glob("run-*")), [], "work directory left behind")

    def vault_seen_by_obsidian(self):
        return json.loads(pathlib.Path(str(self.podman_log) + ".vault").read_text())

    def spawn(self, *docs, stderr=subprocess.DEVNULL, **env):
        """Run capture.py's main in its own process, for tests that need signals or locks."""
        script = (f"import sys, json; sys.path.insert(0, {str(HERE)!r}); import capture\n"
                  f"sys.exit(capture.main(sys.argv[1:], json.loads({json.dumps(self.pins)!r})))")
        child = subprocess.Popen(
            [sys.executable, "-c", script, "--out", str(self.out), "--vault", str(self.vault), "--jobs=2", *docs],
            env={**os.environ, **env}, stdout=subprocess.DEVNULL, stderr=stderr, text=True)
        self.addCleanup(lambda: (child.kill(), child.wait()))
        return child

    def wait_for_container(self, of_another_run_than="no such run"):
        deadline = time.monotonic() + 10
        while not any(c[0] == "run" and of_another_run_than not in str(c) for c in self.podman_calls()):
            self.assertLess(time.monotonic(), deadline, "podman run was never called")
            time.sleep(0.05)

    def record(self):
        return json.loads((self.out / "capture.json").read_text())

    def files(self):
        return sorted(p.relative_to(self.out).as_posix() for p in self.out.rglob("*") if p.is_file())

    def turns(self):
        """What Obsidian was asked to capture, in no particular order."""
        return [json.loads(line) for line in pathlib.Path(str(self.podman_log) + ".turns").read_text().splitlines()]

    def podman_calls(self):
        if not self.podman_log.exists():
            return []
        return [json.loads(line) for line in self.podman_log.read_text().splitlines()]

    def test_success_writes_html_and_record(self):
        code, stderr = self.run_main()
        self.assertEqual(code, 0, stderr)
        self.assertEqual((self.out / "html/strict-off/Sub/b c.html").read_text(), "<p>Sub/b c.md strict=False")
        self.assertEqual((self.out / "html/strict-on/Sub/b c.html").read_text(), "<p>Sub/b c.md strict=True")
        self.assertEqual(self.files(), ["capture.json", *(f"html/strict-{s}/{d}.html"
                                                          for s in ("off", "on") for d in ("Sub/b c", "a")),
                                        "metadata/Sub/b c.json", "metadata/a.json"])
        record = self.record()
        self.assertEqual(record["obsidian"]["app"], VERSION)
        self.assertEqual([d["path"] for d in record["documents"]], ["a.md", "Sub/b c.md"])
        self.assertEqual(record["documents"][1]["captures"],
                         {"html/strict-off": {"empty": False, "ignored": []},
                          "html/strict-on": {"empty": False, "ignored": []}, "metadata": {}})
        self.assertEqual(record["rejected"], [])
        self.assertNotIn(str(self.tmp), (self.out / "capture.json").read_text())

    def test_a_folder_is_enough(self):
        (self.vault / "new.md").write_text("new")
        (self.vault / "picture.png").write_text("not a document")
        (self.vault / ".trash").mkdir()
        (self.vault / ".trash/old.md").write_text("deleted")
        self.assertEqual(self.run_main(docs=())[0], 0)
        self.assertEqual([d["path"] for d in self.record()["documents"]], ["Sub/b c.md", "a.md", "new.md"])

    def test_a_folder_without_documents_is_refused(self):
        self.vault = self.tmp / "none"
        self.vault.mkdir()
        self.assert_failed(self.run_main(docs=()), "no Markdown files")

    def test_a_document_that_would_be_overlooked_is_refused(self):
        (self.vault / "UPPER.MD").write_text("x")
        self.assert_failed(self.run_main(docs=()), "UPPER.MD")

    def test_each_document_is_captured_twice_with_each_setting(self):
        self.run_main()
        for document in ("a.md", "Sub/b c.md"):
            asked = sorted((t["settings"]["strictLineBreaks"], t["round"], t["seed"])
                           for t in self.turns() if t.get("document") == document)
            self.assertEqual(asked, [(strict, number, capture.SEEDS[number])
                                     for strict in (False, True) for number in ("1", "2")])
        self.assertEqual(len(set(capture.SEEDS.values())), 2)

    def test_the_vault_id_is_ignored_kept_and_recorded(self):
        code, stderr = self.run_main()
        self.assertEqual(code, 0, stderr)
        captures = {d["path"]: d["captures"] for d in self.record()["documents"]}
        for name in ("html/strict-off", "html/strict-on"):
            described = captures["a.md"][name]
            self.assertIn(f"app://{described['vault_id']}/vault/pic.png", (self.out / name / "a.html").read_text())
        self.assertNotIn("vault_id", captures["Sub/b c.md"]["html/strict-off"])

    def test_launches_in_a_row_are_for_different_documents(self):
        """Or it would take long to notice that none of them works."""
        self.run_main("--jobs=1", "--reading-view=2")
        documents = [turn["document"] for turn in self.turns() if turn["capture"].startswith("html/")]
        self.assertEqual(documents, ["a.md", "Sub/b c.md"] * 4)

    def test_the_first_of_the_two_captures_is_saved(self):
        self.run_main("--reading-view=2")
        captures = next(d["captures"] for d in self.record()["documents"] if d["path"] == "a.md")
        for name in ("html/strict-off", "html/strict-on", "reading-view"):
            self.assertEqual(captures[name]["vault_id"][-1], "1")
            self.assertIn(captures[name]["vault_id"], (self.out / name / "a.html").read_text())

    def test_what_the_comparison_ignored_is_recorded(self):
        self.run_main("--reading-view=2")
        captures = {d["path"]: d["captures"] for d in self.record()["documents"]}
        ids = ["vault-id", "footnote-ids", "sankey-ids", "pdf-canvas-height", "pdf-page-attribute-order"]
        self.assertEqual(captures["a.md"]["html/strict-on"]["ignored"], ids)
        self.assertEqual(captures["a.md"]["reading-view"]["ignored"], [*ids, "reading-view-height"])
        self.assertEqual(captures["Sub/b c.md"]["html/strict-on"]["ignored"], [])

    def test_pdfs_that_the_plugin_opened_are_recorded(self):
        self.run_main()
        captures = {d["path"]: d["captures"]["html/strict-on"] for d in self.record()["documents"]}
        self.assertEqual(captures["a.md"]["opened_pdfs"], ["Sub/x.pdf"])
        self.assertNotIn("opened_pdfs", captures["Sub/b c.md"])

    def test_diagram_sources_are_recorded(self):
        code, stderr = self.run_main("--reading-view=2", FAKE_MODE="diagrams")
        self.assertEqual(code, 0, stderr)
        captures = {d["path"]: d["captures"] for d in self.record()["documents"]}
        for name in ("html/strict-off", "html/strict-on", "reading-view"):
            self.assertEqual(captures["a.md"][name]["mermaid"], ["A-->B\n", "é", None])
            self.assertNotIn("mermaid", captures["Sub/b c.md"][name])

    def test_diagrams_without_a_certain_source_are_rejected(self):
        for mode, reason in (("diagram-lost", "the page has 3 diagrams, but 2 sources"), ("diagram-unstable", "unstable: ")):
            with self.subTest(mode):
                self.out = self.tmp / mode
                code, stderr = self.run_main(FAKE_MODE=mode)
                self.assertEqual(code, capture.EXIT_REJECTED)
                self.assertIn(f"rejected a.md (html/strict-off): {reason}", stderr)
                self.assertEqual([d["path"] for d in self.record()["documents"]], ["Sub/b c.md"])

    def test_every_published_file_is_hashed(self):
        for mode in ("ok", "unstable"):
            with self.subTest(mode):
                self.out = self.tmp / mode
                self.run_main("--reading-view=1", FAKE_MODE=mode)
                expected = {name: sha256((self.out / name).read_bytes())
                            for name in self.files() if name != "capture.json"}
                self.assertEqual(self.record()["files"], expected)
                self.assertEqual(any(name.startswith("rejected/") for name in expected), mode == "unstable")

    def test_unstable_documents_are_rejected_and_the_rest_is_kept(self):
        for mode in ("unstable", "unstable-id", "unstable-suffix", "unstable-height", "unstable-canvas", "unstable-page"):
            with self.subTest(mode):
                self.out = self.tmp / mode
                code, stderr = self.run_main(FAKE_MODE=mode)
                self.assertEqual(code, capture.EXIT_REJECTED)
                self.assertIn("rejected a.md (html/strict-off): unstable", stderr)
                self.assertIn("INCOMPLETE: 2 captures were rejected", stderr)
                record = self.record()
                self.assertEqual([d["path"] for d in record["documents"]], ["Sub/b c.md"])
                self.assertEqual([(r["path"], r["capture"]) for r in record["rejected"]],
                                 [("a.md", "html/strict-off"), ("a.md", "html/strict-on")])
                self.assertEqual(self.files(), [
                    "capture.json", "html/strict-off/Sub/b c.html", "html/strict-on/Sub/b c.html",
                    "metadata/Sub/b c.json",
                    *(f"rejected/{n}/html/strict-{s}/a.html" for n in "12" for s in ("off", "on"))])

    def test_a_document_that_fails_even_once_is_rejected(self):
        for mode in ("error", "error-once"):
            with self.subTest(mode):
                self.out = self.tmp / mode
                code, stderr = self.run_main(FAKE_MODE=mode)
                self.assertEqual(code, capture.EXIT_REJECTED)
                self.assertIn("rejected a.md (html/strict-off): it broke", stderr)
                self.assertEqual([d["path"] for d in self.record()["documents"]], ["Sub/b c.md"])

    def test_metadata_is_captured_once_with_each_setting(self):
        self.run_main()
        turns = sorted((t["round"], t["settings"]["strictLineBreaks"]) for t in self.turns() if t["capture"] == "metadata")
        self.assertEqual(turns, [("1", False), ("2", True)])

    def test_metadata_that_cannot_be_trusted_rejects_the_document(self):
        for mode, reason in (("metadata-unstable", "unstable"), ("metadata-error", "odd value")):
            with self.subTest(mode):
                self.out = self.tmp / mode
                code, stderr = self.run_main(FAKE_MODE=mode)
                self.assertEqual(code, capture.EXIT_REJECTED)
                self.assertIn(f"rejected a.md (metadata): {reason}", stderr)
                self.assertEqual([f for f in self.files() if "rejected" not in f], [
                    "capture.json", "html/strict-off/Sub/b c.html", "html/strict-on/Sub/b c.html",
                    "metadata/Sub/b c.json"])

    def test_missing_metadata_fails(self):
        self.assert_failed(self.run_main(FAKE_MODE="metadata-missing"), "a.md: no metadata")

    def test_metadata_covers_only_the_requested_documents(self):
        self.assertEqual(self.run_main(docs=("a.md",))[0], 0)
        self.assertEqual([f for f in self.files() if "metadata" in f], ["metadata/a.json"])

    def test_a_sample_is_also_captured_from_reading_view(self):
        for i in range(8):
            (self.vault / f"n{i}.md").write_text("n")
        samples = []
        for name in ("one", "two"):
            self.out = self.tmp / name
            self.assertEqual(self.run_main("--reading-view=3", docs=())[0], 0)
            samples.append([f for f in self.files() if f.startswith("reading-view/")])
            # Which documents are sampled may not depend on what else there is, or a
            # growing corpus would replace the sample each time.
            for i in range(4):
                (self.vault / f"0{i}.md").write_text("sorts first")
        self.assertEqual(len(samples[0]), 3)
        self.assertGreaterEqual(len(set(samples[0]) & set(samples[1])), 2)
        sampled = [d["path"] for d in self.record()["documents"] if "reading-view" in d["captures"]]
        self.assertEqual(sorted(f"reading-view/{pathlib.PurePath(d).with_suffix('.html')}" for d in sampled), samples[1])
        turns = [t for t in self.turns() if t["capture"] == "reading-view"]
        self.assertEqual({t["settings"]["strictLineBreaks"] for t in turns}, {False})
        self.assertEqual(sorted(t["round"] for t in turns), ["1"] * 6 + ["2"] * 6)

    def test_reading_view_problems_are_reported_but_do_not_reject_the_document(self):
        code, stderr = self.run_main("--reading-view=2", FAKE_MODE="reading-view-error")
        self.assertEqual(code, capture.EXIT_REJECTED)
        self.assertIn("rejected a.md (reading-view): it broke", stderr)
        self.assertEqual([(d["path"], len(d["captures"])) for d in self.record()["documents"]],
                         [("a.md", 3), ("Sub/b c.md", 4)])

    def test_a_run_that_rejects_everything_fails(self):
        self.assert_failed(self.run_main(FAKE_MODE="all-error"), "every document was rejected")

    def test_a_setting_that_did_not_take_effect_fails(self):
        for mode in ("setting-ignored", "setting-late", "setting-lost"):
            with self.subTest(mode):
                self.assert_failed(self.run_main(FAKE_MODE=mode), "did not apply strictLineBreaks=true")

    def test_workers_that_disagree_about_the_environment_fail(self):
        self.assert_failed(self.run_main(FAKE_MODE="environment"), "environment changed")

    def test_the_first_failure_stops_every_container(self):
        started = time.monotonic()
        self.assert_failed(self.run_main(FAKE_MODE="crash-one"), "status 3")
        self.assertLess(time.monotonic() - started, 10)
        self.assertEqual(self.podman_calls()[-1][0], "rm")
        self.assertEqual(len([a for a in self.podman_calls()[-1] if a.startswith("notesmith-capture-")]), 2)

    def test_jobs_limits_the_containers_and_does_not_change_the_output(self):
        seen = []
        for jobs in (1, 3, 50):
            with self.subTest(jobs):
                self.podman_log.unlink(missing_ok=True)
                self.out = self.tmp / f"jobs{jobs}"
                self.assertEqual(self.run_main(f"--jobs={jobs}", docs=["Sub/b c.md"])[0], 0)
                # There are 4 launches for the document and 2 for metadata, so no use for more containers.
                self.assertEqual(sum(c[0] == "run" for c in self.podman_calls()), min(jobs, 6))
                seen.append({name: (self.out / name).read_bytes() for name in self.files()})
        self.assertEqual(seen[0], seen[1])
        self.assertEqual(seen[0], seen[2])

    def test_corpus_hash_covers_every_visible_file(self):
        def corpus_hash(name):
            self.out = self.tmp / name
            self.assertEqual(self.run_main(docs=("a.md",))[0], 0)
            return self.record()["corpus_sha256"]

        original = corpus_hash("original")
        (self.vault / ".obsidian/app.json").write_text("changed")
        (self.vault / "Empty/Nested").mkdir(parents=True)  # git does not carry it
        self.assertEqual(corpus_hash("unchanged"), original)
        # b c.md is not captured here, but a.md could embed it.
        for name in ("a.md", "Sub/b c.md", "picture.png"):
            with self.subTest(name):
                before = corpus_hash(f"before {name[-4:]}")
                (self.vault / name).write_text("changed")
                self.assertNotEqual(corpus_hash(f"after {name[-4:]}"), before)

        before = corpus_hash("before renaming")
        (self.vault / "picture.png").rename(self.vault / "renamed.png")
        self.assertNotEqual(corpus_hash("after renaming"), before)

    def test_notes_whose_output_would_collide_are_refused(self):
        for folder in ("a.html", "a.json", "Sub/b c.html"):
            with self.subTest(folder):
                (self.vault / folder).mkdir()
                (self.vault / folder / "y.md").write_text("y")
                self.assert_failed(self.run_main(docs=("a.md",)), f"needs a file and a folder named {folder}, rename")
                shutil.rmtree(self.vault / folder)
        self.assertEqual(self.podman_calls(), [])

    def test_file_names_that_are_not_utf8_are_refused(self):
        bad = os.fsencode(self.vault) + b"/caf\xe9.md"
        with open(bad, "w"):
            pass
        self.assert_failed(self.run_main(), "caf\\xe9.md")

    def test_documents_can_be_named_in_other_ways(self):
        self.assertEqual(self.run_main(docs=("./a.md", "a.md", "Sub//b c.md"))[0], 0)
        self.assertEqual([d["path"] for d in self.record()["documents"]], ["a.md", "Sub/b c.md"])

    def test_documents_are_looked_up_in_the_copy(self):
        copytree = shutil.copytree

        def copy_and_delete(source, *args, **options):
            copytree(source, *args, **options)
            # It calls itself for every folder in there, and a.md may not be copied yet.
            if pathlib.Path(source) == self.vault:
                (self.vault / "a.md").unlink()

        with mock.patch("shutil.copytree", copy_and_delete):
            code, stderr = self.run_main()
        self.assertEqual(code, 0, stderr)

    def test_the_driver_is_told_the_limit_for_each_launch(self):
        with mock.patch.object(capture, "LAUNCH_SECONDS", 7):
            self.run_main()
        self.assertEqual(json.loads(pathlib.Path(str(self.podman_log) + ".job").read_text())["launch_seconds"], 7)

    def test_every_launch_may_take_as_long_as_it_is_allowed_to(self):
        self.assertGreaterEqual(capture.default_timeout(100), 100 * capture.LAUNCH_SECONDS)

    def test_record_identifies_obsidian_the_tool_and_the_environment(self):
        self.run_main()
        record = json.loads((self.out / "capture.json").read_text())
        self.assertEqual(record["obsidian"]["unpacked_sha256"], self.pins["unpacked"]["sha256"])
        for name in ("capture.py", "driver.py", "plugin/main.js", "plugin/manifest.json", "Containerfile"):
            self.assertEqual(record["tool_sha256"][name], sha256((HERE / name).read_bytes()), name)
        self.assertEqual(record["environment"]["render_width"], 700)
        self.assertEqual(record["environment"]["file_mtime"], capture.FIXED_MTIME)
        self.assertEqual(record["settings"], {"strict-off": {"strictLineBreaks": False},
                                              "strict-on": {"strictLineBreaks": True}})
        # The tarball is not looked at once it is unpacked, so a capture must not vouch for it.
        self.assertNotIn(self.pins["installer"]["sha256"], json.dumps(record))

    def test_obsidian_and_the_system_are_read_only(self):
        self.run_main()
        run = next(c for c in self.podman_calls() if c[0] == "run")
        self.assertIn("--read-only", run)
        self.assertIn(f"{self.cache}/obsidian-{VERSION}:/opt/obsidian:ro,z", run)
        self.assertTrue(any(a.endswith(":/job:ro,z") for a in run))

    def test_vault_copy_has_only_our_settings_and_a_fixed_time(self):
        (self.vault / ".obsidian/community-plugins.json").write_text('["theirs"]')
        (self.vault / "Sub/.obsidian").mkdir()
        self.run_main()
        seen = self.vault_seen_by_obsidian()
        self.assertNotIn(".obsidian/app.json", seen)  # driver.py writes ours
        self.assertEqual(json.loads(seen[".obsidian/community-plugins.json"][1]), ["notesmith-capture"])
        self.assertNotIn("Sub/.obsidian", seen)
        self.assertIn("Sub/b c.md", seen)
        self.assertEqual({mtime for mtime, _ in seen.values()}, {capture.FIXED_MTIME})

    def test_made_notes_are_in_the_vault_but_are_no_documents(self):
        listed = json.dumps({"Sub/Bu\u0308.md": "one\r\ntwo", "New/c.md": ""})
        (self.vault / capture.MADE_NOTES).write_text(listed)
        self.assertEqual(self.run_main(docs=())[0], 0)
        seen = self.vault_seen_by_obsidian()
        self.assertIn("Sub/Bu\u0308.md", seen)
        self.assertEqual(seen["Sub/Bu\u0308.md"][0], capture.FIXED_MTIME)
        self.assertEqual(seen["New/c.md"][1], "")
        self.assertNotIn(capture.MADE_NOTES, seen)
        record = self.record()
        self.assertEqual([document["path"] for document in record["documents"]], ["Sub/b c.md", "a.md"])
        self.assertEqual(record["made_notes_sha256"], sha256(listed.encode()))
        self.assertFalse((self.vault / "New").exists())
        with_notes = record["corpus_sha256"]
        (self.vault / capture.MADE_NOTES).unlink()
        self.out = self.tmp / "without"
        self.assertEqual(self.run_main()[0], 0)
        self.assertEqual(self.record()["corpus_sha256"], with_notes)
        self.assertNotIn("made_notes_sha256", self.record())

    def test_made_notes_that_cannot_be_made_are_refused(self):
        for listed, message in (("{", "Expecting"), ("[]", "items"), ('{"x.txt": ""}', "must be"), ('{"x.md": 1}', "must be"),
                                ('{"../x.md": ""}', "must be"), ('{"/x.md": ""}', "must be"), ('{".x/y.md": ""}', "must be"),
                                ('{"a.md": ""}', "'a.md' is there already")):
            with self.subTest(listed):
                (self.vault / capture.MADE_NOTES).write_text(listed)
                self.assert_failed(self.run_main(), message)
        self.assertNotIn("run", [call[0] for call in self.podman_calls()])

    def test_other_architectures_are_refused(self):
        with mock.patch("platform.machine", return_value="aarch64"):
            self.assert_failed(self.run_main(), "aarch64")

    def test_setup_waits_for_another_setup(self):
        with (self.cache / "setup.lock").open("w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            child = self.spawn("a.md")
            time.sleep(0.7)
            self.assertEqual(self.podman_calls(), [])
            self.assertIsNone(child.poll())
        self.assertEqual(child.wait(timeout=10), 0)

    def test_container_has_no_network_and_a_private_name(self):
        self.run_main()
        run = next(c for c in self.podman_calls() if c[0] == "run")
        self.assertIn("--network=none", run)
        self.assertIn("--http-proxy=false", run)
        self.assertIn("--ulimit=core=1:1", run)
        name = next(a for a in run if a.startswith("--name="))
        self.assertIn(name.split("=")[1], self.podman_calls()[-1])
        self.assertEqual(self.podman_calls()[-1][:4], ["rm", "--force", "--time=0", "--ignore"])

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
        self.assert_failed(self.run_main(), "sha256")
        self.assertEqual(self.podman_calls(), [])

    def test_any_change_to_the_unpacked_files_is_refused(self):
        self.assertEqual(self.run_main()[0], 0)
        app = self.cache / f"obsidian-{VERSION}"
        pak = app / "resources.pak"
        changes = {
            "contents": (lambda: pak.write_bytes(b"pak!"), lambda: pak.write_bytes(b"pak")),
            "executable bit": (lambda: pak.chmod(0o755), lambda: pak.chmod(0o644)),
            "extra file": (lambda: (app / "extra").touch(), lambda: (app / "extra").unlink()),
            "extra folder": (lambda: (app / "extra").mkdir(), lambda: (app / "extra").rmdir()),
            "link": (lambda: (pak.unlink(), pak.symlink_to("obsidian")),
                     lambda: (pak.unlink(), pak.write_bytes(b"pak"))),
        }
        self.out = self.tmp / "second"
        for name, (change, undo) in changes.items():
            with self.subTest(name):
                change()
                self.assert_failed(self.run_main(), "sha256")
                undo()
        self.assertEqual(self.run_main()[0], 0)

    def test_failed_download_fails(self):
        (self.cache / f"obsidian-{VERSION}.tar.gz").unlink()
        self.assert_failed(self.run_main(), "download")

    def test_container_failure_fails(self):
        self.assert_failed(self.run_main(FAKE_MODE="crash"), "status 3")

    def test_the_last_line_says_why_the_container_failed(self):
        result = self.run_main(FAKE_MODE="crash-explained")
        self.assert_failed(result, "")
        self.assertEqual(result[1].splitlines()[-1], "capture failed: a.html: Error: it broke")

    def test_missing_document_fails(self):
        self.assert_failed(self.run_main(FAKE_MODE="missing"), "a.md")

    def test_document_the_plugin_did_not_report_fails(self):
        self.assert_failed(self.run_main(FAKE_MODE="unreported"), "no report on")

    def test_output_lost_after_a_non_empty_render_fails(self):
        self.assert_failed(self.run_main(FAKE_MODE="lost"), "a.md")

    def test_completed_empty_render_is_recorded_as_empty(self):
        code, stderr = self.run_main(FAKE_MODE="empty")
        self.assertEqual(code, 0, stderr)
        record = json.loads((self.out / "capture.json").read_text())
        self.assertEqual([d["captures"]["html/strict-on"]["empty"] for d in record["documents"]], [True, False])
        self.assertEqual((self.out / "html/strict-on/a.html").read_text(), "")

    def test_empty_fixture_fails(self):
        os.environ["FAKE_MODE"] = "empty"
        (self.tmp / "fixtures").mkdir()
        shutil.copy(self.vault / "a.md", self.tmp / "fixtures")
        stderr = io.StringIO()
        with (contextlib.redirect_stderr(stderr), mock.patch.object(capture, "FIXTURE_VAULT", self.tmp / "fixtures"),
              mock.patch.object(capture, "default_documents", return_value=["a.md"])):
            code = capture.main(["--out", str(self.out)], self.pins)
        self.assert_failed((code, stderr.getvalue()), "rendered to nothing")

    def test_links_in_the_vault_are_refused(self):
        outside = self.tmp / "private.md"
        outside.write_text("private")
        for target in (outside, self.tmp, "a.md", "dangling"):
            with self.subTest(target=target):
                link = self.vault / "Sub/link.md"
                link.symlink_to(target)
                self.assert_failed(self.run_main(), "Sub/link.md: symbolic links")
                link.unlink()
        self.assertEqual(self.podman_calls(), [])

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
        for number in (signal.SIGTERM, signal.SIGHUP):
            with self.subTest(number):
                self.podman_log.unlink(missing_ok=True)
                child = self.spawn("a.md", FAKE_MODE="hang")
                self.wait_for_container()
                child.send_signal(number)
                self.assertEqual(child.wait(timeout=10), 128 + number)
                self.assertEqual(self.podman_calls()[-1][0], "rm")
                self.assertEqual(list(self.cache.glob("run-*")), [])

    def test_leftovers_of_killed_runs_are_removed_but_live_runs_are_not(self):
        killed = self.spawn("a.md", FAKE_MODE="hang")
        self.wait_for_container()
        stale, = self.cache.glob("run-*")
        killed.kill()
        killed.wait()
        self.spawn("a.md", FAKE_MODE="hang")
        # A second container of the killed run may still be starting, as nothing stopped it.
        self.wait_for_container(of_another_run_than=stale.name[4:])
        live, = self.cache.glob("run-*")
        self.assertNotEqual(live, stale)
        (self.cache / "run-unpack-abcd_123").mkdir()

        self.out = self.tmp / "second"
        self.assertEqual(self.run_main()[0], 0)
        self.assertEqual(list(self.cache.glob("run-*")), [live])
        removed = [c[-1] for c in self.podman_calls() if c[0] == "rm"]
        self.assertIn(f"notesmith-capture-{stale.name[4:]}-worker-1", removed)
        self.assertNotIn(live.name[4:], str(removed))

    def test_other_files_in_the_cache_folder_are_left_alone(self):
        (self.cache / "run-my-experiments").mkdir()
        (self.cache / "run-my-experiments/data.txt").write_text("mine")
        (self.cache / "run-notes.txt").write_text("mine")
        code, stderr = self.run_main()
        self.assertEqual(code, 0, stderr)
        self.assertEqual((self.cache / "run-my-experiments/data.txt").read_text(), "mine")
        self.assertEqual((self.cache / "run-notes.txt").read_text(), "mine")
        self.assertNotIn("my-experiments", self.podman_log.read_text())

    def results(self):
        """The launches of which the work folder has the results."""
        return sorted(int(path.name) for path in (self.tmp / "work/results").glob("[0-9]*") if path.name.isdecimal())

    def wait_for_results(self, count):
        deadline = time.monotonic() + 30
        while len(self.results()) < count:
            self.assertLess(time.monotonic(), deadline, "too few results")
            time.sleep(0.02)

    def contents(self):
        """The files of the capture, without the ids that are new in each launch."""
        def fixed(text):
            text = re.sub(r"[0-9a-f]{32}[12]|(?<=-)[0-9a-f]{16}|(?<=pele-)[0-9a-f]{5}", "ID", text)
            return re.sub(r'height="[0-9]+"|height: [0-9.]+%|min-height: [0-9]+px', "HEIGHT", text)

        contents = {name: fixed((self.out / name).read_text()) for name in self.files()}
        contents["capture.json"] = {**json.loads(contents["capture.json"]), "files": self.record()["files"].keys()}
        return contents

    def test_a_run_can_be_paused_and_go_on(self):
        for i in range(4):
            (self.vault / f"n{i}.md").write_text("n")
        for mode, status in (("ok", 0), ("unstable", 3), ("error-once", 3), ("metadata-error", 3)):
            with self.subTest(mode):
                self.out = self.tmp / f"{mode} at once"
                self.assertEqual(self.run_main("--reading-view=2", docs=(), FAKE_MODE=mode)[0], status)
                at_once = self.contents()
                self.out = self.tmp / f"{mode} with pauses"
                work = ["--work", str(self.tmp / "work"), "--reading-view=2"]
                pathlib.Path(str(self.podman_log) + ".turns").unlink()
                for more, done in ([], 6), (["--resume"], 12):
                    run = self.spawn(*work, *more, FAKE_WAIT_AT="3", stderr=subprocess.PIPE)
                    self.wait_for_results(done)
                    run.send_signal(signal.SIGUSR1)
                    _, stderr = run.communicate(timeout=10)
                    self.assertEqual(run.returncode, capture.EXIT_PAUSED, stderr)
                    self.assertIn(f"paused: {done} of 30 launches are done", stderr)
                    self.assertFalse(self.out.exists())
                    self.assertEqual(list(self.cache.glob("run-*")), [])
                # Another number of jobs is fine.
                code, stderr = self.run_main(*work, "--resume", "--jobs=3", docs=())
                self.assertEqual(code, status, stderr)
                self.assertIn(f"(30 launches, 12 of them before, 3 at a time)", stderr)
                self.assertEqual(self.contents(), at_once)
                self.assertFalse((self.tmp / "work").exists())

    def test_what_was_done_when_a_run_died_is_not_done_again(self):
        work = ["--work", str(self.tmp / "work")]
        self.assert_failed(self.run_main(*work, FAKE_CRASH_AT="2"), "status 3")
        done = self.results()
        self.assertTrue(0 < len(done) <= 4, done)
        killed = self.spawn(*work, "--reading-view=0", "--resume", "a.md", "Sub/b c.md", FAKE_CRASH_AT="-1", FAKE_WAIT_AT="1")
        self.wait_for_results(len(done) + 2)
        killed.kill()
        killed.wait()
        done = self.results()
        log = pathlib.Path(str(self.podman_log) + ".turns")
        log.unlink()
        code, stderr = self.run_main(*work, "--resume", FAKE_CRASH_AT="-1")
        self.assertEqual(code, 0, stderr)
        self.assertEqual(len(self.turns()), 10 - len(done))
        self.assertEqual(len(self.files()), 7)

    def stopped(self, *arguments):
        """The options to go on with a run of which some is done."""
        work = ["--work", str(self.tmp / "work"), *arguments]
        self.assert_failed(self.run_main(*work, FAKE_CRASH_AT="3"), "status 3")
        os.environ["FAKE_CRASH_AT"] = "-1"
        return [*work, "--resume"]

    def test_only_the_same_run_can_go_on(self):
        resume = self.stopped()
        done = self.results()
        self.podman_log.unlink()
        note = self.vault / "Sub/b c.md"

        def differs(what, *extra, **options):
            with self.subTest(what):
                self.assert_failed(self.run_main(*resume, *extra, **options), f"not the same as then: {what}")

        note.write_text("changed")
        differs("vault")
        note.write_text("b")
        (self.vault / "empty").mkdir()
        differs("vault")
        (self.vault / "empty").rmdir()
        (self.vault / capture.MADE_NOTES).write_text("{}")
        differs("vault")
        (self.vault / capture.MADE_NOTES).unlink()
        differs("documents", docs=("a.md",))
        differs("Reading view", "--reading-view=1")
        with mock.patch.object(capture, "tool_hashes", return_value={}):
            differs("tool")
        with mock.patch.object(capture, "ensure_obsidian"), mock.patch.dict(self.pins, unpacked={"sha256": "other"}):
            differs("Obsidian")
        self.assertNotIn("run", [call[0] for call in self.podman_calls()])
        self.assertEqual(self.results(), done)
        self.assertEqual(self.run_main(*resume)[0], 0)

    def test_a_run_in_another_environment_cannot_go_on(self):
        resume = self.stopped()
        done = self.results()
        self.assert_failed(self.run_main(*resume, "--jobs=1", FAKE_MODE="environment"), "environment changed")
        self.assertEqual(self.results(), done)

    def test_damaged_results_are_made_again(self):
        resume = self.stopped("--jobs=1")
        at = self.tmp / "work/results"
        self.assertEqual(self.results(), [0, 1, 2])
        (at / "0/out/page/a.json").write_text("")
        (at / "1/record.json").write_text('{"outcome"')
        (at / "2").rename(at / "2.partial")
        log = pathlib.Path(str(self.podman_log) + ".turns")
        log.unlink()
        self.assertEqual(self.run_main(*resume)[0], 0)
        self.assertEqual(len(self.turns()), 10)
        self.assertEqual((self.out / "metadata/a.json").read_text(), "{}")

    def test_what_fails_the_run_is_not_kept(self):
        """Or it would fail each time the run goes on."""
        for mode in ("setting-ignored", "metadata-missing", "missing", "lost"):
            with self.subTest(mode):
                work = ["--work", str(self.tmp / "work")]
                self.assert_failed(self.run_main(*work, FAKE_MODE=mode), "")
                self.assertEqual(self.run_main(*work, "--resume", FAKE_MODE="ok")[0], 0)
                shutil.rmtree(self.out)

    def test_the_work_folder_is_never_overwritten(self):
        work = self.tmp / "work"
        work.mkdir()
        self.assert_failed(self.run_main("--work", str(work), "--resume"), "nothing to go on from")
        (work / "mine").touch()
        self.assert_failed(self.run_main("--work", str(work)), "Go on from there with --resume, or delete it")
        self.assert_failed(self.run_main("--work", str(work), "--resume"), "nothing to go on from")
        self.assertEqual([path.name for path in work.iterdir()], ["mine"])

    def test_the_work_folder_must_be_apart(self):
        """It is deleted in the end."""
        for folder in (self.out, self.out / "work", self.tmp, self.vault, self.vault / "work"):
            with self.subTest(folder):
                self.assert_failed(self.run_main("--work", str(folder)), "must be apart")
        self.assertEqual(self.podman_calls(), [])

    def test_only_the_owner_can_read_the_work_folder(self):
        umask = os.umask(0o022)
        self.addCleanup(os.umask, umask)
        self.stopped()
        self.assertEqual((self.tmp / "work").stat().st_mode & 0o777, 0o700)

    def test_the_folder_that_was_locked_is_the_one_deleted(self):
        """Even if --work is a link that someone changes meanwhile."""
        link, real, other = (self.tmp / name for name in ("link", "real", "other"))
        real.mkdir()
        other.mkdir()
        (other / "mine").touch()
        link.symlink_to(real)
        publish = capture.publish

        def publish_and_change(*arguments):
            publish(*arguments)
            link.unlink()
            link.symlink_to(other)

        with mock.patch.object(capture, "publish", publish_and_change):
            code, stderr = self.run_main("--work", str(link))
        self.assertEqual(code, 0, stderr)
        self.assertTrue((other / "mine").exists())
        self.assertFalse(real.exists())

    def test_a_work_folder_that_cannot_be_deleted_is_no_failure(self):
        rmtree = shutil.rmtree

        def refuse(path, *arguments, **options):
            if pathlib.Path(path) == self.tmp / "work":
                raise PermissionError("not allowed")
            rmtree(path, *arguments, **options)

        for mode, status in (("ok", 0), ("unstable", capture.EXIT_REJECTED)):
            with self.subTest(mode), mock.patch("shutil.rmtree", refuse):
                self.out = self.tmp / mode
                code, stderr = self.run_main("--work", str(self.tmp / "work"), FAKE_MODE=mode)
                self.assertEqual(code, status, stderr)
                self.assertRegex(stderr, "warning: .*/work is no longer needed, but could not be deleted: not allowed")
                self.assertTrue((self.out / "capture.json").exists())
            rmtree(self.tmp / "work")

    def test_other_files_among_the_results_do_not_stop_a_resume(self):
        resume = self.stopped()
        outside = self.tmp / "outside"
        outside.mkdir()
        (outside / "mine").touch()
        at = self.tmp / "work/results"
        (at / ".directory").write_text("left by a file manager")
        (at / "9").write_text("")
        (at / "link").symlink_to(outside)
        code, stderr = self.run_main(*resume)
        self.assertEqual(code, 0, stderr)
        self.assertTrue((outside / "mine").exists())

    def test_two_runs_cannot_share_a_work_folder(self):
        resume = self.stopped()
        with (self.tmp / "work/lock").open("w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.assert_failed(self.run_main(*resume), "another run uses")

    def test_a_pause_without_a_work_folder_is_ignored(self):
        run = self.spawn("a.md", "--reading-view=0", FAKE_SECONDS="1", stderr=subprocess.PIPE)
        self.wait_for_container()
        run.send_signal(signal.SIGUSR1)
        _, stderr = run.communicate(timeout=10)
        self.assertEqual(run.returncode, 0, stderr)
        self.assertEqual(stderr.count("cannot pause without --work"), 1)

    def test_progress_is_reported(self):
        with mock.patch.object(capture, "PROGRESS_SECONDS", 0.3):
            code, stderr = self.run_main(FAKE_SECONDS="0.2")
        self.assertEqual(code, 0, stderr)
        self.assertRegex(stderr, r"(?m)^[1-9] of 10 launches are done, about \d+ min left$")

    def test_numbers_that_are_too_small_are_usage_errors(self):
        for option, value in (("--timeout", "0"), ("--timeout", "-1"), ("--jobs", "0"),
                              ("--reading-view", "-1")):
            with self.subTest(option=option, value=value), self.assertRaises(SystemExit) as raised:
                self.run_main(option, value)
            self.assertEqual(raised.exception.code, 2)

    def test_driver_is_the_first_process(self):
        """It stops Obsidian by stopping every other process, and has to reap them."""
        self.run_main()
        self.assertIn("--init=false", next(c for c in self.podman_calls() if c[0] == "run"))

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


class DriverTest(unittest.TestCase):
    def test_any_interface_besides_loopback_is_refused(self):
        with mock.patch("socket.if_nameindex", return_value=[(1, "lo"), (2, "eth0")]):
            with self.assertRaisesRegex(driver.Failure, "eth0"):
                driver.require_no_network()
        with mock.patch("socket.if_nameindex", return_value=[(1, "lo")]):
            driver.require_no_network()

    def test_the_reason_for_a_failure_is_left_for_the_host(self):
        with (tempfile.TemporaryDirectory() as tmp, mock.patch.object(driver, "OUT", pathlib.Path(tmp)),
              mock.patch.object(driver, "LOG", pathlib.Path(tmp) / "no-log"),
              mock.patch.object(pathlib.Path, "read_text", return_value="{}"),
              mock.patch.object(driver, "run", side_effect=driver.Failure("because \ud83d")),
              contextlib.redirect_stderr(io.StringIO())):
            self.assertEqual(driver.main(), 1)
            self.assertEqual((pathlib.Path(tmp) / "failure.txt").read_bytes(), b"because \\ud83d")

    def launch(self, documents, begins=True, status=None, **job):
        """Run the driver with an Obsidian that starts on each document, unless told otherwise, and
        never finishes. With a `status` it has exited."""
        class Obsidian:
            def __init__(self):
                self.process = mock.Mock(returncode=status, poll=lambda: status)
                if begins:
                    (driver.OUT / "begun").touch()

            session = call = evaluate = lambda *_: "something"
            close = lambda _: None

        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = pathlib.Path(tmp.name)
        for name in ("out", "config", "vault-config"):
            (root / name).mkdir()
        turns = [{"document": document, "output": f"{i}.html", "settings": {}} for i, document in enumerate(documents)]
        # The real end_all_processes would end every process of this user.
        with mock.patch.multiple(driver, HOME=root / "home", PROFILE=root / "home/profile", OUT=root / "out",
                                 CONFIG=root / "config", VAULT_CONFIG=root / "vault-config",
                                 Obsidian=Obsidian, end_all_processes=mock.Mock()):
            saved = []
            driver.run_turns({"turns": turns, "launch_seconds": 0.01, "render_width": 1, "viewport": [1, 1]},
                             time.monotonic() + job.get("timeout", 60), lambda *entry: saved.append(entry))
            return [outcome for _, outcome, _ in saved]

    def test_launches_that_reach_their_limit_count(self):
        turns = self.launch("abcdefghi")
        self.assertEqual({turn["error"] for turn in turns}, {f"timed out while rendering {i}.html" for i in range(9)})
        with self.assertRaisesRegex(driver.Failure, "^10 different documents .* capturing 9.html$"):
            self.launch("abcdefghijkl")

    def test_launches_that_end_by_themselves_do_not_count(self):
        turns = self.launch("abcdefghijkl", status=5)
        self.assertEqual(turns[11]["error"], "Obsidian exited with status 5 while rendering 11.html")

    def test_a_timeout_that_is_not_the_documents_fault_fails(self):
        for what in ({"begins": False}, {"timeout": 0}):
            with self.subTest(what), self.assertRaisesRegex(driver.TimedOut, "0.html"):
                self.launch("a", **what)

    def run_turns(self, outcomes, documents=None):
        """Pretend that the launches end like this: "." is fine, "t" timed out, "e" is another error.
        Each is for another document, unless told otherwise."""
        results = {".": ({"empty": False}, {"app": "1"}), "e": ({"error": "it broke"}, None),
                   "t": ({"error": "timed out", "timed_out": True}, None)}
        turns = [{"output": f"{i}.html", "document": document}
                 for i, document in enumerate(documents or range(len(outcomes)))]
        self.saved, saved = "", []

        def save(number, outcome, _):
            self.assertEqual(number, len(saved))
            saved.append(outcome)
            self.saved += outcomes[number]

        with mock.patch.object(driver, "capture", side_effect=[copy.deepcopy(results[o]) for o in outcomes]) as launches:
            try:
                driver.run_turns({"turns": turns}, 0, save)
            finally:
                self.launches = launches.call_count
        return saved

    def test_gives_up_when_every_document_times_out(self):
        with self.assertRaisesRegex(driver.Failure, "10 different documents in a row timed out"):
            self.run_turns("." + "t" * 500)
        self.assertEqual(self.launches, 11)
        # A later run may go on from there, and must not take them for bad documents.
        self.assertEqual(self.saved, ".")

    def test_a_pause_ends_the_turns_and_saves_all_so_far(self):
        with mock.patch.object(driver, "PAUSE", mock.Mock(exists=mock.Mock(side_effect=[False] * 3 + [True]))):
            self.run_turns(".tt..")
        self.assertEqual((self.launches, self.saved), (3, ".tt"))

    def test_a_few_bad_documents_never_end_the_run(self):
        """Even if a container is given nothing else. The tenth one does, at the latest after 55 launches."""
        self.assertEqual(len(self.run_turns("t" * 54, [*range(9)] * 6)), 54)
        with self.assertRaisesRegex(driver.Failure, "10 different documents"):
            self.run_turns("t" * 60, [*range(9)] * 6 + [9] * 6)
        self.assertEqual(self.launches, 55)

    def test_carries_on_while_only_some_launches_time_out(self):
        for outcomes in ("t" * 9 + ".", ("t" * 9 + ".") * 5, ("t" * 9 + "e") * 5, "e" * 50):
            with self.subTest(outcomes):
                turns = self.run_turns(outcomes)
                self.assertEqual([("error" in turn) for turn in turns], [o != "." for o in outcomes])
                self.assertNotIn("timed_out", str(turns))


class ShippedFilesTest(unittest.TestCase):
    def test_default_documents_are_the_notes_about_one_kind_of_formatting(self):
        notes = {p.relative_to(capture.FIXTURE_VAULT).as_posix()
                 for p in (capture.FIXTURE_VAULT / "Formatting").glob("*.md")}
        documents = capture.default_documents()
        self.assertEqual(len(documents), 20)
        # This one embeds all the others.
        self.assertEqual({*documents, "Formatting/Format your notes.md"}, notes)


if __name__ == "__main__":
    unittest.main()
