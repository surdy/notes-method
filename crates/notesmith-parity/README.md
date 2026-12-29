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
| `report [--examples N] [--all] [--only NAME] [--candidate NAME]` | scores and groups, with `N` cases for each group. `--only` takes a vault or a feature, such as `commonmark` or `tables` |
| `diff "<case>"` | every difference in one case, for example `"golden-vault/Daily/2025-01-15.md :: html/strict-on"` |
| `check` | fails if a case fails that is not a known failure, a [waiver](#waivers) is wrong, or a note or capture was edited. `cargo test` does the same |
| `promote` | takes cases that pass now off the lists of known failures |
| `accept` | adds cases that fail to those lists, and drops those that are gone |
| `held-back` | the score of the cases that are not in the repository, and [nothing else about them](../../test-fixtures/obsidian-parity/corpus/README.md#held-back-cases) |
| `failures --candidate NAME [--notes FILE] [--like REPOSITORY]` | what differs first in every case, as lines of JSON, for [`tools/obsidian-fuzz`](../../tools/obsidian-fuzz/README.md), which looks for new differences. The cases are the same as those of `cases`; `--like` adds the fields that Obsidian uses in another repository. `approved` lists what the maintainer has approved to be different and is so in this case, by the rules of [`src/approved.rs`](src/approved.rs) and [`src/approved_page.rs`](src/approved_page.rs). The rest of the line is the first difference behind that, and is missing if there is none |
| `fingerprint` | the hash of this program, for the same tool |
| `cases` | every case and whether it passes, for `check-change.sh` |
| `guard`, `changes` | the two checks of `check-change.sh` |

## What a case is

The notes are the examples of the CommonMark and GFM specifications, handwritten ones for each
feature, for features in one another and for links and embeds, those that a search with random notes has found, and the older fixtures. [The corpus has its own README](../../test-fixtures/obsidian-parity/corpus/README.md),
with sources, licences and how to add cases. Its `shared` notes are only there to be linked to, and
are no cases. Each other note gives these:

- `html/strict-off` and `html/strict-on`: the whole page with either setting of "Strict
  line breaks". Both sides are parsed as HTML5 and compared node by node: elements,
  attributes, text, white space and comments. How the HTML was written does not matter, as
  long as a browser reads the same tree from it: `<br />` is `<br>`, and attributes have
  no order.
- `metadata/<field>`: one field of Obsidian's metadata cache, or `resolvedLinks` or
  `unresolvedLinks`, which say what the links resolve to. Obsidian's metadata does not depend on
  the line break setting.

Which cases there are depends on Obsidian: every note has both pages and every field that
Obsidian uses in any note. In the report, `7/42 3 waived 32 failing 49 empty 2 extra` means that

- Obsidian has something in 42 notes, and the candidate has the same in 7 of them,
- in 3 notes it has the page that is decided instead ([waived](#waivers)), and in 32 it is wrong,
- in 49 notes neither side has anything, which is not to the candidate's credit,
- in 2 notes only the candidate has something. These cases fail like any other, but are not
  in the 42, so that all candidates have the same total. Fields of the candidate's own are
  only here. `all failing, with extra` counts them. Those of them that are as decided come after, as `1 waived extra`.

A field that the candidate knows nothing about fails wherever Obsidian fills it. So does one
with the same key twice in an object. A page nested deeper than 512 levels, where Chrome
stops, is not compared and fails.

A capture is a page that a browser has written. It writes a line break at the start of a `pre` as it is, but does not read one there.
So the judge keeps it when it reads a capture. The same goes for a page that is [waived](#waivers), also one that is written by
hand: a line break at the start of its `pre`, `textarea` or `listing` is one that the page has, however it is spelled, such as `&#10;`.

A candidate can also give a page [in parts](src/parts.rs), one for each embedded note, as the app
gets it. Then these are compared and not its text. Each part is read alone, as HTML5, and put into the
place that asks for it, without its `data-ns-part` and `data-ns-mark`. There are two comparisons, and both count:

1. **As a browser reads it.** The page is written as text and read again, because a capture is a text too: Obsidian has
   the `div`s of an embed inside of a paragraph, and its saved HTML does not read back like that. The report says
   first what differs here.
2. **As it is in the app**, which puts the trees together and never writes them as HTML. Pages that read the same can still
   have something in another place there, such as a card behind its paragraph and not in it. A browser that
   saves a page gives each element its end, so the capture says which tree it was written from
   (`as_written` in [html.rs](src/html.rs)). The nodes are compared as they were put together, so what is in an `input` or an
   `iframe`, which no text can say, counts too. So does whether an element is one of HTML, SVG or MathML. The report calls such a difference "in another place, though the page reads the same". At last,
   an attribute that acts by itself and that was decided to go (23 in [the list](../../docs/obsidian-differences.md)) is a difference if the
   candidate still has it, also if Obsidian has it too.

A [waived](#waivers) page is compared in both ways too. For the second, the file has to have all end tags, and each where the element ends:
a missing or stray one fails the case. No page of Obsidian's in the corpus has one, and a test checks that.

Each part has to be there exactly once: a wrong number, one that is asked for twice and one that nothing asks for fail
the page. So does an embedded note that is in the text of a part, as it would fall apart there. The card of a file is
a part whose content is empty: then all of it is the frame, which needs no `.markdown-preview-view`, but at least
one element. The `span` of a note does not take such a part. Nothing of this may be in a `template`, where the app does not find it.

The second comparison is only for pages in parts: one that the candidate gives as text is compared as text alone.
What is still not found: whether the numbers in `data-ns-mark` are the right ones, what the app takes out before it
shows a part, and where its browser reads HTML in another way than the parser here.

To resolve links as Obsidian does, a candidate gets the vault, with `documents`, the paths of all
`files`, and `made`, the notes that [are not in git](../../tools/obsidian-capture/README.md#notes-that-git-cannot-carry).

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
| `mermaid-source` | what Mermaid drew. Its input, which `capture.json` records for each diagram, becomes the text of the container. If the container has exactly `style="position: relative;"`, that goes, too | Drawing is Mermaid's work, and the HTML has only the drawing. The style is on some of the containers only, and nothing of the note asks for it. Applies only to Obsidian's side. An element that the note itself contains as HTML, `null` in `capture.json`, is not a drawing and stays as it is. If a page has more or fewer elements with the class `mermaid` than recorded, its capture is unusable and the case fails | how a diagram looks |
| `pdf-viewer` | what is inside the viewer of an embedded PDF, and the `height` in `style` that the viewer gives the embed | The viewer is a program of Obsidian's, and what it draws comes from the PDF, not from the note. See below | how a PDF looks, how high its viewer is, and that a file is broken or locked |
| `code-highlighting` | `span.token` in `code.language-*`, but not the text in it | Colouring is Prism's work. A span around an entity, such as `&amp;`, also has a `title` with what that stands for, `&`, or with its text if it stands for nothing, as `#a;` in Mermaid. With exactly that, and the class `entity`, it goes too, but only on Obsidian's side | the colours |
| `utf16-offsets` | nothing. Offsets become byte offsets into the file | Obsidian counts UTF-16 code units and does not count a byte order mark | |
| `line-and-column` | `line` and `col` | They repeat the offset, which is checked each time; a line ends at LF, CR LF or a CR without LF. If they do not, the position stays as it is and cannot match | that Notesmith's own lines and columns are wrong. They count from the end of the frontmatter |
| `footnote-sections` | `line` and `col` of two empty sections, `text` and `element`, at the end of `sections`, and of the block in `blocks` that `element` names | Obsidian adds them if a note has footnotes, and gives them the offset of one place and the line below it. See below | |
| `key-order` | the order of keys in an object | It means nothing in Obsidian's own objects. For frontmatter, see below | |
| `cache-version` | `v: 2` in the cache | It is the same for every note | |

There is deliberately no rule for white space, `dir`, the copy button on code, icons, or
classes such as `is-loaded`. They are in Obsidian's markup, and that is the target.

**An embedded PDF** is compared by the embed around the viewer, without the height that the viewer
writes on it. The maintainer approved both on 2026-12-23. For
`before ![[three.pdf#page=2|My file]] after` the right answer is

```html
<p dir="auto">before <span class="internal-embed pdf-embed is-loaded" src="three.pdf#page=2" alt="My file"></span> after</p>
```

- *Compared* is everything about this element: its name, all classes and attributes, its place in
  the page, and that the candidate puts nothing into it. `src` has the link as it is in the note
  with all options, such as `#page=2`, `#height=300` or `&selection=`. `alt` has the alias. Without
  one it is made from the link: `three.pdf`, but `three.pdf > page=2` for `![[three.pdf#page=2]]`
  and `three.pdf#height=300` for `![[three.pdf#height=300|400x300]]`. A size such as `|400x300` is
  in `width` and `height`.
- *Not compared* are the toolbar, the sidebar and the pages, and `height: 724px;` at the end of
  `style`. The viewer sets it from the shape of the PDF's pages, the width it has, and the options.
  With `#height=300` it is 338, but then `src` says so. Anything else in `style` is compared.
  If the file cannot be shown, the viewer sets a height only for `#height=`, so only this one, 38
  more than in `src`, is left out.
- Which page `#page=` shows can only be seen in `src`, and in `alt` if there is no alias. Obsidian
  does not write into the page which file a link leads to, so a link to the wrong one of two files
  with the same name is found in the metadata, not here.
- A file that is broken or has a password gets a viewer, too, and the same embed. A missing file
  does not: there Obsidian writes "could not be found", and that is compared in full.
- HTML in a note is left alone, even if it has the same classes or is the copy of a whole viewer.
  Obsidian removes `autocorrect` from HTML in notes, and only a viewer that has it, in the search
  field, is a real one. If the HTML has a real viewer in it, only that one is emptied. Obsidian also
  makes a real one for `<span class="internal-embed" src="one.pdf">` in a note. The
  viewer's height then replaces one that the HTML has in `style`. At the end of `style` it is left
  out as always. Before other properties it stays, and the page cannot match.

**The two sections behind footnotes** are empty: first `text`, then `element`. Their offset is that
of the end of the last block, but their position says the line below it, column 0, even if the note
has no such line. For `a[^1]`, an empty line and `[^1]: note`, where the last section ends at offset
17, line 2, column 10, both are at offset 17, line 3, column 0. So line and column do not repeat the
offset, and `line-and-column` leaves them in, which no candidate could match. They follow from the
offset, so they go.

The last block is most often the last section. It is not if it is only a block id, such as `^c` alone
below a definition: that names the section before and is none itself.

If a footnote has a block id, `element` has it as its `id`. Then `blocks` has the position of
`element` for this id, also with the line below, and there line and column go, too.

- *Compared* is that both sections are there, at the end and in this order, with their types, the id
  and their offset as a byte offset, and that `blocks` has the id with the same offset.
- The rule applies only to Obsidian's side, and only if all of this is so: the two are the last
  sections, have these types and nothing but type and position, and `element` an `id` if there is one,
  start and end at the same point, and are not before the end of the section before them, which is
  consistent. Their line has to be the one below their offset, and their column 0. In `blocks` it
  applies only to a block with the id of `element`, at exactly that point. Any other position that
  is not consistent stays as it is.

**The order of frontmatter properties** is information, and is compared as a field of its
own, `frontmatterOrder`. The right order is Obsidian's, which puts names that are whole
numbers, such as `2024`, before all others. In captures from before the capture tool kept
the order there is no such field, and the report says so.

## Known failures

`test-fixtures/obsidian-parity/known-failures/<candidate>.txt` lists the cases that may
fail. Any other case has to pass.

The parser and what judges it never change together. *Together* is one pull request, or
one push to main. [ADR 0026](../../docs/adr/0026-obsidian-parity-gate.md) says why.

- **Parser**: the crates of this workspace that `notesmith-parity` is built from, which
  are those that the candidates use, without their own `tests/`; the adapters in
  `src/candidates`; the toolchain and `.cargo`; whatever in the root `Cargo.toml` and in
  `Cargo.lock` those crates depend on.
- **Judge**: `test-fixtures/obsidian-parity`, the rest of this crate,
  `tools/obsidian-parity`, `tools/obsidian-capture`, `tools/obsidian-fuzz` and `.github/workflows/ci.yml`; whatever
  in `Cargo.lock` only this crate depends on.

So a fix takes two changes:

1. Change the parser. The check names the cases that pass now, and CI shows a warning. It
   does not fail. The list is not touched.
2. Run `promote` and commit the list. From then on the cases must pass.

`tools/obsidian-parity/check-change.sh BASE` checks this. It names the files on both sides, and
only sums up the new ones of a folder of fixtures if they are many. It also builds the state before
the change and compares the verdict on every case. Whatever passed has to pass still, which
protects fixed cases until they are promoted. If only the judge changed, whatever failed has
to fail still, because the parser has not become any better. Together with `check`, this is
all that CI checks.

**To change a verdict on purpose**, for example because Obsidian behaves differently now, run
`accept` or `promote` and add the lines that the script prints to the end of
`test-fixtures/obsidian-parity/acknowledged.txt`, below a comment with the reason. They
count only in the change that adds them, and only for cases whose verdict it changes. Never
change older lines. Promoting a case that a parser change has fixed needs no such line.

### Waivers

On some pages Notesmith differs from Obsidian on purpose, because the maintainer decided so. For example, a note
gets no `form`. `test-fixtures/obsidian-parity/waived.txt` has these cases, in paragraphs:

```
# Forms: no `form`, but its fields and its text
# Decided by the maintainer on 2026-12-26 (#322).
ofm handwritten/raw-html/boundary-tag-form.md :: html/strict-off
ofm handwritten/raw-html/boundary-tag-form.md :: html/strict-on
```

The first line is the class. **The page that is to be there instead** is in `test-fixtures/obsidian-parity/waived/`, here as
`handwritten/raw-html/boundary-tag-form.md.html`. If the two cases have to be different, there is a
`….md.strict-off.html` and a `….md.strict-on.html` instead. A field of the metadata is a file such as
`….md.links.json`, with positions in bytes, as `diff` shows them.

- A case is waived only if the candidate has this page, compared as strictly as with Obsidian's. If it has another one, it
  is failing, and the report says below "Waivers of" where it differs from what is decided. `diff` shows both.
  So a waiver excuses nothing that nobody has looked at.
- **Write the page by hand, or take it from the parser once, and then read it** against the note, the capture and
  the decision. All that the decision does not name has to be as in the capture. The change that adds it shows it next to
  Obsidian's. Nothing writes these files by itself, and no command should.
- `check` fails if a waiver has no page or one that cannot be compared, or a page no waiver.
- A waived case stays a known failure. `check` fails if it is none, if it passes, or if there is no such case. It does not
  fail if the page is not yet the one that is decided: that failure is known, until the parser is better.
- Both are on the side of the judge. If a change of the parser makes a waived page pass, take the
  waiver out first, in a change before it.
- **Only the maintainer decides on a waiver.** The check sees that the date is there, not that it is true.

So a feature is done when nothing of it is failing. What is waived is counted apart, and never as passing.

**To change the guard or `check-change.sh`**, note that a change is judged by the script and
the tool from before it, and that yours count from the next change on. The old script runs
one thing of the new state, `cargo run --locked -p notesmith-parity -- cases`. To change that
command or what it prints, add the new form beside it and use it in the script, and remove the
old one in a later change. The same goes for how the workflow calls the script.

**To add cases**, add notes and their captures and run `accept`, in a change without any
parser. This includes the note that shows a bug: first the note as a known failure, then
the fix.

**To add or update a dependency of this crate**, change its `Cargo.toml` and `Cargo.lock`
with the rest of the judge. If the guard then lists `Cargo.lock` as parser, the new lock file
also changes something that the parser is built from. Make that update a change of its own
first, or undo it with `cargo update -p <package> --precise <version>`. A `cargo update` of
everything usually is on both sides and has to be split in the same way.

**To add a candidate** takes two changes, because its library is the parser and its known
failures are the judge:

1. Add the library crate, with its entries in the root `Cargo.toml`.
2. Add only the adapter `src/candidates/<name>.rs`, the entry in `all()`, the dependency in
   this crate's `Cargo.toml` and in `Cargo.lock`, and `known-failures/<name>.txt`, which
   `accept` writes. The guard allows this combination, and nothing else with it.

**To remove a candidate**, delete its adapter and its list, take it off `all()` and out of
`Cargo.toml`, and add its passing cases to `acknowledged.txt`. The guard allows this, too, if
nothing else is with it.

## Captures

`test-fixtures/obsidian-parity/vaults.txt` lists the vaults. After any change to a file in
one of them, also one that is not a note, the check fails until Obsidian has seen it:

```
tools/obsidian-parity/refresh.sh [--full] [--jobs N] [--work DIR] [VAULT...]
```

It needs what [`tools/obsidian-capture`](../../tools/obsidian-capture/README.md) needs. A full
capture takes hours for all, most of them for `handwritten`, and one minute for `gfm`. Never edit a
capture by hand: `capture.json` has the hash of every file, and the check compares them. If a
document cannot be captured, nothing is replaced. With `--work`, what is done is kept in that folder
until all of it is, so the same command goes on after a stop. Only one run can use a folder at a
time. It belongs to `refresh.sh`, so keep nothing of your own there: what is in the folders that it
makes in it is deleted in the end, whoever put it there. The script refuses a folder in which one of these is a symbolic link.

**Without `--full`** Obsidian captures only these, and the other notes keep their captures:

1. New and changed notes. These are captured twice, in the whole vault and in a small one that has
   only them and what they link to. If the two differ, the script stops: such a note depends on
   something that it does not name. Notes that show a base may.
2. Old notes that these could change: those with a link to a name, path or alias of a file that is
   new, changed or gone, whatever its folder, case and accents, those that could show a base, and those
   that embed one of all these.
3. A sample of the other old notes, two of each folder. The hash of the vault chooses them, so
   nobody else can. If one is not the same as before, the script stops and asks for a full capture.
   Only what the capture tool also ignores between its own two launches may differ, such as the
   vault's id.

The old vault comes from the last commit that changed the capture, so commit a capture before the
next one.

`capture.json` then has a list `runs`, with the tool, Obsidian, environment, settings, vault and
sample of each, and every document says from which run it is. `check` prints how many are from
each, and fails if

- the runs differ in anything but `capture.py` and the vault. After a change of `driver.py`, the
  plugin, `pins.json` or the `Containerfile`, all has to be captured again;
- a run after the first has no sample, or the last one has another than the vault asks for.
  Which notes were old for an earlier run is no longer known; it was checked when it was the last;
- a run does not say with what it was made, or a document is from no run.

What it cannot see is whether the script overlooked an old note in step 2. The sample finds that
only by luck, a full capture always. That one begins again at run 0. Make one before a claim that
rests on all captures being from the same tool.

## Baseline

Today's renderer and extraction, candidate `current`, against Obsidian 1.16.2 on 3502 notes, the
corpus without its shared notes and the older fixtures:

| | matches Obsidian |
|---|---|
| HTML, strict line breaks off | 1 of 3473 |
| HTML, strict line breaks on | 1 of 3473 |
| Metadata, single fields that Obsidian fills | 431 of 7255 |
| Metadata, whole notes | 0 of 3498 |

In 500 more cases only Notesmith has something, most often unresolved links. The committed list of
known failures is the exact record. It has 14268 cases: 6944 pages, 6824 fields and those 500. Most pages
already differ in their first element, because Obsidian gives it a `dir` and Notesmith does not.
`report` has the scores of each set and each feature.
