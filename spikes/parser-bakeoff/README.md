# Parser bake-off

Which parser should Notesmith start from on the way to reading a note as Obsidian does? This is
the evidence for [issue #315](https://github.com/surdy/notes-method/issues/315). The results are
in [FINDINGS.md](FINDINGS.md). The decision is [ADR 0027](../../docs/adr/0027-own-parser-from-remark-parse-8.md):
a parser of our own, based on remark-parse 8.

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
| `./run.sh nesting`, `random` | Deep nesting with a stack of 8 MiB, and panics on random notes |
| `./run.sh look-ahead` | Emphasis in linear time, a proof of concept |
| `./run.sh reference-slow` | What is slow in remark-parse 8 or stops it, for [the design](../../plans/ofm-parser-design.md) |
| `./run.sh trial COMMAND` | The same with the changed parsers of `trials/` |
| `./run.sh more-trial COMMAND` | With `trials/more/` on top, which came out of the review |
| `./run.sh held-back`, `trial held-back` | Totals for the [held-back cases](../../test-fixtures/obsidian-parity/corpus/README.md#held-back-cases), for whoever has them |

**Do not run `held-back` while working on a parser**, and never to see whether a change helped. It checks
the seal like `notesmith-parity held-back`, and prints numbers per set and between two candidates. Its
container sees this repository and that one folder, cannot write, and has no network.

The other commands read only the visible corpus and the captures. None changes them, and all use the
comparison rules of `notesmith-parity` as they are.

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
so that what the candidates miss is their parsing. For the bake-off it was only run, and its source was
not read. That was allowed only by the decision that followed.

`src/scratch/` is a prototype of a parser of our own, to measure what that takes.

## Trials

`trials/*.patch` change what a candidate does towards Obsidian. They are experiments, not a base
to build on. They contain lines of these projects, whose notices are in `trials/licences/`:

| Patch | Project | Licence |
|---|---|---|
| `comrak-1.4.0` | [comrak](https://github.com/kivikakk/comrak) | [BSD-2-Clause, and others for parts](trials/licences/comrak-1.4.0.txt) |
| `markdown-1.0.0` | [markdown-rs](https://github.com/wooorm/markdown-rs) | [MIT](trials/licences/markdown-1.0.0.txt) |
| `pulldown-cmark-0.13.6` | [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) | [MIT](trials/licences/pulldown-cmark-0.13.6.txt) |
