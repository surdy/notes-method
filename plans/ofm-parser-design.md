# Design of the Obsidian Parser, `notesmith-ofm`

How the parser decided in [ADR 0027](../docs/adr/0027-own-parser-from-remark-parse-8.md) is laid
out, what it takes from remark-parse 8 and what it does differently, and in which pull requests it
comes. The ADR has the rules, this the plan. **None of it is built yet.** Sizes are estimates and
names are proposals. Whoever does the work changes this file when they find something better,
and works only from the committed corpus.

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
pub fn parse(source: &str) -> Document;                                      // cannot fail
pub mod html     { pub fn write(note: &Document, options: &Options, resolver: &dyn Resolver) -> String; }
pub mod metadata { pub fn extract(note: &Document) -> Metadata; }
pub trait Resolver { /* what a link points to; what an embedded note contains */ }
pub const THIRD_PARTY: &str = include_str!("../THIRD-PARTY.md");
```

- **Strict line breaks** are an option of the writer. The tree is the same for both.
- **Metadata** has the shape of Obsidian's cache, but positions in bytes. Lines, columns and UTF-16
  offsets are made by whoever needs them, such as the adapter in `notesmith-parity`.
- **Dependencies**: none for the parser, except one for YAML once #320 needs it.

## The tree

- Nodes are in one vector and refer to each other by index: parent, first child, next sibling.
  Walking and dropping a tree then needs no recursion.
- **Each node has a span**, a range of bytes of the file, with its markers. Parts that somebody will
  want to change have a span of their own: the target, heading and alias of a wikilink, the address
  of a link, the character of a task. #326 rewrites links with these.
- Text is a node for each run that stands in the file as it is. An escape, an entity and a line
  ending are nodes of their own, so a position inside a text is always exact. The writer puts them
  together.
- `[a]` and `[a][b]` are nodes whether or not `b` is defined, as in remark-parse 8. The writer
  decides what becomes of them, so definitions need no pass before the inlines.
- Raw HTML is a node with its text. The parser does not say whether it is safe.

## Blocks

remark-parse 8 takes blocks from the outside in. A quote or a list first collects all of its lines,
then strips its markers, and what is left is parsed as a text of its own. Which line belongs to a
list, when a lazy line ends a quote, and what makes a list loose follow from this order. **We keep
the order and replace the means:**

- Everything it strips, it strips from the start of lines, and it never adds a character. So the
  content of a block is a **list of pieces of the file**, one for each line, and no text is copied
  or put together. Every position is exact for free.
- Containers wait in a list of work to do instead of calling the parser again.
- Each line is looked at once per level of nesting. With a limit on nesting, that is linear.
- What can start a block, and what can interrupt a paragraph, a list or a quote, are ordered lists,
  as there. The first character of the line rules most of them out.

**The limit on nesting** is 100 to begin with. Deeper markers are text. The number is a guess: what
Obsidian does with deep notes has not been captured (see [Open](#open)).

## Inlines

The content of a leaf block is copied once into a buffer, with a map from there to the file. The
parser goes through it from left to right. At each character that can start something, it asks where
that ends. If it does, the content is parsed next, with that end as its limit. If not, the character
is text.

**Looking ahead** is answered from tables, which are built in one pass over the buffer when they are
first needed:

| Question | Table |
|---|---|
| Where do `*`, `**`, `_`, `__` close? | next deciding marker, next pair, next single, end of the run, next character that is no white space. This exists as a [proof of concept](../spikes/parser-bakeoff/look-ahead/poc.rs) |
| Where do `~~`, `==`, `%%`, `$` and `$$` close? | next pair or single that can close |
| Which `]` belongs to this `[`, which `)` to this `(`? | the partner of each, from one pass with a stack. remark-parse 8 counts brackets in code too, which makes this possible |
| Where does this run of backticks close? | next run of the same length |
| Where does this tag, comment or instruction end? | next `>`, `-->`, `?>`, `]]>` and quote, and a scanner by hand for attributes |

An answer behind the limit counts as no answer. There are two traps:

- **Whether a character is escaped depends on where the search starts.** In `www.a.bc/\* foo*` the
  address ends after the backslash, so the `*` behind it opens emphasis. A table of escaped
  characters for the whole paragraph gets this wrong.
- **Limits cut runs.** A run of markers can go across the limit, and then counts as a shorter one.

So each table gets a test that compares it with the rule written out literally, on random texts and
on all short texts of the characters that matter, as the proof of concept has it.

## Obsidian's own syntax

There is no interface for plugins. Each construct is an entry in the ordered lists of what can start
a block or an inline, with its function. **Its place in the list is its precedence**, and comes from
captures. The places below are a first proposal.

| Construct | Where it attaches | Issue |
|---|---|---|
| Frontmatter | before all blocks, only at the start of the file. #316 finds where it ends, #320 reads it | #316, #320 |
| Wikilinks, embeds | inline, before links | #316, #318 |
| Callouts | a quote whose first line starts with `[!type]`, decided on the pieces, before the inlines | #319 |
| Tasks | the start of an item, with any character | #319 |
| Tags | inline at `#`, depending on the character before it | #320 |
| Block ids | the end of a leaf block's content, cut off before the inlines | #320 |
| Comments `%%` | a start of a block **and** of an inline, as they can go across blank lines | #321 |
| Math `$$`, `$` | the same | #321 |
| Highlights | inline, like strikethrough | #321 |
| Footnotes | `[^a]:` starts a block, like a definition; `[^a]` and `^[…]` are inlines | #321 |

