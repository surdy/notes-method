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
        failures.append({"kind": kind, "feature": feature, "group": group, "path": "p", "obsidian": "a", "candidate": "b", "approved": None})
    if "@@" in text:
        fail("html/strict-off", "tags", "p: text")
    if "@@" in text or "##" in text:
        fail("html/strict-on", "tags", "p: text")
    if "==@" in text:
        fail("metadata/listItems", "listItems", "listItems: no")
    if "SHIFTED" in text:
        fail("metadata/links", "links", "links: number")
        failures[-1]["approved"] = "approved: positions"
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
            there = [generate.Seen(text).text for text in notes]
            self.assertEqual(any("![[" in text for text in there), bool(options))
            self.assertEqual(any(generate.HTML.search(text) for text in there), bool(options))
            # In code there are both.
            self.assertTrue(any(generate.HTML.search(text) for text in notes))
            self.assertTrue(made.left_out.found)
            for reason, (count, texts) in made.left_out.found.items():
                self.assertTrue(1 <= len(texts) <= min(count, 3), reason)
                self.assertEqual({generate.left_out(text, options) for text in texts}, {reason})

    EVERYTHING = {"html": True, "embeds": True}

    def left_out(self, text):
        return generate.left_out(text, self.EVERYTHING)

    def test_every_class_that_is_left_out(self):
        for text, reason in {
            '<IFRAME src="https://example.com">': "approved: iframe", "a <form>b": "approved: form", "- <dialog open>": "approved: dialog",
            '<b style="position: fixed">a</b>': "approved: style with other properties",
            "<b title=a style=float:left>": "approved: style with other properties",
            "![a](file:///a.png)": "approved: image with a file: address", "![a]( <FILE:///a b.png>)": "approved: image with a file: address",
            "x ![a][B  c]\n\n[b c]: file:///a.png": "approved: image with a file: address",
            '<img alt="" src="file:///a">': "approved: image with a file: address",
            '<a rel="next">': "approved: rel",
            '<a class="x internal-link">': "approved: names of the app", '<b class=svelte-1a>': "approved: names of the app",
            '<a data-href="a">': "approved: names of the app",
            '<b id="__a">': "approved: id or name of the app", "<b name='fn-1'>": "approved: id or name of the app",
            '<img src="a" name="b">': "approved: name of an image",
            "<svg>": "approved: svg", "<math>": "approved: math", "<Template>": "approved: template", "<noscript>": "approved: noscript",
            "<xmp>": "approved: xmp", "<plaintext>": "approved: plaintext",
            "```base\n": "approved: block with a base", "> - ~~~ base x\n": "approved: block with a base",
            "![[a.base]]": "approved: embedded base", "![[a/b.base#c|d]]": "approved: embedded base", "![a](b.base)": "approved: embedded base",
            "<h1>a\n<h2>b": "approved: heading in a heading", "> # a <h2>b</h2>": "approved: heading in a heading",
            "<a href=x>a<table><tr><td><a href=y>b</a>": "approved: link in a link with a table or marquee between",
            "<a href=x>a<marquee>b <a href=y>c</a></marquee></a>": "approved: link in a link with a table or marquee between",
            "a <b>c ![[Harbour#Boats|d]]</b>": "approved: note embedded in invalid HTML", "<table>![[Old Mill.md]]</table>": "approved: note embedded in invalid HTML",
            "<select><option>a<b>c": "approved: select with more than choices", "<select><input>": "approved: select with more than choices",
            "a <a href=x>b" + "\n\nc" * 9: "approved: link that is not closed around many blocks",
            '<div title="a\n\nb">c</div>': "approved: quoted value over a blank line",
            "> - a\r\n> - <Div hidden\r\n> id = 'a\r\n> \r\n> b' x>": "approved: quoted value over a blank line",
            ">" * 401: "approved: limit of nesting", "- " * 201 + "a": "approved: limit of nesting", "<b>" * 401: "approved: limit of nesting",
            "[a" * 101 + "](b)" * 101: "approved: limit of nesting",
            "![[ ]]": "Obsidian never finishes it",
            "HTTP://a.C": "address of a real host", "www.example.co": "address of a real host", "`a@example.con`": "address of a real host",
            " \n": "empty", "a" * 2001: "too long",
        }.items():
            self.assertEqual(self.left_out(text), reason, text)
        for text, reason in {"<b>": "option: raw HTML", "<!-- a": "option: raw HTML", "a <b": "option: raw HTML", "![[a]]": "option: embeds"}.items():
            self.assertEqual(generate.left_out(text, {}), reason, text)
            self.assertIsNone(self.left_out(text), text)
        for text in ("a < b", "<https://example.com>", "<lamp@example.com>", "1 <2", "http://a", "www.example.com.", "a@b", "https://a@www.example.org/a.b", "![a](https://example.com)",
                     '---\na: "b\n\nc"\n---', 'a="b\n\nc"', ">" * 400, "[a](b)" * 101, "- " * 200 + "a", "- a\n" * 300, "- " * 300, "`<b>` ![a](b)", "```\n![[a]]\n<b>\n```"):
            self.assertIsNone(generate.left_out(text, {}), text)

    def test_what_only_looks_like_it_is_no_reason(self):
        for text in (
            "a.base and [[a.base]]", "`a.base`", "`![[a.base]]`", "![[a.based]]", "```baseline\na\n```", "```js\n```base\n```", "base ```\n",
            '<b class="ordinary">', '<b class="Internal-Link callout">', '<b title="internal-link">', "class=internal-link", '<b data-x="a">', "data-href=a",
            "<input type=checkbox>", "<br>" * 401, "a <b>b\n\n" * 5, '<b id="a__" name=fn>', "id=__a", '<i name="b"><img src=a>', "<b rel=x>", "rel=x",
            "[a](file:///a.png)", "file: a", "![a](b)\n\n[c]: file:///a.png", '<a href="file:///a">b</a>', '<b style="color: red">', "style=float:left",
            "<svgx>", "</svg>", "< svg>", "<svg", "\\<svg>", "<h1>a</h1><h2>b</h2>", "# a\n<h2>b</h2>", "- <h1>a\n- <h2>b", "| <h1>a | <h2>b |", "<h1>a\n\n<h2>b",
            "<a href=x>a<a href=y>b</a>", "<table><tr><td><a href=x>a<a href=y>b", "<a href=x><table></table></a><a href=y>", "<a href=x>a" + "\n\nc" * 8,
            "<div>\n![[Harbour]]\n</div>", "<table><tr><td>![[Harbour]]", "<b>a</b> ![[Harbour]]", "<b>a\n\n![[Harbour]]", "<b>![[lamp.png]] ![[tone.wav|a]] [[Harbour]]</b>",
            "<select><optgroup label=a><option>b</option></optgroup><hr>*c*</select>", "<select></select><b>", "<option><b>",
            "<a href=x>a</a>" + "\n\nc" * 9, "<a>a" + "\n\nc" * 9, "- <a href=x>a" + "\n\nc" * 9, "<a href=x>a" + "\n\n- c" * 9,
        ):
            self.assertIsNone(self.left_out(text), text)
        self.assertFalse(generate.too_deep(generate.Seen("<b>a</b>" * 401)))
        # What hides them.
        for tag in ("<svg>", "![[a.base]]", '<b class="tag">', "![a](file:b)"):
            for text in ("`{}`", "a ``b ` {}`` c", "```\n{}\n```", "> ~~~js\n> {}\n> ~~~", "- a\n\n  ```\n  {}\n  ```", "```\n{}", "    {}", "a\n\n\t{}", "%%{}%%",
                         "a\n%%\n{}\n%%", "$$\n{}\n$$", "a $x{}$", "---\na: {}\n---\nb", "<!-- {} -->"):
                self.assertIsNone(self.left_out(text.format(tag)), text.format(tag))
            # And what does not.
            for text in ("{}", "``` {}```\n{}", "```\na\n```\n{}", "> ```\n> a\n\n{}", "- ```\n  a\n{}", "- a\n\n    {}", "a\n    {}", "a ` {}\n\n`", "%%a%%{}", "$ {}$", "---\n{}",
                         "\\`{}`", "{}`a`", "<!-- a -->{}", "$1 {} 2$3"):
                self.assertIsNotNone(self.left_out(text.format(tag, tag)), text.format(tag, tag))

    def test_a_blank_line_outside_of_a_value_is_no_reason(self):
        for text in ('<b title="a\nb">\n\n"c"', '<b title="a">\n\n<i title="b">', '<b title="a\n\nb', "<b\n\ntitle='a'>", '<b> = "\n\n"',
                     '<b title="a\n\nb">', 'x <div title="a\n\nb">', '# <div title="a\n\nb">'):
            self.assertIsNone(self.left_out(text), text)

    def test_only_styles_that_the_library_keeps(self):
        for element, style in (
            ("b", "color: red; margin-top:1px"), ("b", "COLOR : #aBc;;"), ("b", "border-left-width: 2px; border: 1px solid rgb(1, 2, 3)"),
            ("b", "font: 12px/1.5 'Old Font', serif"), ("b", "background-color: hsla(1 2% 3% / 0.5)"), ("b", "width: 50%; word-break: break-all"),
            ("b", "border-radius: .5em 2px"), ("img", "max-height: 20px; height: 1em"), ("b", ""), ("b", "opacity: 0.5"),
        ):
            self.assertFalse(generate.other_style(element, style), style)
        for element, style in (
            ("b", "position: fixed"), ("b", "color: red; float: left"), ("b", "height: 1px"), ("p", "max-height: 1px"), ("b", "margin: -1px"),
            ("b", "background: url(a.png)"), ("b", "color: var(--a)"), ("b", "width: calc(1px + 1px)"), ("b", "color: r\\65 d"), ("b", "color: /* a */ red"),
            ("b", "width: 1001px"), ("b", "width: 100em"), ("b", "width: 1px 2000pt"), ("b", "width: 1vw"), ("b", "color"), ("b", "color:"),
            ("b", "border-top-radius: 1px"), ("b", "background-image: none"), ("b", "color: red !important"), ("b", "--a: 1"), ("b", "font-family: 'a"),
        ):
            self.assertTrue(generate.other_style(element, style), style)
            if '"' not in style:
                self.assertEqual(self.left_out(f'<img><{element} title=a STYLE = "{style}">'), "approved: style with other properties")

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

    def test_what_is_approved_is_no_failure(self):
        found = self.look({"a": "SHIFTED", "b": "SHIFTED ==@"})
        self.assertEqual(found["a"], {"failures": [], "approved": "approved: positions"})
        self.assertEqual(self.groups(found["b"]), [("metadata", "listItems", "listItems: no")])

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
                     "- 2 × approved: positions\n  - `\"SHIFTED\\n\"`\n  - `\"SHIFTED ==@\\n\"`", "**1 notes differ"):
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
                return {note: [{"approved": None}, {"approved": "why"}] for note in notes}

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
            self.assertEqual(found, {"a/1.md": {"failures": [{"approved": None}]}})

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
