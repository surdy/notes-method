"""python3 -m unittest discover tools/obsidian-parity"""

import collections
import contextlib
import io
import pathlib
import shutil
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
TREE = "ea4fc7978f7bb1af94539cdcc2f46ce84034738bc613172de440f5c97d549338"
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

    def test_batches_without_traits_are_chosen_as_when_they_were_made(self):
        self.assertEqual(corpus.choose(CASES, KEY),
                         {"s/a/minimal-4.md", "s/a/unicode-0.md", "s/b/minimal-4.md", "s/b/unicode-2.md"})

    def test_depends_on_the_key_and_the_names_only(self):
        self.assertEqual(corpus.choose(CASES, KEY), corpus.choose(CASES[::-1], KEY))
        self.assertGreater(len({frozenset(corpus.choose(CASES, bytes([n]))) for n in range(20)}), 10)

    def test_leaves_a_case_of_every_kind(self):
        cases = ["s/a/minimal-x.md", "s/a/unicode-x.md", "s/a/unicode-y.md"]
        for key in range(20):
            chosen = corpus.choose(cases, bytes([key]), smallest=2)
            self.assertEqual(len(chosen), 1)
            self.assertNotIn(cases[0], chosen)

    def test_takes_none_of_a_few(self):
        cases = [f"s/a/minimal-{number}.md" for number in range(5)]
        self.assertEqual(corpus.choose(cases[:4], KEY), set())
        self.assertEqual(len(corpus.choose(cases, KEY)), 1)


    def test_the_last_case_with_a_trait_stays_across_features(self):
        cases = [f"s/{feature}/{number}.md" for feature in "abc" for number in range(5)]
        # Each file is named by one case of every feature, and one by a single case.
        traits = {case: [f"s/shared/{case[-4]}.md"] for case in cases} | {cases[0]: ["s/shared/once.md"]}
        for key in range(50):
            chosen = corpus.choose(cases, bytes([key]), traits=traits)
            self.assertEqual(len(chosen), 3)
            self.assertNotIn(cases[0], chosen)
            stay = {trait for case in cases if case not in chosen for trait in traits[case]}
            self.assertEqual(stay, {trait for case in cases for trait in traits[case]})
            self.assertEqual(corpus.choose(cases[::-1], bytes([key]), traits=traits), chosen)

    def test_traits_are_the_pair_or_kind_and_the_shared_files_that_a_case_names(self):
        shared = ["s/shared/a/Caf\u00e9.md", "s/shared/Two words.md", "s/shared/Log.md", "t/shared/Log.md"]
        for name, text, found in (
                ("tag--first", "[[a/CAFE\u0301#x|y]]", ["s/f tag", shared[0]]),
                ("minimal-x", "[z](../shared/Two%20words.md) Logbook", ["s/f minimal", shared[1]]),
                ("other", "![[log]]", ["s/f None", shared[2]])):
            self.assertEqual(corpus.traits(f"s/f/{name}.md", text, shared), sorted(found))


