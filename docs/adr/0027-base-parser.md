# ADR 0027 — Base Parser: Our Own, Started From comrak

## Status

Proposed (2026-12-23), for issue [#315](https://github.com/surdy/notes-method/issues/315) of epic
[#309](https://github.com/surdy/notes-method/issues/309). Once accepted, it supersedes
[ADR 0001](0001-native-ofm-parser.md).

## Context

ADR 0001 renders with comrak and finds everything of Obsidian's with regular expressions. The two
do not know of each other: a tag in a code block, or a wikilink across emphasis, is read twice and
differently. Epic #309 replaces both by one parser that we own, in which each piece of Obsidian's
syntax is a node with its place in the file, and measures it against Obsidian
([ADR 0026](0026-obsidian-parity-gate.md)). This decides what that parser starts from.

A bake-off compared comrak 1.4.0, markdown-rs 1.0.0, pulldown-cmark 0.13.6 and a prototype from
scratch on the visible corpus. The program, the patches and all numbers are in
[`spikes/parser-bakeoff`](../../spikes/parser-bakeoff/FINDINGS.md). In short, by structure, on 553
notes of the CommonMark and GFM specifications:

| | comrak | markdown-rs | pulldown-cmark | from scratch |
|---|---|---|---|---|
| As released | 434 | 434 | 420 | 535 (fitted to these notes) |
| After a trial of three changes, for comrak four | 515 | 497 | 475 | |
| Size of the trial | +190 −23 | +169 −8 | +94 −1 | |
| Patterns with quadratic time, of 22, as released | 0 | 11 | 0 | 14 |

- The starting score does not decide it. The three fail on the same notes, because Obsidian is not
  a CommonMark parser: it reads emphasis and links from left to right and looks ahead for the end.
- No candidate resisted the trials. comrak also took a change of links, and then nothing in the
  specifications failed that had passed before.
- Their positions are all accurate enough.

## Decision

**Copy comrak 1.4.0 into this workspace, as a crate with a name of its own, and own it from then on.**

- It already has wikilinks, embeds, highlights, comments, callouts, block ids, inline footnotes and
  any task character as nodes with positions. The others have few of them, and would need them built.
- It gives a tree, which nodes of our own fit into. pulldown-cmark gives events and decides in two
  passes. markdown-rs spreads a construct over states, events and resolvers, and was the hardest to
  change and by far the slowest.
- It has no quadratic case in our patterns, and its tests for such cases come with it.

It is a start, not a dependency. How it reads inline syntax will be replaced step by step by
Obsidian's rule. Upstream is not merged again. Its security advisories are watched, and what
applies is ported by hand.

### How it comes in

Each step is a pull request of its own, as ADR 0026 wants it. The first was rehearsed in a scratch
clone: the guard accepts it, and the format check passes.

1. **The library, unchanged.** Name `notesmith-markdown`, so that it can stand beside the released
   comrak that `notesmith-html` uses until it is replaced. Its README names the version, commit and
   checksum. Nothing is built from it yet, so the guard has no objection.
2. **The candidate.** Its adapter in `notesmith-parity`, with its first list of known failures. The
   guard has an exception for this.
3. **Less of it.** Out go the command line, the CommonMark and XML writers, the plugins, and the
   syntax that Obsidian lacks, such as grid tables, HEEx, spoilers and shortcodes, with their tests.
   From here on the crate is on the parser's side, and the check shows that no verdict changes.
4. **The loop**, one cause at a time.

### The gates

- **Format.** `cargo fmt --check` with our settings already passes for it.
- **Lint.** `cargo clippy -- -D warnings` finds 10 things in the library with Rust 1.97.1. They are
  fixed in a commit of their own, after the unchanged copy, so that both can be reviewed. There is no
  allowance for the crate as a whole. Only the generated `scanners.rs` (19,407 lines) may get one, on
  its module, until hand-written functions replace it. We do not take on its generator. The one
  `unsafe` block goes, and the crate then forbids `unsafe`.
- **Tests.** Its tests are in the crate and run with `cargo test --workspace`. All 2,061 passed
  unchanged here. Some of its `pathological` tests have time limits and failed in a debug build on
  a busy machine. They will need wider limits or a release build in CI.
- **Rust version.** It needs 1.89, and the workspace declares 1.85. Raise that to 1.89 in step 1.
  The toolchain is pinned to 1.97.1, so nothing else changes. The guard takes this line for the
  parser's, which is fine, because the step touches nothing of the judge.

### Upstream tests that must diverge

Where comrak and Obsidian differ, a capture decides. In the trial 71 of 1,752 tests failed, most of
them from the CommonMark specification.

- A test of syntax that contradicts a capture is changed to what Obsidian does, or removed if the
  corpus has that very text. This happens in the change that alters the parser, and the commit
  message names the captured case.
- A test that no capture speaks about stays as it is. If a change breaks it, either the change is
  wrong or the note has to be captured first.
- No test is ignored or loosened to get a change through. Ignoring one says nothing about which side
  is right.
- Tests for time, nesting, panics and positions never diverge. They are kept whatever Obsidian does.

The guard counts these tests as the parser's, as they are inside `src/`. That fits: they say what the
parser does. The judge is the captures alone.

### Licence

comrak is BSD-2-Clause, with parts from cmark, houdini and others under BSD and MIT. All of them fit
an MIT project. `COPYING` stays whole in the crate, whose manifest says `MIT AND BSD-2-Clause`, and
the notices go with binaries, as BSD-2-Clause requires. Test cases from the CommonMark specification
are CC-BY-SA 4.0. They keep that notice and are not part of any binary.

## Alternatives

- **From scratch.** The strongest alternative. The prototype passes 535 of 553 with about 1,540
  lines, and Obsidian's inline rules are simple. A public parser of the older kind, remark-parse 8,
  agrees with Obsidian on 545, so such a design is likely the closer fit in the end. But the prototype
  saw the captures, takes quadratic time in 14 of 22 patterns, has no limit on nesting, and lacks
  footnotes, callouts and block ids. We would meet again what comrak has already been fixed for.
- **pulldown-cmark.** The fastest, and small. It has few of Obsidian's constructs and no tree.
- **markdown-rs.** Good positions. Slow, quadratic in 11 patterns, no release for 20 months.
- **Depend on a released parser and correct its result.** That is what ADR 0001 does.

This should be decided anew if, after the inline rules are replaced, the remaining differences in
blocks (lists, tabs, lazy lines, definitions) turn out to need changes all over the block parser. The
38 notes that still fail in the trial would show it early. It should also be if porting remark-parse 8
is wanted. Its licence allows it. Whether it fits the epic's rule to go by observed behaviour only is
not decided here.

## Consequences

- We maintain a parser of about 12,000 lines, less what step 3 removes, with nobody upstream.
- Looking ahead has to be made linear. Done naively it made the trials quadratic. This must come with
  the first change to emphasis, or a note can hang the daemon.
- Until the last inline rule is replaced, two ways of reading inline syntax live side by side.
- The regular expressions of `notesmith-vault` go only when the new parser has replaced them.
