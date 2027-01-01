# Copy as HTML on `notesmith-ofm`, and the end of the old paths (#327)

A plan, written at `2f9b68bc`. Only step 1 is being built. What the library does is in [`ofm-parser-design.md`](ofm-parser-design.md), and the
switch of the reading view in [`viewer-switch.md`](viewer-switch.md).

## Who still reads or writes Markdown in the old way

| Who | What it needs | When it can go |
|---|---|---|
| **Copy as HTML, CLI** (`cli/src/commands/copy_html.rs`): `render_to_html_with_inline_styles`, `strip_frontmatter`; reads the vault itself, without the daemon, and ignores `strict_line_breaks` | a page for other programs, with embedded notes | **step 1** |
| **Copy as HTML, app** (`commands.ts` → `GET …/copy/{path}`, before `…/html/{path}?inline_styles=true` → `noteDocument` in `safe-html.ts`) | the same page | **step 1**; the route and its parameter stay |
| **Previous reading view**: `GET …/html/{path}`, `render_to_html_with_tasks`, `unique_task_hashes`, `NoteViewer.svelte`, `showNote`, the old boxes of the editor, toggling by `task_hash` | the setting | **after the user has tried the new view** and says so |
| `notesmith-html` itself (comrak, 10 regular expressions, `guarded.rs`, five test files) | the previous view, and the candidate `current` of `notesmith-parity` | after the setting, and after the judge no longer needs `current` |
| `vault/src/index_changes/before.rs`, `task_changes/before.rs`: copies of the old rules, for `notesmith vault index-changes` and `task-changes` | to say what a switch changes in a vault | when the user no longer needs the two commands |
| `indexer.rs:614-649`: links in properties by a regular expression | the library's properties | **#326 PR 3** |
| Which note a link leads to, in the index and its views | `Files` of the library | **#326 PR 3** |
| `vault/src/wikilink_rewrite.rs` and `parser.rs::find_code_block_ranges`: renaming | places of links from the tree | **#326 PR 4**; the second also needs `before.rs` to be gone |
| Live Preview (`ofm-decorations.ts`, `live-preview.ts`) | – | stays, the issue leaves the live editor out |
| Chat (`agent/markdown.ts`) | – | stays: messages of an agent, not notes |

**MCP, agents, templates, routing, search:** none of them renders. MCP and agents give out the Markdown as it is, and what they know of links and tasks comes from the index, which reads by the library.
`extract_frontmatter` splits off properties to read or change them, and is no Markdown. It belongs to #326 as far as anything does.

## A copied page, now and then

| | Now | With step 1 |
|---|---|---|
| Styles | a `<style>` in the head, with variables, `color-mix` and `::before`; mail and word processors drop much of it | in the `style` of each element, plain values only; no class is left |
| Tasks | an `<input>`; other statuses as text | ☐ or ☑ as text, as mail drops fields |
| Callouts | a box without an icon in most programs | a box with its colour and title; a folded one is open, because nothing can open it there |
| Code | a box, without colours | the same; no button for copying |
| Formulas, Mermaid | `$a$` as text; the source as code | the LaTeX, or the source, as code |
| Links to notes | `<a href="Name">`, which leads nowhere | the text, without a link |
| Links to places in the note | lead nowhere | the text; those of footnotes work |
| Other links | as written | `http`, `https`, `mailto`, `tel`, `sms`; of any other only the text, also those that are not surely to another computer (`html/host.rs`) |
| Pictures from the vault | broken | in the page as `data:`, or their name *(decision A)* |
| Pictures from the web | load | load *(decision B)* |
| Embedded notes | a link or an empty box | the note, up to five in one another, with its name and a line at the side |
| Sound, film, PDF, canvas, other files | – | their name |
| Properties | left out | left out |
| HTML in the note | what DOMPurify leaves, also SVG | what the library leaves, without fields, sound and film |

