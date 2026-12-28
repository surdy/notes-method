"""Tests without Obsidian and without a parser: stand-ins say what differs.

    python3 -m unittest discover tools/obsidian-fuzz
"""

import contextlib
import html.parser
import io
import json
import pathlib
import re
import sys
import tempfile
import threading
import types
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
import json, os, pathlib, resource, sys, time
if sys.argv[1:] == ["fingerprint"]:
    print(FINGERPRINT)
    sys.exit()
root, notes = pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[-1]).read_text().splitlines()
corpus = root / "test-fixtures/obsidian-parity/corpus"
captured = json.loads((root / "test-fixtures/obsidian-parity/captures/fuzz/capture.json").read_text())["documents"]
if "--like" not in sys.argv:
    sys.exit("a verdict must not depend on the other notes")
if "shared/Harbour.md" not in [document["path"] for document in captured]:
    sys.exit("a parser needs the texts of embedded notes")
for note in notes:
    print(json.dumps({"begin": note}), flush=True)
    text = (corpus / note).read_text()
    if "HANG" in text or "BUSY" in text and len(notes) > 1:
        time.sleep(60)
    if "ABORT" in text:
        if resource.getrlimit(resource.RLIMIT_CORE)[0] != 1:
            time.sleep(60)  # like a core dump on a busy machine
        os.abort()
    failures = []
    def fail(kind, feature, group):
        failures.append({"kind": kind, "feature": feature, "group": group, "path": "p", "obsidian": "a", "candidate": "b", "approved": []})
    if "@@" in text:
        fail("html/strict-off", "tags", "p: text")
    if "@@" in text or "##" in text:
        fail("html/strict-on", "tags", "p: text")
    if "==@" in text:
        fail("metadata/listItems", "listItems", "listItems: no")
    if "SHIFTED" in text:
        failures.append({"kind": "metadata/links", "approved": ["approved: positions"]})
    if "SVG" in text:
        fail("html/strict-off", "tags", "p: more")
        failures[-1]["approved"] = ["approved: math", "approved: svg"]
    print(json.dumps({"note": note, "failures": failures}), flush=True)
