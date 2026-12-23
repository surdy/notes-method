# Parser bake-off

Which parser should Notesmith start from on the way to reading a note as Obsidian does? This is
the evidence for [issue #315](https://github.com/surdy/notes-method/issues/315). The results are
in [FINDINGS.md](FINDINGS.md), the decision in [ADR 0027](../../docs/adr/0027-base-parser.md).

    ./run.sh

builds and runs everything in containers (Docker, or `ENGINE=podman`) and needs network access
the first time. It writes only to `target/`. Single commands:

| Command | |
|---|---|
| `./run.sh score` | Both scores, for each section of the corpus |
| `./run.sh causes` | Why notes fail, by the hand-sorted `causes.txt` |
| `./run.sh diff CASE` | The skeleton of each candidate that differs from Obsidian's |
| `./run.sh failures`, `groups [NAME]` | Raw lists of what fails |
| `./run.sh positions [NAME]` | Checks of the source positions, with the misses of one candidate |
| `./run.sh adapters` | Whether an adapter loses something its candidate knew |
| `./run.sh speed` | Times as ratios, and growth on repeated text |
| `./run.sh trial COMMAND` | The same with the changed parsers of `trials/` |

It reads only the visible corpus and the captures. It changes neither, and uses the comparison
rules of `notesmith-parity` as they are.

## How it works

Comparing each parser's own HTML with Obsidian's would compare HTML writers. So an adapter
(`src/adapters/`) translates what each parser found to one small tree (`src/tree.rs`), and one
writer (`src/writer.rs`) renders all of them the way Obsidian does.

- **strict**: that page equals Obsidian's by the rules of `notesmith-parity`. Counted for "Strict
  line breaks" off and on.
- **structural**: the skeletons of the two pages are equal. A skeleton keeps the elements that
  come from syntax, their text, and the attributes that a parser decides, such as the address of
  a link, the start of a list or the language of code. `src/skeleton.rs` has the exact list.

`reference/` runs an old parser, remark-parse 8 (MIT), that agrees with Obsidian nearly
everywhere. It is no candidate. It shows that the writer and the scores can reach a high number,
so that what the candidates miss is their parsing. It was only run. Its source was not read.

`src/scratch/` is a prototype of a parser of our own, to measure what that takes.

## Trials

`trials/*.patch` change what a candidate does towards Obsidian. They are experiments, not a base
to build on. The context lines are from [comrak](https://github.com/kivikakk/comrak)
(BSD-2-Clause, © Comrak contributors, © John MacFarlane),
[markdown-rs](https://github.com/wooorm/markdown-rs) (MIT, © Titus Wormer) and
[pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) (MIT, © Google Inc. and
contributors).
