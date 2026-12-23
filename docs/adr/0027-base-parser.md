# ADR 0027 — Base Parser

## Status

Proposed (2026-12-23), for issue [#315](https://github.com/surdy/notes-method/issues/315) of epic
[#309](https://github.com/surdy/notes-method/issues/309). **The choice between the two options below
is open until the maintainer makes it.** Once accepted, this supersedes
[ADR 0001](0001-native-ofm-parser.md).

## Context

ADR 0001 renders with comrak and finds everything of Obsidian's with regular expressions. The two
do not know of each other: a tag in a code block, or a wikilink across emphasis, is read twice and
differently. Epic #309 replaces both by one parser that we own, in which each piece of Obsidian's
syntax is a node with its place in the file, and measures it against Obsidian
([ADR 0026](0026-obsidian-parity-gate.md)). This decides what that parser starts from.

A bake-off compared comrak 1.4.0, markdown-rs 1.0.0, pulldown-cmark 0.13.6 and a prototype from
scratch. The program, the patches and all numbers are in
[`spikes/parser-bakeoff`](../../spikes/parser-bakeoff/FINDINGS.md). By structure, on notes of the
CommonMark and GFM specifications:

| | comrak | markdown-rs | pulldown-cmark | prototype | *remark-parse 8* |
|---|---|---|---|---|---|
| As released, visible, of 553 | 434 | 434 | 420 | 535 | *545* |
| As released, held back, of 140 | 102 | 102 | 99 | 121 | *137* |
| Trial, visible | 515 | 497 | 475 | | |
| Trial, held back | 119 | 116 | 109 | | |

The trials are not a ranking. All three changed emphasis, setext headings and looseness, but only
comrak also got a change of links. The trials and the prototype were made with the visible notes in
view, so only the held-back notes, scored once, say how they do on others.

- **The rules are not CommonMark's.** The released parsers fail on nearly the same notes. Obsidian
  reads emphasis and links from left to right and looks ahead for the end.
- **On notes that nobody saw, the prototype and the changed comrak are level**, 121 to 119. Each is
  right on a few that the other is not (7 and 5). The prototype's lead on the visible notes was mostly
  fitting.
- **Neither is near remark-parse 8**, an old MIT parser that was only run, never read.
- Positions are accurate enough in all of them. markdown-rs is out: by far the slowest, quadratic in
  half of the patterns, panics on some random notes, and the hardest to change. pulldown-cmark is out
  because it gives events rather than a tree and has fewer of Obsidian's constructs.

## Options

### A. Our own parser, from scratch

**For it**

- It follows Obsidian's rules directly. The prototype has about 1,540 lines, and all of them are ours.
- No `unsafe`, no generated code, no foreign licence, no tests of another program's HTML.
- On the visible handwritten notes it is ahead of comrak in highlights (22 to 16 of 23), wikilinks (14
  to 11 of 20) and math (20 to 17 of 26).
- Emphasis and strong can look ahead in linear time. A proof of concept does it, with the same answers
  as the prototype.

**Costs and risks**

- What exists is a prototype. It takes quadratic time in 15 of 22 patterns. 10,000 nested
  quotes overflow its stack, **which ends the process**, so a note could stop the daemon.
- Callouts, footnotes, most of block ids and an entity table of its own are missing. It is behind comrak
  in comments (15 to 23 of 23) and block ids (10 to 18 of 21).
- The review of the bake-off estimates 4,000 to 6,000 lines, without the writer and the metadata. That
  is a guess, as was the first one here of 3,000 to 5,000.
- Everything that other parsers have been fixed for over years, we would have to find ourselves.
- Linear time is shown for emphasis and strong only, not for links, code, highlights or nested blocks.

**First steps**

1. An empty library crate `notesmith-markdown` that forbids `unsafe`, with the tree, a limit on nesting
   and tests for nesting, time and panics on random notes. These come before any syntax.
2. Blocks without recursion on the stack, then inlines on tables of what closes where.
3. The adapter in `notesmith-parity` with its first list of known failures. ADR 0026 has an exception
   for a new candidate.
4. The loop, one cause at a time. The prototype is a source of rules, not of code.

**Gates.** Nothing special: it is a crate like the others, with the notes in the corpus as its judge.

### B. A copy of comrak, changed step by step

**For it**

- A complete parser on the first day. Wikilinks, embeds, highlights, comments, callouts, block ids,
  inline footnotes and any task character are nodes with positions.
- It gave way in the trials: four changes, +190 −23 lines, and no specification note that had passed
  before failed.
- The block parser took 100,000 nested quotes and lists, and linear time in all patterns.

**Costs and risks**

- **The safety holds for the block parser only.** The inline half would be replaced, and the trial made
  11 of 22 patterns quadratic. Linear look-ahead has to be built here as well.
- About 12,300 lines of parser to own, and until the last inline rule is replaced, two ways of reading
  inline syntax side by side. The 38 visible notes that still failed after the trial have 14 causes, most
  of them in blocks.
- **`unsafe`: 707 blocks**, one in `strings.rs` and 706 in the generated `scanners.rs` (19,407 lines,
  40 functions in use). The crate cannot forbid `unsafe` until these are written by hand.
- About 670 calls in its tests assert the HTML of its own writer. So `html.rs` (2,191 lines) stays as a
  test harness, or the tests are rewritten for the tree, as some 400 already are.
- The default features bring the command line and, through syntect, the C library Oniguruma. They have to
  be switched off, and later removed.
- It needs Rust 1.89. The workspace declares 1.85, and so do `README.md` and `docs/getting-started.md`.

**First steps**, each a pull request of its own

1. The library, unchanged, as the package `notesmith-markdown`, with no default features. Its library
   name is `comrak` in all its tests and examples. Renaming that as well is a commit of its own. The guard
   accepted this step in a rehearsal, listing only `Cargo.toml`, for the Rust version.
2. The adapter with its first list of known failures.
3. Removal of the command line, the other writers, the plugins and the syntax that Obsidian lacks. The
   check shows that no verdict changes.
4. Look-ahead in linear time, together with the first change to emphasis. Then the loop.

Upstream is not merged again. Its advisories are watched, and what applies is ported by hand.

**Gates**

- *Format*: passes with our settings.
- *Lint*: `clippy -D warnings` has 9 errors without default features, and 10 with them, on Rust 1.97.1.
  They are fixed in a commit of their own after the unchanged copy. Only the generated module may get an
  allowance, until it is gone.
- *Tests*: all 2,061 pass unchanged in a release build. Some with time limits failed in a debug build on
  a busy machine, so CI needs wider limits or a release build for them.

**Upstream tests that must diverge.** A capture decides. In the trial 71 of 1,752 failed, most of them
from the CommonMark specification.

- A test that contradicts a capture is changed to what Obsidian does, or removed if the corpus has that
  text. It happens in the change of the parser, and the commit names the captured case.
- A test that no capture speaks about stays. If a change breaks it, either the change is wrong, or the
  note has to be captured first.
- No test is ignored or loosened to get a change through.
- Tests for time, nesting, panics and positions never diverge.

The guard counts these tests as the parser's, as they are inside `src/`.

**Licence.** BSD-2-Clause, with parts under BSD and MIT, all fit for an MIT project. `COPYING` stays
whole in the crate, whose manifest says `MIT AND BSD-2-Clause`. BSD-2-Clause wants the notice with every
binary too: in the desktop app, in the container image and beside the command line tool. Nothing in the
repository collects notices today, so this step would add a file of them and put it into all three. Test
cases from the CommonMark specification are CC-BY-SA 4.0. They keep that notice and are in no binary.

## Recommendation

**B, by a small margin** (about 55%). It was B before the held-back notes were scored too, but with
more confidence than the evidence gave. The review ranks A first, with about 60%.

- The measurement gives neither a lead in fidelity. A's main argument was that it fits better, and on
  unseen notes that did not show.
- What is left is a trade. B is complete and sturdy in blocks from the start. A is smaller, has no
  `unsafe`, and is ours throughout. Completeness weighs slightly more, because the
  loop after this is the same in both, and B is usable while it goes on.

It would be A if `unsafe` code or a second inline engine for some time is not acceptable, or if the
changes to blocks turn out to go all over comrak's block parser. The 38 notes would show that early.

**Open: may remark-parse 8 be read or ported?** Its licence allows it, and at 137 of 140 it is by far the
closest. If the answer is yes, A becomes the clear choice, as a port. But it agrees with Obsidian so
closely that this may go against the epic's rule to go by observed behaviour only. Its source has not
been read, and this ADR does not decide it.

## Rejected

- **pulldown-cmark, markdown-rs**: see the context.
- **Depend on a released parser and correct its result.** That is what ADR 0001 does.

## Consequences

Of either option:

- We maintain a parser alone.
- Looking ahead has to be linear from the first release on, or a note can hang the daemon.
- The regular expressions of `notesmith-vault` go only when the new parser has replaced them.
- Once accepted, this ADR is cut down to the chosen option, and ADR 0001 is marked as superseded.