""".replace("FINGERPRINT", repr("0" * 64))


class FakeObsidian:
    def __init__(self, stop=None):
        self.launches = []

    def close(self):
        pass

    def launch(self, vault, turns, out):
        texts = {path.relative_to(vault).as_posix(): path.read_text() for path in vault.rglob("*.md")}
        self.launches.append(sorted(name for name in texts if name.startswith("notes/")))
        out.mkdir(parents=True)
        bad = [name for name, text in texts.items() if "CRASH" in text]
        for turn in turns:
            # The second turn fails if the first one had errors, so that only that one is finished.
            if bad and (turn is not turns[0] or not any("ERROR" in text for text in texts.values())):
                (out / "drawing").write_text(json.dumps([*bad, next(iter(texts))]))
                raise look.capture.CaptureError("Obsidian does not get any further")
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
                    if "NOMETA" not in texts[name]:
                        save(out / turn["output"] / look.capture.file_name("metadata", name), "{}")
            errors = ["Error: somewhere"] if any("ERROR" in text for text in texts.values()) else []
            save(out / turn["output"] / "batch.json", json.dumps({"notes": notes, "errors": errors, "errors_in_all": 25 * len(errors), "vault_id": "v"}))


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
        for options in ({}, {"html": True, "embeds": True}):
            made = generate.Generator(3, options)
            notes = [made.note(number) for number in range(3000)]
            for text in notes:
                self.assertIsNone(generate.left_out(text, options))
                text.encode()
            self.assertEqual(any("![[" in text for text in notes), bool(options))
            self.assertEqual(any(generate.HTML.search(text) for text in notes), bool(options))
            self.assertTrue(made.left_out.found)
            for reason, (count, texts) in made.left_out.found.items():
                self.assertTrue(1 <= len(texts) <= min(count, 3), reason)
                self.assertEqual({generate.left_out(text, options) for text in texts}, {reason})

    EVERYTHING = {"html": True, "embeds": True}

    def left_out(self, text):
        return generate.left_out(text, self.EVERYTHING)

    def test_html_as_people_write_it(self):
        options = {"html": True, "embeds": True, "usual_html": True}
        made, other = generate.Generator(5, options, []), generate.Generator(5, options)
        notes = [made.note(number) for number in range(3000)]
        self.assertEqual(notes, [other.note(number) for number in range(3000)])
        everything = "\n".join(notes)
        for part in ("<div><table>", "<center><table", "<center>\n  <table", "<details><table", '<p align="center">\n  <a href', "<details open>", "</summary>\n\n", "<figcaption>",
                     "<dl>", "<dd>", "<kbd>", "<sub>", "<sup>", "<mark>", "<abbr title", 'width="120" height="80"', "<ul>\n<li>", 'colspan="2"', 'style="display: flex',
                     "<!-- one\n\ntwo -->", "<pre>\n", "> <div", "- <table", "[^1]: <", "| <", "    <td>", "<div>\n\n", "![[lamp.png]]", "<iframe", "\r\n"):
            self.assertIn(part, everything)
        for option in ("html", "embeds"):  # nothing of the other grammar changes
            before = generate.Generator(5, {option: True}, [])
            self.assertNotIn("figcaption", "".join(before.note(number) for number in range(1000)))

        class Tags(html.parser.HTMLParser):
            """Whether each element ends where it should. An `li` does so by itself."""

            ALONE = ("br", "hr", "img", "input", "wbr", "source", "col", "li")

            def __init__(self, text):
                super().__init__()
                self.open, self.right = [], True
                self.feed(text)
                self.close()
                self.right = self.right and not self.open

            def handle_starttag(self, tag, _):
                if tag not in self.ALONE:
                    self.open.append(tag)

            def handle_endtag(self, tag):
                if tag not in self.ALONE:
                    self.right = self.right and bool(self.open) and self.open.pop() == tag

        def right(notes):
            return sum(Tags(re.sub(r"```.*?```", "", text, flags=re.DOTALL)).right for text in notes) / len(notes)

        self.assertTrue(0.7 < right(notes) < 0.95)
        with mock.patch.object(generate.UsualHtml, "slip", lambda _, text: text):
            self.assertEqual(right([made.note(number) for number in range(1000)]), 1)

    def test_ordinary_notes(self):
        for options in ({"usual": True}, {"usual": True, "html": True, "embeds": True}):
            made, other = generate.Generator(5, options, []), generate.Generator(5, options)
            notes = [made.note(number) for number in range(2000)]
            self.assertEqual(notes, [other.note(number) for number in range(2000)])
            everything = "\n".join(notes)
            for part in ("[[##Boats]]", "[[^^crane]]", "==🔴", "$5 and $10", "\n^a1\n", "internal-link;", "|     |     |", "\\begin{aligned}", '  "tags": ["boat"],', "cssclass: wide",
                         "- [x] ", "\n\t- ", "\n    - ", "\n   - ", "\n1. ", "\n1) ", "> > ", "> [!faq]", "> - [ ] ", "[^tide]: ", "[1]: https", "|100x50](", "```js\n", "~~~", ":---:", "%%\n",
                         "___", "* * *", "===", "\r\n", "\\- ", "[mail](mailto", "key:: value"):
                self.assertIn(part, everything)
            for part in ("![[lamp.png#invert|100]]", "![[Timetable.pdf#height=200]]", "![[Tide chart.canvas]]", "![[Harbour#^crane]]", "<kbd>", "Array<number>"):
                (self.assertIn if "html" in options else self.assertNotIn)(part, everything)
            self.assertLess(sum(count for count, _ in made.left_out.found.values()), 250)
            self.assertLess(max(map(len, notes)), generate.LONGEST + 1)
        before = generate.Generator(5, {}, [])
        self.assertNotIn("[[^^crane]]", "".join(before.note(number) for number in range(1000)))

    def test_ordinary_notes_are_right_and_of_every_kind(self):
        options = {"usual": True}
        with mock.patch.object(generate, "slip_of_hand", lambda text, _: text):
            made = generate.Generator(5, options, [])
            right = [made.note(number) for number in range(2000)]
        made = generate.Generator(5, options, [])
        slips = sum(made.note(number) != text for number, text in enumerate(right))
        self.assertTrue(300 < slips < 500, slips)

        for part, least in {
            r"\n\t- ": 120, r"\n  - ": 200, r"\n    - ": 80,  # as different editors indent
            r"\|\n\n\^a1\n": 35, r"\n>.*\n\n\^a1\n": 60, r"\n[-*+] .*\n\n\^a1\n": 40,  # the id of a block that ends before
            "==[🔴🟠🟡🟢🔵🟣]": 40, "==[🟥🟧🟨🟩🟦🟪]": 40, r"\]\(<Old Mill\.md>\)": 40,
        }.items():
            found = sum(bool(re.search(part, text.replace("\r\n", "\n"))) for text in right)
            self.assertGreater(found, least, part)
        for text in right:
            self.assertNotRegex(text, r"\b(Https?://|Www\.)")
            fields = re.match(r"---\r?\n(.*?)\r?\n---\r?\n", text, re.DOTALL)
            names = re.findall(r"^([^\s:#{}-][^:\n]*):", fields[1], re.MULTILINE) if fields else []
            self.assertEqual(len(names), len(set(names)), text)

    def test_a_target_in_angle_brackets_is_no_html(self):
        text = "[a](<b c.md>)"
        for right in (text, '[a](<b c.md> "d")', "![a](<b c.md>  'd' )"):
            self.assertIsNone(generate.left_out(right, {"usual": True}), right)
        self.assertEqual(generate.left_out(text, {}), "option: raw HTML")  # as in the rounds before
        for text in ("[a](<b c.md>", "](<b>", "[a](<b> c)", '[a](<b> "c"', '[a](<b>"c")', "[a](<b c.md>) <b>", "[a] (<b>)", "[a](<b\n>)", "<b>"):
            self.assertEqual(generate.left_out(text, {"usual": True}), "option: raw HTML", text)

    def test_only_one_kind_of_notes_in_a_round(self):
        chosen = types.SimpleNamespace(html=False, embeds=True, usual_html=False, usual=True)
        self.assertEqual(fuzz.options_of(chosen), {"embeds": True, "usual": True})
        chosen.usual_html = True
        with self.assertRaises(SystemExit):
            fuzz.options_of(chosen)

    def test_what_may_not_be_asked(self):
        for text, reason in {
            "![[ ]]": "Obsidian never finishes it",
            "HTTP://a.C": "address of a real host", "www.example.co": "address of a real host", "`a@example.con`": "address of a real host",
            " \n": "empty", "a" * 2001: "too long",
        }.items():
            self.assertEqual(self.left_out(text), reason, text)
        for text, reason in {"<b>": "option: raw HTML", "<!-- a": "option: raw HTML", "a <b": "option: raw HTML", "`<b>`": "option: raw HTML",
                             "![[a]]": "option: embeds"}.items():
            self.assertEqual(generate.left_out(text, {}), reason, text)
            self.assertIsNone(self.left_out(text), text)
        for text in ("a < b", "<https://example.com>", "<lamp@example.com>", "1 <2", "http://a", "www.example.com.", "a@b", "https://a@www.example.org/a.b",
                     "![a](https://example.com)", ">" * 401, "![a](file:///b)", "```base\n```"):
            self.assertIsNone(generate.left_out(text, {}), text)

    def test_no_note_is_left_out_for_what_is_approved(self):
        """That is for notesmith-parity to say, by Obsidian's page."""
        for text in ("- a\n\ntext\n\n    <svg>\n\n@@", '[x](https://example.com "a <svg>")\n\n@@', "<textarea><svg></textarea>", "<svg></svg>",
                     "![[a.base]]", "```base\n```", '<iframe src="https://example.com">', '<b class="internal-link" style="float: left">'):
            self.assertIsNone(self.left_out(text), text)
            self.assertIn(text, generate.Generator(1, self.EVERYTHING, [text]).sources)

    def test_there_are_diagrams_and_every_kind_of_file(self):
        made = generate.Generator(5, {"embeds": True}, [])
        notes = "\n".join(made.note(number) for number in range(3000))
        for part in ("```mermaid\n", ".pdf", ".webm", ".wav", ".png", "[[Bucket", "```query\n"):
            self.assertIn(part, notes)
        files = {path.name for path in look.SHARED.rglob("*") if path.is_file()}
        names = [path.name for path in look.SHARED.rglob("*") if path.is_file()]
        self.assertTrue({"Timetable.pdf", "beam.webm", "tone.wav", "lamp.png"} <= files)
        self.assertEqual(names.count("Bucket.md"), 2)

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

    def test_a_judge_that_says_nothing_about_a_note_ends_the_run(self):
        silent = JUDGE.replace("for note in notes:", "for note in notes[:-1]:")
        self.look.judge = look.Judge([sys.executable, "-c", silent], self.stop)
        with self.assertRaisesRegex(look.LookError, "says nothing about .*notes/b.md"):
            self.look({"a": "a", "b": "b"})

    def test_an_embed_on_the_page_only_counts_with_the_option(self):
        self.assertEqual(self.look({"a": "EMBED @@", "b": "EMBED ==@"}),
                         {"a": {"failures": [], "embeds": 2}, "b": {"failures": [mock.ANY], "embeds": 0}})
        self.look.embeds = True
        self.assertEqual(len(self.look({"a": "EMBED @@"})["a"]["failures"]), 2)

    def test_a_note_without_metadata_has_no_answer(self):
        found = self.look({"a": "NOMETA @@", "b": "fine"})
        self.assertEqual(found, {"a": {"no_answer": "Obsidian gave no metadata"}, "b": {"failures": []}})
        self.assertEqual(self.obsidian.launches[-1], ["notes/a.md"])  # it got another chance

    def test_an_error_that_belongs_to_no_note_is_kept(self):
        self.assertEqual(self.look({"a": "ERROR", "b": "fine"}), {"a": {"failures": []}, "b": {"failures": []}})
        self.assertEqual(self.look.errors.take(), [50, ["Error: somewhere"]])  # 25 for each page
        self.assertEqual(self.look.errors.take(), [0, []])

    def test_an_error_of_a_turn_before_the_one_that_fails_is_kept(self):
        found = self.look({"a": "CRASH ERROR"})
        self.assertIn("no_answer", found["a"])
        self.assertEqual(self.look.errors.take(), [25, ["Error: somewhere"]])

    def test_what_is_approved_is_no_failure(self):
        found = self.look({"a": "SHIFTED", "b": "SHIFTED ==@"})
        self.assertEqual(found["a"], {"failures": [], "approved": ["approved: positions"]})
        self.assertEqual(self.groups(found["b"]), [("metadata", "listItems", "listItems: no")])

    def test_what_is_left_beside_something_approved_is_a_failure(self):
        found = self.look({"a": "SVG", "b": "SVG EMBED SHIFTED"})
        self.assertEqual(self.groups(found["a"]), [("html", "tags", "p: more")])
        self.assertEqual(found["a"]["approved"], ["approved: math", "approved: svg"])
        self.assertEqual(found["b"], {"failures": [], "embeds": 1, "approved": ["approved: positions"]})

    def test_many_notes_are_more_than_one_launch(self):
        with mock.patch.object(look, "A_LAUNCH", 10):
            found = self.look({f"n{number}": "@@" for number in range(35)})
        self.assertEqual(len(found), 35)
        self.assertEqual(sorted(map(len, self.obsidian.launches)), [8, 9, 9, 9])


