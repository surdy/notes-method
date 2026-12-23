# Notesmith against Obsidian

Compares what Notesmith makes of a note, its HTML and its metadata, with what a real
Obsidian made of it, and reports where they differ. Obsidian's side is saved in
`test-fixtures/obsidian-parity/captures`, so nothing here needs Obsidian.

```
cargo run -p notesmith-parity -- report
```

This prints the score of every candidate side by side, then the differences. A case is
named by its first difference: cases with the same syntax and the same place in the
document tree are one group and probably have one cause.

| Command | |
|---|---|
| `report [--examples N] [--all] [--candidate NAME]` | scores and groups, with `N` cases for each group |
| `diff "<case>"` | every difference in one case, for example `"golden-vault/Daily/2025-01-15.md :: html/strict-on"` |
| `check` | fails if a case regressed or a fixture changed. `cargo test` does the same |
| `promote` | takes cases that pass now off the lists of known failures |
| `accept` | adds cases that fail to those lists, and drops those that are gone |
| `guard --base REV` | fails if the parser and what judges it both changed since `REV` |

## What a case is

- `html/strict-off` and `html/strict-on`: the whole page with either setting of "Strict
  line breaks". Both sides are parsed as HTML5 and compared node by node: elements,
  attributes, text, white space and comments. How the HTML was written does not matter, as
  long as a browser reads the same tree from it: `<br />` is `<br>`, and attributes have
  no order.
- `metadata/<field>`: one field of Obsidian's metadata cache, or `resolvedLinks` or
  `unresolvedLinks`. Obsidian's metadata does not depend on the line break setting.

A field that Obsidian fills and the candidate knows nothing about fails, "the candidate
has no such field". Where Obsidian has nothing either there is no case. `(n empty)` in the
score counts passes where both sides have nothing, which says little.

What cannot be read, and a candidate that panics, fail the cases concerned and nothing
else. A stack overflow or an endless loop still takes down the run.

## Normalization rules

Each rule can hide a defect from everyone who relies on the score. So there are only these,
`tests/rules.rs` shows for each one what it does not hide, and the report counts how often
each applied. Before adding one, consider making the output match instead.

| Rule | Removes | Why | Nobody will notice |
|---|---|---|---|
| `vault-id` | the vault's id in Obsidian's URLs | Obsidian makes up a new one at every start. Only the id that `capture.json` records for this capture is replaced, by `vault-id` | |
| `footnote-id` | the random end of footnote ids, in `id`, `href` and `data-footnote-id` | It is new for every render. Different numbers stay different | |
| `math-source` | what MathJax drew. Its input, in `data-latex`, becomes the text of the container | Typesetting is MathJax's work | how a formula looks |
| `mermaid-drawing` | what is inside `div.mermaid.node-insert-event` | Drawing is Mermaid's work | **a wrong source**. Obsidian's HTML has only the drawing, so it cannot be checked. The report counts such passes as "not all seen" |
| `code-highlighting` | `span.token` in `code.language-*`, but not the text in it | Colouring is Prism's work | the colours |
| `utf16-offsets` | nothing. Offsets become byte offsets into the file | Obsidian counts UTF-16 code units and does not count a byte order mark | |
| `line-and-column` | `line` and `col` | They repeat the offset, which is checked each time. If they do not, the position stays as it is and cannot match | that Notesmith's own lines and columns are wrong. They count from the end of the frontmatter |
| `key-order` | the order of keys in an object | It means nothing in Obsidian's own objects. For frontmatter, see below | |
| `cache-version` | `v: 2` in the cache | It is the same for every note | |

There is deliberately no rule for white space, `dir`, the copy button on code, icons, or
classes such as `is-loaded`. They are in Obsidian's markup, and that is the target.

**The order of frontmatter properties** is information, and is compared as a field of its
own, `frontmatterOrder`. The right order is Obsidian's, which puts names that are whole
numbers, such as `2024`, before all others. In captures from before the capture tool kept
the order there is no such field, and the report says so.

## Known failures

`test-fixtures/obsidian-parity/known-failures/<candidate>.txt` lists the cases that may
fail. Any other case has to pass.

The parser and what judges it never change together. *Together* is one pull request, or
one push to main. Which path is on which side is in `src/guard.rs`:

- **Parser**: the crates that decide what a candidate answers, without their `tests/`; the
  adapter of the candidate; the versions of the dependencies that parse.
- **Judge**: captures, known failures, and this crate with its rules.

So a fix takes two changes:

1. Change the parser. The check names the cases that pass now, and CI shows a warning. It
   does not fail. The list is not touched.
2. Run `promote` and commit the list. From then on the cases must pass.

Between the two, the list would allow the fixed cases to break again. Therefore CI also
builds the state before each change to the parser, and whatever passed there has to pass
still.

To add cases, add notes and their captures and run `accept`, in a change without any
parser. This includes the note that shows a bug: first the note as a known failure, then
the fix.

A new candidate may come with its list, because a crate or adapter that did not exist
before has nothing to lose. Implement `Candidate` in a file in `src/candidates`, add it to
`all()`, and add its paths to `guard::PARSER`.

`tools/obsidian-parity/check-change.sh BASE` runs all that CI checks about a change.

## Captures

`test-fixtures/obsidian-parity/vaults.txt` lists the vaults. After any change to a file in
one of them, also one that is not a note, the check fails until Obsidian has seen it:

```
tools/obsidian-parity/refresh.sh [VAULT...]
```

It needs what [`tools/obsidian-capture`](../../tools/obsidian-capture/README.md) needs, and
takes about three minutes for all. Never edit a capture by hand. If a document cannot be
captured, nothing is replaced.

## Baseline

Today's renderer and extraction, candidate `current`, on 91 notes:

| | matches Obsidian |
|---|---|
| HTML, strict line breaks off | 0 of 91 |
| HTML, strict line breaks on | 0 of 91 |
| Metadata, single fields | 596 of 991, of which 543 have nothing on either side |
| Metadata, whole notes | 0 of 91 |

The committed list of known failures is the exact record. It has 577 cases.
