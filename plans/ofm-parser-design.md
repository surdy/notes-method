# Design of the Obsidian Parser, `notesmith-ofm`

How the parser decided in [ADR 0027](../docs/adr/0027-own-parser-from-remark-parse-8.md) is laid
out, what it takes from remark-parse 8 and what it does differently, and in which pull requests it
comes. The ADR has the rules, this the plan. **The foundation, code and escapes are built.** Sizes
are estimates and names are proposals. Whoever does the work changes this file when they find
something better, and works only from the committed corpus.

## Parts

```
text ──► parser ──► tree ──┬──► HTML writer ──► HTML as Obsidian has it
                           ├──► metadata ─────► links, headings, tags, … as Obsidian has them
                           └──► Notesmith's own adapter: task statuses, inline fields (outside the crate)
              resolver ────┘
```

One crate, `crates/notesmith-ofm`, with a module for each part. The parser does not know the other
modules, and they do not read the text again to find syntax: what is not in the tree does not exist.

```rust
pub fn parse(source: &str) -> Result<Document, Refusal>;                     // only for a lack of memory
pub mod html     { pub fn write_parts(note: &Document, path: &str, options: &Options, key: u64, resolver: &dyn Resolver) -> Result<Page, Refusal>; }
pub mod metadata { pub fn extract(note: &Document, path: &str, resolver: &dyn Resolver) -> Result<Metadata, Refusal>; }
pub trait Resolver { fn file(&self, note: &str, link: &str) -> Option<String>; } // with embeds, also what a note contains
pub struct Files;    // a resolver with Obsidian's rules, from the paths of a vault
pub const THIRD_PARTY: &str = include_str!("../THIRD-PARTY.md");
```

- **Strict line breaks** are an option of the writer. The tree is the same for both.
- **Metadata** has the shape of Obsidian's cache, but each position has the byte beside
  Obsidian's line, column and UTF-16 offset. In the order of the note they are counted in one pass,
  and out of order each from the nearest of the marks that are 256 bytes apart.
- **Dependencies**: `unicode-normalization` for links and paths, which Obsidian compares in Unicode's
  form C. comrak needs it too, so nothing new is built. YAML has a reader of our own, see "Properties".

## The tree

- Nodes are in one vector and refer to each other by index: parent, first child, next sibling.
  Walking and dropping a tree then needs no recursion.
- **Each node has a span**, a range of bytes of the file, with its markers. Parts that somebody will
  want to change have a span of their own: the target, heading and alias of a wikilink, the address
  of a link, the character of a task. #326 rewrites links with these.
- Text is a node for each run that stands in the file as it is, across lines. An escape and an entity
  are nodes of their own, and where something is left out between two lines, such as the indentation
  of code or the marker of a quote, another text starts. So a position inside a text is always
  exact. The writer puts them together, and finds the line endings in them.
- Code has its content as children, without indentation and padding. What stands after a fence is a
  child `Info`, with its escapes and entities.
- The tree has an entity as it is written, and an address too. The writer knows what they stand for, by
  `entity.rs`. Whether an address runs a program is asked after its entities are read.
- `[a]` and `[a][b]` are nodes whether or not `b` is defined, as in remark-parse 8. The writer
  decides what becomes of them, so definitions need no pass before the inlines. `Document::definition` gives the
  first definition of the name, wherever it is in the note, or none. A name is kept as two hashes with random
  keys, 16 bytes for each reference and each definition, so that a long label takes no memory.
- A link has its text as children, and then its address and its title. An image has the text in one part, because
  only escapes and entities count there. A definition has its label, its address and its title.
- Raw HTML is a node with its lines as children, one kind for blocks and one for what is in a text. An
  address in `<…>` is a node too, with the text that is shown. The parser does not say whether they are safe.

**Positions are bytes of the original file**, before any normalization:

- LF, CR LF and a lone CR each end a line, and none is replaced. A line knows how long its ending
  is.
- One byte order mark at the start is skipped, and so is a second one. The first span then starts
  after them. Obsidian drops the first before it counts, so its offsets are smaller by one
  (`byte-order-mark/boundary-heading`), but it counts the second (`byte-order-mark/malformed-two`).
  The module for metadata subtracts the first, not the parser.
- Spans are `u32`.

## What is written

Found in the captures, by #316. `tools/ofm-compare` compares each byte with them.

- Nothing is around the page. Its blocks are joined by a line ending, and a note without blocks is
  an empty page.
