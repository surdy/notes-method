# ADR 0027 — Our Own Parser, Based on remark-parse 8

## Status

Accepted (2026-12-23) by the maintainer, for issue
[#315](https://github.com/surdy/notes-method/issues/315) of epic
[#309](https://github.com/surdy/notes-method/issues/309). Supersedes [ADR
0001](0001-native-ofm-parser.md). Since #325 the reading view and tasks
use it. The renderer and extraction from before stay in use for the rest until #326 and #327 replace them.

How the parser is laid out, and in which pull requests it comes, is in
[`plans/ofm-parser-design.md`](../../plans/ofm-parser-design.md).

## Context

ADR 0001 renders with comrak and finds everything of Obsidian's with regular expressions. The two do
not know of each other: a tag in a code block, or a wikilink across emphasis, is read twice and
differently. Epic #309 replaces both by one parser that we own, in which each piece of Obsidian's
syntax is a node with its place in the file, and measures it against Obsidian ([ADR
0026](0026-obsidian-parity-gate.md)). This decides what that parser starts from.

A bake-off compared comrak 1.4.0, markdown-rs 1.0.0, pulldown-cmark 0.13.6 and a prototype from
scratch, and ran remark-parse 8 beside them as a reference. The program, the patches and all numbers
are in [`spikes/parser-bakeoff`](../../spikes/parser-bakeoff/FINDINGS.md). Notes with the same
structure as in Obsidian:

| | comrak | markdown-rs | pulldown-cmark | prototype | **remark-parse 8** |
|---|---|---|---|---|---|
| Specifications, visible, of 553 | 434 | 434 | 420 | 535 | **545** |
| The same, held back, of 140 | 102 | 102 | 99 | 121 | **137** |
| Trial, visible | 515 | 497 | 475 | | |
| Trial, held back | 119 | 116 | 109 | | |
| Handwritten, visible, of 558 | 395 | 341 | 325 | 401 | 304 |
| Handwritten, held back, of 133 | 90 | 77 | 76 | 94 | 71 |

The trials changed emphasis, setext headings and looseness in copies of the parsers. Only comrak
also got a change of links, so they are not a ranking. The held-back notes were scored once, in
totals.

- **Obsidian's rules are not CommonMark's.** It reads emphasis and links from left to right and
  looks ahead for the end. The released parsers all fail on nearly the same notes.
- **remark-parse 8 has these rules.** It keeps its score on notes that nobody saw (98.6% and 97.9%),
  where the prototype falls from 96.7% to 86.4%, and the changed comrak from 93.1% to 85.0%.
- **It knows nothing of Obsidian's own syntax.** That is why it is last on the handwritten notes.

## Decision

**We write our own parser in Rust, based on remark-parse 8**, which may be read and ported.

1. **We port behaviour, not lines.** The rules are taken over, with methods that are safe and take
   linear time. It is not a line-by-line translation.
2. **Obsidian's own syntax is built from the captures**: wikilinks, embeds, callouts, comments,
   highlights, tags, block ids, math, footnotes and properties.
3. **Obsidian's captured output decides every disagreement**, also with remark-parse 8. Where no
   capture speaks, the port follows remark-parse 8 until somebody else has captured a note. Parser
   authors do not add cases to the corpus.
4. **The rule about Obsidian's code is unchanged.** Its bundled source is not read, unpacked or
   decompiled, not even to check where a rule comes from.
5. **The crate is `notesmith-ofm`**, the working name of the epic. It says which dialect it reads.

### Rules for the port

**What may be read.** remark-parse 8.0.3 and the packages below it that it needs to parse, at these
versions, from npm or their public repositories. The SHA-512 of each is in the [lock file of the
bake-off](../../spikes/parser-bakeoff/reference/package-lock.json). `npm ci` checks them. For
remark-parse itself:

- npm: `remark-parse-8.0.3.tgz`, SHA-256
  `b3530824f18b809e69c4205dceb8a6a239675e2660b7ff8ddd398f2fa2f31b96`
- git: tag `remark-parse@8.0.3` of `remarkjs/remark`, commit
  `daddcb463af2d5b2115496c395d0571c0ff87d15`

| Package | What it gives |
|---|---|
| `parse-entities` 2.0.0, `character-entities` 1.2.4, `character-entities-legacy` 1.1.4, `character-reference-invalid` 1.1.4 | entities, with 2,222 names, 106 of them also valid without `;` |
| `markdown-escapes` 1.0.4 | what a backslash can escape |
| `is-alphabetical`, `is-alphanumerical`, `is-decimal`, `is-hexadecimal`, `is-whitespace-character`, `is-word-character`, all 1.0.4 | classes of characters |
| `collapse-white-space` 1.0.6, `trim` 0.0.1, `trim-trailing-lines` 1.1.4, `ccount` 1.1.0, `repeat-string` 1.6.1, `vfile-location` 3.2.0 | small helpers |
| `state-toggle` 1.0.3, `unherit` 1.1.3, `inherits` 2.0.4, `xtend` 4.0.2, `unist-util-remove-position` 2.0.1, `unist-util-visit` 2.0.3, `unist-util-visit-parents` 3.1.1, `unist-util-is` 4.1.0, `@types/unist` 2.0.11 | JavaScript plumbing, nothing to port |

The reader of the YAML in properties is a part of the crate too (`yaml.rs`), and no port: the npm package `yaml` was
only run to compare answers, and its source not read.

Nothing else is covered: no other version of remark-parse, not micromark, and no plugin for remark,
such as those for math, footnotes or frontmatter, although they are public. To use one, ask the
maintainer and change this list first. Archives are unpacked outside the repository, and are never
committed.

**Attribution in the source.** All of the packages are under the MIT licence, `inherits` under ISC.

- `crates/notesmith-ofm/THIRD-PARTY.md` names each package that something was taken from, with its
  version, its checksum, what was taken and the full text of its licence.
- The npm package of remark-parse has **no licence file**. Its text is the file `license` at the
  commit above, with two copyright lines, of Titus Wormer and of Christopher Jeffrey. Both are kept.
  That of `trim` is only in its readme.
- A module that is ported says so at its top: package, version, file, copyright line, and that it
  was changed. So does a table that is generated from a package's data.

**Attribution in what we ship.** MIT wants the notice in every copy. The library exposes
`THIRD-PARTY.md` through `include_str!`, and `notesmith licenses` prints it. The desktop app and the
container image both contain that program, so one mechanism covers all three. This has to be there
before the first release that contains the library.

**Other code.** Nothing is copied, translated or paraphrased from anything else, neither code nor
tests, without recording its source and licence in `THIRD-PARTY.md` in the same commit, and only if
the licence fits an MIT project. comrak is under BSD-2-Clause. Texts from the CommonMark
specification are CC BY-SA 4.0 and stay in the corpus, not in the crate.

**Which cases may be seen.** Whoever works on the parser, person or agent, works only from the
corpus and the captures that are committed in this repository. They do not open, list or search
held-back cases, or new cases that are not committed yet, because some of those may be held back.
They do not run the command that scores held-back cases, and do not try to find out what is missing
from the corpus. Whoever has seen such a case says so, and it no longer counts as held back.

**From the first commit on**, checked by tests or lints rather than promised:

- **Time grows linearly** with the note, for every construct. Tests count the steps of the parser on
  repeated, open and nested patterns, since counts are the same on a busy machine and times are not.
- **Memory is bounded** by the size of the note, and by budgets of lines, nodes and table entries. A
  note beyond them is not parsed and says so. It is never reported as one without links or tags.
  Tests count the bytes that are allocated.
- **Nesting is bounded**, for blocks and inlines. Nothing recurses on the depth of a note, so none
  can overflow the stack, which would end the daemon.
- **No `unsafe` code** in the library: `#![forbid(unsafe_code)]`. The test that counts memory needs an
  allocator of its own, which cannot be written without.
- **No panics.** Clippy denies `unwrap`, `expect`, `panic!`, and indexing or slicing that can fail.
  Each text gives a tree, or an error if it is beyond a budget.
- **No regular expressions over HTML**, neither to read it nor to change what the writer made. The
  crate does not depend on `regex` at all.
- **No file access**, network, clock or environment. A resolver, given by the caller, answers what a
  link points to and what an embedded note contains.

## What speaks against it

- **Obsidian may descend from remark-parse 8.** It agrees with it in odd details, and its metadata
  uses the same names of types. This is an inference from behaviour. Nobody looked, and nobody may
  look, into Obsidian to confirm it. If it is true, the port gets close to Obsidian through a public
  ancestor that both share, rather than by observation alone, which was the spirit of the epic. The
  maintainer knew this, and permits it. What is read is public and under the MIT licence.
- **There is no complete parser on the first day**, as a copy of comrak would have been.
- **remark-parse 8 is slow and can fail**, so its methods cannot be taken over. 6 KB of `_a _a _a …`
  keep it busy for about 40 seconds, and 5,000 nested quotes exceed its stack. Each replacement is a
  chance to change a rule by mistake.
- **It is old.** remark replaced this parser with another one in version 9, so we find its bugs
  ourselves. This matters less here than elsewhere: a bug that Obsidian shares is what we want.
- **Looking ahead in linear time is shown for emphasis and strong only**, by a proof of concept. The
  design says how the rest should go, which is not a proof.
- **We maintain a parser alone.**

## The fallback: a copy of comrak

If the port fails, we copy comrak 1.4.0 into the workspace and change it step by step. This was
rehearsed: the guard of ADR 0026 accepts the copy, and four changes brought it from 434 to 515 of
553 with nothing newly failing. What it costs is in the
[findings](../../spikes/parser-bakeoff/FINDINGS.md#what-a-copy-of-comrak-costs). In short:

- 12,300 lines of parser and 707 `unsafe` blocks, all but one generated.
- Looking ahead in linear time has to be built there as well. The trial was quadratic in 11 of 22
  patterns.
- Rust 1.89, where the workspace has 1.85, and changes for our lints.
- BSD-2-Clause notices with each binary.

The tree, the HTML writer, the metadata, the resolver and the adapter do not depend on where the
tree comes from, so they would be kept.

**We reconsider if**

- after #317, the port gets fewer than 515 of the 553 visible notes of the specifications right,
  which is what comrak had after four changes (by structure, with the program of the bake-off);
- a rule of Obsidian's turns out to need more than linear time, or a parser of another shape;
- the parser, without writer, metadata and tests, passes 8,000 lines before #321 is done;
- the right to port remark-parse 8 is put in doubt, by its authors or otherwise.

## Rejected

- **An own parser from observation alone.** The prototype did it, and fell behind on unseen notes.
  Finding the missing rules one capture at a time costs more than reading them.
- **pulldown-cmark**: gives events rather than a tree, and has fewer of Obsidian's constructs.
- **markdown-rs**: by far the slowest, quadratic in half of the patterns, panics on some random
  notes, and was the hardest to change.
- **Run remark-parse 8 itself.** It needs a JavaScript engine in the daemon, and has the problems
  with time and depth named above.
- **Depend on a released parser and correct its result.** That is what ADR 0001 does.

## Consequences

- One tree serves the viewer, the index, link rewriting and copy-as-HTML once #325 to #327 are done.
  Until then the old and the new exist side by side: since #325 the reading view and the tasks use the new one.
- remark-parse 8 can be asked about any text, without Obsidian. That makes it useful for finding
  candidates for new cases. Its answer is never the expected result of a test in CI.
- The rule that the parser and its judge never change together applies from the adapter on (ADR
  0026).