Notesmith's own syntax, configured task statuses and inline fields, is not Obsidian's and stays out.
An adapter finds it in the tree: the statuses from the character of the task, the fields in nodes of
text (#319).

## What is slow or unsafe in remark-parse 8

`spikes/parser-bakeoff/run.sh reference-slow` measures it: version 8.0.3 with `commonmark: true` on
Node 22, the best of two runs, here on a busy machine. Only the growth means something. Those
without a time are from reading the source.

| What it does | Shown by | Instead |
|---|---|---|
| At each `_` in search of the end, it trims all of the text before it, from every start again (`tokenize/emphasis.js`) | `_a ` repeated: 0.8 s for 1.5 KB, 5.4 s for 3 KB, 42 s for 6 KB. **Cubic** | tables, no strings |
| Searches the end from every `*`, `[`, `~~`, `<` again, to the end of the paragraph | `![a `: 0.7 s, 2.3 s, 9.8 s for 8, 16, 32 KB. `<a@`: 0.4 s, 1.4 s, 5.5 s for 6, 12, 24 KB | the same tables |
| Parses the inside of each inline again as a text of its own | nested emphasis | one pass, with limits |
| After each inline, asks for the next place of all twelve kinds, by searching the rest (`tokenize/text.js`) | from reading | one table: which bytes can start something |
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
Obsidian's**: look for a case in the corpus before porting one, and add it if there is none.

- **`<a ` switches links off until the next `</a>` in running text**, across paragraphs and lists,
  to the end of the note. An `</a>` on a line of its own does not switch them on again. A port that
  parses each paragraph alone loses this. If Obsidian does it too, the state has to go along from
  block to block.
- A run of backticks without an end gives up one backtick and tries again: ` ``foo` ` is a backtick
  and code.
- A backslash does not protect `~~`.
- Entities from old HTML count without `;`: `&copy 1`. This one Obsidian shares, by
  `commonmark/entity-and-numeric-character-references/e745966d02`.
- The label of a definition may contain a blank line.
- An indented line after a quote is code and ends the quote. After a paragraph it goes on.

Where it is already known to differ from Obsidian, on 8 of the 553 visible notes of the
specifications: frontmatter and wikilinks, which it does not know (two notes each), labels that only
match by case folding (`[ẞ]` and `[SS]`), `foo&#10;&#10;bar`, a `<textarea>` in HTML, and a table
whose second line does not start with `|`.

## Pull requests

As ADR 0026 asks, the library comes alone first, then its adapter with its known failures. After
that each change of the parser is one pull request, and the promotion of what it fixed another.
Promotions are not listed. Lines are without tests, which will be about as many again.

### #316, wikilinks end to end

| | Pull request | Lines |
|---|---|---|
| 1 | **Foundation.** The crate with its lints and `THIRD-PARTY.md`. Lines and pieces, the tree, the limit on nesting, the counter of steps with its tests, random notes. Paragraphs, blank lines, text, and where frontmatter ends | 700–1,000 |
| 2 | **Code.** Escapes, fenced and indented code, code spans with the first look-ahead table | 500–700 |
| 3 | **Output.** The writer, the metadata and the resolver for what there is by then | 600–900 |
| 4 | **Adapter** `ofm` in `notesmith-parity`, and `known-failures/ofm.txt`. Nothing else, or the guard refuses it. From here on it is scored beside `current` | 150–250 |
| 5 | **Wikilinks** with alias and heading, in HTML and metadata | 300–500 |

1 to 3 come before the adapter, so nothing scores them. Their tests are in the crate, with
expectations that are taken from captures. Each of them already needs the counter of steps and the
random notes to pass.

### After it

| Issue | Pull requests | Lines |
|---|---|---|
| #317 | headings, rules and quotes · lists · emphasis, strong, strikethrough, line breaks, entities · links, images, references, definitions · addresses without markers · tables · **finding raw HTML**, blocks and inlines, without making it safe | 2,100–3,000 |
| #318 | embeds and their nesting · links to blocks, resolving · sizes and media | 500–900 |
| #319 | callouts · tasks · Notesmith's adapter | 400–700 |
| #320 | tags · block ids · YAML and links in properties | 400–700 |
| #321 | comments · highlights · math · footnotes | 500–800 |
| #322 | making raw HTML safe, on what the tree has | 300–600 |
| #325–#327 | the switch, and `notesmith licenses` before the first release with the library | not estimated |

In all **6,500 to 10,000 lines**, about 4,000 to 6,000 of them the parser, besides a generated table
of 2,222 entities and the tests. For comparison: remark-parse 8 has 3,529 lines of code, without its
packages and any syntax of Obsidian's. The prototype has about 1,540, and the writer of the
bake-off, which lacks callouts, footnotes and embeds, about 610. The estimates are judgement from
these, not measurements. Lists and the look-ahead for links are the likeliest to grow.

## Open

Each needs a capture, not an opinion:

- What does Obsidian do with 100, 1,000 and 10,000 nested quotes, lists and emphases? This settles
  the limit.
- Does `<a ` switch links off for the rest of the note?
- What wins where Obsidian's own syntax meets the rest: `%%`, `$` and `==` against emphasis, code,
  links and tables? #314 captures such pairs.

And one for the maintainer: the repository says that it is under the MIT licence, but has no file
with its text.
