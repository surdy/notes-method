"""python3 -m unittest discover tools/obsidian-parity"""

import collections
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True
import corpus

FENCE = "`" * 32
SPEC = f"""---
title: Spec
---
# Tabs

{FENCE} example
→a

b
.
<p>
{FENCE}

```
# not a section
```

## Tables (extension)

{FENCE} example table
| a |
.
<table>
{FENCE}
{FENCE} example
→a

b
.
<p>
{FENCE}
"""
KEY = b"k" * 32
# Two features with 10 cases of 2 kinds each, and one with a single case.
CASES = [f"s/{feature}/{kind}-{number}.md"
         for feature in ("a", "b") for kind in ("minimal", "unicode") for number in range(5)] + ["s/c/minimal-x.md"]


class Specs(unittest.TestCase):
    def test_every_example_becomes_a_case_once(self):
        cases = corpus.spec_cases({"one": SPEC, "two": SPEC.replace("| a |", "| b |")})
        self.assertEqual(sorted(cases.values()), [b"\ta\n\nb\n", b"| a |\n", b"| b |\n"])
        name = corpus.case_name("\ta\n\nb\n")
        self.assertEqual(cases[f"one/tabs/{name}.md"], b"\ta\n\nb\n")
        self.assertEqual([path.rsplit("/", 1)[0] for path in cases], ["one/tabs", "one/tables", "two/tables"])

    def test_extensions_share_the_feature_of_what_they_extend(self):
        self.assertEqual(corpus.feature("Autolinks (extension)"), corpus.feature("Autolinks"))
        self.assertEqual(corpus.feature("Disallowed Raw HTML (extension)"), corpus.feature("Raw HTML"))


class Choice(unittest.TestCase):
    def test_takes_a_fifth_of_every_feature(self):
        groups = collections.Counter(case.split("/")[1] for case in corpus.choose(CASES, KEY))
        self.assertEqual(groups, {"a": 2, "b": 2})

    def test_depends_on_the_key_and_the_names_only(self):
        self.assertEqual(corpus.choose(CASES, KEY), corpus.choose(CASES[::-1], KEY))
        self.assertGreater(len({frozenset(corpus.choose(CASES, bytes([n]))) for n in range(20)}), 10)

    def test_leaves_a_case_of_every_kind(self):
        cases = ["s/a/minimal-x.md", "s/a/unicode-x.md", "s/a/unicode-y.md"]
        for key in range(20):
            chosen = corpus.choose(cases, bytes([key]))
            self.assertEqual(len(chosen), 1)
            self.assertNotIn(cases[0], chosen)


class HeldBack(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name).resolve() / "repository"
        self.staging = self.root.parent / "new"
        (self.root / corpus.SEAL).parent.mkdir(parents=True)
        self.held = corpus.HeldBack(self.root.parent / "data/held-back", self.root)

    def stage(self, paths, text="x"):
        for path in paths:
            (self.staging / path).parent.mkdir(parents=True, exist_ok=True)
            (self.staging / path).write_text(text)

    def split(self):
        return corpus.split(self.staging, self.held, self.root)

    def files(self, folder):
        return {path.relative_to(folder).as_posix() for path in folder.rglob("*.md")}

    def both(self):
        return self.files(self.root / corpus.CORPUS), self.files(self.held.folder / "vaults")

    def test_every_case_is_on_one_side_and_shared_notes_on_both(self):
        self.stage([*CASES, "s/shared/target.md"])
        self.assertEqual(self.split(), {"s": [17, 4]})
        visible, hidden = self.both()
        self.assertEqual(visible & hidden, {"s/shared/target.md"})
        self.assertEqual(visible | hidden, {*CASES, "s/shared/target.md"})
        self.assertFalse(self.staging.exists())
        self.assertEqual(self.held.folder.stat().st_mode & 0o777, 0o700)
        in_repository = "".join(path.read_text() for path in self.root.rglob("*") if path.is_file())
        self.assertNotIn((self.held.folder / "key").read_text(), in_repository)

    def test_new_cases_move_no_old_ones(self):
        self.stage(CASES)
        self.split()
        before = self.both()
        self.stage([*CASES, *(f"s/a/minimal-new-{number}.md" for number in range(10))])
        self.assertEqual(self.split(), {"s": [8, 2]})
        for old, now in zip(before, self.both()):
            self.assertLess(old, now)

    def test_refuses_a_case_that_would_replace_another(self):
        self.stage(CASES)
        self.split()
        before = self.both()
        self.stage(["s/a/minimal-0.md"], "y")
        with self.assertRaisesRegex(corpus.CorpusError, "another text"):
            self.split()
        self.assertEqual(self.both(), before)

    def test_refuses_what_is_not_a_case_and_a_folder_in_the_repository(self):
        for path in ("s/a.md", "s/a/b/c.md", "s/a/b.txt", "s/.a/b.md"):
            self.stage([path])
            with self.assertRaises(corpus.CorpusError):
                self.split()
            (self.staging / path).unlink()
        self.stage(CASES)
        self.staging = self.staging.rename(self.root / "new")
        with self.assertRaisesRegex(corpus.CorpusError, "into the repository"):
            self.split()

    def test_refuses_a_set_that_is_gone_changed_or_not_ours(self):
        self.stage(CASES)
        self.split()
        key = self.held.folder / "key"
        text = key.read_text()
        key.write_text("0" * 64)
        with self.assertRaisesRegex(corpus.CorpusError, "have changed"):
            self.held.open()
        key.write_text(text)
        self.held.open()
        gone = self.held.folder.rename(self.root.parent / "gone")
        with self.assertRaisesRegex(corpus.CorpusError, "are not at"):
            self.held.open()
        gone.rename(self.held.folder)
        (self.root / corpus.SEAL).unlink()
        with self.assertRaisesRegex(corpus.CorpusError, "is not"):
            self.held.open()

    def capture(self, script):
        tool = self.root.parent / "capture.py"
        tool.write_text("#!/usr/bin/env python3\nimport pathlib, sys\n"
                        "vault, out = pathlib.Path(sys.argv[4]), pathlib.Path(sys.argv[6])\n" + script)
        tool.chmod(0o755)
        with mock.patch.object(corpus, "CAPTURE", tool), mock.patch.object(
                corpus, "tree_sha256", lambda folder: str(len(list(folder.rglob("*"))))):
            self.held.seal()
            corpus.capture(self.held)
            self.held.open()

    def test_captures_all_and_accepts_that_some_are_rejected(self):
        self.stage(CASES)
        self.split()
        self.capture("out.mkdir()\n(out / 'capture.json').write_text(vault.name)\nsys.exit(3)\n")
        self.assertEqual((self.held.folder / "captures/s/capture.json").read_text(), "s")
        with self.assertRaisesRegex(corpus.CorpusError, "a capture failed"):
            self.capture("sys.exit(1)\n")
        self.assertEqual((self.held.folder / "captures/s/capture.json").read_text(), "s")
        self.assertEqual([path.name for path in self.held.folder.parent.iterdir()], ["held-back"])

    def test_the_folder_can_be_moved(self):
        default = corpus.held_back_folder({"XDG_DATA_HOME": "/d"})
        self.assertEqual(default, pathlib.Path("/d/notesmith-parity-held-back"))
        self.assertEqual(corpus.held_back_folder({"XDG_DATA_HOME": "/d", corpus.VARIABLE: "/own"}), pathlib.Path("/own"))


if __name__ == "__main__":
    unittest.main()
