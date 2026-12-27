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

The guard takes the crates from `Cargo.lock`: those of this workspace that the comparison is
built from. Nobody has to declare them, so nobody can forget to, or leave one out on purpose.
A change of `Cargo.lock` is on the side of whichever crates reach what changed, or on both.

There are few exceptions. Before the comparison existed, there was nothing to protect. And a
new candidate may bring its adapter and its first list of known failures together, because
it has no passing cases to lose. Its library must already be there, from a change before. A
candidate may also be removed as a whole, once its passing cases are given up as below.

### 2. Promotion takes two steps

A parser change that fixes a case does not touch the list of known failures. The check names
the case, and the next change promotes it. Until then the list would let the case break
again, so CI builds the state before each change and requires whatever passed there.

### 3. Another verdict without a better parser is said out loud

The same comparison with the state before runs for changes of the judge, in both directions.
Obsidian changes, and captures have mistakes, so a case that passed may rightly fail or go
away, and one that failed may turn out to be right. The change then has to add the case, with
the reason, to `acknowledged.txt`. The file is only ever added to. A line counts only in the
change that adds it, and only if the verdict really changes, so nothing is excused in advance.

Where Notesmith is to stay different from Obsidian, for example because HTML in a note must not run anything,
the case goes on `waived.txt`, with the class, the date and that the maintainer decided it. That changes no
verdict: the case is still a known failure and never counts as passing. It is only counted apart, so that
"nothing is failing" can be reached. For each waiver the exact page that Notesmith is to have instead
is in `waived/`, and with any other page the case counts as failing.

### 4. A change is judged by the state before it

The guard, the comparison of verdicts and the script that runs them are taken from the base of
the change, not from the change. Only the list of verdicts comes from the new state, because
the new parser has to be run. A change of the guard is therefore judged by the old guard, and
counts from the next change on.

This does not reach the workflow. On a pull request GitHub takes the workflow file from the
pull request itself, which can leave out the check. An edit to it is on the judge's side, but
if it switches the check off, only a reviewer can catch that.

### 5. The score cannot be padded

Which cases there are depends on Obsidian alone, so all candidates have the same total.
Where neither side has anything, the case is counted apart and earns nothing. What only the
candidate has is a failure outside the total.

Captures are as the tool wrote them: `capture.json` has the hash of each file, and the check
compares them.

Since 2026-12-26 a capture need not be of all notes at once, because that took hours for a few new
notes. New notes, and old ones that they could change, are captured in a run of their own, together
with a sample of the others that must come out as before. The hash of the vault chooses the sample.
The check refuses runs with another Obsidian, environment, settings or tool, except for
`capture.py`, whose effect the sample shows. It says how many notes are from which run, and a
full capture is always possible. [The crate's README](../../crates/notesmith-parity/README.md#captures)
has the details.

### 6. What Obsidian hands to a program for drawing is compared by what it hands over

Obsidian gives formulas to MathJax, diagrams to Mermaid and embedded PDFs to its PDF viewer. What
these draw is their work, and it would take the same programs to repeat it. So formulas and
diagrams are compared by their source, and PDFs by which file is embedded, where, and with which
options. The maintainer approved this for PDFs on 2026-12-23, and on the same day also that the
height which the viewer writes on the embed is left out. The inside of the viewer (toolbar,
sidebar, pages) and this height come from Obsidian's interface and from the PDF, not from the
note, so a parser could only copy them. A height that the note asks for is still compared in `src`.

Each of these exceptions is a normalization rule of its own. Everything around it stays strict,
and the report counts how often it applied. The rules for diagrams and PDFs apply only to
Obsidian's side, and only to what Obsidian itself has made, not to HTML in a note that looks alike.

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
- Only a reviewer can refuse an edit of the workflow, or a change of the judge that weakens
  the guard for later changes, or that makes `cases` print something untrue. The last two
  cannot be combined with a parser change.
- `Cargo.lock` does not show features. If a dependency of the judge turns on a feature of a
  crate that the parser uses too, the guard does not see it, but the changed verdicts need a
  reason.
- A `cargo update` of everything usually has to be split in two.
