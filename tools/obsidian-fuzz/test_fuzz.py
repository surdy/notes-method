"""Tests without Obsidian and without a parser: stand-ins say what differs.

    python3 -m unittest discover tools/obsidian-fuzz
"""

import contextlib
import io
import json
import pathlib
import sys
import tempfile
import threading
import unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import fuzz  # noqa: E402
import generate  # noqa: E402
import look  # noqa: E402
import shrink  # noqa: E402

TEXTS = ["# One\n\ntext *a*\n", "| a |\n| - |\n| b |\n", "- a\n- b\n", "<b>a</b>\n", "![[a]]\n"]
# Stands in for notesmith-parity. The notes say themselves what is wrong with them.
JUDGE = """
import json, os, pathlib, sys, time
root, notes = pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[-1]).read_text().splitlines()
corpus = root / "test-fixtures/obsidian-parity/corpus"
captured = json.loads((root / "test-fixtures/obsidian-parity/captures/fuzz/capture.json").read_text())["documents"]
if "shared/Harbour.md" not in [document["path"] for document in captured]:
    sys.exit("a parser needs the texts of embedded notes")
for note in notes:
    print(json.dumps({"begin": note}), flush=True)
    text = (corpus / note).read_text()
    if "HANG" in text or "BUSY" in text and len(notes) > 1:
        time.sleep(60)
    if "ABORT" in text:
        os.abort()
    failures = []
    def fail(kind, feature, group):
        failures.append({"kind": kind, "feature": feature, "group": group, "path": "p", "obsidian": "a", "candidate": "b"})
    if "@@" in text:
        fail("html/strict-off", "tags", "p: text")
    if "@@" in text or "##" in text:
        fail("html/strict-on", "tags", "p: text")
    if "==@" in text:
        fail("metadata/listItems", "listItems", "listItems: no")
    print(json.dumps({"note": note, "failures": failures}), flush=True)
"""


class FakeObsidian:
    def __init__(self, stop=None):
        self.launches = []

    def close(self):
        pass

    def launch(self, vault, turns, out):
        texts = {path.relative_to(vault).as_posix(): path.read_text() for path in vault.rglob("*.md")}
        self.launches.append(sorted(name for name in texts if name.startswith("notes/")))
        out.mkdir(parents=True)
        if bad := [name for name, text in texts.items() if "CRASH" in text]:
            (out / "drawing").write_text(json.dumps([*bad, next(iter(texts))]))
            raise look.capture.CaptureError("Obsidian does not get any further")
        for turn in turns:
            notes = {}
            for name in turn["documents"]:
                if "NEVER" in texts[name] or "LATE" in texts[name] and turn["at_once"] > look.AT_ONCE_AGAIN:
                    notes[name] = {"error": "not settled"}
                    continue
                notes[name] = {"mermaid": []}
                page = '<span class="internal-embed">' if "EMBED" in texts[name] else f"<p>{texts[name]}</p>"
                save(out / turn["output"] / look.capture.file_name(turn["page"], name), page)
            if turn["metadata"]:
                for name in texts:
                    save(out / turn["output"] / look.capture.file_name("metadata", name), "{}")
            save(out / turn["output"] / "batch.json", json.dumps({"notes": notes, "errors": [], "vault_id": "v"}))


