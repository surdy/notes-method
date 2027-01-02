# Looking for new differences from Obsidian

The corpus only has what somebody thought of. This makes notes that nobody thought of, asks the
real Obsidian and `notesmith-ofm` about them, and turns every new difference into a short note of
the corpus.

```
tools/obsidian-fuzz/fuzz.py run --work ~/round-7 --seed 7
```

It needs what [`tools/obsidian-capture`](../obsidian-capture/README.md) needs, and `cargo`, or a
built `notesmith-parity` with `--judge`. Nothing of this runs in CI, except the tests, which have
stand-ins for Obsidian and the parser.

| Option | |
|---|---|
| `--work DIR` | keeps every finished step, so the same command goes on after Ctrl-C or a crash. In the end `report.md` and `notes/` are in it. The folder belongs to the tool, which deletes what else is in its folders, so take a new one. Delete it when you are done |
| `--seed N` | another seed is another round |
| `--count N` | 10,000 notes by default |
| `--jobs N` | Obsidians at a time, 3 by default |
| `--html`, `--embeds` | also write raw HTML, and embeds |
| `--usual-html` | only notes with HTML as people write it, most of it right. Together with `--embeds` some have embeds |
| `--usual` | only ordinary notes, as people write them in Markdown, nearly all of it right. With `--html` and `--embeds` some have these |
| `--known` | also make notes for groups that the corpus has. A round that is finished can go on with it |
| `--notes DIR` | also ask about the notes in this folder, for example ideas of your own. Each difference in one of them is a group of its own, and not in the rate |
| `--add` | put the new notes into `corpus/fuzz` |