- **Line breaks.** Without strict line breaks each line ending in a text is `<br>`, a line ending and
  no spaces before it, but a tab stays. With them, it is a line ending without spaces and tabs around
  it. After a `<br>`, the next node loses its white space at the start, also U+00A0. That may be a
  code span or maths, or emphasis or a link that starts with a text, but nothing that is further in: `*** b***` keeps its space (#323). A comment before that text does not count, as in `*%%c%% b*`. All this by batch 17 of #309 too.
- **Code** has a button for copying in its `pre`. A language of ASCII letters, digits, `_` and `-` is
  a class in lower case, whether or not Obsidian knows it. Any other is `language-none`, and keeps
  its name beside that. So no list of languages is needed.
- White space at the end of a class goes, also U+00A0, U+3000 and U+FEFF (#323): a language of only U+00A0 has the class `language-`, and `a` with one behind it is `a`.
- **U+00A0 in code** with a language becomes a space, because Obsidian colours it. Without one it stays.
- **An embed in code with a language**, which only HTML can have, is the text that a link in its place would show, with the size: `![[lamp.png|x|100]]` is `x|100` (#323). Obsidian colours the code before it loads the file. An
  image with an address has no text. `![[lamp.png|lamp.png|100]]` is only `100` here, as the page does not say that the name was written twice.
- **Colours of code** are not written. The judge does not count them (`code-highlighting`), and
  programs that make them are large. **Decided: the library has no highlighter.** Whether Notesmith
  wants colours is up to the UI, for which the class with the language is enough.
- **`Mermaid` and `MERMAID` are code** that Obsidian colours, not diagrams (#323). In it `#a;` is an entity with a `title`, which is left out here like all colours.
- **Diagrams**: code with the language `mermaid`, in this spelling only, is a `div` with its source,
  as the judge expects (`mermaid-source`). Whoever draws it has to set Mermaid's `securityLevel` to
  `strict`, since the source is the note's.
- **Frontmatter** is hidden code with the YAML as it stands, except that U+00A0 becomes a space. Its first
  fence has nothing after it, and its last one may have spaces and tabs, but no U+00A0.
- **Escaping** is a browser's: `&`, `<`, `>` and U+00A0, and `"` in attributes. NUL is dropped from
  text, and U+FFFD in attributes. A form feed or U+00A0 ends the language of code, and the rest is a
  class of its own, as in Obsidian (`code-blocks/malformed-language-with-form-feed`, `unicode-language-with-nbsp`).
  So a note can give its code any class. It can do that with HTML too, so the styles of an app must not
  take a class for more than looks.
- **Size.** An empty block of code is 5 to 8 bytes and becomes more than 400, because of the button.
  The most is about 76 bytes of HTML for each byte of the note. A page of more than 128 MiB is
  refused, and the caller can allow less (`Options::most_html`). While it grows there can be two
  copies, so 256 MiB, and up to 12 more for the directions of cells. Without the memory for it, or for a language as long as the note, the writer
  returns an error. It never aborts.
- **Each request for memory can be refused**, in the parser, the writer and the metadata, and `tests/memory.rs` lets each one fail
  in turn. So `str::to_lowercase`, `nfc`, `collect` into a new list, `format!` and `shrink_to_fit` are not used there: `case.rs` and `wikilink::normal` do it
  themselves. A `Resolver` has no way to say that it has no memory, so `Files` aborts then.
- **Metadata.** `sections` is left out if a note has no block. The section `yaml` is always there,
  but `frontmatter`, `frontmatterPosition` and `frontmatterLinks` only if the YAML is a mapping that
  is not empty. The library also gives the text of the YAML and its place, and why it has no properties: there are none,
  it is malformed, or it is too large.

## Wikilinks

From the captures too. The rules for the parts fit each of the 2,035 wikilinks and embeds in them,
and those for finding files each of the 1,730 notes that have no other kind of link.

- `[[` ends at the first `]]` on its line that has something before it, be it a `]`, and is text if there is
  none, or another `[[` before that. So `[[]]]` leads to `]`, and `[[]]` alone is text (#323). Escapes, code and emphasis inside do not count.
- **U+2028 and U+2029 end a line there, and nowhere else but in these** (#323): a wikilink, an embed, a comment `%%…%%` in a text and the box of a task have none in them. `==…==`, code, maths and emphasis may.
- The first `|` that is not the first character starts the alias. Target and alias lose white space
  at their ends, and the target a backslash at its end, which a table needs before `|`. The white space before that backslash goes too, also U+00A0, but not in the text (#323): `[[a \]]` leads to `a`, and shows `a \`.
- **`link`** is the target with its headings or its block, in Unicode's form C and with a space for
  each U+00A0. The page has it in `href` and `data-href`.
- **The text** without an alias is the target as it stands, with ` > ` for each run of `#`. With an
  alias, `aria-label` has this text. The page does not say whether the file is there.
- **Addresses that are programs** get no `href`: `data:`, and any scheme of ASCII letters that ends with `script` and has others before that, in any case, so also `ascript:` and `typescript:`, but not `script:`, `ascripts:` or `a1script:` (#323).
  In the vault, control characters, white space and some invisible characters in them, such as U+200B, do not count (`without_blanks`). Obsidian
  does this for other links (`raw-html/boundary-javascript-link`), and `data-href` still has them.
  **Open, for #325**: this is a list of what is forbidden, for addresses in `<…>` too. So `file://`,
  `blob://`, `view-source://` and `ms-msdt://` stay links, and with a click on one a browser or the system
  opens another program. Once pages are shown, a list of what is allowed would be safer. It is not decided.
- **`href` is not where a link leads.** It is the target as it stands, as in Obsidian, so
  `[[//evil.example/x]]` and `[[file:///a]]` become real addresses. The viewer must follow
  `data-href` itself, and never let the browser follow `href` of an `internal-link` (#325).
- **A control character can stand in that `href` as it is**, as the tab in a wikilink `a<tab>b`. A browser drops
  some of them and reads what is left. That is safe only because `is_program` is asked without all characters up
  to the space. **For #325, and for links, images and embeds**: whatever writes an address as it stands has to
  ask in the same way. The tests hold it.
- **Which file** is asked for by what is before the first `#`. Nothing there is the note itself. A
  heading or a block that is missing makes no difference, and neither do aliases of notes. The rules
  are at `Files`. The resolver is given the path of the note that has the link in its text, which in
  an embed is the embedded note. Relative and whole paths, else any path that ends with the link
  (`ld/Tower` finds `old/Tower.md`), nearest first, then shortest. Upper and lower case are the
  same.
- **Finding a file takes no look at all of them**, even if all have the same name. `Files` has them
  in the order of their paths, and in that of their paths from the end. A link and a folder are a
  range in each. A tree over both orders gives the best file in the two ranges, in some times the
  root of the number of files. It keeps the paths twice and 40 bytes for each file: 42 MiB for
  500,000 files.
- **Ours, not Obsidian's**, so that no note uses up the memory unasked: a link with more than 30
  accents on one letter is not normalized, and one of more than 64 KiB leads to no file.
- Links in lists, quotes and headings are found, as in any other text. For `![[…]]` see "Embeds".

## Links, images, references and definitions

The syntax is that of remark-parse 8, see "Inlines". From the captures:

- **Which links are of the vault.** A link leads to a note if its address has no `:`, or if it starts with `./` or `../` (#323: `./a:b`,
  `./https://a.bc`, but not `.:a` or `/a:b`). It gets
  `data-href` and `class="internal-link"`. All others get `class="external-link"`: those with a `:`, with an empty
  address, or with a `%` that is no code (`links/malformed-link-percent-in-destination`). So `//example.com/a`,
  `www.example.com` and `?a` are names of notes (`links/boundary-link-without-scheme`). That a `:` anywhere is
  enough stood on one note alone (`commonmark/links/918b44fcf3`, where `foo):` is no scheme).
- **References are always external**, also if they name a note: the page has `class="external-link"`, and the
  metadata does not have them (`note-links/boundary-reference`).
- **The metadata has all definitions**, as `referenceLinks`, also those that nothing refers to and the second with
  a name (`commonmark/link-reference-definitions/a39691dad4`). The name is as the note has it, the address after its
  escapes and entities are read, but with its `%`.
- **A note that is not there is counted without `.md`**, in any case, any other extension stays
  (`note-links/boundary-encoded-slash-and-hash`, `link-extensions/other-extension`).
- **`data-href` is the decoded address**, in Unicode's form C, but what `%` has to say of `; / ? : @ & = + $ , #`
  stays, as with JavaScript's `decodeURI` (`note-links/boundary-encoded-slash-and-hash`).
- **White space around a title goes** in links, images and definitions, and that around the text of an image from elsewhere (#323). If
  nothing is left, the attribute is there and empty, unlike with `""`.
- **An image in the text of a link** counts in `displayText` with where it leads, if that is in the vault, and else with its text without the size. So `[![[N|b]]](m)`
  has `N` and `[![x|100](https://a.bc)](m)` has `x` (#323).
- **Line endings in a link's text** (#323): in `displayText` one at the end goes, one at the start stays, and the spaces before any go, but no tab.
- **The metadata has what is in a `^[…]` after all else** of the note, in `links`, `embeds` and `tags` (#323).
- **A definition is not on the page**, and an item with nothing else is empty. It is a section of its own.
- **An address is asked for a program after its escapes and entities are read**, by one function for links,
  images and definitions (`is_program`). With `%` in the place of white space and control characters there is no
  scheme left: `java%09script:x` is the name of a file, and Obsidian has it in the same way
  (`links/boundary-link-javascript-written-otherwise`). For addresses of the vault, which stand as they are, all
  characters up to the space are left out before it is asked. `aria-label` keeps such an address, as in Obsidian, but is not there if the link starts with the address (#323), so `[javascript:b](javascript:b)` has it nowhere.
  **An image may have `data:` only in these small letters** (#323): `Data:image/png,…` goes, in HTML too, and `data:Image/png,…` stays. The rest of difference 20 is as it was.
- **White space around an address in the vault goes**, also that of an entity or of `%20` (#323): `[a](%20b)` leads to `b`, and `[a](&nbsp;)` to nothing, on the page and in the metadata. That of any other address stays, as `%C2%A0`. In the properties one of white space alone is no link.
- **An external link that starts with its address has no `aria-label`** (#323): its first text has to be the same as the address on the page, and what else is in it does not count:
  `[a:b*c*](a:b)` and `[a:b^[]](a:b)` have none, and `[*a:b*](a:b)`, `[^[]a:b](a:b)` and `[a:b[c]](a:b)` have one. An entity, an escape or a comment ends that text, so `[a&#58;b](a:b)` has one, and `[a:b&amp;](a:b)` has none.
  A comment before it does not count. Without strict line breaks a line ending is the end of a text too, so there `[a:b`, `c](a:b)` has none. `[]()` has none, and `[^[]]()` one, and so has one that starts with a line ending, such as `[`, `]()`, whatever comes behind it (#323). `[a][^1]` is text, and no
  reference, and its second bracket starts no link either: `[a][^1](b)` is all text. **It is a label that never leads anywhere** (#323), so the text before it is read like that of any reference, and a new text starts behind it: `[b][^a]#c` has a tag, and `![#c][^a]` none.
  An item starts with the first block that the page shows, so a definition before it leaves no line ending.
- **Of two paths of the same length Obsidian takes one or the other**, as two captures of one note show. Here it is
  the first in the alphabet. No case can ask for it.
- **Places are always the true ones, also where Obsidian has wrong ones.** That is decided (2026-12-28), as difference 14 of `docs/obsidian-differences.md`. Obsidian's mistakes that are known, of which `metadata` copies none:
  - **Behind two byte order marks**, all in the first line of a list, a quote or a footnote is one character early (#323), also the items further in, but not the block itself, and an item before a nested list ends one early
    (`byte-order-mark/malformed-marks-two-before-list`, which is the one capture with it). Obsidian cuts the `data-heading` of `- # [[a]]` out of the note by such a place, and has `[[a]` there. Here it is the text of the heading.
  - **What starts right behind the `%%` that ends a comment**, if it is a list, a quote, a callout or a footnote, is two too early, but not the block itself: of `%%`, `%%- [[a]]` the link is at 5, where the item starts, and its `original` is `- [[a`. So is the `data-heading` of a heading there.
  - **In the first line of a comment that is a block**, links, embeds, tags and footnotes are too early by the marks and the spaces before them, so `original` of `%%[[a]]` is `%%[[a`. That is so if the block does not end on its first line.
  - **On the line below the title of a callout** within something else.

  **No mistakes, so as in Obsidian** (#323, captures): a definition of a link or a footnote has the spaces before it on its line, as in ` [r]: a`; and behind the section of a footnote come an empty `text` and `element`,
  at the end of the file but with the line after the last one and column 0. Only the offset of these two says where they are. Nothing uses either to change a file; what does must go by bytes.
- **An image may have `data:image/…`**, a link may not. In Markdown an image with any other `data:`, such as `![](data:)`, gets no `src`,
  which is decided (2026-12-27, difference 20 of `docs/obsidian-differences.md`); in HTML it keeps it. Obsidian writes files of the computer with an address of
  its own, `app://…`. Here **an image with `file:` gets no `src`**, which is decided (2026-12-26, "HTML in notes").
- **An image from elsewhere is loaded when the page is shown**, with `referrerpolicy="no-referrer"`, as Obsidian does
  it. That is decided (2026-12-26): point 4 of "What is decided" below.
- **For #325: who shows a page must go by `data-href`**, never by the `href` of an `internal-link`. `[a](//example.com/a)`
  and `[e](\\\\evil.com\\x)` are links into the vault with that address as their `href`, as in Obsidian, and a browser
  would leave the vault with them. For addresses of external links there has to be a list of schemes that are allowed,
  in the place of the list of those that run a program.
- **An image of the vault is an embed**, see "Embeds". One by reference is none, neither on the page nor in the metadata, but it has
  the address of the file that was found (`link-markdown/by-reference-embedded`). If none was found, it has its own, and so has one that starts with `#`, although it leads to the note itself (#323).
- **Where a link starts in a link, the first one ends**, and `em`, `strong` and `del` around that place are closed
  and opened again. `[a [[b]] c](d)` has to become `<a>a </a><a>b</a> c`, because that is what a browser makes of
  it (`links/boundary-link-wikilink-in-text`). Metadata has both, the outer one first, with all of its text.

**What a note has once and the output many times**:

- A definition has its address on the page once for each reference. A note of 20 KB can make a page of 60 MB. Only
  the length of the page limits that, so that `[docs]` can be there as often as anyone likes. So that no other work
  is repeated, a definition is read for its first reference, and its attributes are copied from there for the others.
- Links in links, 100 deep, have the text of the inner ones in each. So all links and embeds of a note may have
  8 MiB and eight times the note together, else `TooMuchMetadata`.

A footnote is none of these. `[^a]` is no reference of a link, and `[^a]: b` no definition, see "Footnotes". But `[^a](b)` is a link.

## Size and memory

A bound on time is none on memory. **The size of a note is no reason to refuse it.** The largest
notes are drawings and pasted pictures, a few very long lines with few nodes, and their links and
tags count. So the budgets are on what takes memory:

| | |
|---|---|
| Lines | 4 Mi (4,194,304), 12 bytes each while parsing, and 16 more for each item of an open list |
| Nodes | 4 Mi, 24 bytes each: kind, start, end, parent, first child, next sibling. What only few kinds have, such as the parts of a link, is in a vector of its own, which counts too |
| Entries in the look-ahead tables | 4 Mi for one paragraph, for backticks 8 bytes each. An entry is a **run of a marker**, not a byte. The memory is used again from paragraph to paragraph |
| Bytes | only what the offsets allow, `u32`, so 4 GiB |

A note beyond a budget is not parsed at all, and neither is one for whose long lists the system has
no memory. **`parse` then returns an error**, so nobody can take the note for one without links by
walking an empty tree. Whoever calls it reports the note as not parsed, and can show its text as it
is.

**Metadata needs a budget too, before the daemon uses the library (#325).** Pages have one, but the
lists of links, headings and sections have none. An empty heading of two bytes is in two lists, so a
note of 8 MiB of them asks for about 370 MiB. The caller should be able to allow less, as with
`Options::most_html`, and the note is then refused as a whole.

An empty footnote, `^[]`, asks for the most: up to 53 bytes of metadata for each of its three while they are read, and almost 600 on the page. So 300,000 of them are
beyond the 128 MiB of a page.

**Nothing that is long grows in place**, as moving a vector takes its memory twice for a moment. The
test counts both places. Lines and runs of markers are counted before they are listed. Nodes are in
parts of 4,096, of which only the first grows.

Measured with links: at most 24 bytes are kept and 29.4 allocated at once for each byte of the note, the first
with 100 lists in each line, the second with `[a](` again and again, where each bracket waits for its end in a list
of 16 bytes for each. Ordinary paragraphs and a
line of 20 MiB keep nearly nothing. A plain note of 4 million lines has three nodes, so it is the budget of
lines that ends it. The tests allow 24.5 and 29.5, and 210 MiB for whatever note, which 4 Mi of such items need.
The proof of concept has a table entry for each byte, about 160 bytes for each byte of the longest
paragraph.

## Blocks

remark-parse 8 takes blocks from the outside in. A quote or a list first collects all of its lines,
then strips its markers, and what is left is parsed as a text of its own. Which line belongs to a
list, when a lazy line ends a quote, and what makes a list loose follow from this order. **We keep
the order and replace the means:**

- Everything it strips, it strips from the start of lines, and it never adds a character. So the
  content of a block is a **list of pieces of the file**, one for each line, and no text is copied
  or put together. Every position is exact for free.
- **There is one list of pieces for the whole note**, with one piece for each line. A container
  moves the starts of its lines behind its markers, in place, and passes on its part of the list.
  Nothing outside needs the old starts again, as the lines were collected before. A list for each
  level would take 100 pieces for each lazy line below 100 quotes.
- Containers wait in a list of work to do instead of calling the parser again. What is inside of one is
  read as soon as its lines are known, because inlines go along from block to block. The items of all open
  lists are in one more vector, since whether a list is loose is only known after its last item.
- **Headings** are as in remark-parse 8 in all 846 captured ones: with a line below, they have only one
  line of text, and nothing else may be in the line below. `data-heading` and `headings` in the
  metadata have the text as it stands, with its markup. `headings` has only outermost ones.
- What can start a block, and what can interrupt a paragraph, a list or a quote, are ordered lists,
  as there. The first character of the line rules most of them out.

**Whether a line has an ending depends on the block, not on the file.** The last line of a container has
none, even if one follows in the file, but that of an item has, if blank lines and another item follow. So
white space at the end of a quote does not end its paragraph, and a fence that is not closed has its last
line ending or not. An empty last line of a container is only the ending of the one before it. `Lines` in
`source.rs` answers for all blocks.

**A container goes by its lines alone**, as in remark-parse 8:

- A quote has all lines with `>`, and each line of text after them until a blank one, a heading of either
  kind, code of either kind, a line across, a bullet or the number 1, or HTML.
- An item has the lines that are indented as far as its text, or by more than four columns, and a line of
  text right after one of its lines. That one ends the list only if it is a heading with marks, a fence or a
  line across. A quote does not end it, but is read inside of the item.
- The lines of an item lose as much white space as all of them have, but no more than the marker takes. One
  line without any, and nothing is taken off the others. For the numbers 1 to 9 with a dot it may be a column
  more, but not with a `)`. Of this rule, one capture shows another side: see "a line of an item without
  indentation" under [Open](#open).
- A list is loose, and all of its paragraphs stand apart, if a blank line is between two items or anywhere
  in one, also in a block of code or in a list inside. A line with more spaces than the item takes off is not
  blank for this.

**HTML as a block** starts in one of two ways:

- With one of some 60 names of elements, a comment, `<?`, `<!` and a letter, or `<![CDATA[`, whatever is after
  that. It interrupts a paragraph and a quote, but not a list. `<script`, `<pre` and `<style` go to the line
  with any of their end tags, and comments and the like to theirs, over blank lines. Without one they have all
  that is left of their container, with its last line ending (`commonmark/html-blocks/fb3c96334d`). The others
  go to the first line with nothing at all: one with a space does not end them.
- With a single tag of any other name, alone on its line. It interrupts nothing.

**`listItems` in the metadata** follow a rule that no document gives. It fits all captured notes with lists but
one, see above, and those with comments, maths, footnotes and block ids, which have more to it. An item
with one block or none is as in the tree, and so has the line ending before a blank line. With more, it ends
with its last block. But if it has two parts or more, and lists at the end, it is their `parent`, that of all that stand there
together, and it ends with the block before them. The box of a task is a part, though not one to end with, and so is a block that the page does not
show, such as a definition. A list that is not at the end, or all that its item has, counts as one that is in none: its `parent` is
the line where it starts, as a negative number, and -1 for line 0. That is by 79 captures that come with batch 12 of #309.

**Time needs a budget too.** Each level looks at all lines again, and a line without a marker belongs to all
levels above it. So the work is bounded by the lines times the levels, and not by the note: 1 MiB of `b`
below 100 quotes takes 106 steps for each byte. That is not the most: lines of one character below 12 to 20
quotes, depending on the character, are already refused at that length. A note may take **128 steps for each byte, and 16 Mi more**, or
it is refused with `TooMuchWork`. Outside of lists and quotes it is 31 at most, and in real outlines, threads
and logs 38. The most for what is not deep are blank lines in a list, because a line is only one byte there:
22 for each byte, and 33 more for each list that they are in. So 1 MiB of blank lines in one item takes 55, in
three lists 121, and in four it is refused. Lines of `1` below quotes take 11 more for each quote. The second
part is for what is deep and short: with 400 quotes a note can be some 4 KB long, with 100 some 17 KB, whatever
is below them. A step is a byte that is looked at, and 20 for each line or block that is
started. On a busy machine all that was tried for 1 MiB was read or refused in less than 0.5 seconds, mostly in
0.1 to 0.3. The answers for lazy lines could stay with their pieces, so that only the first level pays for them.
That was not done: it would help only notes that nobody writes, and indentation can change the answer.

- **A comment can end in the middle of a line, and a block can start there.** See "Comments".

**The limit on nesting** is 400 for blocks and, counted apart, 100 for inlines in a leaf block. What would
open one more is not tried, so its markers are text and its content belongs to the level above. A list takes
two levels, itself and its item, so that is 200 lists. So does a callout, itself and its content, but one is only made if there is
room for its title too, so that is 199. In its title it takes three, so that is 133, because a title is two elements on the page, and a
quote is only made one if there is room for that. Otherwise its mark is text. The rest of the note is parsed as usual. The captures
do not need more inlines: emphases in turn are not in one another (`large-inputs/boundary-nested-emphases-…`),
and of the kinds that can be, one of each makes seven (`emphasis/boundary-all-kinds-in-one-another`). Two
texts get there: a long run of `*` or `_` is strong in strong, with one level for each four markers, and `[a </a> `
again and again is a link in a link, because each `</a>` switches links on again. Obsidian has all of 1,000 such links
(`large-inputs/boundary-nested-links-1000`), here the first 101 are links, so one inside of 100 others still is, and the others are text. No note that is not
made for this has more than one.

Obsidian has no limit of its own that shows: it reads 1,000 quotes in one another and 110 lists, and does not
index a note with 10,000 quotes or 1,000 lists (`large-inputs/boundary-nested-…`). It also has all of 300 callouts, below one another and in titles, by captures that come with batch 12 of #309. But a browser puts elements that are more than 512 deep beside each other, and 400
blocks, 100 inlines and what is around a page stay just below that. The time does not decide the number, as the
budget is on the work itself. So a note with more than 400 quotes, 199 callouts or 133 callouts in titles, or with a link inside of more than 100 others, looks different, and that is decided (2026-12-26). `crates/notesmith-parity/tests/depth.rs` has all of these numbers. In Obsidian the page
of such callouts is broken from 256 and 171 on, because each is two elements, or three in a title.

**The budget of work holds everywhere**: 16 Mi bytes to look at, and 128 for each byte of the note. It is asked for
at each block, at each line of a block and at each place of a text (`Steps::are_too_many`). Whoever asks stops, and
the note is refused with `TooMuchWork`. So a text that takes too long by a mistake in any rule ends in a refusal
within a second for 8 MiB, and not after minutes, as `<?a?>` did in one long line until that was found. **A new loop
that tries rules has to ask too,** as that over the cells of a table does. A test ends the budget within each of
the hard patterns. `cargo run --release -p notesmith-ofm --example slow` looks for such texts at random. It has
marks of all rules, and a new rule adds its own. It counts without the budget, which would end a text before it
shows that it takes the square of its length.

**White space is two different classes**, and confusing them changes rules:

- For blocks, only space and tab indent and make a line blank.
- For inlines, and where remark-parse 8 trims, it is JavaScript's `\s`, with U+00A0, U+FEFF, U+2028
  and others. Both meet at the end of a paragraph: a line with only U+00A0 ends it, but is not
  blank, so it starts the next one.

Likewise a word character after `_` is one of ASCII (`\w`), and a line ending never is U+0085 or
U+2028.

### Tables

As in remark-parse 8 (`table.rs`), after all other blocks and before paragraphs:

- A table is at least two lines in a row with a `|` that is **not their first character**. It does not
  interrupt a paragraph.
- **All its lines start with a `|`, or none does**, after white space, `\s` as in JavaScript (`boundary-lines-nbsp-before-pipe-…`, not in the corpus yet). The first line decides, and this is not in
  remark-parse 8. If the second is not like it, there is no table. A later line that is not, or that has no `|`, ends
  the table and starts a block of its own. Any other goes on, whatever it is: `# a | b`, or a line that is indented by
  four. By captures that come with batch 5 of #309, and `gfm/tables/d9f084a5a0`.
- The second line has only `|`, `-`, `:` and white space, `\s` as in JavaScript, and there may be nothing between
  two `|` but at the start. `:` alone is a column.
- **Cells are cut before anything in them is read.** A `|` ends one also in code, in a link and in `[[a|b]]`, unless
  a backslash is before it. A backslash takes the next character with it, so `\\|` ends a cell. In code the backslash
  stays on the page. Each cell is a content of its own for the inlines, without the spaces and tabs around it,
  also after a backslash. At the start of a row all white space is dropped, `\s` as in JavaScript, also without a `|` behind it (batch 8 of #309).
- **The tree has the note as it is**: a row has the cells that are there. The writer adds those that are missing and
  leaves out those without a column. Their links are in the metadata.
- **`dir`** is on cells only if the page has nothing else, by all captures of tables. A definition is not on the page, and frontmatter is. It is that of the first letter
  that is shown, `ltr` or `rtl`, and `auto` without one. It is known at the end of a cell, but stands at its start.
  An embed counts with the text that a link in its place would show, or its size, and one with an address does not count (#323). Of maths the letters count that are drawn (#323). `src/maths.rs` has the commands that draw none, such as `\frac` and `\infty`, found by asking for some 500; any other counts as one from left to right, as `\alpha` does and the name of one that MathJax does not know. A formula with a mistake is shown as LaTeX by MathJax, so its letters count. Here only a brace without another one is seen as such, so `$\frac$` alone has `auto` and not `ltr`. **That is left as it is.**
  To change it there would move what is copied from later (`Written`), so the places are kept, 4 bytes each, and
  changed at the end, in place.
- **A page can grow by the square** of the note, as each short row gets all columns: half a note of columns and half
  of rows. The limit of a page ends that (`TooMuchHtml`), and the loop that adds cells asks for it.

## Inlines

The parser reads the content of a leaf block in the file, line by line, from left to right. Code and
escapes need no copy of it and no map: a run of a marker never goes across a line. Tags do go across lines,
and are read with a place that steps from line to line. The parser asks where what starts
here ends. If it does end, the content is parsed next, with that end as its limit. If not, the
character is text. What it is inside of is on a stack: the limit from before, and where to go on.

**What is tried where** are two questions, not one:

- **At the start of a content and right after any node, every rule is tried.**
- **Inside text, only a rule's locator can stop the text**, from its second character on. Then every
  rule is tried there.

A locator is narrower than its rule. The rule for addresses takes `HTTP://`, its locator finds only
`http://`, `https://` and `www.`. So `HTTP://a.bc` is a link at the start and after `*x*`, but not
after `see `. At the start of a further line it is one behind a hard line break, and else only on the page without strict line breaks, where
that line starts a text of its own (#323, and batch 17 of #309). There it takes what follows like any other address: `a` with `HTTP://a.bc[[b]]` below is one
address and no link to `b`. **Obsidian's metadata goes with that page, whatever the setting, and so does the tree.** With strict line breaks
the page shows the address as text. *It differs from Obsidian there if something in the address is an inline of its own*: Obsidian has the link `[[b]]`, and here
the brackets are shown. For both, the tree would have to depend on the setting.
One table of bytes that can start something would lose all this. There are two: what a rule accepts, and what ends a text. A mail address starts at the first of its characters that stands
before an `@` (`xéa@b.cd` links `a@b.cd`). The text is cut there, whether a link starts or not, and the entities
of each part are read alone: `&copy@ b` stays as written, and `a&copy@b.example` links `copy@b.example`
(`autolinks/malformed-reference-before-at-sign`, `malformed-reference-in-mail`).

**Addresses without markers** (`bare.rs`) are those of remark-parse 8, and all captures agree. Names without a
folder are in `autolinks/`.

- **Before all other inlines.** So `` ` ``, `[[`, `%%`, `$`, `|` and a backslash belong to an address, up to white
  space or `<`. Only an inline that was open before it ends it, because its content ends: `*https://a.bc*`.
- **`http://` and `https://`** in any case, but at any place only in lower case. **`www.`** only in lower case, and
  the page adds `http://`. A host has a dot in it, no two beside each other, and no `_` in its last two parts.
- **At the end** `! * , . : ? _ ~` stay out. Then a `)` does, for each that has no `(` in the path. Then one `;`,
  with the entity that it ends. This is done once, so `(see https://example.com/a.)` keeps the full stop
  (`boundary-bare-inside-parentheses`).
- **A mail** has letters, digits and `+ - . _` before its `@`, and the same without `+` after it, with a dot that is
  not the last. What it ends with depends on what follows: `a@b.cd.` keeps the full stop before a space
  (`boundary-bare-mail-then-mark`) or a line ending, but not at the end of the paragraph, and `a@b.cd-` is no link
  there. The end of the paragraph is by remark-parse 8 alone.
- **`aria-label`**, as in links, is there if the page adds a scheme, or if the address is not the first text.
- **None** in the text of a link or a reference, between `<a …>` and `</a>`, and in the text of an image.
- **A `==` ends one only in a highlight**, because what is in that is read on its own. An address that starts first has
  the marks in it.

**One flag goes along through the whole note**: whether links are off. `<a ` in running text sets it
and `</a>` clears it. Entering the text of a link sets it too, and leaving the link brings back the
value from before, so it is a stack. That is why `[a </a> [b](c) d](e)` has a link inside of a link.
So **the pass over the inlines carries state from block to block**: there is one for the whole note,
and it goes through the blocks in their order, never lazily or in parallel. This is remark-parse 8's
behaviour: after `a <a href="x"> b`, links are off in the next paragraph, in a quote and in a list,
up to the next `</a>`. Obsidian does the same, also from inside a comment: after `%%<a href="x">%%`, on one line
or as a block of its own, `[b](…)` stays text in the next paragraph too, while wikilinks work
(`comments/boundary-link-tag-within-then-link`, `boundary-block-link-tag-within-then-link`,
`boundary-link-tag-within-then-wikilink`). The port keeps the flag in the same way. Images are found in links, and
references are not. After an open `<a href="x">` that shows, `<https://…>` stays text, as in the
port (`raw-html/malformed-open-link-tag-then-address`).

**Looking ahead** reads nothing twice. How that is done depends on where the question is asked:

- **At the place of the parser**, as for emphasis and tags: no table, only the next place that can be the end.
  It is kept, and when the parser has gone past it, the search goes on from there (`Answer` in `source.rs`).
  This holds because what can end emphasis does not depend on where it started. There is one for each question:
  for `*`, `**`, `_`, `__` and `~~`.
- **Where the answer depends on a length**, as for backticks: a cursor for each length that there
  is. A run that has no end gives up one backtick and tries again, so it asks for each length up to
  its own. That is one question for each of its bytes at most, and each has its answer at once.
- **Further ahead**, as for a link, whose destination is asked for at its `]`, or for the quotes in
  a tag: one pass over the block, when its first `[` asks, finds the answers for all and **stores each with
  the entry that will ask**, so each `](` knows where its link ends, or that it does not. A cursor
  would have to go back and forth. In `[ [a](x y` repeated, followed by `](x y` repeated, that is
  quadratic, or wrong if it cannot go back. `link.rs` has 16 bytes for each `[`. The same rules, written out
  literally, are its test.
- **Over the blocks of the rest**, as for definitions, whose label, address and title can all have blank lines: what is
  known not to come is kept for each container (`Ahead` in `definition.rs`).

**Content that nests has a limit**, and what is kept has to be right for what comes after it too:

- **The limit is a parameter of the question**, never of what is kept. That is looked for in the whole block.
- **An answer behind the limit is none.** For backticks, the next shorter length is tried. The cursor does not
  move for it, because what comes after the limit will ask for the same run.
- **Questions that are asked ahead**, such as whether a `*` is in code, must not move a cursor
  either. Their answer is stored with the entry that asks, as for links.
- **Code spans are provisional until all inlines are there.** In nine captured notes emphasis, a
  link, a tag, an address, a comment or a highlight takes the backtick first. The parser goes from
  left to right, so this comes with each of them, and needs no change of the rule for code.

| Question | Answer |
|---|---|
| Where does `**` or `__` close? | at the last two markers of the next run of two or more, unless there is only white space before them |
| Where does `*` or `_` close? | at the next run of an odd length, if it is one marker. If it is longer, or right behind an escaped one, nowhere. A `_` before a word character does not count. A single marker opens nothing if a run of an odd length is next, or only white space is between |
| Where does `~~` close? | at the next two without white space before them, also after a backslash |
| Where do `==`, `%%`, `$` and `$$` close? | the next pair or single that can close, whatever it is in |
| Which `]` belongs to this `[`? | the partner of each, from one pass with a stack. remark-parse 8 counts brackets in code too, which makes this possible |
| Where does the destination after `](` end? | see below |
| Where does this run of backticks close? | for each length, the next run of it. The longest length up to that of this run counts |
| Where does this tag, comment or instruction end? | next `>`, `--`, `?>`, `]]>`, quote and line ending, and a scanner by hand for attributes |

**A destination is not balanced.** `[a](b(c )` is a link to `b(c`. Without `<`, it ends at whichever
comes first from its start: white space (`\s`), or a `)` at depth 0. A backslash takes the next
character along, also white space. After white space there may be a title in `"…"`, `'…'` or `(…)`,
up to the next such marker without a backslash, and then only white space until the `)`, or it is no
link. A quote without white space before it belongs to the destination. In linear time:

- One pass from left to right has a stack of the `](` that wait for their end, each with the number of `(` that
  were open there. A `)` ends the last one if that number is its own. White space ends the addresses of all of them,
  and what is after it, a title or a `)`, is the same question for all.
- `<…>` ends at the next `>`, and is no link if a line ending comes first. A title ends at the next
  marker of its kind that has only white space up to a `)`, in any of the three kinds, so an answer for each kind
  holds for all that open before it.

**Scanning that has no table**: an address in `<…>` runs to white space or `>`. It is read once if it matches. If
it does not, the end that was found is remembered for the next start before it. For one without markers, the next
start is kept (`Answer`), and three places before which none can start, because it would fail for the same reason:
the end of a host that is none, an `@` without a host after it, and the end of what is around it. In
`https://a.b/c)https://a.b/c)` each ends at its own `)`, because all that follow are too many. So the path is kept
too, with the number of its `(`. All of that (`Known`) belongs to one content, so it is on the stack with it. Only the end of an address that is
none, because it goes on over what is around it, holds inside of its marks too: nothing in it is an address or a mail.

An answer behind the limit counts as no answer. There are three traps:

- **Whether a character is escaped depends on where the search starts.** In `www.a.bc/\* foo*` the
  address ends after the backslash, so the `*` behind it opens emphasis. A table of escaped
  characters for the whole paragraph gets this wrong.
- **Limits cut runs.** A run of markers can go across the limit, and then counts as a shorter one.
- **The [proof of concept](../spikes/parser-bakeoff/look-ahead/poc.rs) is not remark-parse 8.** It
  proves the rule of the prototype, which gives up at a run after nothing but white space: `**
  ***a**` is strong in remark-parse 8 and not there. It also knows only the white space of ASCII.
  Its method holds, its rule for `**` does not: Obsidian does as remark-parse 8
  (`emphasis/boundary-strong-after-two-stars`, `emphasis/unicode-ideographic-space-first`).

So each table gets a test that compares it with the rule written out literally, on random texts and
on all short texts of the characters that matter, as the proof of concept has it.

**Tags need no table.** A `<` whose tag has no end is text, and the next `<` is tried. But of all tags that
look at the same character, each is outside of quotes, in `"` or in `'`, no two of them alike, so there are three
at most. For `<?`, `<!a`, `<![CDATA[` and addresses in `<…>` the last answer is kept: where the next end is, and
from where on that is not known. A comment ends at the first `--`, or not at all.

## What later steps have to settle

- **Blocks in blocks** (#317, #319). The line ending between two blocks, and what the writer forgets
  at the start of a block (`trim`, `is_after_line`), now hang on the parent being the document.
  Quotes, lists and callouts need the same for any parent.
- **HTML in notes** (#322) has a section of its own, below.

## HTML in notes

A mistake here lets a note run a program. So this says first what Obsidian does, by its captures, then what is
done here. **Finding** HTML (#317, `raw_html.rs`) and making it **safe** (#322, `clean.rs`, `open.rs`, `style.rs`) are
two steps.

Addresses in `<…>` are links, because the writer makes them from an address alone. As for wikilinks,
those that are programs get no `href`: `<javascript://…>`. What is not allowed in an address is written with `%`.

### What Obsidian does

The browser reads the whole page at once, and it is cleaned then. All from `raw-html/` and
`commonmark/html-blocks/`:

| In the note | On the page | Capture |
|---|---|---|
| ordinary elements, also `details`, `audio`, `video`, `textarea`, `title` | stay, in lower case | `boundary-details`, `boundary-video`, `4768a7e1e1` |
| `class`, `id`, `data-…`, `title`, and all of `style`, also `position: fixed` | stay | `boundary-attributes`, `boundary-style` |
| `script` and `style`, with their content | go | `boundary-script`, `boundary-style-element` |
| elements that HTML does not have, such as `my-tag` | go, their content stays | `boundary-custom-element` |
| `onclick` | goes | `boundary-event-handler` |
| white space around a value | goes, but not in the attribute `value` | not in the corpus yet (#323) |
| `srcset` that starts with `data:` | goes, but one behind another image stays | not in the corpus yet (#323) |
| `href` with `javascript:` or `data:` | goes, the link stays | `boundary-javascript-link`, `boundary-data-url-link` |
| `src` of an image with `data:` | stays | `boundary-img-attributes` |
| each `a` | gets `target="_blank" rel="noopener nofollow"` | `boundary-javascript-link` |
| each image | gets `referrerpolicy="no-referrer"` | `boundary-img-attributes` |
| **`iframe`** | **stays, with scripts**: `sandbox="allow-forms allow-presentation allow-scripts allow-modals"` | `boundary-iframe` |
| comments, `<?…?>`, `<![CDATA[…]]>` as blocks | go | `boundary-block-comment`, `95d6f4c490` |
| an element that is not closed | takes in all blocks after it | `malformed-unclosed-block`, `malformed-unclosed-inline` |
| `</div>` that closes nothing | goes | `malformed-closing-only` |

The 24 captures `raw-html/boundary-tag-…` show more: `form`, `input`, `button`, `select`, `textarea`, `svg`, `math` and
`template` stay; `embed`, `base`, `meta`, `link` and `noscript` go; of `object` its content stays; `srcdoc`, `formaction`, `ping`,
`accesskey`, `contenteditable` and `autofocus` go; `srcset`, `popover`, `tabindex` and an address with `file:` stay; `javascript:`
with entities in it goes. One that is easy to miss: `is="…"` removes the element and its text
(`boundary-tag-is-attribute`). `<pre><code>` of a note gets the copy button (`2fe5212933`).

### How it is made safe

**The library makes it safe, and the viewer does not have to trust it.** This is decided. The library, because the same page
goes to the viewer, to embeds and to copy-as-HTML, and because only the writer knows which elements are its
own. The viewer has a second line of defence in #325: a Content-Security-Policy without scripts in the page,
which the app does not have today (`csp` is `null`).

The browser repairs a page as a whole, so a tag of a note can hold what the writer wrote after it, or end it. So the
writer puts the HTML of the note on the page as it stands and records where, and `clean` then reads all of the page as
a browser does and writes a new one:

- **A list of what is allowed**, for elements (`ELEMENTS`), for attributes (`allowed`) and for the schemes of
  what an image, a sound or a video loads (`MEDIA`). A link of HTML can have any address but a program (`…script:`, `data:`), as one of Markdown and as in Obsidian, by captures that are not in the corpus yet (#323):
  nothing happens without a click, and what a click opens is the app's own list. What is not in it goes, and its text stays, but for `script`, `style` and others whose
  content is no text. Elements and attributes that no capture shows are in the list only if they do nothing but look like
  something, such as `h3` and `colspan`. Both lists name them.
- **Any element can have the attributes that only say how something looks or what it is** (`ANYWHERE`, `ARIA`), as in Obsidian, by captures that are not in the corpus yet (#323). What loads, sends, starts,
  moves the focus or acts on another element is allowed element by element, or not at all: the comment of `ANYWHERE` has the reason for each that goes. In its own area a note can name things for a
  screen reader, but it cannot pass for a window of the app, read something out at once or take over the keyboard (`ROLES`).
- **Each tag of the note is written anew** from its name and its attributes, never copied. In values `<`,
  `>`, `&` and `"` are escaped, and in text each `<`, so that no value can end an element whose content the browser
  reads as text, such as `title` and `textarea`. Character references are decoded before a scheme is looked at. Tags
  of the writer are whole and copied. A `<` is of the writer or of the note by where it stands, and nothing else.
- **`svg`, `math`, `template`, `noscript`, `xmp` and `plaintext` stay out**, with their content, whatever a capture says (decided, below):
  browsers read them in other ways, and most known ways around such lists go through them.
- **HTML of the note that is open at the end of a block goes on in the next one, and ends where a browser would end it.** So the rest of a note
  is not lost, by captures that are not in the corpus yet:
  - **In what the writer wrote, `&gt;` ends a comment or a tag.** Obsidian's own page has a plain `>` there: `<!-- b`, blank line, `c -->` ends at
    that `-->`, wherever it stands: in text, code, a heading or a value of the writer. In HTML of the note itself `--&gt;` ends nothing. In a tag this also ends the name of an attribute and a value without quotes: `<div title='a`, blank line, `b' y=1>c` shows the `c`. A value in quotes goes on over it.
  - **What has text as its content** (`script`, `style`, `iframe`, `xmp`, `noembed`, `noframes`) and a comment only end at their own end, a `template` and a `plaintext` too.
    Without one, the rest of the note is not on the page, as in Obsidian.
  - **Known, and not as in Obsidian:** a `noscript`, or an element with `is="…"`, that is not closed also takes the rest of the note here. In Obsidian it ends with what is around it: of `<div><noscript>b</div>`,
    blank line, `c` it shows the `c`. A `svg` and a `math` end at the next tag of the writer, so they take what is left of their own block. An end tag of the note in there goes too, and so do the blocks of HTML right behind it, up to that next tag of the writer: of `<div>`, `<svg>a`, `</div>`, blank line, `<div>b</div>` it does not show the `b`. What follows stays in the element around it.
    One attempt to end them earlier (2026-12-28) showed text that has to go: such an end tag can be in a value or a comment, or behind a `select` or a cell that keeps it from ending anything. A right way needs the rules of `open.rs` for what is not written, too.
- **On the page each end tag belongs to the last start tag that has none yet, and at the end none is left.** `open.rs` follows
  what a browser does with the tags, and the page says all of it: `</p>` where a block ends a paragraph, `<tbody>` where a row has none,
  `<b>` once more in the next block. So nothing is left to repair, with one exception: something in a table but in no cell
  that cannot be written before the table (next point). Therefore a document that has the page in it must not be written as HTML and read again (below, `<div><h1><table><h1>x`). Also there, nothing around the page can be closed, and nothing of
  it is open behind it, also if the page is put into a longer text, with the limit in the next point. That holds whether or not `open.rs` is right about a browser. If it is wrong, a page looks different.
- **What is not on our page still makes others start again**, if a browser does that before it: `svg`, `math`, `xmp`, `embed`, elements that we do not know, and those in a text with `is="…"`. Of `<p><b>a</p><svg></svg><textarea>x</textarea>`
  the `textarea` is in a second `b`. `Cleaner::leave_out` starts them right there, so nothing behind it has to know of it. But their tags wait until something
  comes into them, as a format with nothing in it can be seen: `code` has a colour behind it. What an `</b>` ends before a block, as in `<p><b>a</p><svg></svg><div></b>`, can still be empty then. Such a tag has `<?>` before it, and `without_empty` takes it off
  with its end tag. What the author wrote with nothing in it stays. Not before a `form`, `iframe`, `script`,
  `listing`, `search`, `rb` or `rtc` (Chromium, WebKit and Firefox, 2027-01-01). html5ever 0.38 does not do it for `svg` and `math`, so the tests give it an `x` there.
- **What is in a table but in no cell and no caption** goes before the table (#323), elements with all that is in them and texts, in their order. A browser does that, and `moved.rs` does it for it, so that what reads the page after that has it where the
  reader sees it. White space stays in the table. A browser decides that
  for all of a text up to the next token that is none: if anything in it is no white space, all of it moves. So it counts what the parser of HTML takes for a token (`Cleaner::is_blank_run`): a comment, `<!x>`, `<?x>` and every tag are one, also an end tag
  without a start, or `<x>`, which is not on our page. A `</>` and a NUL are nothing, so in `a</> <b>b</b>` the space belongs to the `a` and moves with it. A `<` that starts no tag is a text, and `&#32;` is a space. Between columns, white space stays by
  itself before a text, and every token but those of columns, a comment and white space ends the `colgroup`. Our page does not have all of that. So only the cleaner knows which text moves, and puts it into an element without a name, `<>b</>`, which is
  gone at the end and does not count for the limit of a page. White space in an element that is not on our page, such as `<x>`, moves with that.
  - It is a step over the finished page, as an end tag can still put tags before a block that is written already. It is before the step for scrolling and the directions of cells, which goes by the order that Obsidian has.
  - A text that is looked for (#325) moves along, and what is before it is counted on the page that is done. If something stays in a table (below), that is not counted, as the browser has it elsewhere.
  - It keeps a list of what moves, with neighbours as one, and writes each part of the page once, however deep the tables are in one another.
  - **What stays in the table:** what would end something around it if it were before it, as a page cannot say that: `<h1><table><h1>`, `<li><table><li>`, and so with `dd`, `dt`, `option`, `rt`, `rp` and `button`. All behind it
    in the same table stays too, or it would come before it. The browser moves these, with the white space right beside such a text.
  - **What a browser leaves in the table too:** a hidden field (`<input type=hidden>`), and only if its type is exactly that: Obsidian drops the white space in `type="hidden "` afterwards, so that one moves, and is hidden too. Only the cleaner knows
    which ones stay, and writes `<!>` before them, which is gone at the end and does not count for the limit, as `<>`. The standard has more that stays, which our page never has: `style`, `script`, `template`, `form` and comments. A `caption`, a `col`
    and a `colgroup` are parts of the table, see `open.rs`.
  - **Nothing that is still open starts again for a hidden field** in a table, also in something that moves out of it. But it can have started again before something that is not on our page (next point), and then the field is in that.
  - An end tag without a start between two texts, such as `</col>`, was tried before and given up: that all tags have their partner is what makes a page safe inside another one.
- **Where a page can go (#325).** It can begin with `<li>x`, as in Obsidian. So whoever puts it somewhere has a rule to keep, which the docs of
  `html::Part` have too:
  - into the tree of an element, by `innerHTML` or as a fragment: always safe
  - as text of a longer page: only right into a `section` or an `article`, which can be in an item, a cell, a quote or beside paragraphs. In a `div`, a `p` or
    an `address`, a browser goes on looking for an item to end, and what follows is out of its place.
  - never in a `p`, a link, a button or a `select`

  `check_around` in the browser tests tries each page of the fuzz in these places. The app puts each part into the tree of an element. A copy as HTML is one text, and keeps the rule: the page is in an
  `article`, and each embedded note in a `section`.
- **No page comes to a bound of a browser.** The table below has them. Until 2026-12-26 the repair was left to the browser and `open.rs`
  only knew what it would do. Two times a link or a `<b>` was still open behind the page, because the two differed at a bound.
- Ours: 400 of the note's elements can be in one another (`large-inputs/malformed-open-html` has 300), and tags beyond that go. After 10,000 that were
  started again, or in an element that is 400 deep, they end with their block. Tags that are there again are together at most 1 MiB, and the ones after
  that have no attributes. An element has 64 attributes. `clean` has no budget of steps: its time is that of the length times the depth.
- `dir="auto"` is on each `blockquote` and heading of a note too, and on what has the class `callout`, whatever `dir` the note gives them; cells have a
  direction if the page is nothing but their table, as in those of Markdown. White space beside the table is something too.
- **A Markdown table behind HTML that leaves nothing in the body is alone too** (#323, captures), so its cells have directions: behind a comment, a `<style>`, a `<link>` or a `</div>` that ends nothing, but not behind `<b></b>`,
  and not with a comment below it, as a line ending is between them. When the table starts, the writer asks the cleaner about the page so far (`leaves_nothing`). In an embedded note this is not done.
- **An element with a table and nothing else scrolls** (#323, captures): it gets `overflow-x: auto;` behind its own styles and, instead of its own `dir`, that of the first letter of the first cell, `auto` if there is
  none. All cells in it have one too. A line ending, a `<br>` or an empty `<b>` beside the table is enough that nothing of this happens. A pass over the clean page does it (`with_what_is_inside`), since only there it is known what is in an element.
  `form` and `dialog` are not on our page, so what they hold counts as what is in the element around them.
  A table in a paragraph is not in it on our page, see below, so nothing scrolls there. **But its cells have their directions** (#323, some 3,600 texts asked, not in the corpus), if it is all
  that is in the `p`, or in the `b`, `span` or link in the `p` that is right around it. The cleaner knows that, as it sees what comes behind the table: a `</p>`, a block or the end is nothing, and a space, a `<br>`, an empty `<i>` or a second table is something.
  It says so with one character at the end of the tag, which the last pass takes off.
- **If the page is a table of Markdown and nothing else, the cells of tables in its cells have directions too** (#323, asked), whatever is beside those. `clean` says those of all cells then, also of the writer's, as HTML in one can end it or go. If HTML in a
  cell puts something beside the table, such as `</table> b`, no cell of it has one. What the note says of a cell stays there, as in
  each table that is not alone: the cleaner puts a space at the end of such a tag, by which the last pass tells it from one of the writer, and takes it off. An element around a lone table has the direction of it instead of its own, also an item with its own `auto` (which has a tab at the end
  until then), unless what is around the item has no `dir`: then that is `auto`. Asked: 102 texts, #323.
- **In a cell of HTML an embed counts as in one of Markdown** (#323, asked): the text of a link in its place, none if it has an address, and never what is in it. So the writer puts that behind the `<span ` of the embed, as one character of white space, if the page
  will be cleaned, and the last pass takes it off. Of a formula the letters count that are drawn. The cells of an embedded note are left as they are, as that was read before.
- **Of a `code` with a language only the text stays** (#323, captures), also in a line and without a `pre`: `<code class="language-js"><b>a</b><br>c</code>` shows `ac`. Obsidian colours the text and puts that there
  instead of the elements, so an image or a list in it goes, a U+00A0 is a space, and a `&#13;` a line feed, with a `&#10;` behind it a single one. Code without any text has no colours, so an image alone stays. The same pass does it.
  A `code` for which the note itself says `is-loaded` is left as it is, and its `pre` gets no language. The page has `is-loade&#100;` for it, so that the pass can tell it from one of the cleaner.
- **Where a tag or a comment goes, the texts around it do not become an entity** (#323): of `&<x>lt;</x>` the page has `&amp;lt;`. So each text ends with a whole entity or none, see `push_plain`.
- **A `p` and an `li` have it if the element right around them has no `dir`**, be they of Markdown or of HTML (#323, about 1,000 such tags in captures). If that has one, they have only what the note
  gives them. So `> <div>`, blank, `a` has it on the `p`, and `<h2>`, blank, `a` does not. What is around them is that of the finished tree, so the last pass of `clean`
  says it, over the page as it will be. It only takes a `dir` off or changes its value. A `form` and a `dialog` are not on our page, but count as what is around; an embedded note with one of these, in a note with HTML, is an exception.
  Obsidian also has a `dir` that means nothing, such as `dir="x"`, and does not count it. We do not have it.
  What does not belong into a table is in what is around the table, as a browser moves it there.
- **A table ends its paragraph**, as in a browser that reads the page in the standard way. In Obsidian it is in the paragraph, and so is text of the table that is outside of its cells: `a <table>b</table>` is `a b` there.
  Here `b` is behind the paragraph and before the table. To have it in the paragraph, what is written already would have to change for a text that comes later. The empty `<p>` that the end tag of the paragraph
  leaves has no `dir`. It has that for the first `</p>` only: a second one makes an empty paragraph in Obsidian too, with its `dir`.
- **A value that goes on behind its block** (#323), because its second `"` is missing, ends at the next `"` that the author typed, in HTML or in text, where `&quot;` and `\"` are the same to Obsidian. Obsidian gives the directions later, so those of the writer are not there for it: they
  neither end the value nor are they in it. Any other `"` of the writer, such as in the tag of a link or a heading, ends it in Obsidian, and the text up to there is gone. If one of these comes first, or none at all, the value has no end for us: the first `"` of the page counts,
  whatever it is of, which is mostly the direction of the next paragraph, and all text behind it is shown. So never more text is lost than in Obsidian (`an_open_value_takes_no_more_than_in_obsidian`).
  Who wrote a `"` goes by where it is and not by how it looks, as somebody can type ` dir="auto"`: outside of the HTML of the note, what is between a `<` and a `>` is a tag of the writer, because in its texts and values both are escaped, and the rest is typed (`OwnTags`).
  A value never goes beyond its page: an embedded note is read alone first, and for what is before it the page ends there. With `'` it is the same, but the writer has none outside of values, so without a second one all that is behind it is gone, as in Obsidian.

What the HTML standard says in 13.2.4.3 and 13.2.6 about elements that start again (`a`, `b`, `code`, `nobr` and so on, in the
"list of active formatting elements"), and what becomes of it on a page:

| In a browser | In `open.rs` | On the page |
|---|---|---|
| **Reconstruction**: before text and most tags, all in the list that are not open start again | The same, for the first 10,000 | Each is there as a start tag. When its block ends, its end tag is before that of the block, and an end tag takes an element out of the list. So the list of a browser never has one that is not open |
| **Three equal** ("Noah's Ark"): a fourth with the same name and attributes takes the first out of the list | The same. Equal is what is written the same | Can happen, and then the browser's list is only shorter. The end tag of the one that is missing there ends the innermost element, which is that one |
| **Adoption agency**, an end tag `</b>` with a block after its `<b>`: the block moves out of the `<b>`, and gets one of its own. **8 rounds**, then the browser stops, and `<b>` is still open | 8 rounds too. An `<a>` in a link begins again until none is left | Written with tags at the places that are there already: before the block the ends, and behind its start tag the new start. So each end tag finds its element innermost, where a browser needs no round |
| The same: of the elements between the two, only the **3** next to the block go on | The same | The same tags. None is between when a browser reads it |
| **Scope**: `</b>` does nothing across the edge of a cell, a caption, a `button`, a `marquee` | The same | The end tag goes. The element ends at the edge, or with its block |
| A cell, a caption and a `marquee` have a **list of their own**, from a marker, which goes with them | The same. If something around a `marquee` ends it, its marker stays, so for a browser no link is around what follows. On the page the `marquee` has an end tag, and the link would be found. So a link does not start in one that is open, whatever the list says | All in it have ended before |

In three cases a page differs from what a browser makes of the note, because it cannot say that or should not. They are decided, see
"What is decided":

- **A heading directly in a heading**, as in `<h2><i><h2></i>`: on a page the second ends the first, and its end tag would then end one that is
  around it. The `<i>` does not end there.
- **A link in a link**, where a table is between them: `<a><table><a>`. The second tag goes.
- More than 8 blocks in a link: the next link starts all the same behind the first.

The tests check the page for this itself, without a browser: `check_balance` goes through the tags with the rules of the standard for what a start tag ends (`p`, items,
headings, links, buttons, tables and their parts, `option`, `rt`), and none may end anything. That is for every page of the fuzz.

**Who takes a page into a document must not write that document as HTML and read it again.** Browsers put what is in a table but in
no cell before the table, so `<div><h1><table><h1>x` has a heading in a heading after it was read. That tree has no HTML, and
written and read once more it is another one. Read once, as it was written, a page is good.

`crates/notesmith-ofm-browser` has the tests. They look at the tags of each page, and read it with `html5ever`, a parser of browsers, between
other elements that have to come out as they are without it. They also compare it with what that parser makes of the note itself, and but for the
three above both agree. It is a crate of its own because `notesmith-parity`, the judge, has the
same parser, and a change of the library must not change that.

### What is decided

Obsidian lets through more than is good for Notesmith. The maintainer decided the first five of these on **2026-12-26**. Each
is a difference from a capture, and so a class of waivers (#322).

1. **`iframe`: no frames.** The page has a link to the address instead, and the rules for addresses are those of
   other links. Hosts that the user allows could come later. Why: scripts of others would run while a note is
   open, send requests to any other server, in the user's network too, and draw what they like inside the note.
   By ADR 0028 and `access.rs`, not tried in a browser, a page in a frame can no longer read the vault, but
   that rests on Obsidian's `sandbox` **without `allow-same-origin`**: with it, a frame with an address of the
   daemon, such as an HTML file in the vault, would have all rights of the app.
2. **`style`: only properties for text, colour, size and space**, from a list of what is allowed. Nothing that can
   lay an element over others or move it out of the note, and nothing that can load something: no `position`,
   `transform`, `z-index`, `inset`, `content` or `animation`, no negative margins, no `url()`, no `var()`.
   A `line-height`, also behind the `/` in `font`, is only `normal` or a plain number from 1 to 10. With a unit or a `%` it is handed down as a length, so larger text inside would
   hang over its neighbours. Text can have a `padding` with a colour, so the head of the note and the title of an embedded one are laid over the text (`note.css`). Such a title has a class from the app for that, `embed-name`, which a note cannot have. Nothing is cut off there: letters are
   higher than their line in many scripts, also in a heading without a style. A text in place of the bullets of a list has 20 letters at most, by measurements with 10,000 items in WebKit: with 1,500 letters these took 26 seconds in place of 3. A `text-shadow` has four shadows at most, and `text-wrap` no `balance` or `pretty`, for the same reason. A `text-shadow` has no unit that goes by the size of the text,
   as it is handed down as a length too, and `lh` ends at 6, as a line can have 10 `em`. The name of a font can have every letter, and in quotes every sign but `\`, a control character and `;`. It can begin with `-`, such as `-apple-system`.
   The app reads styles again by the same rules (`note-page.ts`), and both have the list in `styles.txt` for their tests. `list-style` and its parts stay, also with a text for the bullet, but without `url()`,
   and so do all functions that are only a colour, such as `color-mix()` and `light-dark()`. A `background` can have up to four gradients, with lengths in them that have the limits of a size, and the app has a limit for a whole page (`limitGradients`), by measurements in WebKit: 40 over one another took half a minute.
   No number has a `-` there either. `tab-size` and `box-sizing` stay. What goes (decided on 2026-12-30), and what each of these did in a browser, is in `docs/obsidian-differences.md`. `+1px` and `1e1px` are read as a browser does, and the limits are for the number that they stand for.
   Decided on 2026-12-30: `columns` and `column-count` stay with a plain number from 1 to 4, and `columns` also with a width beside it, and `object-fit` with its five words.
   The app lets only two elements with columns be in one another, by measurements: browsers lay each out several times with all that is in it, and twelve take Chromium half a minute.
   It also counts what all columns of a page cost (`ColumnCost` in `layout-cost.ts`): over about two seconds they are taken off, in each such element first the inner ones, and the text stays. A table in columns costs much more than text, as WebKit lays out each cell again and again, and columns that would be higher than 20 million pixels go too, as Chromium never ends above 33.5 million.
   Letters that could be moved nearer to the next one, such as `W W W`, made Chromium place all of a line again for each line that it breaks into: 6 KB in columns took it 39 seconds. A page with much of that is shown without kerning (`data-slow-letters`), with its columns. A paragraph that is hard to lay out is parted earlier in columns.
   Which letters are harmless is known for usual styles only. So `lookOf` in `layout-cost.ts` turns the question round: properties are in one of two lists because they were measured, with letters, digits, signs, Arabic and long words, and **what is in neither list counts as slow**. The first list leaves the letters as they are. The second one (fonts, spacing, `text-transform`) makes all letters count as such that move, so the page goes without kerning sooner. All others (`font-variant*`, `direction`, `unicode-bidi`, `hyphens: auto`, `text-shadow`, `white-space: pre-wrap`) count more by the square of the letters that are before one in the paragraph (6 KB of small capitals took 1.5 seconds, 20 KB more than eight, and in blocks of 1,000 letters a quarter of one), so a long paragraph is parted, and with very much of it the inner columns go. A property that the library lets through one day is slow until it is measured. An `!important` of the note would win against the rule in `note.css`, so the app writes `font-kerning: none !important` behind it in the element.
   A style with a comment or a `\` is read as a browser reads it (`declarations.rs`, by CSS Syntax) and written without them, each comment as a space, and then checked by all these rules.
   So a fault there can change a value, but let nothing through. A declaration goes if its text cannot be written plainly: `1\65 3` is a number with the unit `e3`, not `1e3`. Only such a style is written anew, all others stand as the author wrote them.
   The app refuses `\` and comments, as the library writes none.
   Logical names (`margin-inline`, `inline-size`) stay too. Only an image, a sound, a video and a few fields can say how high they are: elsewhere the content would run out, and be over an
   embedded note behind it with its title. A `%` of a size or a space ends at 100, as more of it can be far over 1,000 pixels, and one of the
   size of text at 6000, as 60 `em`. A shadow of text is at most 20 pixels away and as blurred. An underline can have a colour and a kind, but no size, and is not moved.
3. **Names that Notesmith acts on**: `internal-link`, `data-href`, those of the checkbox of a task, and
   whatever else the writer itself writes and the viewer reads. A note's own HTML cannot have them, but `Tag` and `FN-1` stay (#323), because all that reads
   `tag` and `fn-1` is exact about capitals. (A document without a doctype is not, which is what the app cleans a page in, so its code there does not look for classes with a selector.) They are in `CLASSES` and `DATA` in `clean.rs`,
   each with the file of the app that has it, and `names_in_the_sources_of_the_viewer` reads these files. All other
   `class`, `id` and `data-…` stay, and so do `callout` and `data-callout`: a capture has them, and without `data-fold` and
   `callout-title` they are a colour. The viewer still asks for a task by its place in the file, which the
   daemon checks (#325).
4. **Images, sound and video from the web load** as soon as the note is open, as in Obsidian, though it tells
   a server so. Markdown images do the same. A setting could come later, for both at once.
5. **Images with `file:` get no `src`.** Obsidian has an address of its own for them. A page has no business with
   files of the computer. An image of Markdown gets none either (`links/boundary-picture-other-schemes`).

The maintainer decided four more on the same day, each a class of its own too:

6. **`form` goes**, its fields and its text stay. It could send a request with the rights of the app, or take its window
   to another page.
7. **`dialog` goes**, its text stays. Browsers lay an open one over the text.
8. **`rel` is always `noopener nofollow`** on a link, whatever the note says. With `opener` the page that opens could
   steer the window.
9. **An `id` or a `name` that starts with `__`, and `name` on an image, go.** A browser makes them properties of `window`
   and `document`, and the app looks for `window.__TAURI__`.

**For #325**: the library cannot know the styles of the app. A class such as one with `position: fixed` must not
work inside a note, and what is wider than the note must not be shown outside of it (`overflow` or `contain: paint`).

More of the same day:

- **`svg`, `math`, `template`, `noscript`, `xmp` and `plaintext` go with their content.** Why is above, under "How it is made safe".
- **Broken HTML** in three cases is not what a browser makes of the note, by the table under "How it is made safe":
  a heading directly in a heading, a link in a link with a table between them, and more than 8 blocks in a link that is not closed.
- **A value that goes on over a blank line** ended otherwise, `raw-html/malformed-element-attribute-with-blank-line`, as the direction of the `<p>`
  that the writer starts behind the blank line had a quote that ended the value. Since the round of 2026-12-30 (#323) it is as in Obsidian, see
  "A value that goes on behind its block" above.

Decided on **2026-12-27**, all known from trial captures (batch 16, 467 texts that are not in the corpus):

- **A rule for broken HTML**: it may look different from Obsidian wherever that keeps it from affecting anything outside of its place. A new case of
  the rule needs no question, but it goes on the list in `docs/obsidian-differences.md`. What changes valid HTML, or notes without HTML, is still for the
  maintainer to decide. The cases, besides the three above:
  - **A link in a link with a `marquee` between them.** Obsidian keeps both, and the outer one goes on behind the `marquee`. So it is here, but if
    something around the `marquee` ends that, the second tag goes, as with a table. (With a table and no cell, Obsidian puts the inner link before
    the table and ends the outer one there.)
  - **What an embedded note cannot have because of the note around it**, see "Embedded notes". In Obsidian the two never reach each other: each is a page of its
    own, closed at its end, and put in as one finished element. Only in a table without a cell does the embed go before the table, and in a `select` it stays. HTML as
    text cannot say that, a page in parts can (#325). That is what this step has to reach. The rules here stay for the joined text, as in copy-as-HTML.
- **A `select` keeps only `option`, `optgroup` and `hr`**, and the text of all else, also of the note's Markdown: `<select>*x*` has an `x` and no `<em>`. A task
  in it ends it, as its checkbox is an `<input>`. In Obsidian nearly everything stays, also `b`, `div`, `img`, `a`, `button`, `p` and
  `table`, and so does Markdown in it. `<hr>` and `<optgroup>` end an open `option`. `<input>` and a second `<select>` end the `select`, and the second one goes.
  Why not here: browsers read a `select` in two ways, the newer ones as any other element, those with the rules from before 2025 without most tags in it, and
  a page has to be safe for both, as nobody chooses the version of WebKitGTK. In a `select` in a cell, a `<table>` ends the `select` for an older one, and end tags whose
  start it left out before then end what is around it.

**Files of the vault**: the `src` of an image that leads to one gets its address from `Resolver::address`, as an image of
Markdown does, by `links/link-html/tag-picture` and its two neighbours. So it has none if nobody serves the file. That
sounds and videos do the same is a guess, and `srcset` and links stay as they are.

## Obsidian's own syntax

There is no interface for plugins. Each construct is an entry in the ordered lists of what can start
a block or an inline, with its function. **Its place in the list is its precedence**, and comes from
captures. The places below are a first proposal.

| Construct | Where it attaches | Issue |
|---|---|---|
| Frontmatter | before all blocks, only at the start of the file. Its YAML is read for the metadata alone, see "Properties" | #316, #320 |
| Wikilinks, embeds | inline, before links | #316, #318 |
| Callouts | a quote whose first line starts with `[!type]`, decided on the pieces, before the inlines, see "Callouts" | #319 |
| Tasks | the start of an item, on its first line, before its blocks, see "Tasks" | #319 |
| Tags | inline at `#`, after white space or where a text starts, see "Tags" | #320 |
| Block ids | inline at `^`, at the end of a block, and as a block of its own, see "Block ids" | #320 |
| Comments `%%` | a start of a block, after code and before quotes, **and** of an inline, see "Comments" | #321 |
| Math `$$`, `$` | the same, right after comments, see "Maths" | #321 |
| Highlights | inline, like strikethrough, see "Highlights" | #321 |
| Footnotes | `[^a]:` starts a block, after headings with a line below and before definitions, and has blocks in it; `[^a]` is an inline after links, and `^[…]` one before block ids, see "Footnotes" | #321 |

Notesmith's own syntax, configured task statuses and inline fields, is not Obsidian's and stays out.
An adapter finds it in the tree: the statuses from the character of the task, the fields in nodes of
text (#319).

### Tasks

remark-parse 8 has them, but others. By `handwritten/task-list-items`, `interactions/in-tasks`, and captures that come with batch 11 of #309:

- **A box is `[`, one character, `]`, and a space or a tab**, right behind the marker and what belongs to that. The character can be any one of UTF-16, also `]`, a backslash or white space, but not
  an emoji, which has two. Nothing is read in it, neither an escape nor an entity. U+00A0 behind the box does not count, nor does the end of the line. Behind the space there can be nothing.
- **So it wins over a reference**: `[x] a` is a task also with `[x]: b` below. `[x](a)`, `[x][a]` and `[x]: a` are none, because no space follows.
- It is only at the start of an item: not on its second line, in a later paragraph, a quote or the title of a callout, unless there is a list in that.
- **Behind the box a block starts**, whatever it is: a heading, a list, a quote, a fence, a table. So `task_box` in `container.rs` moves the start of the line, and the loop of blocks knows nothing of tasks.
  The character is a node of its own, `TaskMark`, the first child of its item, because #326 changes it in the file.
- **On the page** the checkbox is in the paragraph that the item starts with. Before anything else, or without anything, it is on a line of its own. `data-task` is empty for all white space, and only the
  space is not done. A list is `contains-task-list` if one of its own items is a task.
  What the page does not show counts there, so with `- [ ] [a]: b` it is alone, also if text comes below that.
- **In the metadata** an item has `task`, the character as it is. With `- [ ] - a` the inner item is below the outer one, unlike in `- - a`.

### Callouts

remark-parse 8 has none. By `handwritten/callouts`, `interactions/in-callouts` and `in-callout-titles`, and captures that come with batches 5, 11 and 12 of #309. `callout.rs` has the mark, the kinds and
their icons:

- **A quote is one if its content starts with the mark on its first line**: `[!`, a kind, `]`, at most one `+` or `-`, and then white space, also U+00A0, or the end of the line. Nothing can be before it, not even a second space or a
  comment. So `[!note](a)`, `[!note]a`, `[!note]+-` and `[![[a]]]` are none, and stay what they are in a quote. Which lines a callout has is the rule of quotes, also for those without a `>`. A second mark in it is text.
- **The kind is all up to the first `]`**, but not nothing. Neither an escape nor anything else is read in it. The page has it in lower case, without white space around it, and with one `-` for all white space between two words. Lower case is that of JavaScript, where a sigma ends a word as `ς`. What is behind the first `|` is its metadata, as it stands.
- **The title is the rest of the line, without the first white space, and is read as if it was all of a note.** So nothing in it goes on in the next line, a `# ` starts a heading, and a `- [ ] ` a list with a task. A paragraph there has no element.
  Without a title, or with only white space, the page has the kind, with a space for each `-` and a capital letter, and the direction is on another element. A letter beyond U+FFFF stays small, because
  JavaScript changes half of it. A title that is there but shows nothing, such as `^b`, `[a]: b` or `%% a`, stays empty.
- **The lines below start a new block**: a line of `===` is text, and a table can start. Their paragraphs have a direction, unlike those in a quote.
- **Without anything below but empty lines** there is no element for the content, and no arrow to fold it. What the page does not show is something. With `-` it is closed at first.
- In the metadata it is a section, `callout`, if it is one of the outermost blocks. An id at the end of its title or of its content names it, and its headings are none of the note.

In the tree a callout has its kind, its metadata, its title and its content as nodes, each if it is there. The loop of `blocks` reads the title and the content one after the other, as `Open::Callout`, so a callout in a title takes no stack.

### Embeds

By `links/embed-…`, `interactions/…/embed--…`, `commonmark/images` and trial captures, which are outputs of Obsidian for texts that the corpus does not have. `html/embed.rs` writes them, and
`part.rs` finds the part of a note.

- **`![[…]]` is read like a wikilink with a `!`**, and has the same parts. `![text](address)` is one too if the address is in the vault. `![[]]` is text. A picture whose address has a wrong `%` is one too, with the address as it is written, unlike a link.
- **The metadata** has the link, all of the source with the `!`, and as its text the alias with the size, or else the link with ` > ` for each `#`. They count
  as resolved or unresolved like links, also in comments.
- **What is shown hangs on the end of the name of the file that was found**, in any case. Pictures, sounds and films have their element, and others a card with an icon and the name.
  A canvas has its name without the end. A PDF is an empty element, because its viewer is not ours, see the README of `notesmith-parity`.
- **The element around it** has the link as `src`, as it is in the metadata, and the text as `alt`. The size is what is after the last `|` of the alias, or all of it: digits, or two times digits with an `x`, with spaces beside each or without. They are numbers as in JavaScript, so `030` is 30.
  If there is nothing else, the text is the link, without ` > `. A zero is no size, but the other number still is one. `![[30]]` has a size too, because the link is its text. A picture has the text and the size a second time, all others only there.
  An empty alias is an empty `alt`, but `![](a)` has none.
- **What is not there** says so. A name whose only `.` is its first character, such as `.png`, has no end, and one of only digits, as in `v 2.5`, counts as none (#323). Without an end, with a space in it, with `.md` or `.canvas` it is a file that can be created, and else one that could not be found. A file whose name has no end, such as `Makefile`, is never found, also not by a link.
- **The address** from which a page loads a file is not in the note. `Resolver::address` gives it, so a caller such as the daemon decides who serves the files, and says with `None` that nobody does.
  Then the element has no `src`. The library escapes the address, and does nothing else to it. `html::encoded` encodes a path for it. A film gets `#t=0.001` at its end, for its first picture.
- **Each embed asks for its file**, which for `Files` takes as long as its link and a little more. The page has a limit on its length, and no other one is needed: a card of 9 bytes makes 600.

**As one text, a page is not what a browser reads.** An embed is in a paragraph, and a card has a `div`. Obsidian puts them together in the document itself. A browser that reads the same as text ends the
paragraph at the first `div`. So the library gives the page only in parts, see below. Until 2026-12-31 there was `html::write` too, with all in one text. HTML of a note
around or in an embedded one then lost elements at the border between the two, and nobody needed it any more (#327).

A base (`.base`) has a card, where Obsidian has a table with a toolbar (`embed-files/other-base`). **That is decided** (2026-12-26), as a difference that stays: the table is a feature of its own. For the same reason a block of code with `base` or `query` is shown as code (2026-12-27).

**Embedded notes**, by `embed-notes`, `embed-sections`, `embed-blocks`, `embed-cycles` and trial captures:

- **Each is a page of its own within the element**: its footnotes are at its end, with other ids for each embed, its links start at its folder, and nothing that it defines or leaves open is known outside, nor the other way round.
  Its title is the name of the file, and empty if the link has a `#`. With nothing but a table it has the direction of a page of that.
- **A part is a page of only its text.** From `#a#b`, each name is looked for behind the heading before and at a deeper level, but not only below it, and the last one counts, up to the next heading of its level or above. Only headings in no quote and no list count. Names are
  the same if their words are, in any case. Punctuation is between words, but not `-`, `'` and `_`, nor signs like `«` and `–`. `#^a` is the first item with that id, wherever other blocks with it are, and if there is none the last block (#323). An item has all that is in it, and is a list of its own, but an id on an item in a quote is that of the whole quote, also in the metadata.
  **It has all of its first line, from the first character that is no space on** (#323): of `- - b ^a` it has both lists, and of `- a` with `  > - b ^a` below it has the quote too. An id in a footnote shows nothing. Behind a heading, `^a` is the name of a heading.
- **What is not there shows the whole note**, and so does an empty name.
- **Five notes can be in one another.** What the fifth embeds is a card, also a picture. Nothing else ends notes that embed themselves, so a note with 10 embeds of itself would have 100,000 of them on its page, and one with 100 ten thousand million.

- **HTML in one ends with it** (#322). Its content is cleaned on its own, with the folder of that note, and is a part of its own. So neither it nor the note around it can end or change the other.
  Each byte of a content that has to be cleaned takes 64 of the budget. If its page gets too long, it has a card, like every other one that does not fit.

**A page in parts** (`html::write_parts`, `html/parts.rs`, #325) has each embedded note and each card by itself, for the app, which puts them together in the document as Obsidian does (`viewer-switch.md`). Copying as HTML starts from it too (`copy-as-html.md`).

- **Each embed with a `div` in it is a part**: notes, and the cards of files, canvases, bases and notes that do not fit. A card has no content, all of it is the frame. Pictures, sounds, films, the empty element of a PDF and the text about a missing file can be in a paragraph, so they stay on the page.
- **On the page there is only the `<span>`** of a part, empty and with `data-ns-part="{key} {number}"`. A `<span>` ends nothing around it. A part has the name of its file, its frame, which is the title and the boxes, and its content. The number is that in the list, and higher than that of the part that has the `<span>`.
- **Each content is cleaned as if it was the only page.** No reader sees two of them in one text. The frame has nothing of a note but the title, which is escaped.
- **Each part has exactly one place.** The cleaner can take a `<span>` away, as in a `<select>` or an unclosed `<textarea>`. Then the part goes too with all in it, and the numbers have no gap. What it cost stays paid.
- **Checkboxes of the note itself** have `data-ns-mark="{key} {place}"`, the place of the character in the box in bytes. One in a footnote that is in both lists is there twice. Those of embedded notes have none, as they are in other files.
- **A note can write neither.** From its HTML every attribute goes whose name starts with `data-ns-`, in every part. The key is another one for each page and chosen by the caller, so an attribute without it is not of the writer.
- **The writer's own attributes are not in the text that is cleaned** (#323). Beside the page, `Html` has a list of the places where they belong, and the cleaner writes each with the tag of the writer that it belongs to. A tag, a value or a `<textarea>` of the note that is still open there takes that tag, but no attribute and no key, and nothing has to tell a mark from a text that looks like one. So the page is the same with and without them.
- **The limits are those of one page**, for all parts together, with frames and names. There are at most `MOST_PARTS`, 5,000 with the first, because each costs the app a call of its own cleaner. Without that there were up to 200,001 in `examples/vault.rs`. A note or a card after that has only the icon and the name in its `<span>`, without a `div`, and stays on the page.
- **With nothing but a table**, the frame has the direction of the first letter in it, also if that is in a note within it.
- **A part is what its note is alone**, but for the numbers and the ids of footnotes. `tests/parts.rs` has that for random notes, and `clean/parts.rs` with HTML in them.
- **So a browser reads each part as the tree that its tags say.** That holds for all notes of the corpus of parity, and for random ones with any Markdown and HTML that is valid. A table with text beside its cells, for example, is read as another tree. `clean/parts.rs` of `notesmith-ofm-browser` tests it.

**Our limits come before that**, and Obsidian has none that is known. All embedded notes of a page share them. What does not fit has a card with its name, as if it was too deep, and never half of a note. The page is as if it had not been tried. If it takes more work than there is, none is left for others, and those around it do not fit either.

| | |
|---|---|
| Work | `MOST_WORK`, 2³⁰: the steps of the parser, 64 for each node, 2 for each byte of the page, 1,024 for each question. Enough for about 20 MiB of ordinary notes |
| Output | half of `Options::most_html`, so that the note itself still has room. After the first that does not fit there, none is tried, or each would be |
| Memory | 64 MiB of text and the nodes of one note for all that are open in one another, at most five. The most that was found is 269 MiB, with a page of a million empty footnotes; the test allows 300 |
| Stack | the writer calls itself for a note in a note, five times. A test does that with 64 KiB |

`examples/vault.rs` has the worst that was found: the slowest pages take some 3 seconds. They have 100,000 embeds of one large note, or of different ones among 500,000 files.
A caller has to have the texts at hand, as `Resolver::text` can be asked for the same one again and again.

What no capture says, with texts that would. `Harbour` has the headings `# Boats`, `## Paint`, `# Cranes`, `## Rope`, `## Paint`:

| Here | Text |
|---|---|
| A name of no words is none | `![[Harbour#:#Boats]]` |
| ASCII punctuation is between words, but for `-`, `'` and `_` | headings `it's 2.5` and `a, b (c) + d/e = "f"!`: `![[Signs#it's 2 5]]` `![[Signs#a b c d e f]]`; heading `a - b`: `![[Signs#a b]]` |
| A table alone has the direction of its first letter | only a table with `1`, `א` and `a` in its first row; with `a` and `א` |
| Numbers from 10³⁰⁹ on are `Infinity` | `![[b.png\|9…9]]` with 310 nines |

### The adapter

`notesmith_vault::syntax` finds tasks, inline fields, links, tags and blocks in the tree. The parser knows nothing of the first two: which character means what is a setting, and `[key:: value]` is only text for Obsidian. **`parse_note` has its tasks from it** since the switch of #325, and with that the index, the lists and toggling.
Since #326 it has its links, tags, blocks and all fields from it too, see "Links, tags and blocks" below. How tasks were found before, `task_changes/before.rs` keeps for comparing:

| | Before | With the tree |
|---|---|---|
| A task | a line with white space, `- [`, one character, `] ` | what is one in Obsidian: any marker, also in quotes and footnotes, and several on a line |
| Not one | a line that touches code, also if only its text has `code` in it | what is in code, HTML, a comment or maths, or goes on with the text above, or has other white space than spaces and tabs before its marker, such as a no-break space. An emoji is no status |
| Its status | the default map. An unknown character is open, a capital letter as the small one. `[task_statuses]` in `vault.toml` comes on top, from the caller | the same from any map, which the caller gives |
| Its text | the rest of the line without its fields, with one space for all white space. Dates, priorities and tags stay in it | the same, up to the next task on that line |
| Fields | `[key:: value]` in a line, not in code. In a task the last with a key counts | the same, but not if the `[` is that of a link, a definition, a footnote or an escape, nor in maths or in a tag of HTML inside a text |
| Nesting | none | the innermost task around it |
| Place | the line, counted from the end of the properties | the line, and the character in the box in bytes, from the start of the file |
| Its hash | that of the line | the same |

- **Fields in comments, `%%` and `<!-- -->`, and in blocks of HTML count**, as today, though a page does not show them. People hide them there. **A block of HTML is one piece of text here**, so a field in an attribute counts in `<div title="[a:: b]">`, as today, and not in a tag inside a text, such as `c <i title="[a:: b]">`. That is chosen: nobody loses a field, and it needs no second reader of HTML.
- **What a task is, one function says** (`marks` in `syntax.rs`). **That a task is what Obsidian takes for one is decided**, in both directions: numbered ones, those with `*` or `+`, in quotes, and with code in their text are some, and what has an emoji in its box, or is in a comment, HTML or maths, is none. Statuses and inline fields stay Notesmith's own.
- `tests/syntax.rs` compares both on all notes of the repository and on random ones. Every difference has to have one of twelve reasons.
- **To change a task**, `mark_of` takes its place, the hash of its line and how many tasks of the note have such a line (`alike`), and says which byte to replace, or that this task is not there any more. A number or a quote before the box is no trouble.
- **What that guarantees:** at this byte is the box of a task, its line has the same text, and there are as many tasks with such a line as before. Without the number, a task would be taken for the one below it with the same text as soon as its own line is deleted. **Whenever all three are so, two tasks cannot be told apart**, however the note came to that. Another line with the same text can have come to its place, or the text of its own line can have moved by one box: in `- [ ] - [ ] - [ ] `, without the first six bytes and with `- [ ] ` at the end, the second task is where the first was. It also refuses if only another task like it was added or removed. Then the caller has to read the note again. A hash of the whole note would see all of that, but refuse after each change anywhere.

For #325:

- `[task_statuses]` of `vault.toml` has to be read and given to the adapter. `CONTEXT.md` promises it.
- Toggling has to go by `mark_of`. The page and the request have to carry **all three from the same `extract`**: where the box starts (`mark.start`), the hash of the line, and `alike`. If it refuses, nothing is written, and the page is loaded again. **After each toggle the page needs new ones too**: the hash of that line is another one, and `alike` of all tasks that were like it. The one of today knows only `- [ ] ` and refuses the other tasks that the page shows.

For the release note of the switch in #325:

- More tasks are in lists and counts: numbered ones, those with `*` or `+`, in quotes and callouts, and those with code in their text. Fewer are there from comments, HTML and maths, and those with an emoji as their status, or with a no-break space before the marker.
- `line_number` counts from the start of the file. In notes with properties it was too small. The number of a row, `id`, is another one, as it is made of the path, the place of the box and the hash.
- `[[a:: b]]` and `\[a:: b]` are no fields of a task any more, and its text keeps them. Since #326 that holds for the whole note.

#### Links, tags and blocks

The first step of #326. `syntax::references` takes from `metadata::extract` what Obsidian has: which links lead into the vault, what they name, tags and ids. From the tree it takes the rest: what kind of link it is, the text to show, and links to elsewhere, which Obsidian's metadata lack.

- **All places in a `Note` count from the start of the file**, by the same rule for lines as tasks (a CR alone ends one). `count_from_body` moves them for the editor, which has only the text below the properties.
- `Link::target` is the link as Obsidian has it, so decoded and without a `\` before a `|`. Of a link to a part of a note it is only the note. Of an embed it is all, and the index leaves the part out of `target_path`.
- `Note::blocks` were all lines of the note. Nobody used them. Now they are the blocks with an id.
- **Refusal.** `links_unknown` of a `Note` says why nobody knows. The library can refuse the metadata alone, for links in links, and then the tasks are known. The index keeps the reason in a column, so that statistics and the panel can say it.
- The tree of a note is read unless it has none of `[`, `#` and `^`. Without one of these there is nothing to find.
- `index_changes` compares both ways for the user, as `task_changes` does. A link is the same one if it ends at the same place, because `[a [b](c)` began at the first bracket before. A tag counts once in a note. `tests/syntax.rs` sees to it that each difference has a reason, on all notes of the repository and on random ones, and that the numbers add up.

#### Properties in the index

The second step of #326, `properties.rs` in `notesmith-vault`:

- **Where they end** is what `notesmith_ofm::frontmatter` says, for the index and for all that writes. It reads the lines up to the last fence and no tree, by the same two functions as the tree. So there is an answer for a note that is refused. The body stays the exact end of the file, on which searching relies.
- **They are read alone**: the note up to its last fence is a note of its own. So the properties of a note are known even if its text is too large.
- The values are the library's. `1.0` is `1`. Only a whole number beyond 2^53, which JavaScript rounds, stays as it is written, because the index is searched for it, such as a long id, difference 30.
- **Tags** by `metadata::property_tags`, from a vault of 94 notes, for which the public API of Obsidian 1.16.2 was asked (`parseFrontMatterTags`, and the list of all tags of the vault). A key `tags` in any case counts and `tag` does not. There is no split at a comma or a space: `a, b` is one text and no tag. The list of all tags has only those that could be one in a text.
- **Links** that are all of a text are those of `metadata::extract`. For others `metadata::wikilinks_in` finds each `[[link]]` in a text, difference 29. For `[[a]] [[b]]` Obsidian has one link with the name `a]] [[b`; here there are two.
- **There is one reader.** `Properties::of_note` gives the properties, tags and links of a note, and `parse_note` has the same in the `Note`. The index, lists, filing and the memory tools ask one of them, and a list asks the index. `Frontmatter` has no `tags()` any more, which had its own rules.
  `crates/notesmith-cli/tests/one_answer.rs` asks all of them for the same notes. Prompts, skills and templates in the folders of the app and of a vault are no notes. They have formats of their own, and stay with `serde_yaml`.
- **What changes properties does not write them anew.** `property_edit.rs` takes the places of the properties from the library and replaces the bytes of those that change. Of a list, `list_edit.rs` keeps each item that stays. Then the note is read again, and if anything else changed with it, nothing is saved. `serde_yaml` only writes new values. Links in properties are changed by `link_rewrite.rs`, see below.

#### Where links lead, in the index

The third step of #326, `resolve.rs` in `notesmith-index`:

- **The rules are those of `Files`**, so the index, the reading view and Obsidian agree. A link leads to one note, and no longer counts for all notes with the name. If no file fits, the title counts, difference 31.
- **The answer stands beside each link** (`resolved_path`), because SQL cannot have the rules. It depends on all other notes: a new one can take over the links of another. But a link can only lead to a note whose name, or the end of whose title, is its own last part. So the index keeps
  this part of links, names and titles in one form (`name_key`, `title_key`). After a change it asks again for the links in the changed notes, and for those with the name or title of a note that came, went or got another title. `Files` is only made of the notes with that name, which gives the same answer as all.
  `after_each_change_the_links_are_those_of_a_new_index` compares this with a new index after each of many random changes.
- **Files that are no notes** count, because `[[chart.png]]` and `![a](chart.png)` lead to the picture, and only without it to a note `chart.png.md` or to one with this title. So the index has the paths of all files that a link can lead to (`other_files`), from the same look at the disk as the notes. The watcher keeps them as it keeps the notes: single files that came or went, whole folders, and everything that it missed. A change asks again only for the links with the name. `is_to_other` says that a link leads to such a file, but not to which, since nobody asks.
- **The editor** resolves links by its list of notes. Each note in that list has the files that are like it (`other_files` in the answer of `GET /notes`), mostly none. If one comes or goes, `file.changed` is sent, and the app asks for the list again. The note itself is not announced: its text is the same, and hooks would run.
- **An open page** that embeds such a file is loaded again when one with its name comes or goes. The event `file.changed` names the files. The app does not conclude it from the list of notes: that is there only after some time or not at all, and says nothing of most files.
- **Names that only the disk tells apart**, such as two forms of `ü`, are one name for Obsidian. Then it is the file that is written as the library does (form C, no U+00A0), or else the first by the alphabet: the same in the index, the reading view and the editor, whatever the order in which the files came.
- `links_lead_to_the_notes_that_obsidian_says` in `notesmith-parity` compares where the links of the captures lead with `resolvedLinks`.
- **The app** has the rules once more, in `wikilink-resolver.ts`, because the editor marks links at each key. Both read the same cases, `test-fixtures/link-resolution`.

#### Links after a note or folder moved

The last step of #326, `link_rewrite.rs` in `notesmith-vault`. One rule for renaming and moving, of notes and of folders: **what a link led to before is what it leads to afterwards.**

- **Which links.** Two `Files`, with the names before and after, say where a link led and leads. Only one whose note has another name, or that would lead elsewhere now, is changed. So a link to another note can change too, if the renamed one now has its name. A link by title is never changed. If it leads to another note now, because two have the title and the paths decide, or because a file now has that name (difference 31), its note is named. The index has the titles, and hears of a change a moment later; no note is read for them.
  Files are told apart by their real paths, as two names can be the same but for the form of an accent.
- **Which notes.** Parsing 10,000 notes takes about five seconds. So a note that did not move is only parsed if it has all words of an old or a new name, or of a title that another note has now, or something like `%41` that could be one. With more than 20 such names, as in a large folder, all are parsed. The choice may only leave out what cannot change: a note with any percent code or entity, a `\` in its properties, or one of the two signs that have `k` or `i` for a small letter is always parsed.
- **Which bytes.** `link_places` of the library has the place of the name alone, without heading, text and size. So code, formulas, HTML and what is behind a `\` cannot change, because the tree has no link there. The name gets the form of the link: with or without `.md`, and in an address with `%20`. `LinkPlace::parts` has the places between each `/`, which can also be `&sol;` or `\/`. Folders that are the same before and after keep their bytes.
  The new name behind the old folder is tried first, then the whole path without `.md`, then with it. The first that leads there is taken.
- **Properties** are not written anew (difference 32). `file_links_in` says which links a text has, to the index and to this. `Places` goes once over the text of a value and over its bytes, with quotation marks, escapes and line endings, and so knows where each character is. If the two do not fit, the note is left alone.
- **The result is read again** before it is saved. It has to have the same links, and all else in the properties has to be the same. Otherwise the note stays as it is and is named in the answer. Each new link is judged by where it leads there, as the index reads it. In `[x](100%/b%20c.md)` in a property, for one, the wrong `%` makes `%20` stand for itself, and another file can have that name. A link that does not lead where it should stays, the others are updated, and the note is named.
- **Each note is written as a whole**, by a second file that takes the place of the first, and only if it still has the text that was read. If not, the new text is read, up to five times. The file is moved before any link changes. So if the program ends half way, some links have the old name, but no note is lost or half written.
- **One rename at a time.** Each waits until the links of the one before are written. Two at once could write a link to where the other one has just taken the note away. There is one queue for all vaults, as two can have the same files: through a link on the disk, or as one is in the other. So a drive that hangs during a rename holds up other renames, but nothing else. If the vault is removed or replaced before a rename begins to work with the files, the answer is 404. After that, the rename ends in the folder where it began, also if it still waits for the lock of a file; the index, the events and the hooks of a vault that then has the name get nothing from it.
- **The files are those of the index**, also those that a symbolic link puts into the vault. Such a link is never replaced by a file. The note is changed where it is, and its links are checked from each place that it has: `./` leads elsewhere from there. What is outside of the vault is not read for this, only by the index as before. The index has its links, and it is named if one of them leads elsewhere now.
  Before the move, `links_on_disk` tells where each symbolic link leads. Afterwards, one can lead nowhere or to another file, or to a file for the first time. Such a link counts as a file that is gone or new, and notes with links through it are named.

### Tags

remark-parse 8 has none. By the captures in `handwritten/tags` and `interactions/beside-text`:

- **A `#` starts one after white space, and where a text starts**: at the start of a block, a cell, emphasis or
  the text of a link, and behind anything that is no text. So `#one#two` are two, `[x]#urgent` has one because `[x]`
  is a reference, and `[#tag]` has one. After a letter, a digit, an emoji or any punctuation there is none. An escape
  or an entity is no `#`, and an entity before it is text.
- **It goes on** to white space, to ASCII punctuation other than `-`, `_` and `/`, to General Punctuation,
  U+2000 to U+206F, and to Supplemental Punctuation, U+2E00 to U+2E7F, of which five characters are captured. That has the zero width joiner, so an emoji of several ends after the first (`tags/unicode-emoji-tags`),
  but not `。` and `、`. It takes a `_` that would start or end emphasis, unless the tag is in that emphasis.
- **Digits of ASCII alone are none**: `#2024`, `#000`. With anything else they are, also `#12/34` and `#١٢٣`.
- A link around a tag ends where the tag starts, as with a link in a link. The page and the metadata have the tag as the note
  has it, in its case and its Unicode form. Tags in properties are not in `tags`.
- **In maths and in code there is none.** In a paragraph that starts with `[ ] ` and a fence and is in no item, that fence is text and hides no tag.
- A highlight ends a tag, and a tag can be right behind the `==` that starts one.

### Highlights

remark-parse 8 has none. By `handwritten/highlights` and `interactions/in-highlights`, and by captures that come with batch 10 of
#309, 97 of them for this:

- **`==` starts one if neither white space nor another `==` is right behind it**, and the next `==` with no white space before it ends
  it. So the last three of `====a==` start it, with `=a` in it. White space is that of JavaScript, U+00A0 too. An entity is none.
- **Nothing is looked over for the end**: not code, links, maths or comments, and no backslash. A backslash before the first `=` hides
  only that one.
- **What starts first counts.** An emphasis, a link, code, maths, a comment or a tag of HTML that starts before keeps its marks.
- What is in it is read on its own: an address without markers ends there. It goes on over line endings, but not over the end of its block, its cell or
  what else it is in.
- **A sign of a colour right behind the first `==` gives the highlight that colour** and goes from the page (#323): `==🔴a==` is `<mark data-highlight="red">a</mark>`. Signs are 🔴🟠🟡🟢🔵🟣 and 🟥🟧🟨🟩🟦🟪, for red,
  orange, yellow, green, blue and purple. By 119 captures that are not in the corpus yet; 42 other signs do nothing. Only that one character goes: a space, a second sign or U+FE0F behind it stays. The sign
  counts when the end is looked for, so `==🔴 ==` is no highlight, and `==🔴==` is an empty one. As an entity, behind a backslash or another mark, or in a `<mark>` it is text. The metadata have the source: a heading keeps
  the sign, and a tag can be right behind it.
- `Dollars` and `highlight` in `inline.rs` keep the next end that they found, so none is looked for twice.

### Block ids

remark-parse 8 has none either. By `handwritten/block-ids`, and by captures that come with batches 5 to 8 of #309:

- **`^` and letters, digits and `-` of ASCII, at the end of a paragraph, a heading, a cell, or anything in them**: emphasis, the text of a link,
  a comment. Text can follow behind that. White space, a line ending, the start of what it is in, or the end of another node, such as code, `[1]` or a link, has to be before the `^` (#323), and nothing may follow, not even
  a space. What is before it stays on the page, also the line break.
- **It names the innermost item that it is in, or else the outermost block.** So below a list, where the line belongs
  to the last item, it names that item, and below a quote it names the quote. In a cell, or behind the last `|` of a row, it names the table.
- **Alone in a paragraph, without white space before it, it names the block before**, whether or not a blank line is between them. But if the line below
  is not empty and has only white space, be it one space, it is a paragraph like any other: an empty one, which it names itself (#323). What it names can also be the frontmatter.
  That paragraph is then no section and not on the page. Without a block before it, it is text, but at the start of an item, a quote or a cell it is an id of that, and there is no paragraph.
- **Behind white space it is in a paragraph of its own**, which it names, and which has that white space. In an item, the indentation of the item is none. With more it is in such a paragraph, and names the item.
- In a list in the definition of a footnote, it names that definition, as in a quote (#323), but if the definition is in an item, that item.
- The metadata of the library has one id for each block, as in Obsidian: the last of a section, but the first of an item. Two blocks can have the same, whatever its case: the last one counts in `blocks`, by
  `block-ids/malformed-duplicate`.
- **At the end of a comment it is right before the last `%%`**, not behind a line ending. In one that is not closed it is where the comment ends, so there is none if a line ending of the note, or of the item, follows, or in a quote another line with `>`.
  At the end of something in the comment there is one all the same, as in `%%~~^a~~` and `%%[b ^a](c)` with a line ending behind them (#323).

### Comments

remark-parse 8 has none. By the captures in `comments/`, `in-comments/` and `across-blocks/`, and by some that come with batch 5 of #309:

- **Blocks come first, and a comment never goes on from one block to the next.** There are two kinds, and the line where one starts
  says which it is. So no pass before the blocks is needed.
- **A block of its own** starts with a line that has `%%` first and no other `%`, not even one. Text can follow. It is tried where a block starts, and it
  interrupts a paragraph, a table and a list, and a quote too. A line that is indented by four is code, or goes on with its paragraph.
- **It ends right behind the next `%%`**, wherever that is: over blank lines, in code, at the end of a heading. Without one it has all of the container that it is in. In the metadata
  it is a section, `comment`.
- **A block can start in the middle of a line**, right behind that `%%`: a heading, a list, a quote, or a paragraph, which keeps the space before it. For
  this, `comment` in `block.rs` leaves the line in the list of pieces, with a later start. So the next block is read like any other, in the same container, and its place is exact.
  If nothing is left, the line is done, and nothing counts as blank.
- **In a text it is `%%…%%` on one line**: in a paragraph, a heading, a cell, a link or emphasis. It is an inline like these, so what starts first counts, and nothing in it goes on over its end.
  With a line ending in between, both marks are text. `%%%%` is an empty one.
- **What is in it, of either kind, is one content with inlines**, also over blank lines. So it is in the tree. The page leaves it out, and the metadata has
  its links, embeds, tags and ids. Headings, items, tasks and definitions are none there, because no blocks are read in it. An `<a ` in it switches links off.
- **Beyond the limit of inlines in one another it is hidden all the same**, but nothing in it is read. Quotes beyond theirs are text, so a `%%` behind their marks opens no block.
- **After a line break it is the next node**, so the white space after it stays. Only the line break is captured, by a note of batch 5.

### Maths

remark-parse 8 has none. By the captures in `math/`, `beside-text/` and the `in-…/` sets, and by some that come with batches 5 and 7 to 9 of #309.
So `tools/ofm-compare` does not compare a note that has two `$` anywhere, and the tests and the captures are all there is for them:

- **It is a block or an inline by the same rule as a comment**, with `$$`: a line that has the mark first, behind at most three spaces but no tab, and no other `$` behind it opens a block. The mark can be longer, `$$$`, and then it takes as many to end it, or more. So `$$x$$` alone in its line is in a
  paragraph. The first of the two counts, by `math/boundary-block-comment-across-the-end` and `comments/boundary-open-math-block-within`.
- **A block ends only at the end of a line**, unlike a comment: at the next such mark with nothing but spaces after it. Text can be before it. With text or a tab after it, it is
  a part of the maths, which then often has all of the note, the quote or the item. That is what Obsidian does. Without an end it does the same.
- **It needs a line ending behind the line that opens it**, one that belongs to the same block. So a `$$ a` that is all of a callout's title is text, and so is a `$$` in an item with only blank lines below, which are not part of that. An open `%%` needs none.
- **The line ending behind `$$…$$` in a text goes**, by `obsidian-sandbox/Benches/Bicycle stand`, and with it the white space between them, but not that at the start of the next line, nor a line ending behind the emphasis that it is in, `*$$x$$*` (#323).
- **After a `<br>`, `$$ x$$` loses its white space at the start**, if it is the next node itself and not in emphasis (#323).
- **It interrupts** a paragraph and a table, and it ends a quote. But below a line of a list it stays in the item, also without any indentation, and so does what follows it.
- **Its LaTeX** is what is between the marks, without the spaces after the first one or before the second, and without the line endings next to them. Tabs stay. Each further line loses as many spaces as there are before the first mark, or all if it has fewer.
  **But a line below an empty one is taken as it is** (#323): it keeps its spaces, and the line ending before it stays even if nothing else is on the line. If it is empty too, the one below it is like any other again.
  So `$$`, an empty line, `$$` is one line ending, two empty lines are one as well, and three are three. A line with spaces or a tab is not empty.
- **The end** is a line whose first `$` starts a mark that is long enough, with nothing but spaces behind it. So `a$b $$` does not end it, and `x $$` does. U+00A0 is the six characters `&nbsp;` in the LaTeX, for which MathJax has an error.
- **In a text there are two kinds.** `$…$` has no space or tab next to its marks, but it can have a line ending there. It has no digit after the second one. `$$…$$` can have spaces there, and be empty.
  `\$` ends neither, but `\\$` does. A `$$` without an end is a `$` as text, and one behind it that can start maths.
  Neither has to be apart from letters. Both can go over a line ending, but not over the end of what they are in, such as emphasis, a link or a cell.
- **Nothing is read in it**, neither links nor tags nor ids. As an inline, it has the place of code: what starts first counts.
- **So prices can be maths**: `$5 #a to $10, or US$3 and 4$` is. That is what Obsidian shows, and no place to be better than it.
- **The page has the LaTeX as text**, in `span.math-inline`, `span.math-block` or `div.math-block`, and the text of a link in the metadata has it without its marks. Whoever shows the page draws it, as with
  diagrams. The library has no engine for it, and does not say whether it is right. The page also has the class `is-loaded`, which Obsidian adds after drawing, because the page of the
  captures is compared as it is. For #325: whoever draws it must not take that for done.

### Footnotes

remark-parse 8 can read some, but differs, and it is not what these rules are from. They are from `handwritten/footnotes` and `interactions/in-footnotes`.

**What there is:**

- **A label** goes from `[^` to the first `]`, also behind a backslash. It has at least one character, and no space, tab or line ending. U+00A0 can be in it, and so can `[`, `*` and a backtick.
  Labels are compared in lower case, not without case: `ß` is not `SS`.
- **`[^a]` is a reference**, whether or not there is something for it, `Document::footnote` knows. A link counts before it, a reference to a link after it. `![^a]` is a `!` and a reference. `[a][^b]` leads nowhere, also if there is a definition of `a` or of `^b`, but `[^a][^b]` is two references.
- **`[^a]:` starts a definition**, up to three spaces in, and has blocks. It interrupts no paragraph, nor is it one if a line of `=` or `-` below makes it a heading.
  A line that opens a comment goes on with a definition, but not if the line below makes a heading or a table of it (#323): of `[^1]: a`, `%%`, `---` the comment is a block of its own, with the last line in it. Of two with the same
  label **the last counts**, unlike with links. It can be in a quote, an item, or another definition.
- **What goes on with a definition:** right below one of its lines, any line that could not end a paragraph, even behind a heading or code. So a list, a quote, a fence or HTML ends it if it is not further in, and so do a table,
  a definition and a heading with a line below. A comment does not. Behind a blank line, or if nothing at all is behind the `:`, not even a space, a line has to be four columns in.
  Four columns are taken off each line. Blank lines at the end are not in it. **Blank is only what those four columns take away** (#323): with a fifth space the line belongs to the definition, and one of U+00A0 is a text like any other.
  That a table starts is not seen if the line has only one `|`, at its start, behind spaces or not.
- **A `!` before `[^` starts no reference to an image** (#323): `![^a][b]` is a `!`, a reference to the footnote `a` and a link. `![^a](b)` is an image.
- **`^[…]` is a footnote with its text in place.** Pairs of brackets count, a backslash hides one, and code is looked over. Links, maths and comments are not. A backtick without an end hides all that is behind it. If it is none, its `[` can start a link: ``^[`](b)`` (#323).
  What is in it is read on its own. All brackets of a block are read at once, and again if one starts in what was code then, eight times at most.

**On the page** they are in a list below everything else, in the order in which they are first referred to:

- That counts references in comments and in definitions, also those in definitions that nothing leads to. What nothing leads to has no number, and a reference that leads nowhere has its label as it is written, `[^A]`, but in lower case and without white space around it in `data-footref` (#323).
  `footnote.rs` finds the numbers in one walk, for the page and for the metadata.
- Each has links back to all of its references, in its last paragraph, if it ends with one. Code that ends a definition and has no closing fence gets one more line ending, if the note has one there, by `in-footnotes/code-block--unclosed-after-blank-line` and `boundary-note-definition-fence-not-indented`.
- **What is in one with its text in place has a second list**, with other elements. The first list and the numbers know nothing of it.
  All by batch 15 of #309 and the captures of #323: a reference there goes by its label, in lower case in the ids, and as it is written on the page, whether or not it has a definition. One that has a definition is in the second list, and of two with the same label the **first** is taken there.
  A `^[…]` in a `^[…]` has as its label the next number, from 1, that no definition has as its label. The list is in the order in which they first come.
  **If a reference before it has that number as its label**, and no definition has, the `^[…]` is in the list at the place of that reference as well, and has two links back each time (#323): `^[[^1]^[a]]`. What is in it gets other numbers the second time.
  In ids, the label has no white space at its end, so `[^a]` with U+00A0 behind the `a` has the id `fnref-a`. The link back to it still has `%C2%A0`.
  In a definition of the second list the references are as usual, so its ids can be there twice.
  A definition that is in both has the links of the first list in the second one too, and then one more with `↩`, however often it is referred to in there, by five captures that are not in the corpus yet.
  Behind a list or code, each of the first stands on a line of its own and the last in a paragraph.
  **If one footnote of the second list has more than one part, all in the list have lines of their own, and their texts are paragraphs** (#323). A block that is not shown is a part, such as a comment or `[b]: c`,
  and so are links back that no paragraph can take: those of the first list together, and the last. So `[^1]:` alone has one part, and two if the text refers to it as well.
  Only what the first list refers to is in the second: a `^[…]` in there gets the next number, and leads nowhere (`large-inputs/boundary-nested-inline-footnotes-300`).
- The ids end with 16 hexadecimal digits, which Obsidian draws for each page. Here they are an option. **For #325: whoever shows several pages at once must give each another number**, or links lead to the footnotes of
  another page. The ids of the second list have none, not in Obsidian either.
- In a link, a reference ends that link, like another link in it, and also the `sup` around itself.

**In the metadata** `footnotes` has all definitions, and those with their text in place, of which the position is the text alone. Their name is `[inline` and the number, less one. `footnoteRefs` has the references. An empty `^[]`
is a reference without a name. What is in one with its text in place is in neither. There are two empty lines above the list on the page, and one less if nothing else is shown (#323).
If the page has a list, two empty sections come last, `text` and `element`, on the line below the last block, with the offset of its end. An id alone below that block counts as the last one there. An id in a
footnote on the page names its definition and the second of these, and the footnote that is last in the list wins.

### Properties

The YAML between the fences, read by `src/yaml.rs` when the metadata is asked for, not with the note. `src/properties.rs` has the values.
By the captures in `handwritten/properties`, `handwritten/frontmatter` and `links/link-properties`:

- **Values are those of YAML 1.2.** `yes`, `on`, `1_000`, dates and times are texts, `010` is 10, `0x1F` is 31, and -0 stays that.
- **A mistake anywhere, or a key that is there twice, and the note has no properties.** So it is if the YAML is empty, a list or one text.
  A no-break space is no white space, and a tab does not indent.
- **A byte order mark at the start is not in them** (#323), and a `---` right behind it starts the document instead of ending the properties. Only blank lines and comments can be before that line, each also behind a mark. Behind the `---` there can be a comment, an anchor, a tag
  or a value, but no key without brackets: `---` and a mark, `--- {a: 1}` is one, and `--- a: 1` is malformed.
- **Keys are in the order of a JavaScript object:** whole numbers first, from the lowest, and then the others as they stand.
- **`frontmatterLinks` has a text only if all of it is a link** to the vault, in double brackets or of Markdown, and no embed. The key is the path to it, as in
  `a.b.0`. **They are not read like a note** (#323): `[[…]]` is one whatever is in it, also `]] [[`. `[text](address title)` has as its text all up to the first `](` with which it is a link, as it is written, and nothing is an escape or an entity.
  The address is in `<…>`, or has no white space and no `"`, and brackets in it need no pairs. The title is one word, or a text in quotes or in `(…)`. One that leads out of the vault does not count, and a wrong `%` stays as it is. They count in `resolvedLinks` and `unresolvedLinks` like those of the note.

**The rest follows the public npm package `yaml` 2.9.1**: anchors, aliases, tags, `>`, `|+`, texts of several lines, and keys that are not
texts. If a lone CR ends a line, which the package does not do, it gives what Obsidian does on all 120 notes of the corpus with frontmatter, and in the 163 captures of batches 6 to 8 of #309 that are about YAML, but for what is named below. The oddities
of the package are there too, so they are rules here:

- `x: [1, 2]: y`, and a line further in that starts with `:`, have a second key with an empty name.
- `? a` with a list below has only the key, and the list is dropped.
- Of a `|+` or `>+` that has nothing but one line of spaces, a line ending is left (#323). With an empty line in its place there is none.
- An unclosed text whose last character is an escaped quote ends there: `a: "b\"`, and `a: 'two / empty: ''`.
- **An entry starts anew behind a blank line or a comment**, but not if there is nothing in the value before it. Then a key in brackets is malformed. And a `?` that has a `:` behind it is dropped: below `a: 1` and a blank line, `? : b` is `{"": "b"}`, and else `{"{ : b }": null}`.
  Comments that are further in than the key belong to the entry before, by `properties/comment-one-in-then-list-key`, and so does one that is as far in as a list or a mapping in that entry, with all that follows.
  In a mapping that is further in, a key in brackets is malformed behind any value. Of all this, one capture has the comment and one the `?`.
- Behind the `|` of a key with a `?`, a word that starts with `*`, `&`, `!` or a quote is dropped with its line, if that is the last or the `:` is right below (`properties/malformed-yaml-explicit-key-block-text-with-star`).
- Behind a `...` there can be lines that start with `%`, which are for a next document. Only `%YAML` and `%TAG` have to be right.
- A tab alone on the line below a key without a value is malformed, if it is no further in than the key and another key of the same mapping follows. So is a last line of white space, below blank lines and comments too, if its tab is no further in than the key. That is by the package, and no capture has it.
- A comment without a space, `#b`, or one right behind the first tab of its line, between a key and its text lets that go on as far out as the comment is, where the tab has no width. With more white space behind the tab it does not, by the package. So `a: / #b / __c / d: 1` is malformed, and with `# b` it is not. Obsidian does the same, by `properties/malformed-yaml-comment-touching-below-key` and its neighbours.
  Any comment that is right below an empty line, at the start of its line, does so too: `a:`, an empty line, `# b`, `  c`, `d: 1`, by a capture that is not in the corpus yet. With a CRLF it does not, by the package.
- An alias counts: a hundred of one anchor are too many, and one in an anchor counts for each alias of that. So does an empty value, but not a list or a mapping without any text in it, such as `[]`.
- **Comments in brackets in such a key** (#323), all by captures that are not in the corpus yet:
  - One behind the last part of its line is behind the `,` then: `[a # n`, `, b]` is `a, # n`. But one behind a pair such as `a: b` in a list belongs to the pair, which has lines for it: `{`, `a: b # n`, `},`.
  - So does one behind a pair without a value, also on a later line. One below a pair that has a value is behind the `,` or, if it is the last of the list, dropped. In a mapping it is dropped too.
  - One behind an anchor or a tag without a value is behind that.
- A key that is a list or a mapping is written out as `[ a, b ]`, with its anchors and tags, its numbers as they stand, and in lines if it is wider than 80, or has comments or blank lines, which it keeps.
  Its long texts are broken at spaces, and in double quotes also in a word, with a `\` at the end of the line. `title: {{…}}` with a long template is such a key.
  A text in it with blank lines keeps them (#323), if it is not in double quotes: `{{a`, blank, `b}}` is `{`, `a`, blank, `b`, `}`. But a key in it that has a value, or comes after one that has, is `"a\nb"`. Known: such a key has a line for each bracket, so one of about 300 lists in one another is longer than all names may be, and the properties are refused as too large.

The package was run, and **its source was not read**. `tools/ofm-compare` compares it on the corpus and on random YAML, and allows no difference but these, by name:

- In the name of a key that is a list or a mapping, a comment is in another place if there are two behind one part, or if it is on its own line further in, below a list or an empty value.
  Two more by captures (#323): `? {&x # n`, `: 1}` has `&x : # n` and `1` below in Obsidian, and `&x : 1` here. `? [&x # n`, `, c]` is malformed in Obsidian, and a key here.
  And of `? [a: # n`, `# m`, `, b]` Obsidian has both comments on lines of their own below `a:`. Here the second is missing.
  And in double quotes, a line ending is written as `\n`. The package has a blank line for it if the text is longer than 40.
- In such a name that is 20 or more lists deep, the package writes `undefined` into texts in double quotes. That is a mistake of it which no note needs.
- What is dropped after a key with a `?` is not looked at, but for whether it is a mapping, because a `:` below that is dropped with it. So a mistake in it is none. The package sees some.
  But what is right behind a key in quotes or a key of lines, as in `? "a" b`, is malformed. The package drops it.
- A tab can be before a `:` without a key if enough spaces are before the tab: `a: 1`, and ` `, a tab and `: c` below. Here that is malformed.
- An anchor or a tag takes room from the first line of a text also if it is before a list around that text, or before an item to its left, by a capture that is not in the corpus yet. In a mapping, one before a key does so in the value. But a long key without a value behind such a key is not broken by the package, and is here.
- The tags `!!set`, `!!omap`, `!!binary` and `!!timestamp` do nothing here, as in Obsidian. Half a surrogate pair is U+FFFD, as Rust has none. Obsidian has the half.
- A value that has an alias for itself, as in `a: &x [*x]`, is malformed. The package gives a list that contains itself, and Obsidian never indexes that note.
- Lists and mappings can be 511 deep. The package has 1,000 and not 2,000. **Obsidian has no fixed limit**: it depends on what it read before, and looks like a stack that is used up. By captures it always
  has 300 and never 1,000, and alone in a vault 386 in brackets and 456 on lines. So no fixture should be between these two. Ours is a number, because nothing here calls itself. It is far below what a serializer that does call itself can take.

On random characters, a few texts in a million differ otherwise, such as `a: | :`, which has an empty text and an empty key there. **So a seed can fail without a new mistake.** Below such a comment at the start of its line, `|` takes the next key here, as in `a:`, `#b`, `  |`, `d: 1`, and the package says that it is malformed. Of 200,000 texts, seed 9 had two: `#-#`, `?`, `- >`, `  :   `, and `? :`, `- a{:`, `  'a`, `:`. All are about a `?` with nothing or a `:` behind it, and no note needs them.

On changed properties of the corpus, seven to nine texts in 20,000 differ. The tool does not know these by name, so it fails with many texts. No capture has them:

- A mapping in brackets that starts with one, as in `{{b}` and `}: a` below, can be a key if only the last bracket is on another line. Here that is malformed.
- `a: |+` with spaces alone on the last line is a line ending in the package, and an empty text here.
- `title: &a` with `  &b : text` below is an error in the package. Here the key is nothing: `{"title":{"":"text"}}`.
- `? [!!str [x]]` has `undefined` in its name in the package, and `[ !!str [ x ] ]` here.
- A `?` with nothing behind it in the name of a key, as in `? [?` and `]` below, has a line for itself and a blank one before it in the package, and is `[ { ? } ]` here.
- Most of the others have a mistake in what is dropped after a key with a `?`, where the reason above does not match the text.

**Budgets**, in `yaml::BUDGET`: 2²⁰ steps and 64 more for each byte, 2²⁰ values, fewer than 512 lists and mappings in one another, 100,000 values that
aliases stand for, 1 MiB for the names of keys that are not texts, and a limit for the texts of links, which repeat the names of all keys around them. Beyond them a note has no properties, as with malformed YAML, and all
else of it counts. Only a lack of memory refuses the metadata. Nothing calls itself.

**Why no crate.** In December 2026 `saphyr-parser` 0.4.1, `granit-parser` 3.1.1, `yaml-rust2` 0.13.2 and `serde_yaml` 0.9.34 were compared with a prototype. The first
two agreed with all captures too, but on random texts they differed from the package two to three times as often, among others because they take lone CRs for line endings, as Obsidian does by batch 6, and tabs for
indentation. Their worst case took nearly three times as long. None allocates fallibly, the
first three have calls that can panic, and `serde_yaml` is archived. The prototype had a quadratic mistake that they did not,
a block text after many blank lines, which is now in `tests/common/yaml.rs`.

## What is slow or unsafe in remark-parse 8

`spikes/parser-bakeoff/run.sh reference-slow` measures it: version 8.0.3 with `commonmark: true` on
Node 22, the best of two runs, here on a busy machine. Only the growth means something. Those
without a time are from reading the source.

| What it does | Shown by | Instead |
|---|---|---|
| At each `_` in search of the end, it trims all of the text before it, from every start again (`tokenize/emphasis.js`) | `_a ` repeated: 0.8 s for 1.5 KB, 5.4 s for 3 KB, 42 s for 6 KB. **Cubic** | tables, no strings |
| Searches the end from every `*`, `[`, `~~`, `<` again, to the end of the paragraph | `![a `: 0.7 s, 2.3 s, 9.8 s for 8, 16, 32 KB. `<a@`: 0.4 s, 1.4 s, 5.5 s for 6, 12, 24 KB | the same tables |
| Parses the inside of each inline again as a text of its own | nested emphasis | one pass, with limits |
| After each inline, asks for the next place of all twelve kinds, by searching the rest (`tokenize/text.js`) | from reading | one step for each character, with a table of what ends a text |
| The search for a mail address calls itself for each `@` (`locate/email.js`) | 10,000 times `@ `: **exceeds the stack** | a loop, from one `@` to the next |
| Calls the parser again for each quote and list | 5,000 nested quotes: **exceeds the stack** | a list of work, and the limit |
| Copies all lines of a list for each line that it adds (`tokenize/list.js`) | one item with lazy lines: 0.4 s, 1.4 s, 5.2 s for 8, 16, 32 KB | ranges of lines |
| Each level looks at all lines again | 16 KB of lazy lines below 50 quotes: 4.7 s, below one: 0.6 s | the same, but with a limit on the levels |
| Looks for the `]` of a definition and for the `\|` of a table in the rest of the note, across blank lines | from reading | once for each line, while the lines are split |
| Reads HTML with regular expressions, compiled again for each block that it tries | from reading | a scanner by hand |
| Looks for blank lines and trims with regular expressions that start again at each space | from reading | the first and last character of each line, found once |
| Knows positions as line and column, and corrects them by the indentation it removed, which tabs and merged texts can break | from reading | spans in pieces of the file |
| Raises an error when no rule matches, or when a rule takes what is not there | from reading | paragraph and text always match; the tree has no way to fail |

## Rules worth knowing

Found by reading and confirmed by the same command. They are remark-parse 8's, **not yet
Obsidian's**: look for a case in the corpus before relying on one.

- **`<a ` switches links off until the next `</a>` in running text**. The tag has to be complete,
  with a space after the `a`, in upper or lower case. A tab does not count. It holds across
  paragraphs and lists, to the end of the note. An `</a>` on a line of its own does not switch them
  on again. A port that parses each paragraph alone loses this. If Obsidian does it too, the state
  has to go along from block to block.
- A run of backticks without an end gives up one backtick and tries again: ` ``foo` ` is a backtick
  and code. Obsidian shares it, by `commonmark/code-spans/cd4c3284ad`.
- A backslash does not protect `~~`.
- If a note ends right after a fence and its language, the spaces at its end count as part of what
  is after the fence. The port drops them, because nothing shows them.
- Entities from old HTML count without `;`: `&copy 1`. This one Obsidian shares, by
  `commonmark/entity-and-numeric-character-references/e745966d02`. Numbers do too, `&#65`, and so does the
  start of a name: `&notit;` is `¬it;`. In an address each needs its `;`, so `?a&copy=b` stays, but the
  text on the page is `?a©=b`.
- After a fence, and in what comes with links, escapes are read before entities. So `\&amp;` is an entity
  there, and in a text it is not. **Obsidian does not do this** after a fence, by a capture that is not in the
  corpus yet, and neither does the port. That it is the same with links is a guess.
- References find their definitions without regard to case, but only by `toLowerCase`. **In Obsidian** `[ẞ]` finds
  `[ss]:`, by `links/unicode-link-label-in-other-case`, and in the port.
- 97 of its names of entities are not in HTML: they lack the last letter, such as `&cop;` and `&no;`. For
  `&par;`, `&ord;`, `&ecir;` and `&ocir;` it has the character of `&para;` and so on. **Obsidian has the names of
  HTML**, by another such capture, and so has the port: `tools/ofm-entities/names.mjs`.
- An `&` that starts no entity repeats the entity before it in the same piece of text: `&copy; &!` is
  `© ©!`, and `<x://a?b&amp;c&d>` leads to `x://a?b&c&`. **Obsidian does not do this**, by a third one, and
  neither does the port.
- The label of a definition may contain a blank line.
- An indented line after a quote is code and ends the quote. After a paragraph it goes on.
- A line with a tab and nothing else does not end a paragraph, and one with spaces does.
- A comment in running text may not contain `--`, start with `>` or `->`, or end with `-`. Obsidian
  shares it, by `commonmark/raw-html/eec99f6108` and `ac8da9c499`. A comment that is a block ends at
  any `-->`.
- `<?…?>` in running text stays on one line. `<!A …>` and `<![CDATA[…]]>` may go on.

Where it is already known to differ from Obsidian, on 8 of the 553 visible notes of the
specifications: frontmatter and wikilinks, which it does not know (two notes each), labels that only
match by case folding (`[ẞ]` and `[SS]`), `foo&#10;&#10;bar`, a `<textarea>` in HTML, and a table
whose second line does not start with `|`, as its first does.

## Pull requests

As ADR 0026 asks, the library comes alone first, then its adapter with its known failures. After
that each change of the parser is one pull request, and the promotion of what it fixed another.
Promotions are not listed. Lines are without tests, which will be about as many again.

### #316, wikilinks end to end

| | Pull request | Lines |
|---|---|---|
| 1 | **Foundation.** The crate with its lints and `THIRD-PARTY.md`. Lines and pieces, the tree, the limit on nesting, the budgets, the counters of steps and of memory with their tests, random notes. The entry in `[workspace.dependencies]` too: a change of the root `Cargo.toml` would void the guard's exception for step 4. Paragraphs, blank lines, text, and where frontmatter ends | 700–1,000 |
| 2 | **Code.** Escapes, fenced and indented code, code spans with the first look-ahead table | 500–700 |
| 3 | **Output.** The writer, the metadata and the resolver for what there is by then | 600–900 |
| 4 | **Adapter** `ofm` in `notesmith-parity`, and `known-failures/ofm.txt`. Nothing else, or the guard refuses it. From here on it is scored beside `current` | 150–250 |
| 5 | **Wikilinks** with alias and heading, in HTML and metadata | 300–500 |

1 to 3 come before the adapter, so nothing scores them. Their tests are in the crate, with
expectations that are taken from captures. Each of them already needs the counter of steps and the
random notes to pass.

### #317, in parts

Each is a branch and a review of its own, on top of the one before.

| | Part | Why there | What was provisional and goes |
|---|---|---|---|
| 1 | Headings, lines across the page | they need nothing else, are scored at once, and lists, quotes and paragraphs have to know where they start | |
| 2 | Quotes and lists | most of what fails has one, and all that comes later has to work inside of them | `starts_container` |
| 3 | Finding raw HTML, and addresses in `<…>` | the last that can interrupt a paragraph or a quote. `<a ` also switches links off. What a `<` starts is either of the two, so they come together | |
| 4 | Entities | small, and links need them for their address | |
| 5 | Emphasis, strong, strikethrough | the first inlines with others inside, so the limits come here, first without links | that code always wins |
| 6 | Links, images, references, definitions | need the limits, entities, and HTML | `Around::has_bracket`, which is gone |
| 7 | Addresses without markers | only where links are not switched off | `Around::is_highlight`, which is gone |
| 8 | Tables | the content of a cell needs all inlines | `Around::is_table`, which is gone |

### #321, in parts

Each is a branch and a review of its own, on top of the one before. **The order is that in which the most provisional rules go**, and
so maths comes before highlights: one rule hid the blocks of comments and of maths, and half of it would else go on through two more parts.

| | Part | What is provisional and goes |
|---|---|---|
| 1 | Comments, see above | half of `hides` in `block.rs`, and `Around::cuts` and `percent`, which are gone |
| 2 | Maths, see above | the other half, `is_in_maths`, with the exceptions for hidden lines in `block` and `paragraph`, and `Around::start_maths`, which are gone. `starts_code_after_box` was for tasks, and is gone with #319 |
| 3 | Highlights, see above | `Around` as a whole, with `is_highlight` and `next_end`, and `Known::cut`, which are gone |
| 4 | Footnotes, see above | that they were text, which is gone |

### #319, in parts

| | Part | What is provisional and goes |
|---|---|---|
| 1 | Tasks, see above | `starts_code_after_box`, which is gone |
| 2 | Callouts, see above | that they were quotes with their mark as text, which is gone |

Notesmith's adapter, with its statuses and inline fields, is in use for tasks, see "The adapter".

### #318, in parts

| | Part | What is provisional and goes |
|---|---|---|
| 1 | Embeds in the tree and in the metadata, and all files but notes on the page, see above | |
| 2 | Notes, and their sections and blocks, within one budget | what a browser makes of a block in a paragraph, together with #322 |

### After it

| Issue | Pull requests | Lines |
|---|---|---|
| #317 | headings, rules and quotes · lists · emphasis, strong, strikethrough, line breaks, entities · links, images, references, definitions · addresses without markers · tables · **finding raw HTML**, blocks and inlines, without making it safe | 2,100–3,000 |
| #318 | embeds and their nesting · sizes and media | 500–900 |
| #319 | callouts · tasks · Notesmith's adapter | 400–700 |
| #320 | tags · block ids · YAML and links in properties | 400–700 |
| #321 | comments · highlights · math · footnotes | 500–800 |
| #322 | making raw HTML safe, on what the tree has | 300–600 |
| #325–#327 | the switch, with links that follow `data-href`, and `notesmith licenses` before the first release with the library | not estimated |

In all **6,500 to 10,000 lines**, about 4,000 to 6,000 of them the parser, besides a generated table
of 2,125 entities and the tests. For comparison: remark-parse 8 has 3,529 lines of code, without its
packages and any syntax of Obsidian's. The prototype has about 1,540, and the writer of the
bake-off, which lacks callouts, footnotes and embeds, about 610. The estimates are judgement from
these, not measurements. Lists and the look-ahead for links are the likeliest to grow.

## Different from Obsidian on purpose

All that are approved are in `docs/obsidian-differences.md`, each with its reason. This one is about the parser alone:

- **Places right below the title of a callout that is in something else**, such as a quote, an item or another callout (number 14 there, and batch 15 of #309, cause 8). **Decided on 2026-12-26 by the maintainer.**
  - *The difference:* in `>>[!a] a` with `[[l]]` on the line below, which goes on with that paragraph, Obsidian's metadata has places that are too far at the front, or
    below zero, such as `offset: -1`. Here the metadata has the true ones, as the tree does. The page is the same but for one attribute: Obsidian cuts the
    `data-heading` of a heading there out of the note by those places. `1. >[!n] a` with `># bbbbbbbbbbbb` below has `1. >[!n] a`, a line ending and `># bb`
    in it, and here the text of the heading.
  - *Why:* those places lead to the wrong text or to none, so nothing can use them, and whoever changed a link by them would damage the note.

## Open

These need captures, not opinions. **Someone who does not work on the parser writes the notes**,
because parser authors do not add cases to the corpus. The first column is what the port does until
then.

| remark-parse 8, or a guess | Question, with a text that shows it |
|---|---|
| By the order in the note | Which number has a footnote that is first referred to in a definition above the text? `[^1]: a[^2]`, a blank line, `[^2]: b`, a blank line, `c[^1]` |

| `dir="auto"`, and nothing else that a callout has | `<div class="callout" data-callout="note"><div class="callout-title">a</div></div>` |
| These stay | Elements that no capture has: `<h3>a</h3><h6>b</h6>`; `<em>a</em> <cite>b</cite> <time datetime="2026-01-01">c</time>`; `<fieldset disabled><legend>a</legend><label for="b">c</label></fieldset>`; `<table><caption>a</caption><colgroup><col span="2"></colgroup><tfoot><tr><td colspan="2">b</td></tr></tfoot></table>`; `<menu><li>a</li></menu><nav>b</nav>` |
| These go | Attributes that no capture has: `<b role="note" aria-hidden="true" aria-label="a">b</b>`; `<video poster="https://example.com/a.png" autoplay playsinline></video>`; `<img src="https://example.com/a.png" loading="lazy" usemap="#b">`; `<td>` with `axis`; `<b itemprop="a" translate="no" spellcheck="false">c</b>` |
| A sound and a video have the address of a file as an image does, `srcset` does not | `<audio src="a.mp3" controls></audio>` `<video controls><source src="a.mp4"></video>` `<img srcset="b.png 2x">`, with such files |
| Fields for text | `<input type="file">`, `<input type="image" src="https://example.com/a.png">`, `<input type="password">` |

What wins where Obsidian's own syntax meets the rest, `%%`, `$` and `==` against emphasis, code,
links and tables, is for #314.

And one for the maintainer: the repository says that it is under the MIT licence, but has no file
with its text.
