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
import signal
import subprocess
import sys
import tempfile
import time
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
    "links.md": "---\nzero: -0.0\nhuge: .inf\nnone: .nan\n---\n\U0001f600 [[m1]] [[m1|again]] ![[pic.png]] "
                "[[no such note]]\n",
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


def pdf(pages, extra=b"", size=(200, 200)):
    """A PDF with a line of text on each page. `extra` goes into the trailer."""
    objects = [b"<</Type/Catalog/Pages 2 0 R>>",
               b"<</Type/Pages/Count %d/Kids[%s]>>" % (pages, b" ".join(b"%d 0 R" % (4 + 2 * i) for i in range(pages))),
               b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"]
    for i in range(pages):
        text = b"BT /F1 24 Tf 20 100 Td (Page %d) Tj ET" % (i + 1)
        objects += [b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 %d %d]/Resources<</Font<</F1 3 0 R>>>>"
                    b"/Contents %d 0 R>>" % (*size, 5 + 2 * i),
                    b"<</Length %d>>stream\n%s\nendstream" % (len(text), text)]
    data, offsets = b"%PDF-1.4\n", []
    for number, content in enumerate(objects, 1):
        offsets.append(len(data))
        data += b"%d 0 obj%sendobj\n" % (number, content)
    table = b"".join(b"%010d 00000 n \n" % offset for offset in offsets)
    return data + (b"xref\n0 %d\n0000000000 65535 f \n%strailer<</Size %d/Root 1 0 R%s>>\nstartxref\n%d\n%%%%EOF\n"
                   % (len(objects) + 1, table, len(objects) + 1, extra, len(data)))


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
    def start(cls, name, *arguments, vault=None):
        return subprocess.Popen(
            [sys.executable, HERE / "capture.py", "--out", cls.tmp / name, "--vault", vault or cls.vault, *arguments],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)

    def html(self, run, document, strict="off"):
        return (self.tmp / run / f"html/strict-{strict}" / document).with_suffix(".html").read_text()

    def record(self, run):
        return json.loads((self.tmp / run / "capture.json").read_text())

    def assert_same_capture(self, one, other):
        """Identical files, except that each holds the vault ids it recorded. With them the hashes change."""
        contents = []
        for run in (one, other):
            record = (self.tmp / run / "capture.json").read_text()
            hashes = json.loads(record)["files"]
            self.assertEqual(hashes, {name: capture.file_sha256(self.tmp / run / name) for name in hashes})
            files = {p.relative_to(self.tmp / run).as_posix(): p.read_text()
                     for p in (self.tmp / run).rglob("*") if p.is_file()}
            for vault_id in set(re.findall(r'"vault_id": "([^"]+)"', record)):
                files = {name: text.replace(vault_id, "VAULT") for name, text in files.items()}
            files["capture.json"] = {**json.loads(files["capture.json"]), "files": sorted(hashes)}
            contents.append(files)
            for name in files:
                if name.endswith(".html"):
                    files[name] = capture.PDF_CANVAS_HEIGHT.sub(rb"\1M\2M\3", files[name].encode()).decode()
                if name.startswith("reading-view/"):
                    files[name] = capture.MEASURED_HEIGHT.sub(rb"\1MEASURED", files[name].encode())
        self.assertEqual(sorted(contents[0]), sorted(contents[1]))
        self.assertEqual([name for name in contents[0] if contents[0][name] != contents[1][name]], [])

    def test_output_does_not_depend_on_jobs_or_concurrent_runs(self):
        self.assert_same_capture("first", "second")

    def test_output_does_not_depend_on_pauses(self):
        work = self.tmp / "work"
        for turn, resume in enumerate(([], ["--resume"])):
            run = self.start("paused", "--jobs=2", "--work", work, *resume)
            deadline = time.monotonic() + 200
            while len([*work.glob("results/*/record.json")]) < 15 * (turn + 1) and time.monotonic() < deadline:
                time.sleep(0.1)
            run.send_signal(signal.SIGUSR1)
            _, stderr = run.communicate(timeout=100)
            self.assertEqual(run.returncode, capture.EXIT_PAUSED, stderr)
        run = self.start("paused", "--jobs=3", "--work", work, "--resume")
        _, stderr = run.communicate(timeout=300)
        self.assertEqual(run.returncode, 0, stderr)
        self.assert_same_capture("first", "paused")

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

    def metadata(self, run, note):
        return json.loads((self.tmp / run / "metadata" / note).with_suffix(".json").read_text())

    def test_metadata(self):
        """Values as Obsidian has them: UTF-16 offsets, and numbers that JSON has no word for."""
        saved = self.metadata("first", "links.md")
        self.assertEqual(saved["resolvedLinks"], {"m1.md": 2, "pic.png": 1})
        self.assertEqual(saved["unresolvedLinks"], {"no such note": 1})
        cache = saved["cache"]
        self.assertEqual(list(cache["frontmatter"]), ["zero", "huge", "none"])  # as in the note
        self.assertEqual(cache["frontmatter"]["huge"], {"$number": "Infinity"})
        self.assertEqual(cache["frontmatter"]["none"], {"$number": "NaN"})
        self.assertIn('"zero": -0', (self.tmp / "first/metadata/links.json").read_text())
        source = DOCUMENTS["links.md"]
        offset = cache["links"][0]["position"]["start"]["offset"]
        self.assertEqual(offset, len(source[:source.index("[[m1]]")].encode("utf-16-le")) // 2)
        self.assertNotEqual(offset, source.index("[[m1]]"))
        self.assertEqual(self.metadata("first", "comment.md")["unresolvedLinks"], {})

    def test_a_name_in_decomposed_letters(self):
        """Obsidian finds the file, and calls it by the composed name."""
        vault = self.tmp / "decomposed"
        vault.mkdir()
        (vault / capture.MADE_NOTES).write_text(json.dumps({"Bu\u0308cher.md": "shelf\n"}))
        for name, link in (("composed", "B\u00fccher"), ("decomposed", "Bu\u0308cher")):
            (vault / f"{name}.md").write_text(f"![[{link}]]\n")
        run = self.start("decomposed-out", "--reading-view=0", vault=vault)
        self.assertEqual(run.wait(timeout=300), 0, run.stderr.read())
        run.stderr.close()
        for name in ("composed", "decomposed"):
            self.assertEqual(self.metadata("decomposed-out", f"{name}.md")["resolvedLinks"], {"B\u00fccher.md": 1})
            self.assertIn("shelf", (self.tmp / f"decomposed-out/html/strict-off/{name}.html").read_text())

    def test_metadata_is_complete_in_a_larger_vault(self):
        """Obsidian indexes one note after the other, and is not done when the plugin starts."""
        vault = self.tmp / "many"
        vault.mkdir()
        for i in range(1500):
            (vault / f"n{i}.md").write_text(f"[[z last]] [[gone]] #tag\n{'- item\n' * 40}")
        (vault / "z last.md").write_text("[[n0]] [[n1499]] [[gone]]\n\n# Part\n\nfound it\n")
        (vault / "embed.md").write_text("![[z last#Part]]\n")
        run = self.start("many-out", "z last.md", "n1499.md", "embed.md", "--reading-view=0", vault=vault)
        self.assertEqual(run.wait(timeout=300), 0, run.stderr.read())
        run.stderr.close()
        saved = self.metadata("many-out", "z last.md")
        self.assertEqual(saved["resolvedLinks"], {"n0.md": 1, "n1499.md": 1})
        self.assertEqual(saved["unresolvedLinks"], {"gone": 1})
        self.assertEqual(len(self.metadata("many-out", "n1499.md")["cache"]["listItems"]), 40)
        # Obsidian needs the index to find the part to embed.
        self.assertIn("found it", self.html("many-out", "embed.md"))

    def test_reading_view_holds_the_whole_note(self):
        """Obsidian draws only the part of a note near the visible one."""
        vault = self.tmp / "long"
        vault.mkdir()
        (vault / "long.md").write_text("".join(f"## Heading {i}\n\nText {i}\n\n" for i in range(600)) + "The end")
        (vault / "Übung.md").write_text("![[long]]\n")
        run = self.start("long-out", vault=vault)
        self.assertEqual(run.wait(timeout=300), 0, run.stderr.read())
        run.stderr.close()
        page = (self.tmp / "long-out/reading-view/long.html").read_text()
        self.assertEqual(re.findall(r'data-heading="Heading (\d+)"', page), [str(i) for i in range(600)])
        self.assertIn("The end", page)
        # The marks of a real leaf, which MarkdownRenderer does not leave.
        for mark in ("inline-title", "heading-collapse-indicator", 'class="el-h2"'):
            self.assertIn(mark, page)
            self.assertNotIn(mark, (self.tmp / "long-out/html/strict-off/long.html").read_text())

    def test_diagram_sources(self):
        """In the order of the page, whatever is drawn first, and each from the place where it stands."""
        def fence(source):
            return f"```mermaid\n{source}\n```\n"

        def indented(prefix, text):
            return "".join(prefix + line + "\n" for line in text.splitlines())

        big = "flowchart LR\n" + "".join(f"  n{i} --> n{i + 1}\n" for i in range(80)) + "  a & b --> n0"
        twice, bad = "flowchart LR\nA-->B", "flowchart LR\nA--%%zz(("
        quote, callout, item, inner = ("pie\n\"%s\" : 1" % name for name in ("quote", "callout", "<item> & é", "inner"))
        vault = self.tmp / "diagrams"
        vault.mkdir()
        (vault / "inner.md").write_text(f"# Part\n\n{fence(inner)}\n# Other\n\n{fence('pie')}")
        (vault / "middle.md").write_text(f"{fence(callout)}\n![[inner#Part]]\n")
        (vault / "all.md").write_text("\n".join((
            fence(big), fence(twice), "![[middle]]\n", fence(twice), fence(bad), indented("> ", fence(quote)),
            "> [!note]\n" + indented("> ", fence(callout)), "- item\n\n" + indented("  ", fence(item)),
            "```js\nno diagram\n```\n")))
        raw = '<div class="mermaid">flowchart LR</div>'
        (vault / "raw.md").write_text(raw + "\n")
        (vault / "mixed.md").write_text("\n".join((
            fence(twice), raw + "\n", "![[raw]]\n", fence(inner), 'a <span class="x mermaid">pie</span> b\n',
            "> [!note] <b class='mermaid'>title</b>\n> " + raw + "\n", "![[inner#Part]]\n",
            '<div class="mermaid">\n\n' + fence(quote) + "\n</div>\n", fence(bad))))
        run = self.start("diagrams-out", vault=vault)
        _, stderr = run.communicate(timeout=300)
        self.assertEqual(run.returncode, 0, stderr)
        documents = {d["path"]: d["captures"] for d in self.record("diagrams-out")["documents"]}
        captures = documents["all.md"]
        expected = [f"{source}\n" for source in (big, twice, callout, inner, twice, bad, quote, callout, item)]
        for name in ("html/strict-off", "html/strict-on", "reading-view"):
            with self.subTest(name):
                self.assertEqual(captures[name]["mermaid"], expected)
                page = (self.tmp / f"diagrams-out/{name}/all.html").read_text()
                kinds = re.findall(r'aria-roledescription="(\w+)"|class="pele (pele-error)"', page)
                self.assertEqual(["".join(kind) for kind in kinds],
                                 ["flowchart"] * 2 + ["pie"] * 2 + ["flowchart", "pele-error"] + ["pie"] * 3)
                # What the note has as HTML is left alone, and has no source.
                self.assertEqual(documents["raw.md"][name]["mermaid"], [None])
                self.assertIn(raw, (self.tmp / f"diagrams-out/{name}/raw.html").read_text())
                self.assertEqual(documents["mixed.md"][name]["mermaid"], [source and f"{source}\n" for source in (
                    twice, None, None, inner, None, None, None, inner, None, quote, bad)])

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
        self.assertRegex(stderr.splitlines()[-1], "^capture failed: timed out while ")
        self.assertFalse((self.tmp / "late").exists())

    def test_capture_with_a_network_is_refused(self):
        out = self.tmp / "network"
        with mock.patch.object(capture, "NETWORK", "host"), contextlib.redirect_stderr(io.StringIO()):
            code = capture.main(["--out", str(out), "--vault", str(self.vault), "m1.md"])
        self.assertEqual(code, 1)
        self.assertFalse(out.exists())

    def misbehave(self, name, cases):
        """Capture one document for each of these cases in test-plugin/main.js."""
        vault = self.tmp / f"{name}-vault"
        vault.mkdir()
        for case in cases:
            language = "mermaid" if case == "unseen" else "misbehave"
            (vault / f"{case}.md").write_text(f"```{language}\n{case}\n```\n")
        return self.capture_with_test_plugin(name, vault, "--reading-view=0")

    def capture_with_test_plugin(self, name, vault, *arguments):
        with (mock.patch.dict(capture.PLUGINS, misbehave=HERE / "test-plugin"),
              contextlib.redirect_stderr(io.StringIO()) as stderr, contextlib.redirect_stdout(io.StringIO())):
            code = capture.main(["--out", str(self.tmp / name), "--vault", str(vault), *arguments])
        return code, stderr.getvalue()

    def test_embedded_pdfs(self):
        """Also when they load slowly. Nothing on the page tells that from a file that cannot be opened."""
        vault = self.tmp / "pdfs"
        vault.mkdir()
        locked = b"/ID[<00><00>]/Encrypt<</Filter/Standard/V 1/R 2/P -4/O<%s>/U<%s>>>" % (b"11" * 32, b"22" * 32)
        for name, data in {"one": pdf(1), "many": pdf(12), "tall": pdf(2, size=(600, 3000)),
                           "locked": pdf(1, locked), "none": pdf(0), "cut": pdf(3)[:300],
                           "text": b"text", "empty": b""}.items():
            (vault / f"{name}.pdf").write_bytes(data)
        # How many pages the viewer says there are, for each PDF in the note.
        notes = {"slow-file": ("![[one.pdf]]\n\n![[many.pdf#page=2]]\n\n![[one.pdf]]\n\n![[inner]]\n", [1, 12, 1, 12]),
                 "slow-pages": ("![[one.pdf]]\n", [1]),
                 "slow-text": ("![[one.pdf]]\n", [1]),
                 # The index does not list the first one. The viewer of the second says for
                 # good that a page is loading.
                 "special": ('<span class="internal-embed" src="one.pdf"></span>\n\n![[tall.pdf]]\n', [1, 2]),
                 "inner": ("![](many.pdf)\n", [12]),
                 "broken": ("![[cut.pdf]]\n\n![[text.pdf]]\n\n![[empty.pdf]]\n\n![[locked.pdf]]\n", [0] * 4)}
        for name, (text, _) in notes.items():
            (vault / f"{name}.md").write_text(text)
        (vault / "none.md").write_text("![[none.pdf]]\n")
        (vault / "gone.md").write_text('<span class="internal-embed pdf-embed is-loaded" src="gone.pdf"></span>\n')
        code, stderr = self.capture_with_test_plugin("pdfs-out", vault, "--reading-view=9")
        self.assertEqual(code, capture.EXIT_REJECTED, stderr)
        self.assertEqual({(r["path"], r["reason"]) for r in self.record("pdfs-out")["rejected"]},
                         {("none.md", "Error: none.pdf has no pages"),
                          ("gone.md", "Error: cannot tell which file gone.pdf is, which the note embeds")})
        captures = {d["path"]: d["captures"] for d in self.record("pdfs-out")["documents"]}
        for kind in ("html/strict-off", "reading-view"):
            self.assertEqual(captures["slow-file.md"][kind]["opened_pdfs"], ["many.pdf", "one.pdf"])
        for name, (_, counts) in notes.items():
            for kind in ("html/strict-off", "html/strict-on", "reading-view"):
                with self.subTest(name, kind=kind):
                    page = (self.tmp / f"pdfs-out/{kind}/{name}.html").read_text()
                    _, *embeds = re.split('(?=<span class="internal-embed pdf-embed)', page)
                    self.assertEqual([int(re.search('class="pdf-page-input[^"]*"[^>]* max="([0-9]+)"', embed)[1])
                                      for embed in embeds], counts)
                    for embed, count in zip(embeds, counts):
                        self.assertNotRegex(embed, 'class="page [^"]*[lL]oading')
                        self.assertEqual(embed.count('data-loaded="true"'), embed.count("endOfContent"))
                        self.assertEqual("endOfContent" in embed, count > 0)
                    self.assertEqual(page.count('type="password"'), name == "broken")

    def test_waits_for_late_changes(self):
        cases = ("quiet", "marked", "image", "video", "search", "cards", "embed", "pdf", "page", "steps")
        code, stderr = self.misbehave("waits", cases)
        self.assertEqual(code, 0, stderr)
        for case in cases:
            page = self.html("waits", f"{case}.md")
            self.assertIn("step 8" if case == "steps" else "finished<", page, case)
            self.assertNotIn("unfinished", page, case)

    def test_waits_for_the_index(self):
        # Each needs another part of the wait, and would satisfy the other part of the other.
        for case in ("unindexed", "changing"):
            with self.subTest(case):
                code, stderr = self.misbehave(case, [case])
                self.assertEqual(code, 0, stderr)
                self.assertIn("sections", self.metadata(case, f"{case}.md")["cache"])

    def test_what_never_settles_or_breaks_is_rejected(self):
        reasons = {"endless": "not settled", "random": "unstable", "clock": "unstable", "error": "misbehaved",
                   "surrogate": "half of a surrogate pair",
                   "stray": "a diagram has no known source", "unseen": "a code block became a diagram unseen",
                   "crash": "timed out while rendering"}
        self.assertEqual(self.misbehave("rejects", ("quiet", *reasons))[0], capture.EXIT_REJECTED)
        record = self.record("rejects")
        self.assertEqual([d["path"] for d in record["documents"]], ["quiet.md"])
        self.assertEqual({r["path"] for r in record["rejected"]}, {f"{case}.md" for case in reasons})
        for rejected in record["rejected"]:
            self.assertIn(reasons[rejected["path"].removesuffix(".md")], rejected["reason"])


if __name__ == "__main__":
    unittest.main()