class Launch(unittest.TestCase):
    def test_what_was_finished_stays_when_a_launch_fails(self):
        def run(image, app, work, workers, seconds, watch):
            save(workers[0] / "out/drawing", "[]")
            save(workers[0] / "out/html-strict-off/batch.json", "{}")
            save(workers[0] / "out/html-strict-off/a.html", "")
            raise error

        obsidian = object.__new__(look.Obsidian)
        obsidian.stop, obsidian.cache, obsidian.app, obsidian.image = threading.Event(), in_folder(self), None, None
        for error in (look.capture.CaptureError("down"), look.Stopped()):
            work, out = in_folder(self), in_folder(self) / "out"
            with mock.patch.multiple(look.capture, run_directory=lambda _: contextlib.nullcontext(work), prepare_worker=mock.DEFAULT,
                                     read_made_notes=lambda _: [None], run_containers=run), self.assertRaises(type(error)):
                obsidian.launch(None, [{}], out)
            self.assertEqual(sorted(path.relative_to(out).as_posix() for path in out.rglob("*") if path.is_file()), ["drawing", "html-strict-off/batch.json"])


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

    def test_a_drawing_that_the_note_wrote_is_compared(self):
        save(self.vault / "x/a.md", '<svg width="1"></svg>')
        save(self.captures / "html/strict-off/x/a.html", '<p><svg width="2"></svg></p>')
        self.assertEqual(self.check()[1], ["x/a.md (html/strict-off)"])

    def test_only_what_the_judge_leaves_out_is_not_compared(self):
        def drawn(before="", latex="x", draw="1", after=""):
            return (f'{before}<div class="math math-block is-loaded"><mjx-container class="MathJax"><mjx-math data-latex="{latex}"><b>{draw}</b></mjx-math>'
                    f'</mjx-container></div><div class="mermaid a"><div><svg><style>a > b {{}}</style><g>{draw}</g></svg></div></div>{after}').encode()

        icon = '<div class="callout-icon"><svg class="svg-icon"></svg></div>'
        same = look.undrawn(drawn(), ["pie"])
        self.assertEqual(same, look.undrawn(drawn(draw="2"), ["pie"]))
        self.assertNotIn(b"svg", same)
        for page, diagrams in ((drawn(latex="y"), ["pie"]), (drawn(), ["graph"]), (drawn(), [None]), (drawn(after=icon), ["pie"]), (drawn(before=icon), ["pie"])):
            self.assertNotEqual(look.undrawn(page, diagrams), same)
        for page in (icon, '<mjx-container><mjx-math data-latex="x">1</mjx-math></mjx-container>', '<svg><g class="a"></g></svg>',
                     '<span class="math"><mjx-container><mjx-math data-latex="x"></mjx-math></mjx-container>a</span>', '<!-- <div class="mermaid">a</div> -->',
                     '<style><div class="mermaid">a</div></style>'):
            self.assertEqual(look.undrawn(page.encode(), ["pie"]), page.encode())
        # One of the note itself is recorded without a text, and keeps its place among the others.
        two = b'<div class="mermaid"><svg>1</svg></div><div class="mermaid"><svg>2</svg></div>'
        self.assertEqual(look.undrawn(two, [None, "pie"]), b'<div class="mermaid"><svg>1</svg></div><div class="mermaid">"pie"</div>')