Then go on as for any other note, with
[Adding cases](../../test-fixtures/obsidian-parity/corpus/README.md#adding-cases): `corpus.py check`,
`refresh.sh`, `accept`. The new cases are known failures and a change for review of their own,
without any parser.

`fuzz.py note SEED NUMBER…` prints notes of a round again, given the same options. `fuzz.py check` only
does the first step below.

A round of 10,000 notes took 22 minutes with three Obsidians: three for the notes, 14 to shrink those of 190 groups,
and five to confirm 111 notes. More notes mostly cost more of the first, about two minutes for each 10,000.

## What a round does

1. **Checks itself.** One launch of Obsidian renders some 400 notes of `handwritten` in the quick way,
   and reads all of them. If a page or the metadata of a note is not what is committed, the
   round ends. Of formulas and diagrams only the text is compared, as the judge does it, see below.
2. **Makes the notes.** Half are from a grammar in `generate.py`, which puts blocks into blocks and every
   inline feature into every other. Half are notes of `handwritten`, `interactions` and `links` with one to
   four slips: a line deleted, doubled or moved, another indentation, a stray mark, two notes joined. `commonmark` and
   `gfm` are not used, because changed examples would be under their licence.

   With `--html` any tag can be anywhere, so nearly all of it is broken. `--usual-html` is another grammar: tables, alone in a `div` or
   not, `details` with Markdown, centered pictures with links, figures, lists of terms, boxes with styles, indented or in one
   line, with blank lines or without, also in quotes, items, footnotes and cells. One of five notes has one mistake.

   In both grammars hardly any note is one that somebody would write. `--usual` is a third one: sentences with a link, a formula or a sign that means nothing,
   such as `$5 and $10` or `5 * 3 * 2`, cut into lines of one width or not, lists in lists with the indentation of the app or of other
   editors, tables with even columns, real code, callouts, diagrams, properties, and block ids where the help of Obsidian puts them. It has everything
   that this help names, except bases. One of five notes has one mistake.
3. **Asks both.** Obsidian renders a few thousand notes in one launch, each with both settings of "Strict line
   breaks". `notesmith-parity failures` says what the parser does differently, with the
   same rules as for the corpus. A crash, a panic and more than 2 s for one note are differences, too.
4. **Shrinks.** For the three shortest notes of every group, 300 at most, it tries deletions, up to 18,000 texts in
   each of at most 40 steps. The same page or metadata field has to stay in the same group. A group is what `report`
   prints: the first difference. A PDF in a note becomes a picture first, if that has the same difference, because its viewer is slow.
5. **Confirms.** `capture.py` captures the shortest note of each new group, as it does for the corpus: a launch for
   every page, twice. If the difference is gone, the next shortest gets its turn. What only ever differs in
   the quick way is a fault of this tool, and the report lists it.

If the parser or the judge was built anew since a stop, the round asks it again about everything. What
Obsidian captured for step 5 stays.

The same seed, options, generator and corpus make the same notes. The report has the seed, the commit and a hash of
the rest.

## The report

It has the rate of notes that differ, and every group with the number of notes, the shrunk
text and both answers. Where the three notes of a group became different texts, it has all of them, because a group can have
more than one cause:

- **New cases**, with the name of the note.
- **Known groups**: the corpus has a note that fails in the same way, so there is no new one. If the shrunk text has
  a feature that none of the known notes has, the report says so. Then it may be another fault, and `--known` makes a
  note of it.
- **Probably the same as a shorter one**: the same difference in another place, such as `~~[^A]~~` when there is `[^A]`.
  There is no note for these either. If a fix of the shorter one does not fix them, the next round
  finds them again.
- What the quick way got wrong, what the capture tool rejects, and notes to which Obsidian gave **no answer**. Some
  never finish rendering, and are not cases for that reason.
- **Approved differences**, by rule, each with the three shortest notes and how many of the notes differ in something
  else, too. See below.
- How many drafts were **left out**, by reason, each with the three shortest, to see whether the reason is
  right. They are drawn again, so the number of notes stays.
- **Errors that belong to no note**, for every step. Obsidian reported them, but nothing tells what they are about. If there are
  any, the second line says that the round is not clean, also after a stop.

## What is approved

[The page about the differences](../../docs/obsidian-differences.md) lists what the maintainer has approved to differ from
Obsidian: `iframe`, `form`, `svg`, `file:` images, most styles and others. The notes are asked about it like about all
else, and `notesmith-parity failures` decides **by Obsidian's page**, not by the text of the note, where a tag
can be in code or in the title of a link. It goes to the first place where the pages part. If a rule is
about just that, it makes the approved change to Obsidian's page and goes on, so everything else in the note counts as ever. In
the corpus nothing of this applies: there it is a failure, or has a waiver.

The rules are in `src/approved_page.rs` of the crate for pages and in `src/approved.rs` for positions:

- **One element or attribute.** `svg`, `math` and `template` are taken out, never an icon, a diagram or a formula of the app. `form` and
  `dialog` are replaced by what is in them, a `file:` image is without its `src` and otherwise the same, and so is an image with a `data:` address that does not begin with
  `data:image/`. The page does not tell whether that is from Markdown, so it counts if there is `<im` anywhere in the note, or an embed. A frame is replaced by a
  link to the same address, only of the web, also if Obsidian's page has spaces and letters outside of ASCII as codes. A dropdown keeps its choices.
  A `file:` image has to have the whole address that the note has.
  Of a style only that may be missing which does not stay by the lists in the code, and the rest has to be in the same order and to have the same texts. Names of the app may be missing where Obsidian cannot have
  written them for Markdown: a link that it writes has the same in `href` and `data-href`. If it could have, or if the note has no tag of this element with this very attribute, the difference counts. A tag is only a proof if the element can be of it:
  it needs all classes and attributes that Obsidian's element has, but for `rel`, `target` and `dir`, and may have another address. A tag in code that looks the same is still one, as nothing here tells what is code.
  Of a `rel` whose quote is missing, only its first line has to be the same. The names and properties are the list
  of the library for [#322](https://github.com/surdy/notes-method/issues/322), and have to follow it.
  The lists follow difference 2 and "Styles that go" in [the list](../../docs/obsidian-differences.md). A style only goes if that names it.
  All else is told, whether the library drops it or not: names that are not in it, a text in quotes whose line ends too early, and a missing quote that takes a readable declaration with it.
  Told is also what should count and the library drops, such as a `;` in quotes. The limits for all gradients of a page are not known here.
- **A style around a table** may be as the author wrote it where Obsidian's browser writes it anew. Only on an element that has a table right inside of it, at the same place on both pages, if its two styles have the
  same declarations in the same order and both end with the `overflow-x: auto` that Obsidian and the library add, and if no style of the note has an `overflow` of its own. A colour with a `#` may be the same one with `rgb` or `rgba`, a 0 may be
  `0px` where a length can be, a number may have another spelling, and words may have other capitals, but not names of fonts and bullets. All else that a browser makes shorter or longer counts, such as `rgb(1 2 3)`, and so does such a style
  together with one that goes.
- **A table has to scroll.** What an author lets scroll goes, but if an element with a table right inside of it has any `overflow` or `overflow-x` on Obsidian's page, the candidate's has to have `overflow-x: auto`, whatever the note says.
- **Comments and `\` in a style** may be left out if the note has the style just as Obsidian does, and if a browser reads the same declarations in the same order, with the same parts: `a\ b` is not `a b`, and `1/**/px` is not
  `1px`. If the candidate still has a comment or a `\`, that counts. Columns inside of columns (27) are the app's part, so here all of them have to be there.
- **A `dir` that does not exist** may be missing, and so may a `src` or an `href` on an element that does nothing with it, mostly in a tag that was not closed before the next one.
- **A frame without an address**, or with one that begins with `about:`, is taken out. If the candidate has anything in its place, that counts.
- **`id` and `name` that the browser has itself**, such as `title` or `links`: Obsidian takes them away, because a page could hide something of the
  browser with them. The candidate may keep them on the element that has them in the note. This is only told for elements that Markdown does not make, and if
  the note has as many tags of this name as Obsidian's page, and never in an embedded note. The list is what Obsidian 1.16.2 took away when it was asked for 640 words.
- **An attribute that acts by itself or on the app**, such as `autoplay`, `for` or `role="alert"`, may be missing, and `tabindex` with any other value
  than 0 and -1. Only those that are in [the list](../../docs/obsidian-differences.md) as 23, only on an element that Obsidian cannot have made itself, and
  only if the element is otherwise the same. A `role` with several words counts.
- **A table right inside a `<p>`** is taken out of it, as a browser does with a standard page, with all behind it. The style with which Obsidian lets
  such a paragraph scroll goes too, and it and the empty paragraph behind the table may have `dir="auto"` or not. If there is nothing but
  tables in it, any direction may be missing, as Obsidian takes that one from the table, unless a `<p>` in the note, or in the embedded one that it is in, may have a `dir`. A table that is in a `<b>` in the `<p>` counts.
  The page does not show whether the note has a `</p>`, so the empty paragraph behind the table is always expected.
- **An embedded base** is compared as the card of a file, and **a block with a base** as the code of any other
  language, with exactly the text that it has in the note. That only if its fence begins a line outside of any
  quote, item or callout, and if the note has no other fence and nothing that could hide this one, such as HTML or a comment.
- **The whole note**, only beyond the limits of nesting, and only if every letter and digit of Obsidian's page is still there, in the same order.
  Capitals count. So a callout without a title that lies deeper than the limits is reported without need, as Obsidian shows `Note` for `[!note]`,
  and the pages do not tell whether the note has that title. Somebody has to look at such a report.
- **Positions** on the line below the title of a callout inside something else, where Obsidian's can be too far to the right. Only that line, and only if
  the candidate has the very position that follows from the note and from what Obsidian has.
- **Positions** on the line on which a comment of several lines ends, if a list, a quote, a callout or a footnote begins right behind its `%%`.
  Obsidian's are two places too early there, in `original` too. Again only if the candidate has the very position. If the comment is in
  an item or a quote, or if Obsidian is wrong by more or less than two, the difference counts, and `data-heading` always does.
- **Positions** on the first line of a comment that is a block, such as `%%[[a]]`, which are too early by the `%%` and the spaces in front of it, and on
  the first line of a list, a quote, a callout or a footnote behind two byte order marks, which are one place too early. The same conditions.

The other way round, what was decided to go and is **still there** is a difference, also if Obsidian has it and the rest of the page is the same: such an element,
attribute, name or style, and an address of an image that is of a file, or in Markdown of data that is no image. This also counts for the corpus.
The library writes some of these itself, such as the class of a link or an icon. An element is only taken for one of those if it is like them and the note has no
tag that it could be of. If the note has such a tag in code, and one of the library is the same, it is reported without need.

Some approved cases are reported all the same, because Obsidian's page does not say enough to tell them from a mistake, and
that the note has such a thing somewhere is not enough either: a heading in
a heading, a link in a link, a link that is not closed around many blocks, a form or a dialog in a paragraph, which it splits, an embedded
note with HTML in or around it, a block with a query in an embedded
note, a paragraph that Obsidian hides for a comment and a `<` in it, `data-heading` below the title of a nested callout, and an address in capitals that begins a further line, with strict
line breaks on (difference 17). So is all other broken HTML. In doubt a
difference counts, because one that was reported without need only costs a look, and one that was forgiven
is never seen. The tests in `tests/approved_page.rs` have to follow if more is approved: one makes pages that are nearly right of an
approved one for each rule, so a new rule needs a line there.

These also have no rule. A rule would have to find the place in the note, and reading its Markdown as a browser would is no proof: what is in code or in
a comment counts as if it were there. A person looks at them, and in a round with much HTML some come each time (11 of 9,876 notes with seed 5203):

| Smallest example | Obsidian | Notesmith, rightly |
| --- | --- | --- |
| `<p><table><b>a</b><tr><td>a</td></tr></table></p>` | what is in the table but in no cell stays in the paragraph, before the table | it is behind the paragraph, before the table |
| `<p dir="rtl"><table><tr><td>a</td></tr></table></p>` | the paragraph has the direction of the table | the empty paragraph before the table has its own |
| `<p style="color:#888"><table><tr><td>a</td></tr></table></p>` | the browser has written the style anew | the empty paragraph before the table has it as in the note |
| `- <p>` and in the next line `<table><tr><td>a</td></tr></table>`, without a `</p>` | the table is in the paragraph | no empty paragraph behind the table |
| `- <b>c</b> <table><br></b>` | what is in the open table stays there | it comes before the table |
| `<details><iframe src="https://example.com/a"></iframe></details>` | an empty frame, as nobody has seen it yet | the link |
| `<iframe src="https://example.com/a"><iframe src="https://example.com/a"></iframe>` | nothing for the frame inside | a link |
| `<pre><code class="language-js">a</pre>`, an empty line, `<iframe src="https://example.com/a"></iframe>`, an empty line, `b` | the frame, in the code that opens again | only the text of the link |
| `> [!note] a`, `> <a href="#a" rel="b>c</a>`, an empty line, `<b title="d">e</b>`: a `rel` without its second quotation mark, in a callout or a list | the value goes on to the next quotation mark, behind tags of the app | `noopener nofollow`, as for every link |
| `<div`, an empty line, `#### a`, an empty line, `<b>b</b>`, an empty line, `</div>` | `data-heading` is in the open tag | it is not |
| `<div class="tag" title="a`, an empty line, `b">c</div>`: anything of the app that goes from an element with a value that Obsidian has changed | `title` has `<p>` in it, so no tag of the note is like it | without the class `tag` |
| `<template class="math">a</template>`, also `mermaid`, also inside of such an element of the author | the element, which looks like a formula or a diagram of the app | nothing |

## What is left out

Before anything is asked, only what may not be asked: addresses that could be of somebody, an embed for which Obsidian waits
for good, and texts that are too long. Without `--html` everything that looks like a tag is left out, also
in code, and without `--embeds` every embed. With `--usual` the target of a link in
angle brackets is no tag. That is only told by its brackets, so such a target can also be in a note where it is none, as in `the mill](<Old Mill.md>)`.
If such a note differs, leave it out by hand, and if shrinking ends at `](<Old>`, look at the note that it came from.

## The quick way

A full capture launches Obsidian four times for a note, which takes about ten seconds. `look.py` instead gives a copy of the
capture tool's plugin another method, `batch.js`, that renders 50 notes at a time, up to 2,000 in one launch. The
capture tool itself is not changed. For all 3,204 notes of `handwritten`, `interactions`, `links` and `commonmark` that were there
in December 2026, pages and metadata were the same as in the committed captures, except for the drawings of 18
formulas: MathJax numbers formulas through, and keeps what earlier notes have defined. So a
note may depend on others there, and nothing it says is final.

If Obsidian goes down or stands still for a minute, the notes it was at are tried apart from the others, and
halved until the one is found. Notes that do not settle within 5 s get 20 s with only nine others.
