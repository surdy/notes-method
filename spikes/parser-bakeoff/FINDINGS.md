# Findings

Measured on 2026-12-23 against Obsidian 1.16.2: 553 visible notes from the CommonMark and GFM
specifications, 558 visible handwritten ones, and once, in totals only, the 273 that are held back.
`./run.sh` prints the scores, causes, positions and times again. [README.md](README.md) defines the
two scores. Corrected after an independent review, whose points are marked where they were not
measured again here.

Candidates, each at its latest release: comrak 1.4.0, markdown-rs 1.0.0, pulldown-cmark 0.13.6,
and a prototype from scratch.

## Score

Cells are strict with line breaks off / on, then structural.

| Notes | | comrak | markdown-rs | pulldown-cmark | from scratch | *reference* |
|---|---|---|---|---|---|---|
| CommonMark | 522 | 396/397, 413 | 392/394, 412 | 389/390, 408 | 487/488, 505 | *463/464, 515* |
| GFM | 31 | 21/21, 21 | 22/22, 22 | 12/12, 12 | 30/30, 30 | *30/30, 30* |
| **both** | 553 | 417/418, **434** | 414/416, **434** | 401/402, **420** | 517/518, **535** | *493/494, **545*** |
| handwritten | 558 | 366/369, 395 | 319/323, 341 | 299/301, 325 | 370/373, 401 | *271/272, 304* |

- **The starting score hardly separates the three.** All follow CommonMark, so they fail on the
  same notes. pulldown-cmark is behind because it does not link bare addresses.