class Rounds(unittest.TestCase):
    """The whole command, except that some of the notes are given and nothing is Obsidian."""

    NOTES = ("Some text @@ and *more*\n", "- a ==@ b\n- c\n", "ABORT a\n", "@@@@@ with more\n", "## here\n", "NEVER\n")

    def setUp(self):
        self.work = in_folder(self) / "work"
        generated = generate.Generator.note
        judge = self.judge = in_folder(self) / "judge.py"
        judge.write_text(JUDGE)
        self.command = ["run", "--work", str(self.work), "--count", "50", "--jobs", "1", "--judge", f"{sys.executable} {judge}"]
        self.corpus = in_folder(self)
        self.captured, self.flaky = [], []
        for target, name, new in (
            (generate.Generator, "note", lambda made, at: self.NOTES[at] if at < len(self.NOTES) else generated(made, at).replace("#", "")),
            (look, "Obsidian", FakeObsidian), (fuzz, "checked", lambda *_: {"pages": 1, "metadata": 1}), (fuzz, "CORPUS", self.corpus),
            (fuzz, "capture_notes", self.capture), (look, "A_NOTE", 5),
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

    def test_another_judge_is_asked_again(self):
        self.fuzz()
        self.assertNotIn("asked again", self.fuzz()[1])
        self.judge.write_text(JUDGE.replace("0" * 64, "1" * 64).replace('"==@" in text', 'False'))
        status, said = self.fuzz("--known")
        self.assertEqual(status, 0)
        self.assertIn("asked again", said)
        self.assertNotIn("listItems", (self.work / "report.md").read_text())
        self.assertEqual({name.split("/")[0] for name in self.notes(self.work / "notes")}, {"tags", "no-answer"})
        # When all is solved, none of the notes from before is left, but what is not of this tool is.
        save(self.work / "notes/tags/mine.md", "mine")
        self.judge.write_text(JUDGE.replace("0" * 64, "2" * 64).replace("in text", "in ()"))
        self.assertEqual(self.fuzz("--known")[0], 0)
        self.assertEqual(self.notes(self.work / "notes"), {"tags/mine.md": "mine"})

    def test_a_judge_that_changes_meanwhile_ends_the_round(self):
        confirm = fuzz.Round.confirm

        def change(*arguments):
            self.judge.write_text(JUDGE.replace("0" * 64, "1" * 64))
            return confirm(*arguments)

        with mock.patch.object(fuzz.Round, "confirm", change):
            status, said = self.fuzz()
        self.assertEqual(status, 1)
        self.assertIn("changed meanwhile", said)
        self.assertFalse((self.work / "report.md").exists())
        self.assertEqual(self.fuzz()[0], 0)

    def test_a_judge_without_a_fingerprint_is_refused(self):
        self.judge.write_text("print('hello')")
        status, said = self.fuzz()
        self.assertEqual(status, 1)
        self.assertIn("does not run", said)

    def test_what_is_left_out_has_examples(self):
        self.NOTES = ("EMBED @@ same\n", "EMBED\n", "SHIFTED\n", "SHIFTED ==@\n", "ERROR\n")
        self.fuzz()
        report = (self.work / "report.md").read_text()
        for part in ("- 1 × option: embeds, on the page only, which differs there\n  - `\"EMBED @@ same\\n\"`",
                     "- 1 × option: embeds, on the page only, which is the same\n  - `\"EMBED\\n\"`",
                     "- 2 × approved: positions; 1 of these notes differ in something else, too\n  - `\"SHIFTED\\n\"`\n  - `\"SHIFTED ==@\\n\"`", "**1 notes differ"):
            self.assertIn(part, report)
        self.assertRegex(report, r"\d+ × address of a real host\n  - `")

    def test_a_round_with_errors_of_no_note_does_not_look_clean(self):
        self.NOTES = ("fine\n",)
        self.assertNotIn("belong to no note", self.fuzz()[1])
        self.assertNotIn("no note", (self.work / "report.md").read_text())
        self.NOTES = ("ERROR\n",)
        self.command[2] = str(self.work.with_name("other"))
        report = self.work.with_name("other") / "report.md"
        with mock.patch.object(fuzz.Round, "confirm", side_effect=KeyboardInterrupt):
            self.assertEqual(self.fuzz()[0], 130)
        self.assertFalse(report.exists())
        # Going on asks nothing again, and does not forget them.
        for _ in range(2):
            self.assertIn("reported 50 errors that belong to no note", self.fuzz()[1])
            text = report.read_text()
            self.assertIn("**Not clean: Obsidian reported 50 errors that belong to no note.**", text.split("- commit")[0])
            self.assertIn("- 50 × in `batches/0000`, of these different ones:\n  - `\"Error: somewhere\"`", text)

    def errors(self):
        return sum(count for count, _ in fuzz.Round(self.work, None, 0).all_errors().values())

    def test_no_error_is_lost_when_a_step_does_not_come_to_its_end(self):
        self.NOTES = ("ERROR\n",)
        for target, name in ((fuzz.Round, "keep_errors"), (fuzz, "write_whole"), (look.Judge, "failures")):
            self.work = self.work.with_name(name)
            self.command[2] = str(self.work)
            real, stopped = getattr(target, name), []

            def stop(*arguments):
                """Once, and for a file only at that of the batch."""
                if not stopped and (name != "write_whole" or arguments[0].name == "0000.json"):
                    stopped.append(1)
                    raise KeyboardInterrupt
                return real(*arguments)

            with mock.patch.object(target, name, stop):
                status = self.fuzz()[0]
            if name == "keep_errors":  # only called when something else has failed
                self.assertEqual((status, self.errors()), (0, 50))
                continue
            self.assertEqual((status, self.errors()), (130, 50))
            # The next attempt has no errors, and does not make those from before go away.
            self.NOTES = ("fine\n",)
            self.assertIn("reported 50 errors", self.fuzz()[1])
            self.assertIn("**Not clean", (self.work / "report.md").read_text())
            self.NOTES = ("ERROR\n",)

    def test_a_step_and_its_errors_are_there_together(self):
        self.NOTES = ("ERROR\n",)
        rename = pathlib.Path.rename

        def stop(path, target):
            done = rename(path, target)
            if target.name == "0000.json":
                raise KeyboardInterrupt
            return done

        with mock.patch.object(pathlib.Path, "rename", stop):
            self.assertEqual(self.fuzz()[0], 130)
        self.assertEqual(self.errors(), 50)
        self.assertIn("reported 50 errors", self.fuzz()[1])

    def test_errors_stay_when_another_judge_is_asked(self):
        self.NOTES = ("ERROR\n",)
        self.fuzz()
        self.NOTES = ("fine\n",)
        self.judge.write_text(JUDGE.replace("0" * 64, "1" * 64))
        self.assertIn("reported 50 errors", self.fuzz()[1])

    def test_a_pdf_that_does_not_matter_is_gone_before_the_shrinking(self):
        self.NOTES = ("![[Timetable.pdf#page=1]] @@\n", "-\n")
        asked = []
        shrinking = fuzz.shrink.shrink
        with mock.patch.object(fuzz.shrink, "shrink", lambda jobs, *more, **options: asked.extend(jobs) or shrinking(jobs, *more, **options)):
            self.fuzz("--embeds")
        self.assertEqual({text for text, _, _ in asked}, {"![[lamp.png]] @@\n"})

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
        self.assertEqual({group: [example.text for example in found] for group, found in groups.items()},
                         {("html", "a", "b"): ["z", "xx"], ("html", "a", "b", 1): ["yyy"]})

    def test_every_note_counts_in_its_group_also_with_the_same_text(self):
        failure = {"kind": "html/strict-on", "feature": "a", "group": "b", "candidate": ""}
        [found] = fuzz.by_group([("x", [failure, failure]), ("yy", [failure]), ("x", [failure])]).values()
        self.assertEqual([(example.text, example.notes) for example in found], [("x", 2), ("yy", 1)])
        self.assertEqual(fuzz.notes_in(found), 3)

    def test_the_confirmation_goes_on_after_a_stop(self):
        class Judge:
            def failures(self, root, notes):
                if (root / fuzz.FIXTURES / "vaults.txt").read_text() != f"{look.VAULT}\n":
                    raise AssertionError("no vault")
                return {note: [{"feature": "a", "approved": ["why"]}, {"approved": ["why"]}] for note in notes}

        def capturing(command, **_):
            save(command[command.index("--out") + 1] / "capture.json", '{"rejected": []}')

        rename = pathlib.Path.rename
        for before in (True, False):  # the stop is before the vault is in its place, or right after
            def stopping(path, target):
                if path.name == "vault.partial" and not before:
                    rename(path, target)
                if path.name == "vault.partial":
                    raise KeyboardInterrupt
                return rename(path, target)

            work = in_folder(self)
            with mock.patch.object(pathlib.Path, "rename", stopping), self.assertRaises(KeyboardInterrupt):
                fuzz.capture_notes(work, Judge(), 1, {"a/1.md": "x"}, "n")
            with mock.patch.object(fuzz.subprocess, "run", capturing):
                found = fuzz.capture_notes(work, Judge(), 1, {"a/1.md": "x"}, "n")
            self.assertEqual(found, {"a/1.md": {"failures": [{"feature": "a", "approved": ["why"]}]}})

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

    def test_half_a_note_is_never_taken_for_one(self):
        folder = in_folder(self)
        with mock.patch.object(pathlib.Path, "rename", side_effect=KeyboardInterrupt), self.assertRaises(KeyboardInterrupt):
            fuzz.save_notes(folder, {"a/1.md": "all of it"})
        self.assertEqual(list(folder.rglob("*.md")), [])
        self.assertEqual(fuzz.save_notes(folder, {"a/1.md": "all of it"}), 1)
        self.assertEqual([path.name for path in folder.rglob("*") if path.is_file()], ["1.md"])
        save(folder / "a/1.md", "all")
        with self.assertRaisesRegex(fuzz.FuzzError, "a/1.md is not the note"):
            fuzz.save_notes(folder, {"b/1.md": "all of it"})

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