def save(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def in_folder(test):
    folder = tempfile.TemporaryDirectory()
    test.addCleanup(folder.cleanup)
    return pathlib.Path(folder.name)


class Generate(unittest.TestCase):
    def test_a_seed_and_a_number_make_a_note(self):
        one, other = (generate.Generator(7, {}, TEXTS) for _ in range(2))
        notes = [one.note(number) for number in range(400)]
        self.assertEqual([other.note(number) for number in reversed(range(400))], notes[::-1])
        self.assertEqual(one.sha256, other.sha256)
        self.assertNotEqual([generate.Generator(8, {}, TEXTS).note(number) for number in range(400)], notes)
        self.assertGreater(len(set(notes)), 300)

    def test_the_hash_covers_options_and_sources(self):
        hashes = {generate.Generator(7, options, texts).sha256
                  for options in ({}, {"html": True}) for texts in (TEXTS, TEXTS[:2])}
        self.assertEqual(len(hashes), 4)

    def test_no_note_has_what_is_left_out(self):
        for options in ({}, {"html": True, "embeds": True, "undecided": True}):
            made = generate.Generator(3, options)
            notes = [made.note(number) for number in range(3000)]
            for text in notes:
                self.assertIsNone(generate.left_out(text, options))
                text.encode()
            self.assertEqual(any("![[" in text for text in notes), bool(options))
            self.assertEqual(any(generate.HTML.search(text) for text in notes), bool(options))
            self.assertTrue(made.left_out)

    def test_every_class_that_is_left_out(self):
        everything = {"html": True, "embeds": True, "undecided": True}
        for text, reason in {
            '<IFRAME src="https://example.com">': "approved: iframe",
            "</form>": "approved: form",
            "< dialog open>": "approved: dialog",
            '<b style="position: fixed">a</b>': "approved: style with other properties",
            "![a](file:///a.png)": "approved: image with a file: address",
            '<a rel="next">': "approved: rel",
            '<a class="internal-link">': "approved: names of the app",
            '<a data-href="a">': "approved: names of the app",
            '<b id="__a">': "approved: id or name with __",
            '<img src="a" name="b">': "approved: name of an image",
            "![[ ]]": "Obsidian never finishes it",
            "HTTP://a.C": "address of a real host",
            "www.example.co": "address of a real host",
            "a@example.con": "address of a real host",
            " \n": "empty",
            "a" * 2001: "too long",
        }.items():
            self.assertEqual(generate.left_out(text, everything), reason, text)
        for text, reason in {"<b>": "option: raw HTML", "<!-- a": "option: raw HTML", "![[a]]": "option: embeds", "<svg>": "undecided: svg",
                             "<math>": "undecided: math", "<template>": "undecided: template", "```base\n": "undecided: base"}.items():
            self.assertEqual(generate.left_out(text, {}), reason, text)
            self.assertIsNone(generate.left_out(text, everything), text)
        for text in ("a < b", "<https://example.com>", "<lamp@example.com>", "1 <2", "http://a", "www.example.com.", "a@b", "https://a@www.example.org/a.b", "![a](https://example.com)"):
            self.assertIsNone(generate.left_out(text, {}), text)
        self.assertIsNone(generate.left_out('<b style="color: red; margin-top:1px">', everything))

    def test_only_our_own_notes_are_changed(self):
        self.assertEqual(generate.SOURCES, ("handwritten", "interactions", "links"))
        self.assertGreater(len(generate.sources()), 1000)

    def test_all_addresses_are_reserved_for_examples(self):
        for address in generate.ADDRESSES:
            if "." in address and not address.startswith("tel"):
                self.assertRegex(address.lower(), r"example\.(com|org)")


class Shrink(unittest.TestCase):
    def shrink(self, jobs, differs, **options):
        asked = []

        def look(texts, kinds):
            asked.append(len(texts))
            return {name: {(kind, key) for kind in kinds[name] for key in differs(text)} for name, text in texts.items()}

        return shrink.shrink(jobs, look, **options), asked

    def test_only_what_differs_is_left(self):
        def differs(text):
            return {"g"} if "|" in text and "*" in text[text.index("|"):] else set()

        text = "Some text\n\n" * 20 + "a | b\n\nmore\n\n*c* and\n" + "- item\n" * 30
        [(short, done)], asked = self.shrink([(text, "k", "g")], differs)
        self.assertEqual((short, done), ("|*", True))
        self.assertLess(len(asked), 12)

    def test_another_difference_does_not_count(self):
        def differs(text):
            return {"g"} if "ab" in text else {"other"}

        [(short, _)], _ = self.shrink([("xx ab yy", "k", "g")], differs)
        self.assertEqual(short, "ab")

    def test_letters_and_line_endings_get_simpler(self):
        def differs(text):
            return {"g"} if text.count("[") == 2 and text[1:].split("[")[0].strip("\r\n") and len(text.splitlines()) == 2 else set()

        [(short, _)], _ = self.shrink([("[水水\r\n[", "k", "g")], differs)
        self.assertEqual(short, "[a\n[")

    def test_many_at_once_with_few_tries_each(self):
        jobs = [(f"{'x' * number}@{'y ' * 200}@", "k", "g") for number in range(20)]
        with mock.patch.multiple(shrink, CANDIDATES=800, FEWEST=10):
            shrunk, asked = self.shrink(jobs, lambda text: {"g"} if text.count("@") == 2 else set())
        self.assertEqual(shrunk, [("@@", True)] * 20)
        self.assertLessEqual(max(asked), 800)

    def test_what_is_not_finished_says_so(self):
        [(short, done)], _ = self.shrink([("a" * 99 + "@", "k", "g")], lambda text: {"g"} if "@" in text else set(), steps=1)
        self.assertFalse(done)
        self.assertLess(len(short), 100)

    def test_what_is_not_allowed_is_not_asked(self):
        def allowed(text):
            return len(text) != 1

        [(short, done)], _ = self.shrink([("abc@", "k", "g")], lambda text: {"g"} if "@" in text else set(), allowed=allowed)
        self.assertEqual((len(short), done), (2, True))


class Look(unittest.TestCase):
    def setUp(self):
        self.stop, self.obsidian = threading.Event(), FakeObsidian()
        self.judge = look.Judge([sys.executable, "-c", JUDGE], self.stop, seconds=1)
        self.look = look.Look(self.obsidian, self.judge, self.stop, jobs=2, folder=in_folder(self))

    def groups(self, answer):
        return [fuzz.key(failure) for failure in answer["failures"]]

    def test_what_differs_comes_with_its_note(self):
        found = self.look({"a": "fine", "b": "x @@", "c": "x ==@"})
        self.assertEqual(found["a"], {"failures": []})
        self.assertEqual(self.groups(found["b"]), [("html", "tags", "p: text")] * 2)
        self.assertEqual(self.groups(found["c"]), [("metadata", "listItems", "listItems: no")])

    def test_only_the_kind_that_was_asked_for(self):
        found = self.look({"a": "@@ ==@", "b": "@@ ==@"}, {"a": ["html/strict-on"], "b": ["metadata/listItems"]})
        self.assertEqual([entry["kind"] for name in "ab" for entry in found[name]["failures"]], ["html/strict-on", "metadata/listItems"])

    def test_a_note_that_takes_obsidian_down_is_found(self):
        notes = {f"n{number:02}": "fine" for number in range(40)} | {"bad": "CRASH", "other": "@@"}
        found = self.look(notes)
        self.assertEqual(found.keys(), notes.keys())
        self.assertEqual([name for name, answer in found.items() if "no_answer" in answer], ["bad"])
        self.assertEqual(len(found["other"]["failures"]), 2)
        self.assertLess(len(self.obsidian.launches), 8)

    def test_it_gives_up_when_nothing_works(self):
        found = self.look({f"n{number}": "CRASH" for number in range(4)})
        self.assertTrue(all("no_answer" in answer for answer in found.values()))

    def test_a_note_that_does_not_settle_is_tried_again(self):
        found = self.look({"a": "LATE", "b": "NEVER", "c": "fine"})
        self.assertEqual(found, {"a": {"failures": []}, "b": {"no_answer": "not settled"}, "c": {"failures": []}})

    def test_a_parser_that_crashes_or_never_ends_is_a_failure(self):
        found = self.look({"a": "@@", "b": "ABORT", "c": "HANG", "d": "BUSY", "e": "@@"})
        self.assertEqual(self.groups(found["b"]), [("all", "no answer", "signal 6")])
        self.assertEqual(self.groups(found["c"]), [("all", "no answer", "more than 1 s")])
        self.assertEqual(found["d"], {"failures": []})
        self.assertEqual([len(found[name]["failures"]) for name in "ae"], [2, 2])

    def test_a_judge_that_fails_by_itself_ends_the_run(self):
        self.look.judge = look.Judge([sys.executable, "-c", "import sys; sys.exit('bad')"], self.stop)
        with self.assertRaisesRegex(look.LookError, "bad"):
            self.look({"a": "a"})

    def test_an_embed_on_the_page_only_counts_with_the_option(self):
        self.assertEqual(self.look({"a": "EMBED @@"}), {"a": {"failures": [], "embeds": True}})
        self.look.embeds = True
        self.assertEqual(len(self.look({"a": "EMBED @@"})["a"]["failures"]), 2)

    def test_many_notes_are_more_than_one_launch(self):
        with mock.patch.object(look, "A_LAUNCH", 10):
            found = self.look({f"n{number}": "@@" for number in range(35)})
        self.assertEqual(len(found), 35)
        self.assertEqual(sorted(map(len, self.obsidian.launches)), [8, 9, 9, 9])


class Check(unittest.TestCase):
    def setUp(self):
        self.vault, self.captures = in_folder(self) / "v", in_folder(self) / "c"
        documents = []
        for name in ("a", "b", "c", "d"):
            save(self.vault / f"x/{name}.md", name)
            made = {"metadata": {}}
            for page in look.PAGES:
                made[page] = {}
                save(self.captures / page / f"x/{name}.html", f"<p>{name}</p>")
            save(self.captures / f"metadata/x/{name}.json", "{}")
            documents.append({"path": f"x/{name}.md", "captures": made})
        save(self.captures / "capture.json", json.dumps({"documents": documents}))

    def check(self):
        return look.check(FakeObsidian(), captures=self.captures, vault=self.vault)

    def test_the_same_is_fine(self):
        self.assertEqual(self.check(), ({"pages": 4, "metadata": 4}, []))

    def test_any_difference_is_told(self):
        save(self.captures / "html/strict-on/x/b.html", "<p>other</p>")
        save(self.captures / "metadata/x/c.json", "{1}")
        self.assertEqual(self.check()[1], ["x/b.md (html/strict-on)", "x/c.md (metadata)"])


class Rounds(unittest.TestCase):
    """The whole command, except that some of the notes are given and nothing is Obsidian."""

    NOTES = ("Some text @@ and *more*\n", "- a ==@ b\n- c\n", "ABORT a\n", "@@@@@ with more\n", "## here\n", "NEVER\n")

    def setUp(self):
        self.work = in_folder(self) / "work"
        generated = generate.Generator.note
        judge = in_folder(self) / "judge.py"
        judge.write_text(JUDGE)
        self.command = ["run", "--work", str(self.work), "--count", "50", "--jobs", "1", "--judge", f"{sys.executable} {judge}"]
        self.corpus = in_folder(self)
        self.captured, self.flaky = [], []
        for target, name, new in (
            (generate.Generator, "note", lambda made, at: self.NOTES[at] if at < len(self.NOTES) else generated(made, at).replace("#", "")),
            (look, "Obsidian", FakeObsidian), (fuzz, "checked", lambda *_: {"pages": 1, "metadata": 1}), (fuzz, "CORPUS", self.corpus),
            (fuzz, "judge_command", lambda args: args.judge.split()), (fuzz, "capture_notes", self.capture), (look, "A_NOTE", 5),
            (fuzz, "known_groups", lambda judge: {("metadata", "listItems", "listItems: no"): [("links/a/b.md", "- a")]}),
        ):
            patch = mock.patch.object(target, name, new)
            patch.start()
            self.addCleanup(patch.stop)

    def capture(self, work, judge, jobs, notes, number):
        self.captured.append(notes)
        looking = look.Look(FakeObsidian(), judge, threading.Event())
        found = looking({f"c{at}": text for at, text in enumerate(notes.values())})
        return {name: {"failures": []} if text in self.flaky else found[f"c{at}"] for at, (name, text) in enumerate(notes.items())}

    def fuzz(self, *more):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as said:
            status = fuzz.main([*self.command, *more])
        return status, said.getvalue()

    def notes(self, folder):
        return {path.relative_to(folder).as_posix(): path.read_text() for path in folder.rglob("*.md")}

    def test_every_new_group_becomes_one_short_note(self):
        self.assertEqual(self.fuzz("--add")[0], 0)
        found = self.notes(self.work / "notes")
        self.assertEqual(found, {f"{folder}/{fuzz.note_name(text)}.md": text for folder, text in (("tags", "##"), ("no-answer", "ABORT"))})
        self.assertEqual(self.notes(self.corpus), found)
        report = (self.work / "report.md").read_text()
        for part in ("## New cases", "## Known groups", "`links/a/b.md`", "signal 6", '"NEVER\\n"', "seed 1", "**5 notes differ, 10.20 %**"):
            self.assertIn(part, report)

    def test_a_known_group_gets_a_note_if_asked(self):
        self.fuzz()
        before = sum(map(len, self.captured))
        self.fuzz("--known")  # goes on with the same round
        self.assertEqual(sum(map(len, self.captured)), before + 1)
        self.assertEqual({name.split("/")[0] for name in self.notes(self.work / "notes")}, {"tags", "no-answer", "list-items"})

    def test_a_note_given_by_hand_gets_a_case_also_in_a_known_group(self):
        own = in_folder(self)
        save(own / "1.md", "more ==@\n")
        save(own / "2.md", "fine\n")
        self.fuzz("--notes", str(own))
        self.assertEqual({name.split("/")[0] for name in self.notes(self.work / "notes")}, {"tags", "no-answer", "list-items"})
        report = (self.work / "report.md").read_text()
        for part in ("**5 notes differ, 10.20 %**", "and 2 notes given by hand", "(by hand)", '`"fine\\n"`: the same'):
            self.assertIn(part, report)

    def test_what_the_capture_tool_does_not_confirm_is_no_case(self):
        self.flaky = ["@@", "##", "@@@", "@@@@"]
        self.fuzz()
        self.assertEqual({name.split("/")[0] for name in self.notes(self.work / "notes")}, {"no-answer"})
        self.assertIn("## Only in the quick way", (self.work / "report.md").read_text())

    def test_it_goes_on_after_a_stop(self):
        with mock.patch.object(fuzz.Round, "confirm", side_effect=KeyboardInterrupt):
            self.assertEqual(self.fuzz()[0], 130)
        launches = []
        with mock.patch.object(FakeObsidian, "launch", side_effect=launches.append), \
                mock.patch.object(fuzz.Round, "confirm", lambda *_: {}):
            self.assertEqual(self.fuzz()[0], 0)
        self.assertEqual(launches, [])

    def test_another_round_needs_another_folder(self):
        self.fuzz()
        status, said = self.fuzz("--seed", "2")
        self.assertEqual(status, 1)
        self.assertIn("seed", said)

    def test_a_folder_with_something_else_is_refused(self):
        save(self.work / "mine", "")
        self.assertEqual(self.fuzz()[0], 1)


class Parts(unittest.TestCase):
    def test_the_same_difference_in_another_place_is_one(self):
        def group(what, *more):
            return ("html", "footnote", what, *more)

        shrunk = {group("p > a > #text: text"): "[^A]", group("h1 > del > a > #text: text"): "# ~~[^A]~~", group("p > a > #text: missing"): "x[^A]",
                  group("div > #text: text"): "[^B]c", group("p > a > #text: text", 0): "[^A]"}
        self.assertEqual(fuzz.elsewhere({name: [{"text": text}] for name, text in shrunk.items()}),
                         {group("h1 > del > a > #text: text"): group("p > a > #text: text")})

    def test_a_note_given_by_hand_is_a_group_of_its_own(self):
        failure = {"kind": "html/strict-on", "feature": "a", "group": "b", "candidate": ""}
        groups = fuzz.by_group([("xx", [failure]), ("yyy", [failure]), ("z", [failure])], ["n", "yyy"])
        self.assertEqual({group: [text for text, _, _ in found] for group, found in groups.items()},
                         {("html", "a", "b"): ["z", "xx"], ("html", "a", "b", 1): ["yyy"]})

    def test_a_known_group_with_another_feature_is_pointed_out(self):
        self.assertEqual(fuzz.other_features("- a $x$", [("a", "- a"), ("b", "*a*")]), ["math"])
        self.assertEqual(fuzz.other_features("- a", [("a", "- a")]), [])

    def test_a_reason_of_no_answer_is_a_group(self):
        failure = {"kind": "html/strict-on", "feature": "no answer", "group": "panicked", "candidate": "index 12 of 5\nmore"}
        self.assertEqual(fuzz.key(failure), ("html", "no answer", "panicked: index 0 of 0"))

    def test_nothing_in_the_report_is_invisible(self):
        self.assertEqual(fuzz.shown("a\u200b`\r"), '`` "a\\u{200b}`\\r" ``')

    def test_a_note_that_is_there_is_not_added_again(self):
        folder = in_folder(self)
        self.assertEqual(fuzz.save_notes(folder, {"a/1.md": "x", "b/1.md": "x", "b/2.md": "y"}), 2)
        self.assertEqual(fuzz.save_notes(folder, {"c/2.md": "y"}), 0)

    def test_the_known_groups_come_with_the_texts_of_the_corpus(self):
        class AllFail:
            def failures(self, root, notes):
                return {note: [{"kind": "metadata/a", "feature": "a", "group": "g", "candidate": ""}] for note in notes}

        [cases] = fuzz.known_groups(AllFail()).values()
        names = {name for name, _ in cases}
        self.assertFalse([name for name in names if "/shared/" in name and name.startswith(("links/", "fuzz/"))])
        self.assertGreater(len(names), 2000)


if __name__ == "__main__":
    unittest.main()