**Rules.** The copied page is made from the finished page in parts (`write_parts`), the same that the reading view gets, by a list of what may be there: elements, and for each its attributes. So nothing gets in only because
nobody thought of it. Not in it: classes, `data-*`, `id` but for footnotes, paths of files, addresses of the daemon or with a token, scripts, fields, buttons, frames, and text that nobody sees on the page, also because of styles (`html/look.rs`, and `html/room.rs` for pictures). A style for the colour or the size of text that is not surely understood never makes that something is seen. For room it is the other way
round: a picture is left out only if it surely has no size, by a width or height of its own, or because a block around it has a width of 0. Nothing is laid out for that, no table, column, padding or margin, so a picture in an
ordinary note is never lost by it. Text that the reading view shows has a colour and a size in the copy too, whatever styles the copy does not have. The
resolver for it gives out no addresses, only numbers that stand for files. An embedded note is read by the same rules as for the reading view: not if it is outside of the vault, hidden, or in a reserved folder.
A link stays if it leads to another computer, also to one in a private network (decided on 2026-12-31: nothing goes there until somebody clicks). To the computer of the reader itself, or perhaps to it, there is none. What loads by itself, so
each picture, stays only if it is from outside of all private networks (`html/host.rs`).
A note can begin with an `<li>` without a list, so the page stands in an `<article>`, and each embedded note in a `<section>`.

**Why not from `write`:** the plan was that at first. But in one text an embedded note with HTML falls out of its paragraph and out of its box (difference 10). From
the parts, the copy can turn a paragraph with a note in it into a `<div>`, and nothing falls out. The parts are also what the judge compares.

## Steps

1. **Copying, app and CLI.** `notesmith_ofm::html::write_copy`; the daemon and the CLI use the same code for the files of the vault. The app still cleans what it gets.
2. **The end of `write`** (done with step 1, after the judge did without it). **#326 PR 3 and 4** (another author): properties, where links lead, renaming. Nothing in step 1 waits for them, and they do not wait for it.
3. **The end of the setting**, when the user says so: `NoteViewer`, `showNote`, the route without `inline_styles`, `task_hash` in toggling, their tests, the text in the docs.
4. **The end of `notesmith-html`:** first the judge without `current` (a change of the judge alone), then the crate, comrak, and tests of markup that no longer exists.
   `ofm_golden.rs` and `ofm_structural.rs` go only after each case is known to have one in the corpus.
5. **The end of `before.rs`** with its two commands, and then of `find_code_block_ranges`.
6. **Docs:** the library, and how to capture again for a new Obsidian.

## What is needed from `notesmith-parity`

For step 1 nothing, as copying starts from the parts, which are compared with the captures. `write`, the page as one text, had been
compared with none since the adapter hands over parts. The judge does without it since #523 and #524, and so it went, with the rules in the library that only a joined text needs.

Before step 4: a judge without `current`, and `guard.rs` without the path of `notesmith-html`. The copied page itself has no capture, as Obsidian has no such page. Its tests have fixed texts.

## What the user decided

All on **2026-12-31**, as recommended:

- **A. Pictures of the vault are in the copy**, as `data:`, up to 5 MB each and 20 MB in all; larger ones by name. What is a picture goes by the bytes of the file and not by its name. An
  SVG only if it is made of plain shapes and text, with nothing that runs, moves, leads or loads from outside of it, or can repeat a part so often that a program hangs; else its name (`html/picture.rs`). The same one twice counts twice. Those that a note has in a `data:` address itself go by the same rules. Files
  outside of the vault, hidden ones and those in reserved folders stay out, also over a link. How long a file is comes before reading it.
  **Without hidden details** (decided on 2026-12-31): others get only what a picture needs to look the same, so no place, time, camera, names, comments or smaller pictures inside. `html/details.rs` takes over the blocks that are known,
  byte by byte, and nothing is encoded anew; so a block that nobody knows of yet is gone too. Which side is up is in a new block that has nothing else. A picture that cannot be read for sure is only its name. What stays: the
  colour profile, as the colours need it. It can have the name of a screen, and one that somebody has measured can have the name that they gave it. What is gone although some would see it: on a screen for HDR, the extra brightness that some phones keep in a second picture behind a JPEG. The aim is what cameras, phones and programs write. What somebody hides on purpose can stay, as the points themselves could have it too.
- **B. Pictures from the web** stay and load from there, as in Obsidian and as before.
- **C. Links to notes** are only their text: others do not have the vault, and an `obsidian://` link would tell its name.
- **D. The plain text beside the HTML** is the Markdown of the note without its properties, in the app and the CLI. The app had the HTML there. Both come from one reading of the file, and the app saves the note first.
- **E. Tasks** are ☐, and ☑ for every status that counts as checked in Obsidian.
- **F. Folded callouts are open**, or their text would be lost without a sign.
- **G. The previous reading view stays** until the user says so, and then goes in a release of its own.
