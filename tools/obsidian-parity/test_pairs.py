"""python3 -m unittest discover tools/obsidian-parity"""

import pathlib
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
import pairs

WORDINGS = {
    "seed": "1",
    "contexts": {context: {"inline": {"alone": "{}", "twice": "> {} {}", "after": "a {}"}, "block": {"in-item": "- {}"}}
                 for context, _ in pairs.table()},
    "features": {feature: {"one": f"{feature} 1", "two": f"{feature} 2", "three": f"{feature} 3"}
                 for _, feature in pairs.table()},
    "pairs": {"in-tables": {"tag": {"by-hand": "| #x |\n"}}},
}


class Table(unittest.TestCase):
    def test_every_pair_has_cases_or_a_reason(self):
        letters = pairs.table()
        self.assertEqual(set(letters.values()), {"x", *pairs.LEFT_OUT})
        contexts, features = ({pair[side] for pair in letters} for side in (0, 1))
        self.assertEqual(len(letters), len(contexts) * len(features))
        described = pairs.describe()
        for text in (*contexts, *features, *pairs.LEFT_OUT.values()):
            self.assertIn(text, described)

    def test_the_corpus_has_the_pairs_of_the_table_and_no_others(self):
        if not pairs.CORPUS.exists():
            self.skipTest("the cases are not there yet")
        self.assertEqual(pairs.problems(pairs.CORPUS), [])

    def test_finds_missing_and_unknown_pairs(self):
        with tempfile.TemporaryDirectory() as folder:
            corpus = pathlib.Path(folder)
            cases = [f"{context}/{feature}--x.md" for context, feature in pairs.pairs()]
            for case in (*cases, "shared/target.md"):
                (corpus / case).parent.mkdir(exist_ok=True)
                (corpus / case).touch()
            self.assertEqual(pairs.problems(corpus), [])
            (corpus / "in-tables/tag--x.md").rename(corpus / "in-tables/list--x.md")
            (corpus / "in-lists/tag.md").touch()
            self.assertEqual(pairs.problems(corpus), ["in-lists/tag.md is not <context>/<feature>--<what>.md",
                                                      "no case for tag in-tables", "list in-tables is not in the table"])


class Make(unittest.TestCase):
    def test_every_pair_gets_a_case_and_how_many_is_drawn(self):
        cases = pairs.make(WORDINGS)
        counts = {pair: 0 for pair in pairs.pairs()}
        for path in cases:
            _, context, name = path.split("/")
            counts[context, name.split("--")[0]] += 1
        self.assertEqual(set(counts.values()), {1, 2, 3})
        self.assertEqual(cases, pairs.make(WORDINGS))
        self.assertNotEqual(cases, pairs.make({**WORDINGS, "seed": "2"}))
        self.assertEqual(cases["interactions/in-tables/tag--by-hand.md"], "| #x |\n")

    def test_refuses_a_pair_without_texts_or_outside_the_table(self):
        with self.assertRaisesRegex(ValueError, "nothing for tag in-tables"):
            pairs.make({**WORDINGS, "features": {**WORDINGS["features"], "tag": {}}, "pairs": {}})
        with self.assertRaisesRegex(ValueError, "not in the table"):
            pairs.make({**WORDINGS, "pairs": {"in-tables": {"list": {"x": ""}}}})

    def test_further_lines_stay_in_the_list_quote_or_footnote(self):
        for template, expected in (
                ("- {}\n- z", "- a\n  b\n- z\n"),
                ("- [ ] {}", "- [ ] a\n  b\n"),
                ("1. {}", "1. a\n   b\n"),
                ("> x\n> > {}", "> x\n> > a\n> > b\n"),
                ("> - {}", "> - a\n>   b\n"),
                ("[^1]: {}", "[^1]: a\n    b\n"),
                ("## {}", "## a\nb\n"),
                ("x {} y", "x a\nb y\n")):
            with self.subTest(template):
                self.assertEqual(pairs.put(template, "a\nb"), expected)

    def test_definitions_go_to_the_end(self):
        self.assertEqual(pairs.put("> {}\n\ny", "x[^1]\n===\n[^1]: z"), "> x[^1]\n\ny\n\n[^1]: z\n")


if __name__ == "__main__":
    unittest.main()