- The prototype was written with these captures in view, so its score is fitted to them. It says
  what such a parser can reach. How it does on other notes is [below](#held-back-notes).
- The handwritten notes say less. The shared writer does not render callouts, footnotes or the
  content of embeds, for anyone.
- **The writer is not what holds the candidates back.** The same writer and scores give the
  reference parser 545 of 553. Rendering each candidate with its own writer instead gives the
  same skeleton for 549, 547 and 550 of the 553 notes (comrak, markdown-rs, pulldown-cmark).
  Three of markdown-rs's six come from its tree and its writer disagreeing about tabs in code.

### Obsidian's own syntax

The score for the specifications does not show who already knows Obsidian's constructs. The
handwritten notes show a part of it (structural):

| | Notes | comrak | markdown-rs | pulldown-cmark | from scratch |
|---|---|---|---|---|---|
| Comments | 23 | **23** | 5 | 5 | 15 |
| Block ids | 21 | **18** | 10 | 10 | 10 |
| Highlights | 23 | 16 | 3 | 3 | **22** |
| Wikilinks | 20 | 11 | 3 | 10 | **14** |
| Math | 26 | 17 | 16 | 15 | **20** |
| Addresses without markers | 22 | 15 | 15 | 6 | 16 |

So comrak having a construct does not mean that it reads it as Obsidian does. It is ahead in two of
the six and behind in four. Its callouts and inline footnotes are not measured here.

### Held-back notes

Structural, line breaks off. `./run.sh held-back` and `./run.sh trial held-back` were each run once,
with the prototype and the trials as they were. Nothing about a parser was changed afterwards.

| | Notes | comrak | markdown-rs | pulldown-cmark | from scratch | *reference* |
|---|---|---|---|---|---|---|
| CommonMark, as released | 130 | 93 | 93 | 93 | 112 | *127* |
| GFM, as released | 10 | 9 | 9 | 6 | 9 | *10* |
| **both, as released** | 140 | **102** | **102** | **99** | **121** | ***137*** |
| **both, trial** | 140 | **119** | **116** | **109** | | |
| handwritten, as released | 133 | 90 | 77 | 76 | 94 | *71* |
| handwritten, trial | 133 | 91 | 77 | 78 | | |

As shares of the specifications, visible and held back:

| | Visible | Held back |
|---|---|---|
| Reference | 98.6% | 97.9% |
| From scratch | 96.7% | 86.4% |
| comrak, trial (with links) | 93.1% | 85.0% |
| markdown-rs, trial | 89.9% | 82.9% |
| pulldown-cmark, trial | 86.1% | 77.9% |
| comrak, as released | 78.5% | 72.9% |

- **The prototype and the changed comrak are level.** 12 of the 140 notes tell them apart, 7 for the
  prototype and 5 for comrak. Of the 133 handwritten ones 19 do, 11 to 8. Neither is a difference that
  such small sets can support.
- **Obsidian's rules do carry over.** The prototype is right on 24 notes that the released comrak
  gets wrong, and wrong on 5 that it gets right. comrak's trial gained 17.
- **Part of what they gained was fitting.** The held-back notes are a little harder for all, 5.6
  points for the released comrak. The prototype lost 10.3 and comrak's trial 8.1.
- **The reference keeps its score.** It is right on 17 notes that the prototype gets wrong, and wrong on
  one that it gets right. The rules can be known well; neither the prototype nor a trial has them yet.
- With 140 notes one standard error is about 3 points for each share.

### The reference parser

remark-parse 8, a JavaScript parser from before remark followed CommonMark strictly, agrees with
Obsidian on 98.6% of the specifications, with all 106 notes about emphasis among them. Section
types and positions in Obsidian's metadata match its tree as well. It is under the MIT licence
and public. It was run as a black box; its source was not read for this work. Since then
[ADR 0027](../../docs/adr/0027-own-parser-from-remark-parse-8.md) allows it, and
[the design](../../plans/ofm-parser-design.md) says what is in it.

## Why notes fail

Structural failures in the specifications, sorted by hand (`causes.txt`). 17 of them, over all the
larger groups, were compared element by element: 16 are parsing differences, and one is a line
ending that Obsidian keeps in a code block without an end.

| Cause | comrak | markdown-rs | pulldown-cmark | from scratch |
|---|---|---|---|---|
| Emphasis: which marker closes, and precedence over code, links and HTML | 66 | 66 | 66 | 0 |
| Links before what is inside them | 11 | 11 | 11 | 0 |
| Lists: looseness, siblings, long numbers | 6 | 6 | 6 | 3 |
| Link definitions | 5 | 5 | 5 | 3 |
| Link labels and addresses | 5 | 5 | 5 | 4 |
| Setext headings | 5 | 5 | 5 | 1 |
| Tables | 4 | 4 | 4 | 1 |
| Tabs | 4 | 2 | 4 | 2 |
| HTML and its comments | 3 | 3 | 3 | 1 |
| Fenced code | 3 | 3 | 3 | 2 |
| Addresses without markers | 2 | 1 | 15 | 0 |
| Entities | 2 | 3 | 2 | 1 |
| Schemes in `<...>` | 2 | 2 | 2 | 0 |
| Code spans | 1 | 1 | 1 | 0 |
| Frontmatter, wikilinks | 0 | 2 | 1 | 0 |
| **All** | **119** | **119** | **133** | **18** |

All differences listed in #315 are in the captures: `_` opens inside words, and closes
unless an ASCII letter or digit follows, `*foo *bar baz*` is `<em>foo </em>bar baz*`, `***foo***` nests the other way round,
emphasis and links win over code and HTML that they cut through, a setext heading is one line with
its underline at the margin, ten-digit list numbers count, and looseness spreads to outer lists.

Emphasis and links are two thirds of it, and have one rule: read from left to right, look ahead
for the end of what starts here, ignore what is in between. CommonMark instead finds code and HTML
first and matches emphasis afterwards.

## Trials

The same changes in a copy of each parser (`trials/`, `./run.sh trial score`): look ahead for the
end of emphasis, setext headings of one line, looseness that spreads. In comrak also links by
looking ahead.

**This is not a ranking. Only comrak got the change of links.**

| | comrak, four changes | markdown-rs, three | pulldown-cmark, three |
|---|---|---|---|
| Structural, both specifications | 434 → 515 | 434 → 497 | 420 → 475 ³ |
| Lines, with a 47-line scanner that all share | +190 −23, 2 files | +169 −8, 6 files | +94 −1, 3 files |
| Fixed / newly failing | 81 / 0 | 65 / 2 | 57 / 2 |
| Upstream tests that then fail | 71 of 1752 ¹ | none in the package ² | 94 of 1267 |

¹ All tests but the pathological ones, with a very large stack. One pathological test ran out of
memory, because the trial copies the rest of the text at each level of nesting; those after it did
not run. ² The published package leaves out its integration tests. ³ 488 with one more line, which
the review found (`trials/more/`, `./run.sh more-trial score`). It makes every `*` and `_` a possible
marker in the first pass. The held-back notes were scored without it.

- **No candidate resisted.** Expected was that a delimiter stack could not be turned into looking
  ahead. In comrak, a function that finds the end, cuts the input there and calls the existing
  loop was enough.
- **Emphasis alone breaks links.** After the first three changes the same two notes failed anew
  in all three, `[foo *bar](baz*)` and its reference form. The fourth change, in comrak, fixed
  them. It was not tried in the others: in pulldown-cmark it would go into the pass that also
  resolves links, in markdown-rs into `label_end.rs` (838 lines) and its resolver.
- **markdown-rs was the hardest.** The change needed three new states and a limit in the
  tokenizer, and events of one kind are silently merged by a later step, which first showed as a
  panic elsewhere.
- **pulldown-cmark** decides in its first pass which characters can be markers, and leaves out `_`
  inside words. That cost 13 notes, and one line brings them back.
- Setext headings and looseness took a condition or a few lines in each.
- **Looking ahead costs worst-case time** if it is done naively, as here and in the prototype. See below.

## Where the rest would be changed

Judged from reading the code, not tried.

| Cause | comrak | markdown-rs | pulldown-cmark |
|---|---|---|---|
| Lists | `parser/mod.rs`, local | `list_item.rs`, `document.rs`, spread out | `firstpass.rs`, local |
| Definitions, labels | `parse_reference_inline`, local | four state machines | `firstpass.rs`, `linklabel.rs` |
| Tables | `table.rs`, local | `gfm_table.rs`, 1038 lines | `firstpass.rs`, local |
| Tabs | line cursor, touches all blocks | virtual spaces, mostly right already | line scanner, touches all blocks |
| HTML comments, schemes | generated scanner, replace by hand-written | `html_text.rs`, `autolink.rs` states | `scanners.rs`, local |
| A new Obsidian construct | new node and function | states, events, resolver, tree | token in both passes, event |

## Positions

| | comrak | markdown-rs | pulldown-cmark | from scratch |
|---|---|---|---|---|
| Unit | line and column of bytes | byte offset | byte range | byte range |
| Spans inside the file, the parent and after the sibling | 29061 of 29062 | all | all | all |
| Inline spans that start and end with their markers | 2304 of 2317 | 1006 of 1013 | all 2249 | 3488 of 3494 |
| Obsidian's sections and links at the very same place ⁴ | 4263 of 4329 | 3249 of 3258 | 1102 of 4236 | 4429 of 4464 |
| the same, without white space at the end ⁴ | 4266 | 3254 | 4186 | 4440 |
| Obsidian's list items ⁴ | 151 of 218 | 149 of 209 | 1 of 202 | 161 of 229 |

⁴ Only in notes whose structure the candidate gets right, so the totals differ.

All are good enough to build on. Most misses are a convention: Obsidian counts the indentation of a block in,
and pulldown-cmark the line ending. The inline misses are bare mail addresses and other forms
that the check does not know, not wrong places. The one real error is in comrak, on the first line
of a file with a byte order mark.

## Speed and safety

Ratios, because the machine was shared. The runs agreed on the order of magnitude.

| | comrak | markdown-rs | pulldown-cmark | from scratch |
|---|---|---|---|---|
| All small notes, 1.0 is the fastest | 2.4–2.9 | 14 | 1.0 | 2.1–2.3 |
| The same as one long note | 1.6–1.9 | 460–560 | 1.0 | 2.5–2.8 |
| Open or nested patterns with quadratic time, of 22 | 0 | 11 | 0 | 15 |
| The same in the trials | 11 | 15 | 6 | |
| Panics on the corpus | none | none | none | none |
| Panics on 40,000 random notes | 0 | 77 | 0 | 0 |
| 10,000 nested quotes, 8 MiB of stack | fine | fine | fine | **stack overflow** |
| 100,000 nested quotes or lists | fine | over 20 s | fine | **stack overflow** or over 20 s |
| `unsafe` blocks | 707, of which 706 generated | none | none by default | none |

- **A stack overflow ends the process.** It cannot be caught like a panic, so with the prototype a note
  of 20 KB could stop the daemon.
- **comrak's safety is that of its block parser**, as far as our work goes. The inline half would be
  replaced. The trial made 11 of the 22 patterns quadratic, and text that is closed as well: repeated `*a* ` and `[a](b) `. Nested links, closed
  again, grew 2.8-fold at the sizes tried, which does not settle it.
- comrak's generated `scanners.rs` reads each byte in an `unsafe` block, 706 times. The other one is in
  `strings.rs`. The rest of the crate uses 40 of the scanners. As long as they are generated, the crate
  cannot forbid `unsafe`.
- The shortest random note on which markdown-rs panicked is `"---\n\n\n> "`. The review had 3 panics in
  40,000 notes of its own making; the rate depends on how they are made.

### Looking ahead in linear time

It can be done, for emphasis and strong. `look-ahead/poc.rs` is the review's proof of concept
(`./run.sh look-ahead`). One pass over the paragraph from its end notes, for each byte and for `*` and
`_` each, where the next pair, the next single marker and the next one that decides are, where the run of
markers ends, and where the next character is that is no white space. Each question of the prototype's
rule is then a few look-ups, for any end of the text that is searched.

It gave the same answers as the literal rule on 22 million questions about random texts, on 84 million
about every text of up to nine of the five kinds of bytes that matter, and for 20,000 whole texts. 1 MiB
of any of its patterns takes 35 to 70 ms, 16 times as long as 64 KiB or a little more, where the literal
rule needs up to seconds for 64 KiB of the worst of them.

Its limits: white space is ASCII only. Links, highlights, math, code, comments and nested blocks are not
covered. Brackets that match should yield to one pass with a stack, but nobody tried. The limit on nesting
that a real parser needs is a guess at 64 there, and what Obsidian does is not known.

## Project facts

| | comrak | markdown-rs | pulldown-cmark |
|---|---|---|---|
| Latest release | 1.4.0, 2026-12-09 | 1.0.0, 2025-04-23 | 0.13.6, 2026-10-30 |
| Licence, all fit for an MIT project if the notice stays | BSD-2-Clause, parts MIT ⁵ | MIT | MIT |
| Result | tree | tree | events |
| Parser | 12.3k lines and 19.4k generated | most of 42.5k lines, 12k of them tables | 5.9k lines in two files, of 13.8k |
| Needs Rust | 1.89 | 1.56 | 1.71 |
| Dependencies | seven small ones, two to build | one | a few small ones |
| Extension points for new syntax | none public, but many switches | on/off per construct | none for syntax |
| Has of Obsidian's syntax | wikilinks, embeds, highlights, comments, callouts, block ids, inline footnotes, math, any task character | math, footnotes, frontmatter | wikilinks, math, footnotes, frontmatter |

⁵ Its licence file also names CC-BY-SA 4.0 for test cases taken from the CommonMark specification.

## What a copy of comrak costs

- By default it builds its command line and, through syntect, the C library Oniguruma: 107 lines of
  dependency tree. Without default features seven small crates and theirs are left.
- Its library name is `comrak`, in all tests and examples, whatever the package is called.
- 664 calls in its tests check the HTML of its own writer, and 416 its tree. So `html.rs` (2,191 lines)
  stays as a test harness, or these tests are rewritten. (The review counted about 750.)
- `clippy -D warnings` has 9 errors without default features and 10 with them. Both numbers that were
  reported are right.
- `docs/getting-started.md`, `README.md` and `Cargo.toml` say Rust 1.85. It needs 1.89.
- Nothing in the repository collects the notices of third parties yet. BSD-2-Clause wants them with each
  binary.

The guard was rehearsed twice. In a fresh clone, copy the package to `crates/notesmith-markdown`, rename the
package, add it to the members, set `rust-version` to 1.89.0, let cargo renew `Cargo.lock`, commit, and run
`cargo run -p notesmith-parity -- guard --base HEAD~1`. It prints `parser: Cargo.toml` and succeeds.

## What an own parser costs

The prototype has about 1,540 lines. It lacks callouts, footnotes, most of block ids, a table of entities,
limits on nesting, and bounds on time. The review estimates 4,000 to 6,000 lines for a complete one, without
the writer and the metadata. My first guess was 3,000 to 5,000. Neither is a measurement. The risks are in
time, nesting, and rules of blocks that nobody has written down.

## Not verified

- Why notes fail that are held back. Nobody looked, on purpose.
- Looking ahead in linear time for anything but emphasis and strong, and inside any of the candidates.
- Links by looking ahead in markdown-rs and pulldown-cmark.
- How hard the remaining 38 notes are in comrak. They are spread over 14 causes.
- Fuzzing, beyond the random notes above.
