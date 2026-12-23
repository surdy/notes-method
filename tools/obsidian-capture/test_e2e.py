"""Real captures. Opt in with:

    NOTESMITH_CAPTURE_E2E=1 python3 -m unittest discover tools/obsidian-capture

Needs podman and an image and Obsidian download that an earlier capture has set up.
"""

import base64
import contextlib
import io
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import capture  # noqa: E402

DOCUMENTS = {
    "footnote.md": "One[^1] and two.^[inline]\n\n[^1]: note\n",
    # Long enough to wrap differently at different widths.
    "diagram.md": "```mermaid\nsequenceDiagram\n    Alice->>John: Hello John, how are you doing today, "
                  "and can you hear me from over there?\n```\n\n> [!note]\n> text\n",
    # m2 renders differently in an Obsidian that has rendered m1.
    "m1.md": "$$\\newcommand{\\foo}{XYZ} a \\label{eq1}\\tag{1}$$\n",
    "m2.md": "$$\\foo + b \\label{eq1}\\tag{1}$$\n",
    # Keeps changing after MarkdownRenderer.render has resolved: the table is filled in
    # after about 0.1 s, and the PDF is laid out a second time after about 0.2 s.
    "late.md": "![[table.base]]\n\n![[page.pdf]]\n",
    "comment.md": "%%\nonly a comment\n%%\n",
    "breaks.md": "one\ntwo\n",
    # Ids that are new at each start or random. m1 is captured in the same vault.
    "ids.md": "![[pic.png]]\n\nOne[^1]\n\n[^1]: note\n\n![[footnote]]\n\n"
              "```mermaid\nsankey-beta\nA,B,10\nA,C,5\n```\n",
}

# One red pixel.
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC")

PDF = b"""%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>endobj
trailer<</Size 4/Root 1 0 R>>
"""


def skip_reason():
    if os.environ.get("NOTESMITH_CAPTURE_E2E") != "1":
        return "real captures are opt-in: set NOTESMITH_CAPTURE_E2E=1"
    if not shutil.which("podman"):
        return "podman is not installed"
    if subprocess.run(["podman", "image", "exists", capture.image_name()]).returncode != 0:
        return f"{capture.image_name()} is not built: run capture.py once first"
    return None


REASON = skip_reason()


