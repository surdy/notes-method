#!/usr/bin/env python3
"""Which features the set `interactions` of the Obsidian parity corpus shows together.

    tools/obsidian-parity/pairs.py                     the pairs, and why the others are left out
    tools/obsidian-parity/pairs.py check               whether the corpus has a case for each pair
    tools/obsidian-parity/pairs.py make WORDINGS NEW   write cases for `corpus.py split` to the folder NEW

A case is <context>/<feature>--<what it shows>.md, for example in-tables/tag--last-cell.md.

This file has pairs and no texts, on purpose. A pair has one or more cases, some may be held back,
and one that is not is always here. How many there are, how they are worded and what they are called
is in none of the committed files, so a pair with a single case is no sign of another. WORDINGS has
the texts. It is kept with the held-back cases.
"""

import argparse
import pathlib
import random
import re
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
SET = "interactions"
CORPUS = ROOT / "test-fixtures/obsidian-parity/corpus" / SET

# One row for each feature, one column for each context. x: there are cases. Any other letter says
# why there are none.
TABLE = """
                 in-tables in-lists in-tasks in-callouts in-callout-titles in-quotes in-headings in-footnotes in-emphasis in-highlights in-link-text in-comments in-html beside-text across-blocks
wikilink         x         x        x        x           x                 x         x           x            x           x             x            x           x       x           x
embed            x         x        x        x           x                 x         x           x            x           s             x            x           x       x           s
external-link    x         p        p        p           x                 p         x           x            x           x             x            x           x       x           p
tag              x         x        x        x           x                 x         x           x            x           x             x            x           x       x           n
highlight        x         s        x        s           x                 s         x           x            x           i             x            x           x       x           x
strikethrough    p         p        x        p           s                 p         s           s            x           x             x            s           x       x           x
emphasis         p         p        p        p           x                 p         p           s            i           x             x            s           x       x           x
inline-code      x         p        p        p           x                 p         x           x            x           x             x            x           x       x           x
inline-math      x         x        x        x           x                 s         x           x            x           x             x            x           x       x           x
comment          x         x        x        x           x                 x         x           x            x           x             x            i           x       x           x
footnote         x         x        x        x           x                 x         x           i            x           x             x            x           x       x           s
inline-footnote  x         s        x        x           x                 s         x           i            x           x             x            x           s       x           x
html             x         x        p        x           x                 x         x           x            x           x             x            x           i       s           x
block-id         h         x        x        x           x                 x         h           x            x           s             s            x           x       h           n
heading          b         x        x        x           b                 x         b           x            b           b             b            x           x       b           n
list             b         i        p        x           b                 x         b           x            b           b             b            x           x       b           n
task             b         h        i        x           b                 x         b           x            b           b             b            x           x       b           n
callout          b         x        x        h           b                 x         b           x            b           b             b            x           x       b           n
quote            b         x        p        x           b                 i         b           x            b           b             b            s           s       b           n
code-block       b         x        x        x           b                 x         b           x            b           b             b            x           x       b           n
table            b         x        s        x           b                 x         b           x            b           b             b            x           x       b           n
math-block       x         x        x        x           x                 x         x           x            x           s             s            x           x       x           h
diagram          b         x        s        x           b                 x         b           x            b           b             b            s           s       b           n
divider          b         x        s        x           b                 x         b           s            b           b             b            x           s       b           n
"""

LEFT_OUT = {
    "b": "a block cannot begin there, so its markers are plain text, and `handwritten` has markers in the middle of text",
    "h": "`handwritten` has it, among the cases of the feature or of the context",
    "i": "it is the same feature in itself, which `handwritten` and the specifications have on their own",
    "n": "it has no pair of delimiters that could be in two blocks",
    "p": "plain CommonMark or GFM on at least one side and nothing special on the other: `commonmark` and `gfm` show the rule",
    "s": "the same rule as for a neighbour in the row or column that has cases",
}


def table(text=TABLE):
    """The letter for each (context, feature)."""
    contexts, *rows = [line.split() for line in text.strip().splitlines()]
    letters = {}
    for feature, *row in rows:
        for context, letter in zip(contexts, row, strict=True):
            letters[context, feature] = letter
    return letters


def pairs():
    return [pair for pair, letter in table().items() if letter == "x"]


