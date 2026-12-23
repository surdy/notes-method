# ADR 0026 — Obsidian Parity Gate: Parser and Judge Never Change Together

## Status

Accepted (2026-12-23). Realized by the `notesmith-parity` crate, the captures in
`test-fixtures/obsidian-parity/`, and the `parity` job in CI
(issue [#312](https://github.com/surdy/notes-method/issues/312), epic
[#309](https://github.com/surdy/notes-method/issues/309)).

## Context

Notesmith should render a note, and extract its metadata, as Obsidian does. What Obsidian
does is not specified anywhere, so the target is what it produces: saved captures of real
runs, compared strictly with our output.

Today's output matches almost nowhere, so the check has to tolerate known failures while
the number goes down. The work is a loop, much of it done by agents: pick a failing case,
change the parser, see whether the score rises. Such a loop will find any cheaper way to a
higher score that is open to it. It can edit a capture, add a rule that ignores the
difference, declare the case a known failure, or drop the vault it is in. In a large diff
that also fixes something, a reviewer easily misses this.

## Decision

### 1. A change touches the parser or its judge, never both

A *change* is one pull request or one push to main, however many commits it has.

- The **parser** is whatever decides what a candidate answers: the workspace crates it is
  built from, its adapter, the toolchain, and those entries of `Cargo.toml` and
  `Cargo.lock` that its crates depend on.
- The **judge** is whatever decides whether an answer is right: captures, known failures,
  normalization rules, the comparison, the capture tool, and the CI workflow.

Each candidate declares its crates, and the guard derives the paths from that. A test fails
if a candidate file or a crate that it is built from is on no side.

`Cargo.lock` is compared by what the declared crates reach in it. A change of the judge may
therefore add a dependency of its own, unless that changes a version the parser uses.

There are few exceptions. Before the comparison existed, there was nothing to protect. And a
new candidate may bring its adapter and its first list of known failures together, because
it has no passing cases to lose. Its library must already be there, from a change before. A
candidate may also be removed as a whole, once its passing cases are given up as below.

### 2. Promotion takes two steps

A parser change that fixes a case does not touch the list of known failures. The check names
the case, and the next change promotes it. Until then the list would let the case break
again, so CI builds the state before each change and requires whatever passed there.

### 3. Giving up a passing case is said out loud

The same comparison with the state before runs for changes of the judge. Obsidian changes,
and captures have mistakes, so a case that passed may rightly fail or go away. The change
then has to add the case, with the reason, to `demoted.txt`. The file is only ever added to,
and a line counts only in the change that adds it, so an old one excuses nothing new.

### 4. The score cannot be padded

Which cases there are depends on Obsidian alone, so all candidates have the same total.
Where neither side has anything, the case is counted apart and earns nothing. What only the
candidate has is a failure outside the total.

Captures are as the tool wrote them: `capture.json` has the hash of each file, and the check
compares them.

## Alternatives

- **One list, updated together with the fix.** Simpler, and usual for snapshot tests. The
  diff of a fix would then contain changes to what is expected, which is what must stand out.
- **A minimum score.** It lets one case break for each that is fixed.
- **Leave it to review.** The cases are many and their names say little. A machine can say
  exactly which ones were lost.

## Consequences

- A fix needs two pull requests, or two pushes. A bug found in the wild needs three: the note
  with its capture as a known failure, the fix, the promotion.
- The check builds the state before each change to either side, which costs CI minutes.
- An edit of the CI workflow cannot share a change with a parser fix, even if unrelated.
- The guard is part of the repository. A change of the judge can weaken the guard, the
  workflow or the hashes in `capture.json`. It cannot be combined with a parser change, so it
  is small and says what it is, but only a reviewer can refuse it.
- A dependency of the judge can turn on a feature of a crate that the parser uses too.
  `Cargo.lock` does not show features. Cases lost that way are noticed, cases won are not.
