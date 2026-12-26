"""python3 -m unittest discover tools/obsidian-parity"""

import json
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True
import partial

NAME = "vaults/notes"
LINK = re.compile(r"(!?)\[\[([^\]]*)\]\]")


class PartialTest(unittest.TestCase):
    """With a stand-in for capture.py, in whose pages an embed shows the text of the other note."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name)
        self.vault, self.out = self.root / NAME, self.root / "out"
        self.committed = self.root / partial.CAPTURES / "notes"
        self.launches, self.launched = 0, []
        self.environment, self.odd = {"seeds": 1}, lambda vault, note: ""
        self.tool = {"capture.py": "1", "driver.py": "1"}
        for replaced in (mock.patch.object(partial, "obsidian", self.obsidian),
                         mock.patch.object(partial.capture, "tool_hashes", lambda: dict(self.tool)),
                         mock.patch("sys.stderr")):
            replaced.start()
            self.addCleanup(replaced.stop)
        self.git("init", "-q")
        for number in range(5):
            self.write(f"plain/{number}.md", "text")
        self.write("links/target.md", "old")
        self.write("links/embeds.md", "![[target]]")
        self.write("links/embeds-that.md", "![[embeds]]")
        self.write("links/to-nothing.md", "[[Später]]")
        self.obsidian(self.vault, partial.capture.discover_documents(self.vault), self.committed, None)
        self.commit()
        self.launched.clear()

    def git(self, *command):
        subprocess.run(["git", "-C", self.root, "-c", "user.name=a", "-c", "user.email=a@example.com", *command], check=True)

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "a")

    def write(self, path, text):
        (self.vault / path).parent.mkdir(parents=True, exist_ok=True)
        (self.vault / path).write_text(text)

    def obsidian(self, vault, documents, out, jobs):
        self.launches += 1
        self.launched.append(sorted(documents))
        files = {partial.names(path).pop(): vault / path for path in partial.contents(vault)}
        vault_id, sources = f"id{self.launches}", {}

        def page(path):
            shown = lambda link: page(files[link[2]]) if link[1] and link[2] in files else link[2]
            return LINK.sub(shown, path.read_text())

        with tempfile.TemporaryDirectory() as folder:
            for note in documents:
                found = LINK.findall((vault / note).read_text())
                cache = {"links": [{"link": link} for embed, link in found if not embed],
                         "embeds": [{"link": link} for embed, link in found if embed]}
                if (vault / note).read_text().startswith("alias: "):
                    cache["frontmatter"] = {"Aliases": [(vault / note).read_text().removeprefix("alias: ")]}
                texts = {"html/strict-off": f"app://{vault_id}/ {page(vault / note)}{self.odd(vault, note)}",
                         "metadata": json.dumps({"cache": cache, "resolvedLinks": {}, "unresolvedLinks": {}})}
                for name, text in texts.items():
                    file = partial.capture.file_name(name, note)
                    sources[file] = pathlib.Path(folder) / file
                    sources[file].parent.mkdir(parents=True, exist_ok=True)
                    sources[file].write_text(text)
            partial.capture.publish(sources, out, {
                "obsidian": {"app": "1"}, "tool_sha256": dict(self.tool), "corpus_sha256": partial.tree(vault)[0],
                "environment": self.environment, "settings": {}, "rejected": [],
                "documents": [{"path": note, "captures": {"html/strict-off": {"empty": False, "vault_id": vault_id},
                                                          "metadata": {}}} for note in documents]})
        return partial.read(out)

    def recapture(self):
        """Returns the record, and which notes are from the last run."""
        work = tempfile.mkdtemp(dir=self.root / ".git")
        self.assertTrue(partial.recapture(self.root, NAME, self.out, pathlib.Path(work)))
        record = partial.read(self.out)
        last = len(record["runs"]) - 1
        return record, [document["path"] for document in record["documents"] if document["run"] == last]

    def refused(self, reason):
        with self.assertRaisesRegex(partial.PartialError, reason):
            self.recapture()
        self.assertFalse(self.out.exists())

    def test_a_new_note_is_captured_with_all_and_alone_and_the_rest_is_kept(self):
        self.write("plain/new.md", "[[target]]")
        record, last = self.recapture()
        self.assertEqual(last, ["plain/new.md"])
        self.assertEqual(self.launched[:2], [["plain/new.md"]] * 2)
        same = record["runs"][1]["sample"]["same"]
        self.assertEqual(self.launched[2], same)
        self.assertEqual([note.split("/")[0] for note in same], ["links", "links", "plain", "plain"])
        self.assertEqual(record["runs"][1]["sample"]["seed"], partial.tree(self.vault)[0])
        self.assertEqual([document["path"] for document in record["documents"]],
                         partial.capture.discover_documents(self.vault))
        old = "html/strict-off/plain/0.html"
        self.assertEqual((self.out / old).read_text(), (self.committed / old).read_text())

    def test_notes_are_captured_again_if_another_one_could_change_them(self):
        embeds = ["links/embeds-that.md", "links/embeds.md"]
        for path, text, expected in (
            ("links/target.md", "changed", [*embeds, "links/target.md"]),
            ("plain/target.md", "same name", [*embeds, "plain/target.md"]),
            ("plain/SPATER.md", "without case and accents", ["links/to-nothing.md", "plain/SPATER.md"]),
            ("plain/x.md", "alias: später", ["links/to-nothing.md", "plain/x.md"]),
        ):
            with self.subTest(path):
                self.write(path, text)
                self.assertEqual(self.recapture()[1], expected)
                self.git("clean", "-dfq")
                self.git("checkout", "-q", ".")
        (self.vault / "links/target.md").unlink()
        record, last = self.recapture()
        self.assertEqual(last, embeds)
        self.assertNotIn("links/target.md", [document["path"] for document in record["documents"]])

    def test_notes_with_a_base_can_depend_on_any_note(self):
        self.write("plain/base.md", "> ```base\n> ```")
        self.write("plain/shows.md", "![[some.base]]")
        self.write("links/embeds-base.md", "![[shows]]")
        self.odd = lambda vault, note: str(len(partial.contents(vault))) if note.split("/")[1] in expected else ""
        expected = ["embeds-base.md", "base.md", "shows.md"]
        _, last = self.recapture()  # though they differ in the small vault
        self.assertEqual([note.split("/")[1] for note in last], expected)
        partial.shutil.rmtree(self.committed)
        self.out.rename(self.committed)
        self.commit()
        self.write("plain/new.md", "a")
        _, last = self.recapture()
        self.assertEqual([note.split("/")[1] for note in last], ["embeds-base.md", "base.md", "new.md", "shows.md"])

    def test_a_base_is_found_whatever_stands_around_it(self):
        notes = {"item": "- ```base\n  ```", "mark": "\ufeff```base\n```", "cr": "a\r~~~~ BASE\r~~~~",
                 "file": "[a](x.Base)", "shows": "![[item]]", "none": "``base``, a base"}
        for name, text in notes.items():
            self.write(f"plain/{name}.md", text)
        partial.shutil.rmtree(self.committed)
        self.obsidian(self.vault, partial.capture.discover_documents(self.vault), self.committed, None)
        self.commit()
        self.write("plain/new.md", "a")
        expected = sorted(f"plain/{name}.md" for name in [*notes, "new"] if name != "none")
        self.assertEqual(self.recapture()[1], expected)

    def test_folders_that_overlap_are_refused_before_anything_is_touched(self):
        self.write("plain/new.md", "a")
        (self.root / "link").symlink_to(self.root / "vaults")
        captures = self.root / partial.CAPTURES
        before = sorted(self.root.rglob("*"))
        for work, out in ((self.vault, self.out), (self.vault.parent, self.out), (self.vault / "x", self.out),
                          (self.root / "link", self.out), (self.root / "link/notes/x", self.out),
                          (captures / "x", self.out), (self.root / "x", self.root / "x"),
                          (self.root / "x", self.root / "x/out"), (self.root / "out/x", self.out),
                          (self.root / "x", self.vault / "out"), (self.root / "x", captures / "out"),
                          (self.root / "x", self.root)):
            with self.subTest(work=work, out=out), self.assertRaisesRegex(partial.PartialError, "apart"):
                partial.recapture(self.root, NAME, out, work)
        self.assertEqual(sorted(self.root.rglob("*")), before)

    def test_what_is_in_the_work_folder_already_is_not_deleted(self):
        self.write("plain/new.md", "a")
        mine = self.root / "work/small-vault/mine.md"
        mine.parent.mkdir(parents=True)
        mine.write_text("mine")
        partial.recapture(self.root, NAME, self.out, self.root / "work")
        self.assertEqual(mine.read_text(), "mine")

    def test_a_second_partial_capture_adds_a_run(self):
        self.write("plain/new.md", "a")
        self.recapture()
        partial.shutil.rmtree(self.committed)
        self.out.rename(self.committed)
        self.write("plain/newer.md", "b")
        self.refused("does not have the notes that were captured")  # not committed yet
        (self.vault / "plain/newer.md").unlink()
        self.commit()
        self.write("plain/newer.md", "b")
        record, last = self.recapture()
        self.assertEqual((last, len(record["runs"])), (["plain/newer.md"], 3))
        self.assertEqual({document["path"]: document["run"] for document in record["documents"]}["plain/new.md"], 1)

    def test_only_another_capture_py_needs_only_the_sample(self):
        self.assertFalse(partial.recapture(self.root, NAME, self.out, self.root / "work"))
        self.tool["capture.py"] = "2"
        record, last = self.recapture()
        self.assertEqual((last, len(record["runs"]), len(self.launched)), ([], 2, 1))
        partial.shutil.rmtree(self.out)
        self.tool["driver.py"] = "2"
        self.refused("tool_sha256.*--full")

    def test_what_does_not_fit_stops_it(self):
        self.write("plain/new.md", "a")
        self.odd = lambda vault, note: " odd" if note.startswith("plain/") else ""
        self.refused("no longer the same.*--full")
        self.odd = lambda vault, note: " alone" if vault != self.vault and note == "plain/new.md" else ""
        self.refused("not the same with only.*plain/new.md")
        self.odd, self.environment = lambda vault, note: "", {"seeds": 2}
        self.refused("environment.*--full")
        self.environment = {"seeds": 1}
        (self.committed / "html/strict-off/plain/0.html").write_text("edited")
        self.refused("not what the capture tool wrote")

    def test_the_sample_is_the_one_that_the_check_expects(self):
        # The same in crates/notesmith-parity/src/corpus.rs.
        notes = ["top.md", "a/1.md", "a/2.md", "a/3.md", "a/deep/4.md", "b/é.md"]
        self.assertEqual(partial.sample("0" * 64, notes), ["a/1.md", "a/3.md", "b/é.md", "top.md"])


if __name__ == "__main__":
    unittest.main()