def describe():
    lines = []
    for context in dict.fromkeys(context for context, _ in table()):
        lines.append(f"{context}: {', '.join(feature for where, feature in pairs() if where == context)}")
    for letter, reason in LEFT_OUT.items():
        lines.append(f"\nNot there, because {reason}:")
        left_out = [pair for pair, found in table().items() if found == letter]
        for feature in dict.fromkeys(feature for _, feature in left_out):
            lines.append(f"  {feature} {', '.join(where for where, name in left_out if name == feature)}")
    return "\n".join(lines)


def problems(corpus):
    """What is wrong with the cases in the repository."""
    cases = [path.relative_to(corpus) for path in corpus.glob("*/*.md") if path.parent.name != "shared"]
    found = {(case.parent.name, case.name.partition("--")[0]) for case in cases if "--" in case.name}
    return [*(f"{case} is not <context>/<feature>--<what>.md" for case in cases if "--" not in case.name),
            *(f"no case for {feature} {context}" for context, feature in pairs() if (context, feature) not in found),
            *(f"{feature} {context} is not in the table" for context, feature in sorted(found - set(pairs())))]


# --- Making cases -------------------------------------------------------------------------------

def put(template, snippet):
    """Put the snippet where the template has `{}`. In a list or quote, its other lines get what they
    need to stay in there. What comes after `===` goes to the end of the note, for footnotes."""
    text, _, end = snippet.partition("\n===\n")
    lines = []
    for line in template.split("\n"):
        # A list item or footnote goes on after spaces, a quote after another `>`.
        markers = re.match(r"(\s*(>|[-*+] |\d+[.)] |\[\^[^\]]*\]:))*\s*", line.partition("{}")[0])[0]
        more = re.sub(r"[^>\s]", " ", re.sub(r"\[\^[^\]]*\]:", "   ", markers))
        lines.append(line.replace("{}", text.replace("\n", "\n" + more)))
    return "\n".join(lines) + "\n" + (f"\n{end}\n" if end else "")


def make(wordings):
    """The path and text of each case.

    `contexts` and `features` in the wordings have several templates and snippets by name, and
    `pairs` has whole notes for where combining them gives nonsense. Which of the combinations are
    taken, and how many for each pair, is drawn with the `seed`: if there was one for each, the ones
    that are not in the repository would be those that are held back.
    """
    cases = {}
    for context, feature in pairs():
        chance = random.Random(f"{wordings['seed']} {context} {feature}")
        notes = dict(wordings["pairs"].get(context, {}).get(feature, {}))
        snippets = dict(wordings["features"].get(feature, {}))
        is_block = snippets.pop("is_block", False)
        templates = wordings["contexts"].get(context, {}).get("block" if is_block else "inline", {})
        combinations = [(name, template, what, snippet) for name, template in templates.items()
                        for what, snippet in snippets.items()]
        chance.shuffle(combinations)
        wanted = chance.choice((1, 1, 1, 1, 2, 2, 3)) - len(notes)
        taken = set()
        for name, template, what, snippet in combinations:
            # Neither twice, so that the cases of a pair differ in more than one way.
            if wanted > 0 and not {name, what} & taken:
                notes[f"{what}-{name}"] = put(template, snippet)
                taken |= {name, what}
                wanted -= 1
        if not notes:
            raise ValueError(f"there is nothing for {feature} {context}")
        cases |= {f"{SET}/{context}/{feature}--{name}.md": text for name, text in notes.items()}
    unknown = {(context, feature) for context, features in wordings["pairs"].items() for feature in features}
    if unknown := unknown - set(pairs()):
        raise ValueError(f"not in the table: {sorted(unknown)}")
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("list", "check", "make"), nargs="?", default="list")
    parser.add_argument("paths", type=pathlib.Path, nargs="*", metavar="PATH")
    args = parser.parse_args()
    if len(args.paths) != (2 if args.command == "make" else 0):
        parser.error("make needs WORDINGS and NEW, the others no paths")
    if args.command == "list":
        print(describe())
    elif args.command == "check":
        found = problems(CORPUS)
        print("\n".join(found) or "OK")
        sys.exit(bool(found))
    else:
        wordings, new = args.paths
        if new.resolve().is_relative_to(ROOT):
            sys.exit("what may be held back must not get into the repository")
        for path, text in make(tomllib.loads(wordings.read_text())).items():
            (new / path).parent.mkdir(parents=True, exist_ok=True)
            (new / path).write_bytes(text.encode())


if __name__ == "__main__":
    main()