@unittest.skipIf(REASON, REASON)
class EndToEndTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.tmp = pathlib.Path(tmp.name)
        cls.vault = cls.tmp / "vault"
        cls.vault.mkdir()
        for name, text in DOCUMENTS.items():
            (cls.vault / name).write_text(text)
        (cls.vault / "table.base").write_text("views:\n  - type: table\n    name: T\n")
        (cls.vault / "page.pdf").write_bytes(PDF)
        (cls.vault / "pic.png").write_bytes(PNG)
        runs = [cls.start("first", "--jobs=8"), cls.start("second", "--jobs=3")]
        for run in runs:
            _, stderr = run.communicate(timeout=300)
            if run.returncode != 0:
                raise AssertionError(f"capture failed:\n{stderr}")

    @classmethod
    def start(cls, name, *arguments):
        return subprocess.Popen(
            [sys.executable, HERE / "capture.py", "--out", cls.tmp / name, "--vault", cls.vault, *arguments],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)

    def html(self, run, document, strict="off"):
        return (self.tmp / run / f"html/strict-{strict}" / document).with_suffix(".html").read_text()

    def record(self, run):
        return json.loads((self.tmp / run / "capture.json").read_text())

    def assert_same_capture(self, one, other):
        """Identical files, except that each holds the vault ids it recorded."""
        contents = []
        for run in (one, other):
            record = (self.tmp / run / "capture.json").read_text()
            files = {p.relative_to(self.tmp / run).as_posix(): p.read_text()
                     for p in (self.tmp / run).rglob("*") if p.is_file()}
            for vault_id in set(re.findall(r'"vault_id": "([^"]+)"', record)):
                files = {name: text.replace(vault_id, "VAULT") for name, text in files.items()}
            contents.append(files)
        self.assertEqual(sorted(contents[0]), sorted(contents[1]))
        self.assertEqual([name for name in contents[0] if contents[0][name] != contents[1][name]], [])

    def test_output_does_not_depend_on_jobs_or_concurrent_runs(self):
        self.assert_same_capture("first", "second")

    def test_output_does_not_depend_on_other_documents(self):
        run = self.start("reversed", *sorted(DOCUMENTS, reverse=True)[:-2])
        self.assertEqual(run.wait(timeout=300), 0, run.stderr.read())
        run.stderr.close()
        for document in ("m1.md", "m2.md", "late.md", "footnote.md"):
            self.assertEqual(self.html("reversed", document), self.html("first", document), document)

    def test_strict_line_breaks(self):
        self.assertIn("one<br>", self.html("first", "breaks.md"))
        self.assertNotIn("<br>", self.html("first", "breaks.md", strict="on"))

    def test_changing_ids_are_accepted_and_kept(self):
        page = self.html("first", "ids.md")
        captures, = (d["captures"] for d in self.record("first")["documents"] if d["path"] == "ids.md")
        self.assertIn(f'src="app://{captures["html/strict-off"]["vault_id"]}/vault/pic.png?', page)
        self.assertEqual(len(set(re.findall(r'data-footnote-id="fn-1-([0-9a-f]{16})"', page))), 2)
        self.assertRegex(page, r'id="pele-\w+-1-sankey')

    def test_output_is_finished(self):
        diagram = self.html("first", "diagram.md")
        self.assertIn('aria-roledescription="sequence"', diagram)
        self.assertIn("lucide-pencil", diagram)
        late = self.html("first", "late.md")
        self.assertNotIn("is-loading", late)
        self.assertRegex(late, r"\d+ results")
        # 736 px until the second layout.
        self.assertIn('src="page.pdf" alt="page.pdf" style="height: 724px;"', late)

    def test_record(self):
        record = json.loads((self.tmp / "first/capture.json").read_text())
        self.assertEqual({d["path"]: d["captures"]["html/strict-off"]["empty"] for d in record["documents"]},
                         {d: d == "comment.md" for d in DOCUMENTS})
        self.assertEqual(record["rejected"], [])
        self.assertEqual(record["environment"]["render_width"], capture.RENDER_WIDTH)
        self.assertEqual(record["environment"]["viewport"], capture.VIEWPORT)

    def test_timeout_fails_without_output(self):
        run = self.start("late", "--timeout", "1", *DOCUMENTS)
        _, stderr = run.communicate(timeout=60)
        self.assertEqual(run.returncode, 1)
        self.assertIn("timed out while", stderr)
        self.assertFalse((self.tmp / "late").exists())

    def test_capture_with_a_network_is_refused(self):
        out = self.tmp / "network"
        with mock.patch.object(capture, "NETWORK", "host"), contextlib.redirect_stderr(io.StringIO()):
            code = capture.main(["--out", str(out), "--vault", str(self.vault), "m1.md"])
        self.assertEqual(code, 1)
        self.assertFalse(out.exists())

    def test_waits_for_late_changes_and_rejects_what_never_settles(self):
        vault, out = self.tmp / "misbehaving", self.tmp / "misbehaved"
        vault.mkdir()
        waits = ("quiet", "marked", "image", "pdf", "steps")
        rejects = {"endless": "not settled", "random": "unstable", "clock": "unstable", "error": "misbehaved",
                   "crash": "timed out while rendering"}
        for case in (*waits, *rejects):
            (vault / f"{case}.md").write_text(f"```misbehave\n{case}\n```\n")
        with (mock.patch.dict(capture.PLUGINS, misbehave=HERE / "test-plugin"),
              contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(io.StringIO())):
            code = capture.main(["--out", str(out), "--vault", str(vault)])
        self.assertEqual(code, capture.EXIT_REJECTED)
        record = self.record("misbehaved")
        self.assertEqual([d["path"] for d in record["documents"]], sorted(f"{case}.md" for case in waits))
        for case in waits:
            page = self.html("misbehaved", f"{case}.md")
            self.assertIn("step 8" if case == "steps" else "finished<", page, case)
            self.assertNotIn("unfinished", page, case)
        self.assertEqual({r["path"] for r in record["rejected"]}, {f"{case}.md" for case in rejects})
        for rejected in record["rejected"]:
            self.assertIn(rejects[rejected["path"].removesuffix(".md")], rejected["reason"])


if __name__ == "__main__":
    unittest.main()
