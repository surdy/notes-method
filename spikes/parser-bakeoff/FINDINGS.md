# Findings

Measured on 2026-12-23 against Obsidian 1.16.2, with the visible corpus only: 553 notes from the
CommonMark and GFM specifications and 527 handwritten ones. `./run.sh` prints the scores, causes,
positions and times again. [README.md](README.md) defines the two scores.

Candidates, each at its latest release: comrak 1.4.0, markdown-rs 1.0.0, pulldown-cmark 0.13.6,
and a prototype from scratch.

## Score

Cells are strict with line breaks off / on, then structural.

| Notes | | comrak | markdown-rs | pulldown-cmark | from scratch | *reference* |
|---|---|---|---|---|---|---|
| CommonMark | 522 | 396/397, 413 | 392/394, 412 | 389/390, 408 | 487/488, 505 | *463/464, 515* |
| GFM | 31 | 21/21, 21 | 22/22, 22 | 12/12, 12 | 30/30, 30 | *30/30, 30* |
| **both** | 553 | 417/418, **434** | 414/416, **434** | 401/402, **420** | 517/518, **535** | *493/494, **545*** |
| handwritten | 527 | 356/359, 379 | 308/312, 324 | 289/291, 309 | 359/362, 384 | *265/266, 292* |

- **The starting score hardly separates the three.** All follow CommonMark, so they fail on the
  same notes. pulldown-cmark is behind because it does not link bare addresses.
- The prototype was written with these captures in view, so its score is fitted to them. It says
  what such a parser can reach, not how it would do on new notes.
- The handwritten notes say less. The shared writer does not render callouts, footnotes or the
  content of embeds, for anyone. comrak's lead there is mostly highlights and comments, which
  the other two do not know.
- **The writer is not what holds the candidates back.** The same writer and scores give the
  reference parser 545 of 553. Rendering each candidate with its own writer instead gives the
  same skeleton for 549, 547 and 550 of the 553 notes (comrak, markdown-rs, pulldown-cmark).
  Three of markdown-rs's six come from its tree and its writer disagreeing about tabs in code.

### The reference parser

remark-parse 8, a JavaScript parser from before remark followed CommonMark strictly, agrees with
Obsidian on 98.6% of the specifications, with all 106 notes about emphasis among them. Section
types and positions in Obsidian's metadata match its tree as well. It is under the MIT licence
and public. It was run as a black box; its source was not read for this work.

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

| | comrak | markdown-rs | pulldown-cmark |
|---|---|---|---|
| Structural, both specifications | 434 → **515** | 434 → 497 | 420 → 475 |
| Lines, with a 47-line scanner that all share | +190 −23, 2 files | +169 −8, 6 files | +94 −1, 3 files |
| Fixed / newly failing | 81 / 0 | 65 / 2 | 57 / 2 |
| Upstream tests that then fail | 71 of 1752 ¹ | none in the package ² | 94 of 1267 |

¹ All tests but the pathological ones, with a very large stack. One pathological test ran out of
memory, because the trial copies the rest of the text at each level of nesting; those after it did
not run. ² The published package leaves out its integration tests.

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
- **pulldown-cmark** decides in its first pass which characters can be markers. `_` inside words
  never becomes one, so 15 notes about emphasis stay wrong until that pass changes as well.
- Setext headings and looseness took a condition or a few lines in each.
- **Looking ahead costs worst-case time.** Done naively, as here and in the prototype, a text of
  unclosed markers takes quadratic time in every parser. Finding all ends in one pass from the
  back should avoid it, but was not tried.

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
| Spans inside the file, the parent and after the sibling | 28776 of 28777 | all | all | all |
| Inline spans that start and end with their markers | 2293 of 2306 | 996 of 1003 | all 2238 | 3479 of 3485 |
| Obsidian's sections and links at the very same place ³ | 4247 of 4313 | 3230 of 3239 | 1101 of 4220 | 4410 of 4445 |
| the same, without white space at the end ³ | 4250 | 3235 | 4170 | 4421 |
| Obsidian's list items ³ | 143 of 186 | 142 of 177 | 1 of 170 | 153 of 197 |

³ Only in notes whose structure the candidate gets right, so the totals differ.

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
| Repeated patterns with quadratic time, of 22 | 0 | 11 | 0 | 14 |
| Panics on the corpus | none | none | none | none |
| `unsafe` | one block | none | none by default | none |

The prototype also recurses without a limit, as do the trials. A real parser must not.

## Project facts

| | comrak | markdown-rs | pulldown-cmark |
|---|---|---|---|
| Latest release | 1.4.0, 2026-12-09 | 1.0.0, 2025-04-23 | 0.13.6, 2026-10-30 |
| Licence, all fit for an MIT project if the notice stays | BSD-2-Clause, parts MIT ⁴ | MIT | MIT |
| Result | tree | tree | events |
| Parser | 12.3k lines and 19.4k generated | most of 42.5k lines, 12k of them tables | 5.9k lines in two files, of 13.8k |
| Needs Rust | 1.89 | 1.56 | 1.71 |
| Dependencies | seven small ones, two to build | one | a few small ones |
| Extension points for new syntax | none public, but many switches | on/off per construct | none for syntax |
| Has of Obsidian's syntax | wikilinks, embeds, highlights, comments, callouts, block ids, inline footnotes, math, any task character | math, footnotes, frontmatter | wikilinks, math, footnotes, frontmatter |

⁴ Its licence file also names CC-BY-SA 4.0 for test cases taken from the CommonMark specification.

## From scratch

The prototype is about 1,540 lines and passes 535 of 553. Obsidian's inline rules are indeed simple
enough to write down directly. It lacks callouts, footnotes, block ids, nearly everything about
errors, a table of entities, limits on nesting, and bounds on time. My guess, not a measurement, is
three to five thousand lines for all of it. The risk is in the last two and in rules of blocks that
the specifications do not show.

## Not verified

- Nothing was scored on the notes that are held back.
- Whether looking ahead can be made linear, in any candidate.
- Links by looking ahead in markdown-rs and pulldown-cmark.
- How hard the remaining 38 notes are in comrak. They are spread over 14 causes.
- Fuzzing was not done here.