class Interrupted(BaseException):
    """Like a kill: nothing gets to clean up."""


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

    def test_what_cases_link_to_is_on_both_sides_and_in_no_batch(self):
        shared = ["s/shared/deep/er/target.md", "s/shared/picture.png", "s/.made-notes.json", "s/a/a.md"]
        self.stage(CASES)
        self.stage(shared, '{"shared/x.md": ""}')
        self.stage(["sources/wordings.json"])
        self.assertEqual(self.split(), {"s": [17, 4]})
        for folder in (self.root / corpus.CORPUS, self.held.folder / "vaults"):
            for path in shared:
                self.assertTrue((folder / path).is_file(), path)
        self.assertEqual({case for batch in self.held.batches() for case in batch["cases"]}, set(CASES))
        self.assertTrue(self.check())
        # What the cases were made from would name them all.
        self.assertTrue((self.held.folder / "sources/wordings.json").is_file())
        self.assertEqual(list(self.root.rglob("wordings.json")), [])

    def test_the_corpus_has_a_case_for_every_pair_and_every_shared_file(self):
        pairs = [f"s/in-a/{pair}--{name}.md" for pair in ("x", "y") for name in ("one", "two", "three")]
        links = [f"s/links/{number}.md" for number in range(10)]
        for _ in range(3):  # Each with a new key.
            self.stage(pairs, "[[both]]")
            for number, path in enumerate(links):
                self.stage([path], f"[[n{number // 2}]]" if number else "[[alone]]")
            self.stage([f"s/shared/{name}.md" for name in ("both", "alone", *(f"n{n}" for n in range(5)))])
            self.assertEqual(self.split(), {"s": [13, 3]})
            visible = {path: (self.root / corpus.CORPUS / path).read_text() for path in self.both()[0]}
            self.assertEqual({path.split("--")[0] for path in visible if "--" in path}, {"s/in-a/x", "s/in-a/y"})
            self.assertEqual(set(visible.values()), {"x", "[[both]]", "[[alone]]", *(f"[[n{n}]]" for n in range(5))})
            self.assertTrue(self.check())
            shutil.rmtree(self.root / corpus.CORPUS)
            shutil.rmtree(self.held.folder.parent)
            self.held.seal_file.unlink()

    def test_knows_the_shared_files_of_earlier_splits(self):
        self.stage(["s/shared/target.md"])
        self.split()
        self.stage([f"s/a/{number}.md" for number in range(5)], "[[target]]")
        self.split()
        found = self.held.batches()[-1]["traits"]
        self.assertEqual({tuple(traits) for traits in found.values()}, {("s/a None", "s/shared/target.md")})

    def test_refuses_a_link_to_a_case(self):
        self.stage(CASES)
        for path, text in (("s/shared/x.md", "![[minimal-0#part|text]]"), ("s/a/minimal-1.md", "[x](../b/Minimal-0.md)")):
            self.stage([path], text)
            with self.subTest(text), self.assertRaisesRegex(corpus.CorpusError, "links to a case"):
                self.split()
            self.stage([path])
        for path, text in (("shared/x.md", "[label]: ../a/minimal-1.md 'title'"),
                           ("shared/x.md", "[label]: <../a/minimal%2D1.md>"),
                           ("shared/x.md", "<obsidian://open?vault=v&file=a%2Fminimal-1%23part>"),
                           ("shared/x.md", "<file:///v/a/minimal-1.md>"),
                           ("shared/x.md", "<a class=x href='minimal-1.md'>"),
                           ("shared/x.md", "| [[minimal-1\\|text]] |"),
                           ("shared/x.md", "[x](minimal-1.md 'title')"),
                           (".made-notes.json", '{"shared/y.md": "see [[minimal-1]]"}'),
                           ("shared/x.canvas", '{"nodes": [{"type": "file", "file": "a/m\\u0069nimal-1.md"}]}'),
                           ("shared/x.canvas", '{"nodes": [{"type": "text", "text": "[[minimal-1]]"}]}'),
                           ("shared/x.base", "filters: file.name == 'minimal-1'")):
            self.stage([f"s/{path}"], text)
            with self.subTest(text), self.assertRaisesRegex(corpus.CorpusError, "links to a case"):
                self.split()
            (self.staging / "s" / path).unlink()
        self.assertFalse((self.root / corpus.CORPUS).exists())
        self.stage(["s/shared/MINIMAL-1.md"])
        with self.assertRaisesRegex(corpus.CorpusError, "has the name of a case"):
            self.split()
        (self.staging / "s/shared/MINIMAL-1.md").unlink()
        self.stage(["s/a/minimal-self.md"], "[[minimal-self]] to itself, but also `minimal-1` and "
                   "https://example.com/minimal-1 and [^1]\n\n[^1]: minimal-1")
        self.split()

    def test_refuses_a_link_to_a_case_of_an_earlier_batch_wherever_that_is(self):
        self.stage([f"s/a/minimal-{number}.md" for number in range(10)])
        self.split()
        visible, hidden = map(sorted, self.both())
        messages = set()
        for case in (visible[0], hidden[0]):
            self.stage(["s/d/new.md"], f"[[{pathlib.Path(case).stem}]]")
            with self.assertRaises(corpus.CorpusError) as refused:
                self.split()
            messages.add(str(refused.exception))
        self.assertEqual(messages, {"s/d/new.md links to a case. Link to a shared note instead"})
        self.stage(["s/d/new.md"])
        self.stage(["t/d/new.md"], f"[[{pathlib.Path(visible[0]).stem}]]")
        self.assertEqual(self.split(), {"s": [1, 0], "t": [1, 0]})

    def test_no_name_of_a_case_gets_into_a_temporary_folder(self):
        """A kill would leave it there."""
        self.stage(CASES)
        self.split()
        self.stage(["s/shared/new.md"])
        self.stage(["s/.made-notes.json"], '{"shared/made.md": ""}')
        temporary = self.root.parent / "temporary"
        temporary.mkdir()
        seen = set()

        def make_notes(vault, notes):
            make(vault, notes)
            seen.update(path.name for path in temporary.rglob("*.md"))

        make = corpus.capture_tool.make_notes
        with mock.patch.object(tempfile, "tempdir", str(temporary)), \
                mock.patch.object(corpus.capture_tool, "make_notes", make_notes):
            self.split()
        self.assertEqual(seen, {"made.md"})

    def test_refuses_made_notes_that_the_capture_tool_refuses(self):
        self.stage(["s/shared/old.md"])
        self.split()
        before = self.held.seal_file.read_text()
        for text, message in (("{", "Expecting"), ("[]", "made-notes"), ('{"a.txt": ""}', "ending in .md"),
                              ('{"../x.md": ""}', "ending in .md"), ('{"shared/x.md": 1}', "and texts"),
                              ('{"shared/new.md": ""}', "is there already"), ('{"shared/old.md": ""}', "is there already"),
                              ('{"shared/old.md/x.md": ""}', "is there already"),
                              ('{"shared/y.md": "", "shared/y.md/z.md": ""}', "cannot be made")):
            self.stage([*CASES, "s/shared/new.md"])
            self.stage(["s/.made-notes.json"], text)
            with self.subTest(text), self.assertRaisesRegex(corpus.CorpusError, message):
                self.split()
            self.assertEqual(self.held.seal_file.read_text(), before)
            self.assertEqual(self.both()[0], {"s/shared/old.md"})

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
        self.assertTrue(self.check())
        self.stage(["s/a/minimal-0.md"], "y")
        with self.assertRaisesRegex(corpus.CorpusError, "another text"):
            self.split()
        self.assertEqual(self.both(), before)

    def test_refuses_what_is_not_a_case_and_a_folder_in_the_repository(self):
        for path in ("s/a.md", "s/a/b/c.md", "s/a/b.txt", "s/.a/b.md", "s/shared/.x", ".made-notes.json"):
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
        with self.assertRaisesRegex(corpus.CorpusError, "not those of this checkout.*Recovery"):
            self.held.open()
        self.assertFalse(self.check())
        key.write_text(text)
        self.held.open()
        self.assertTrue(self.check())
        gone = self.held.folder.rename(self.root.parent / "gone")
        with self.assertRaisesRegex(corpus.CorpusError, "are not at"):
            self.held.open()
        gone.rename(self.held.folder)
        (self.root / corpus.SEAL).unlink()
        with self.assertRaisesRegex(corpus.CorpusError, "is not"):
            self.held.open()

    def check(self):
        return corpus.check(self.held.folder, self.root)

    def test_the_key_chooses_the_same_again_over_several_splits(self):
        self.stage(CASES)
        self.split()
        self.stage([f"s/a/minimal-new-{number}.md" for number in range(10)])
        self.split()
        self.assertTrue(self.check())
        # What is added without a split is part of no choice.
        self.stage(["s/a/minimal-direct.md"])
        (self.staging / "s/a/minimal-direct.md").rename(self.root / corpus.CORPUS / "s/a/minimal-direct.md")
        self.assertTrue(self.check())

    def test_notices_another_choice_even_if_it_is_sealed(self):
        self.stage(CASES)
        self.split()
        hidden = sorted(self.both()[1])[0]
        visible = next(case for case in sorted(self.both()[0]) if case.startswith("s/a/"))
        for old, new in ((hidden, visible), (hidden, None), (None, visible)):
            with self.subTest(old=bool(old), new=bool(new)), self.held.change() as changed:
                if old:
                    (changed / "vaults" / old).unlink()
                if new:
                    (changed / "vaults" / new).write_text("x")
            self.assertFalse(self.check())
            shutil.rmtree(self.held.folder)
            self.held.previous.rename(self.held.folder)
            self.held.seal_file.write_text(corpus.tree_sha256(self.held.folder))
            self.assertTrue(self.check())

    def test_the_command_says_ok_or_not_ok_and_nothing_else(self):
        for is_ok, text in ((True, "OK\n"), (False, "not OK\n"), (corpus.CorpusError("secret"), "not OK\n")):
            effect = {"side_effect": is_ok} if isinstance(is_ok, Exception) else {"return_value": is_ok}
            out, err = io.StringIO(), io.StringIO()
            with mock.patch.object(corpus, "check", **effect), mock.patch.object(sys, "argv", ["corpus.py", "check"]), \
                    contextlib.redirect_stdout(out), contextlib.redirect_stderr(err), \
                    self.assertRaises(SystemExit) as end:
                corpus.main()
            self.assertEqual((out.getvalue(), err.getvalue(), bool(end.exception.code)), (text, "", text != "OK\n"))

    def test_survives_an_interruption_at_any_moment(self):
        """Every step that changes the disk is once the last one."""
        self.stage(CASES)
        self.split()
        before = self.both()
        new = [f"s/a/minimal-new-{number}.md" for number in range(10)]
        backup = self.root.parent / "backup"
        for path in (self.root, self.held.folder):
            shutil.copytree(path, backup / path.name)
        steps = [(pathlib.Path, "rename"), (pathlib.Path, "replace"), (pathlib.Path, "write_text"),
                 (pathlib.Path, "mkdir"), (shutil, "copyfile"), (shutil, "rmtree"), (shutil, "copytree")]
        finished = False
        last = refused = 0
        while not finished:
            count = 0

            def patched(real):
                def step(*args, **kwargs):
                    nonlocal count
                    count += 1
                    if count > last:
                        raise Interrupted
                    return real(*args, **kwargs)
                return step

            self.stage(new)
            with contextlib.ExitStack() as patches:
                for owner, name in steps:
                    patches.enter_context(mock.patch.object(owner, name, patched(getattr(owner, name))))
                try:
                    self.split()
                    finished = True
                except Interrupted:
                    pass
            with self.subTest(step=last):
                self.assertTrue(any(map(self.held.is_sealed, (self.held.folder, self.held.new))))
                self.assertTrue(self.check())
                self.stage(new)
                try:
                    self.split()
                except corpus.CorpusError:
                    # Complete, but stopped right before the seal. Another checkout may need it.
                    refused += 1
                    self.assertFalse(self.held.is_sealed(self.held.new))
                    self.held.new.rename(self.held.beside(".aside"))
                    self.split()
                self.assertTrue(self.check())
                visible, hidden = self.both()
                self.assertFalse(visible & hidden)
                self.assertEqual(visible | hidden, {*CASES, *new})
                self.assertEqual(len(hidden), len(before[1]) + 2)
                for old, now in zip(before, (visible, hidden)):
                    self.assertLessEqual(old, now)
            for path in (self.root, self.held.folder.parent, self.staging):
                shutil.rmtree(path, ignore_errors=True)
            shutil.copytree(backup / self.root.name, self.root)
            shutil.copytree(backup / self.held.folder.name, self.held.folder)
            last += 1
        self.assertGreater(last, 20)
        self.assertEqual(refused, 2, "before the seal is written, and before it is in place")

    def test_a_checkout_that_is_behind_reads_the_version_before_and_changes_nothing(self):
        self.stage(CASES)
        self.split()
        seal = self.held.seal_file.read_text()
        self.stage([f"s/a/minimal-new-{number}.md" for number in range(5)])
        self.split()
        self.held.seal_file.write_text(seal)
        self.assertTrue(self.check())
        with self.assertRaisesRegex(corpus.CorpusError, "newer than this checkout.*Recovery"):
            self.held.open()

    def test_a_complete_version_of_another_checkout_is_kept(self):
        """It is swapped in when that checkout comes to it, and until then this one changes nothing."""
        self.stage(CASES)
        self.split()
        seal = self.held.seal_file.read_text()
        self.stage([f"s/a/minimal-new-{number}.md" for number in range(10)])
        with mock.patch.object(corpus.HeldBack, "replace", side_effect=Interrupted), self.assertRaises(Interrupted):
            self.split()
        theirs, tree = self.held.seal_file.read_text(), corpus.tree_sha256(self.held.new)
        self.held.seal_file.write_text(seal)
        with self.assertRaisesRegex(corpus.CorpusError, "is complete.*Recovery"):
            self.capture("done()\n")
        self.stage([f"s/b/minimal-more-{number}.md" for number in range(10)])
        with self.assertRaisesRegex(corpus.CorpusError, "is complete.*Recovery"):
            self.split()
        self.assertEqual(corpus.tree_sha256(self.held.new), tree)
        self.assertTrue(self.check())
        self.held.seal_file.write_text(theirs)
        self.split()
        self.assertTrue(self.check())
        self.assertEqual(len(self.both()[1]), 8)

    def test_a_version_with_cases_of_its_own_is_kept(self):
        self.stage(CASES)
        self.split()
        shutil.copytree(self.held.folder, self.held.previous, dirs_exist_ok=True)
        (self.held.previous / "vaults/s/a/minimal-lost.md").write_text("x")
        tree = corpus.tree_sha256(self.held.previous)
        for _ in range(2):
            self.capture("done()\n")
        kept, = self.held.folder.parent.glob("held-back.kept-*")
        self.assertEqual(corpus.tree_sha256(kept), tree)

    def test_every_version_has_its_hash_in_case_the_one_here_is_lost(self):
        self.stage(CASES)
        self.split()
        seal = self.held.seal_file.read_text()
        self.assertEqual((self.held.folder / ".seal").read_text(), seal)
        self.capture("done()\n(out / 'x').write_text('x')\n")
        self.held.seal_file.write_text(seal)
        with self.assertRaisesRegex(corpus.CorpusError, "newer"):
            self.held.open()
        shutil.copyfile(self.held.folder / ".seal", self.held.seal_file)
        self.held.open()
        self.assertTrue(self.check())

    def test_hidden_files_are_no_vaults_and_no_cases(self):
        self.stage(CASES)
        self.split()
        for path in (".DS_Store", ".x/a/b.md", "s/a/.b.md"):
            (self.held.folder / "vaults" / path).parent.mkdir(parents=True, exist_ok=True)
            (self.held.folder / "vaults" / path).write_text("x")
        self.assertTrue(self.check())
        self.capture("done()\n")
        self.assertEqual([path.name for path in (self.held.folder / "captures").iterdir()], ["s"])

    def test_the_command_has_no_traceback_for_a_damaged_record(self):
        self.stage(CASES)
        self.split()
        for text in ('[{"smallest": 2, "cases": [1]}]', '[{"smallest": "2", "cases": ["a"]}]', "[1]", "{", "{}",
                     '[{"smallest": 2, "cases": ["no-slash"]}]', "[" * 100_000):
            (self.held.folder / "batches.json").write_text(text)
            self.held.seal_file.write_text(corpus.tree_sha256(self.held.folder))
            with self.subTest(text[:40]), mock.patch.object(corpus, "ROOT", self.root):
                self.assertFalse(corpus.is_as_chosen(self.held.folder))

    def test_only_one_run_changes_it(self):
        self.stage(CASES)
        with self.held.lock(), self.assertRaisesRegex(corpus.CorpusError, "another run"):
            self.split()

    def test_the_hash_is_that_of_notesmith_parity(self):
        """tests/held_back.rs has the same files and the same hash."""
        folder = self.root.parent / "tree"
        (folder / "a/.hidden").mkdir(parents=True)
        for path in ("b", "a/\u00fc \U0001f600.md", ".DS_Store", "a/.hidden/x"):
            (folder / path).write_text("x")
        (folder / "b").chmod(0o755)
        self.assertEqual(corpus.tree_sha256(folder), TREE)
        (folder / "link").symlink_to("a")
        with self.assertRaisesRegex(corpus.CorpusError, "no links"):
            corpus.tree_sha256(folder)

    def capture(self, script):
        tool = self.root.parent / "capture.py"
        tool.write_text("#!/usr/bin/env python3\nimport json, pathlib, sys\n"
                        "vault, out = pathlib.Path(sys.argv[4]), pathlib.Path(sys.argv[6])\n"
                        "def done(rejected=()):\n"
                        "    out.mkdir()\n"
                        "    (out / 'capture.json').write_text(json.dumps({'rejected': rejected}))\n" + script)
        tool.chmod(0o755)
        with mock.patch.object(corpus, "CAPTURE", tool):
            return corpus.capture(self.held)

    def test_captures_all_and_says_only_how_many_were_rejected(self):
        self.stage([*CASES, *(path.replace("s/", "t/", 1) for path in CASES)])
        self.split()
        self.assertEqual(self.capture("done()\n"), 0)
        self.assertEqual(self.capture("done(['x'] if vault.name == 's' else ['y', 'z'])\nsys.exit(3)\n"), 3)
        record = self.held.folder / "captures/s/capture.json"
        before = record.read_text()
        for script, message in (("sys.exit(1)\n", "a capture failed"), ("out.mkdir()\n", "no record")):
            with self.assertRaisesRegex(corpus.CorpusError, message):
                self.capture(script)
        self.assertEqual(record.read_text(), before)
        self.assertTrue(self.check())
        self.assertFalse(self.held.new.exists())

    def test_the_folder_can_be_moved(self):
        default = corpus.held_back_folder({"XDG_DATA_HOME": "/d"})
        self.assertEqual(default, pathlib.Path("/d/notesmith-parity-held-back"))
        self.assertEqual(corpus.held_back_folder({"XDG_DATA_HOME": "/d", corpus.VARIABLE: "/own"}), pathlib.Path("/own"))


if __name__ == "__main__":
    unittest.main()
