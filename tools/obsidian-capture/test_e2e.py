"""Real captures. Opt in with:

    NOTESMITH_CAPTURE_E2E=1 python3 -m unittest discover tools/obsidian-capture

Needs podman and an image and Obsidian download that an earlier capture has set up.
"""

import contextlib
import filecmp
import io
import json
import os
import pathlib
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
    # m2 renders differently when it shares a page with an earlier m1.
    "m1.md": "$$\\newcommand{\\foo}{XYZ} a \\label{eq1}\\tag{1}$$\n",
    "m2.md": "$$\\foo + b \\label{eq1}\\tag{1}$$\n",
    # Keeps changing after MarkdownRenderer.render has resolved: the table is filled in
    # after about 0.1 s, and the PDF is laid out a second time after about 0.2 s.
    "late.md": "![[table.base]]\n\n![[page.pdf]]\n",
    "comment.md": "%%\nonly a comment\n%%\n",
}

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
        runs = [cls.start("first", *DOCUMENTS), cls.start("second", *DOCUMENTS)]
        for run in runs:
            _, stderr = run.communicate(timeout=300)
            if run.returncode != 0:
                raise AssertionError(f"capture failed:\n{stderr}")

    @classmethod
    def start(cls, name, *arguments):
        return subprocess.Popen(
            [sys.executable, HERE / "capture.py", "--out", cls.tmp / name, "--vault", cls.vault, *arguments],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)

    def html(self, run, document):
        return (self.tmp / run / "html" / document).with_suffix(".html").read_text()

    def test_concurrent_captures_are_identical(self):
        names = ["capture.json", *(f"html/{pathlib.Path(d).stem}.html" for d in DOCUMENTS)]
        same, *different = filecmp.cmpfiles(self.tmp / "first", self.tmp / "second", names, shallow=False)
        self.assertEqual(different, [[], []])
        self.assertEqual(same, names)

    def test_output_does_not_depend_on_other_documents(self):
        run = self.start("reversed", *reversed(DOCUMENTS))
        self.assertEqual(run.wait(timeout=300), 0, run.stderr.read())
        run.stderr.close()
        for document in DOCUMENTS:
            self.assertEqual(self.html("reversed", document), self.html("first", document), document)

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
        self.assertEqual({d["path"]: d["empty"] for d in record["documents"]},
                         {d: d == "comment.md" for d in DOCUMENTS})
        self.assertEqual(record["environment"]["render_width"], capture.RENDER_WIDTH)
        self.assertEqual(record["environment"]["viewport"], capture.VIEWPORT)

    def test_timeout_fails_without_output(self):
        run = self.start("late", "--timeout", "1", *DOCUMENTS)
        _, stderr = run.communicate(timeout=60)
        self.assertEqual(run.returncode, 1)
        self.assertIn("timed out after 1 s", stderr)
        self.assertFalse((self.tmp / "late").exists())

    def test_capture_with_a_network_is_refused(self):
        out = self.tmp / "network"
        with mock.patch.object(capture, "NETWORK", "host"), contextlib.redirect_stderr(io.StringIO()):
            code = capture.main(["--out", str(out), "--vault", str(self.vault), "m1.md"])
        self.assertEqual(code, 1)
        self.assertFalse(out.exists())


if __name__ == "__main__":
    unittest.main()
