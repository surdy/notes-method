# The viewer and the tasks on `notesmith-ofm` (#325)

A plan. Nothing of it is built. It was written at `bab726c9`; places are given as file:line of that commit.
**(open)** marks what was not checked. What the library does and why is in [`ofm-parser-design.md`](ofm-parser-design.md),
and what users will see in [`docs/obsidian-differences.md`](../docs/obsidian-differences.md).

## What is there today, in short

- `render_note_html` (`http/src/routes/notes.rs:547`) renders with comrak and regular expressions. A checkbox gets the hash of its
  line, if no other line is like it. The page and the key of its marks go to the app as HTML and a header.
- `safe-html.ts` cleans that with DOMPurify and moves the elements into the page. It never writes them as text again.
- `parse_note` finds the tasks for the index, `getNote`, and lists. `toggle_task` (`tasks/src/lib.rs:21`) knows only `- [ ] `.
- **Some things that one could think are there are not**, so they are new work and nothing can break:
  - The content of an embedded note. Today there is a link to it (`html/src/lib.rs:331-353`).
  - Images from the vault. The daemon has no route for files (`http/src/server.rs:181-325`), so `![[a.png]]` is a broken image.
  - Maths, Mermaid, Dataview, PDF and bases. No engine for any of them is in `ui/app/package.json`.
  - Going to a heading in another note. The part after `#` is dropped.
  - `[task_statuses]`. `CONTEXT.md:25` promises it, and nothing reads it.
- A Content-Security-Policy **is** there, against what the design says (`http/src/page_policy.rs:18-74`, `tauri.conf.json:28-43`):
  scripts only from the app itself.

## 1. The page in parts

### The interface

`write` stays as it is, with the joined text, for the judge's present cases and for copying (it went on 2026-12-31, when neither needed it any more, see `copy-as-html.md`). Beside it:

```rust
pub fn write_parts(note: &Document, path: &str, options: &Options, key: u64, resolver: &dyn Resolver) -> Result<Page, Refusal>;

pub struct Page { pub parts: Vec<Part> }   // The first is the note itself.

pub struct Part {
    pub file: String,        // Whose text it is. Links in it start from here.
    pub frame: String,       // Title and boxes around the content. Only the writer's own HTML. Empty for the first.
    pub html: String,        // Cleaned by itself, as if it were the only page.
}
```

- **The placeholder** is the `<span class="internal-embed markdown-embed inline-embed is-loaded" src alt>` that is there anyway, without
  content and with `data-ns-part="{key} {number}"`. A `span` can be wherever text can be, so nothing ends around it. That is the
  whole trick: the `div`s of the embed are what cannot be in a `<p>`, and they are not in that text any more.
- **Checkboxes**: in the first part, each box that the writer makes has `data-ns-mark="{key} {place}"`, where the place is that of the
  character in the box, in bytes from the start of the file (`PlacedTask::mark.start`). Embedded notes have none.
- **Why attributes and not "the n-th box"**: a footnote with a task is shown at the end, one that nobody refers to is not shown, and the cleaner
  can take a box out of a `select`. So the order on the page is not that of the note.
- **A note cannot write either of them.** In a page in parts the cleaner drops every attribute that starts with `data-ns-` from the note's HTML (`DATA_START` in `ofm/src/clean.rs`). With `write` they stay. The key is drawn by
  the daemon for each page. It is the second lock, as today's key is.
- `write` never writes these attributes.

### In the library

`close_note` (`ofm/src/html/embed.rs:452`) already takes the content of an embedded note out of the page and cleans it alone, but only if there is
HTML, and then puts it back. For parts it always takes it out, cleans it if it has HTML, and keeps it. `is_embedded` is `false` for such a content, because the
rules for what cannot stand inside another page (`<li>` without a list, and others) are only for the joined text.
The cleaner then sees a page with an empty `span`. A part can have placeholders itself, up to five deep.

**Limits** stay those of `write`: one budget of work, of memory and of half the page for all embeds together (`embed.rs:13-33`), and
`most_html` for the sum of all parts. What does not fit is a card, as now.
**A card is a part too**, because it has a `div`: those of files, canvases and bases, and of notes that do not fit. All of it is the `frame`, without a `.markdown-preview-view`, and `html` is empty. Pictures, sounds, films, PDF and
what is said of a missing file have none, and stay in the text. So a note with thousands of missing embeds is one part.
Without a limit there were up to 200,001 parts (`examples/vault.rs`, 200,000 embeds in 1.4 MB). So there are at most 5,000 (`MOST_PARTS`), as each costs the app a call of DOMPurify. After that a note or a card has only its icon and its name in the `span`, without a `div`.

### In the app

A new module, `note-page.ts`, is the only one that builds a page:

1. Clean each part by itself with DOMPurify, into nodes (`RETURN_DOM`). Each is read by the browser on its own.
2. Clean the frame in the same way, and put the nodes of the content into its `.markdown-preview-view`, with `append`. The frame of a card has none, and is all there is.
3. Find the elements with `data-ns-part` and the right key. Each number counts once, in the part that is read, and a part can only have parts with higher numbers. Put
   frame and content in, with `append`. A placeholder without a part stays empty. The library gives no part without a placeholder: if the cleaner takes that away, the part and all in it goes too.
4. Read `data-ns-mark` from the first part only, and remember box and task in a `WeakMap`. Take both attributes away everywhere.
5. Put all of it into the page at once, with `replaceChildren`.

**No step writes the tree as HTML.** A `<div>` in a `<p>` is therefore no problem: browsers allow it in the tree, only their reader of text does not.
Checked with jsdom and DOMPurify 3.5.2 on the shape of `links/embed-notes/note-in-html-block-with-blank-lines`: the result is Obsidian's tree.

**Limits for the whole answer.** The library has them, but the daemon can be another one. So before anything is put together, the app counts: bytes of the answer (while it is read, not afterwards), parts, tasks, and the
nodes that cleaning has made so far, over all parts. Beyond a limit it stops and shows the source as text. Measured in step 6, in Chromium and WebKit: 16 MiB, 5,000 parts, 100,000 tasks and 500,000 nodes, of which some elements count as more (films, `details`, cells). The page
is made in slices with pauses between, so that the window can be used meanwhile. The values and their reasons are at `LIMITS` in `note-page.ts`. Only parts that a placeholder asks for are cleaned, so a part that nobody asks for costs nothing.

Depth: a browser stops nesting at 512 when it reads text, and not when nodes are put in. With five parts of 400 levels each a page could be over 2,000 deep. The app counts the
depth, and where a part would go beyond 500 in total it shows its title as a link instead. (A page of the library today is not deeper than a browser reads.)

### What the judge has to learn

It compares one text today (`parity/src/candidates/ofm.rs:93`). For parts, the candidate has to give a tree: each part read alone by html5ever and put
together as above. The guard sorts files like this: `parity/src/candidates/ofm.rs` is parser, and all else in that crate, `candidates/mod.rs` with the trait included, is judge, as is `known-failures/` (`guard.rs:39-59`). And a case that starts to pass
while the parser is the same has to be acknowledged (`known.rs:160-168`). So there are three changes, in this order, and none needs a line in `acknowledged.txt`:

- **(a) Judge.** The trait `Renderer` gets a method for a page in parts. It has a default, "none", so no adapter has to change, and then the text is compared as today. With parts, the judge puts them together, writes the tree as a text and reads that again, because a capture is a text that was read. A page fails if a part is asked for twice or not at all, or with a wrong number or key. No candidate gives any yet,
  so no verdict changes.
- **(b) Parser with its adapter.** `write_parts` in the library, and `candidates/ofm.rs` hands the parts over. Cases that pass now are won by another parser, which needs no acknowledgment. A case that is lost would need one, which is a file of the
  judge. So **none may be lost**, or this change cannot be merged.
- **(c) Promotion.** What passes leaves `known-failures/ofm.txt`. Nothing else.

What has to come out:

- `note-in-html-block-with-blank-lines` has to pass, in both line break settings. That is the test of this part.
- Four other notes in `links/embed-notes` fail too (`known-failures/ofm.txt:539-548`): `note-bold-tag-never-closed-around-it`, `…-in-it`, `note-div-never-closed-in-it`,
  `note-touching-html-block`. Some may pass with parts **(open)**. None may get worse, and those that then pass leave the list.
- Embeds in a table without a cell and in a `select`: Obsidian puts the first before the table and keeps the second. With parts the first works by itself **(open)**. A `select` keeps only
  options (difference 15), so the placeholder goes, and its part with it.

The joined text stays under test too, because copying uses it from #327 on: by the library's own tests, and by a test that a page without embeds is the same in both ways.

## 2. Tasks

### One source

`syntax::marks` says what is a task (`vault/src/syntax.rs`). View, index, lists, `getNote` and every way to toggle go by it, from one release on. That makes tasks in
quotes, callouts and footnotes, with `*`, `+` or a number, and several on a line, visible to the lists, and all of them can be clicked.

### The request and the answer

The new route reads the file **once**, parses it once, and gives that one `Document` to `extract` and to `write_parts`:

```
GET /api/v/{vault}/page/{path}
200 { "parts": [{"file": "a.md", "frame": "", "html": "…"}, …], "key": "0123456789abcdef", "hash": "<of the whole file>",
      "tasks": [{"mark": 120, "hash": "…", "alike": 1, "status_char": "/", "group": "open"}, …] }
200 { "refused": "the page of the note would be too long" }   // The app shows the source as text, as today.

POST /api/v/{vault}/tasks/toggle           // the route of today
{ "note_path": "a.md", "task": {"mark": 120, "hash": "…", "alike": 1, "note_hash": "<of the whole file>"}, "status": "done" }
200 { "path": "a.md", "hash": "<of the whole file now>" }
409 { "error": "note_changed", "message": "…", "path": "a.md" }
```

- `key` has 16 digits, `0` to `9` and `a` to `f`. On the page it is in `data-ns-part="{key} {number}"` and `data-ns-mark="{key} {mark}"`, both numbers decimal. `mark` counts bytes of the
  file, from its start and with the properties. `hash` and `note_hash` are BLAKE3 in 64 digits. `group` is `open` or `done`.
- `file` is the path as it is on the disk, letter by letter, so it can be compared with the paths of events. That of the first part is the one that was asked for. Pictures, sounds and films have
  `/api/v/{vault}/file/{path}?k={proof}` as their address, with the vault as `encodeURIComponent` writes it. Only `file_address` in `routes/files.rs` makes such addresses, and only for
  files that the note shows. What a note writes as an address itself has no proof, so it loads nothing.
- `refused` is the end of a sentence that starts with "This note is shown as text, because".
- `tasks` is empty if no click could change the note, because it is a link or lies in a folder that is a link out of the vault.
- A click on an open status asks for `done`, one on a done status for `todo`. These two names stay whatever `[task_statuses]` says.
- Errors of the page: 400 for a path that is not allowed, 403 `note_not_readable`, 404 for no such note or vault, 503 with `error` and `message` if the vault cannot be read (`vault_unavailable`) or if
  too many pages are being made or this one takes too long (`too_many_pages`, with `Retry-After`).
- Errors of the click, besides 409 and those of today: 403 `note_is_link`, `note_outside_vault` and `note_read_only`, 422 for a status that cannot be in a box, 503 `too_many_pages`. Nothing is written with any of them. Right before the new file takes the place of the old one, a click looks again whether the note is still no link and in the vault, and then either it begins to save or the 503 was first: one state decides both. After that the answer waits for the result. Another program can still put a link there in the moment between the look and the change.
- A click changes the character in the box, and then the note is saved as after any toggle of today, so `updated` in its properties changes too. The `hash` of the answer is that of what was
  written. The places of tasks can be other ones by then, so the page has to be loaded again.
- `task` is new beside `task_hash`. The daemon checks it inside of `change_note` (`vault/src/change_note.rs:13`), so on the text that it is about to replace, and again on each new try:
  1. **The hash of the whole file** has to be the one that the page was made from. Without this, two equal tasks could be mixed up: with `# A`, `- [ ] pay`, `# B`, `- [ ] pay`, and A and B swapped on disk, place, line and
     `alike` are all the same, and the click would change the other one.
  2. Then `mark_of` has to find the box.
- So any change of the file refuses a click, also one far away from the task. As the page is loaded again after each toggle anyway, that is seldom seen.
- **On refusal nothing is written**: 409, and the app loads the page again and says "The note has changed, try again."
- **After each toggle the page is loaded again**, as today (`NoteViewer.svelte:183-196`), because hash and `alike` are other ones. Until then all boxes are off, so that a second click cannot
  use old values. Scroll position and folded callouts must survive that; today neither does.
- A box is enabled only if its place is in `tasks` and comes once on the page. Everything else is `disabled`: boxes in embeds, and those in the HTML of a note.

### Toggling by hash stays, on the tree

The editor, the command line (`docs/cli.md:927`) and agents (`ops/src/lib.rs:2436`, `docs/mcp.md:313`) name a task by the hash of its line. They keep that. `toggle_task` gets a new
inside: of the tasks of `extract`, the one with this hash. None is "not found", more than one is a conflict, as now: twins stay refused there, because these callers send no hash of the file. So they can change all the new kinds too, except for two on one line. That
moves the function to `notesmith-vault`, or gives `notesmith-tasks` that crate (it has only `core` today, and there is no circle).

### `getNote` and the editor: a trap

`getNote` gives tasks with their line **in the body**, without the properties, and the editor looks for the text of that line (`ui/…/editor/task-hashes.ts:12-15`). `extract` counts from the start
of the file. If the route handed that on, the editor would tie the hash of one task to the text of another line, and a click could change the wrong one. A desktop app can also be older than its
daemon. So **`getNote` goes on counting from the body**: the route subtracts (`syntax::count_from_body`), and a test with properties holds it. Only the index gets lines of the file.

### Statuses

- `[task_statuses]` is read into `VaultConfig` (`config/src/vault.rs:11`): `"!" = { label = "Important", group = "open", icon = "…" }`, on top of the defaults (`core/src/task.rs:50-127`). A key has
  to be one character that can be in a box. A wrong entry is a config warning, and the rest counts.
- Two places in the daemon have the statuses built in and have to ask that map: `routes/tasks.rs:288-339` and its twin in `ops` (`parse_status_str`, `status_name_for_char`). A status of the
  user has its label in lower case with `_` as its name, or its character.
- A change of this setting changes the groups in the database at once, for all tasks. The group follows from the character, which the database has, so no note has to be read again. The watcher already reports a changed `vault.toml` (`watcher.rs:197`).
- **Reading view and editor do the same** (decided, number 19 in `docs/obsidian-differences.md`):

  | | Shows | A click makes it |
  |---|---|---|
  | `[ ]` | an empty box | `[x]` |
  | all of the group "done": `[x]`, `[-]`, own ones | a tick | `[ ]` |
  | everything else: `[/]`, `[b]`, `[?]`, own ones of the group "open" | a dash | `[x]` |

  Today they differ, and neither does that. The page says `checked` for all but `[ ]`, as Obsidian does, and so does today's viewer (`html/src/lib.rs:360`); its clicks are right already. The editor shows the dash only for
  `/`, `b`, `w`, `h`, a click there makes `[-]` into `[x]` (`nextTaskStatus`, `task-markers.ts:30`), and `[?]` and other unknown characters stay text without a box (`TASK_MARKER_PATTERN`, `:3`).
- **One function in the app** says box and click for a character and its group, and both ask it. The group comes from the daemon, in `tasks` of the page and of `getNote`. For a line that is just being typed
  the editor knows none: it goes by the built-in ones, and the box cannot be clicked until the note is saved, as today. `data-task` stays for styles.

### Inline fields

`extract` gives them by the same rules, with the approved differences (`[[a:: b]]` and `\[a:: b]` are none). The page shows `[key:: value]` as text, as today.
In #325 only the fields **of tasks** come from the tree. Fields, links and tags of the whole note stay with `parse_note` until #326.

### The database

- `tasks.line_number` counts from the start of the file. In notes with properties it was too small.
- `tasks.id` is made of path, line and hash today (`index/src/indexer.rs:708`), so two tasks on one line would get the same, and `INSERT OR REPLACE` would lose one. The place of the box replaces the line in it. So every id changes once, and
  from then on an id changes when something above the task does, as it did with the line.
- `raw_markdown` starts with `- ` whatever the note has (`indexer.rs:730`). It gets the real marker and quote marks: the text of the line, and of several tasks on one line its part of it. Docs to change: `sql-views.md:89-98`, `app-guide.md:72`, `guide-custom-workflows.md:289`, `vault-configuration.md:462`.
- **An old database**: `SCHEMA_VERSION` 6 becomes 7 (`index/src/schema.rs`). Each version has a file of its own, `cache-v7.sqlite` beside `cache.sqlite` (`index/src/versions.rs`). The first start fills the new file from the notes, in one transaction that also writes
  down that it was filled. Every start indexes all notes anyway, so this takes no longer than any other.
- **The evidence of a missing drive**: an empty folder is an empty vault, or the place of a drive that is not connected. Only the index knows, as it has the notes of last time. As long as the new file was never filled, the old one is asked,
  also after a first start that was interrupted. If another process has it locked, the vault waits.
- **Two versions at once**, for example an old command line beside a new daemon: each has its own file, so neither sees what the other writes. An old `vault reindex` has no effect on the new daemon then.
- **The way back**: the old version finds its old file, or builds it again if it is gone.
- **When the old file goes**: when the vault is opened with a new file that was filled before, so the first time after the switch both are there. A file that a program has open stays until a later start. Files of newer versions are never deleted, so that going back and forth is safe.
  The lock file and copies of corrupt files stay.
- The full-text index (`tantivy`) has no tasks and has not changed, so both versions go on sharing it.
- A note that the parser refuses has no tasks, and gets a warning in the status, like one with broken properties.
- Two parsers read each note until #326. What that costs at the start of a large vault has to be measured in that step **(open)**.

## 3. All that the viewer does today

"Page" is the module of section 1. Places in the first column are in `NoteViewer.svelte`, if no other file is named.

| Today | With the new page |
|---|---|
| **Links to notes**: `a.wikilink` with `data-target` (99–141) | `a.internal-link` with **`data-href`**, and never `href`. Links in Markdown, `[a](b.md)`, come the same way. A click asks `resolveWikilink` as today. In an embed the link starts from the file of its part, which the page remembers for each part. The popup, opening in a new tab and the keyboard stay |
| **The rules for which note** (`wikilink-resolver.ts`) are the app's own, others than those of the daemon | Stay until #326. **Until then an embed can show one note and a link with the same text open another**, if two notes have the same name. That is a reason not to wait long with #326 |
| **A missing note**: popup, "create" (167–181) | The same, also for a click on an embed that is missing (`.mod-empty`), whose text says "Click to create". Today's action, folder and Inbox included. For `.mod-empty-attachment` nothing happens |
| **Other links** with an address: `data-path` (144–164), `safe-html.ts` | `a.external-link` has its address in `href`. The ↗ goes by that class instead of a list of schemes (314–328). `target` goes as today, and the click handler opens it |
| **Folding callouts**: `data-fold`, toggled at the title | `is-collapsible`, `is-collapsed` on `.callout` and `.callout-fold`. A click toggles both classes and the `style="display: none;"` of `.callout-content`, which the page has when it starts closed. Titles get a button's role and work with Enter and Space, which they do not today |
| **Double title**: a regular expression over the HTML (`duplicate-h1.ts`) | The first element of the first part that is no `.frontmatter`: if it is an `h1` with the text of the title, it is not shown. On the tree, so no text of HTML is looked at. Its tests move along |
| **Strict line breaks** (`notes.rs:565`) | `Options::strict_line_breaks` |
| **Properties** are cut off (`html/src/lib.rs:244`) | The page has them as `pre.frontmatter`, hidden. The app takes them out, so that copying and searching in the page do not find them |
| **Code colours**: `pre > code.language-*` (57–71) | The same, the markup is the same. Runs over all parts. Not on `.frontmatter` |
| **Copy button**: none | The page has one with an icon. DOMPurify drops the `button` and **leaves the icon behind** (checked). The page removes `.copy-code-button` first, and the app adds a button of its own, which is new and small |
| **Mermaid**: a block of code, as text | `<div class="mermaid">` with the source. Shown as code, so it looks as today. It stays code for now (decided). If it is ever done: `securityLevel: 'strict'`, in the app, and its SVG cleaned before it goes in |
| **Maths**: the text with its `$` | `.math` with the LaTeX and without the `$`. The page has to show that it is a formula, or `$x$` would become an x. The app sets it like code. `is-loaded` in the markup says nothing about drawing. Drawing it comes later (decided) |
| **Dataview** and other languages: code | The same |
| **Images**: from the web only | `img` with an address of the new route, see below. Web images load as today |
| **Sound, film**: nothing | `<audio>` and `<video controls>` from the same route |
| **PDF, canvas, bases**: a link that opens nothing | A card with the name. The library's `pdf-embed` is empty, so the app gives it the look of the card (decided) |
| **Headings**: `#id` goes to an element with that id (157) | Headings have `data-heading` and no id. See "Going to a heading", which is a step of its own. Links to footnotes and to an `id` in the HTML of a note stay as they are |
| **Footnotes** | Ids end with a number that the daemon draws for each page (`Options::footnotes`). Embeds have other ones |
| **Selecting and copying** text | By the browser, as today. Checkboxes, icons and copy buttons are `user-select: none` |
| **Copy as HTML** (`commands.ts:255`, `cli/…/copy_html.rs:107`) | **Stays with the old renderer until #327.** Until then the copy can differ from the view. The route `…/html/…` stays for that, and for older desktop apps |
| **Snippets** in search and lists: the text of the body, no HTML | No change |
| **Answers of agents** in the chat: `agent/markdown.ts`, with a renderer of its own | No change. Notes that agents write are notes like all others: their raw HTML follows the new rules |
| **Live Preview** in the editor | No change but for the tasks above. It is a later project |
| **A note changes on disk**: the viewer does **not** load again. Only the editor hears of it (`+page.svelte:211-213`); the viewer loads when the path changes (`NoteViewer.svelte:46-56`) | New: it loads again if the note or one that is embedded changes, by the file of each part. Several changes in a short time count as one. Place and folded callouts stay |

### Files of the vault

`GET /api/v/{vault}/file/{path}`, new. It is needed before images can be seen, and it is the riskiest new thing for the daemon:

- **Only the endings that the library embeds** as image, sound or film, by the same list, so there are not two. Each has a fixed content type; nothing is guessed. Notes, HTML, properties and anything else are 404. SVG is `image/svg+xml`, which runs no
  script inside an `<img>`, and opened alone it has the `INERT` policy (`access.rs:343`), as every answer that is not the app. `nosniff` is already on all answers.
- **Links that the user made in the vault are followed, as they are for notes.** `VaultPath::resolve_file` looks only at the text of the path, on purpose (`core/src/paths.rs:1-39`), and stays as it is. So a picture that is a link
  to a file outside can be seen. That is for `docs/http-api.md`. The route has a **guard of its own** on top, in this order:
  1. `resolve_file`: no `..`, none of `.notesmith`, `.obsidian`, `.git`.
  2. The path has to be **in the vault's list of files**. The list has no hidden files or folders but for notes, which the index has from hidden folders too, and it does not go into folders that are links, like the scan for notes (`vault/src/engine.rs:399-425`, `:500`).
  3. Open the file, without waiting (a pipe would hang), and then look at **what was opened**, not at the path. It has to be an ordinary file, and its real path, name included, has to pass this:
     - **An allowed ending** in its real name, not only in the name of the link.
     - **In the vault, no part of the path below the vault is hidden or reserved**, neither a folder nor the name. So `public.png -> .secret.png` is refused. What is above the vault does not count, so a vault in `~/.local/share/…` works.
       Both paths are the real ones here, or a vault that is reached over a link would look as if its files were outside.
     - **Outside of the vault, the name is not hidden, and no part of the path is `.git`, `.obsidian` or `.notesmith`.** Other hidden folders on the way there do not count: the list does not go into folders that are links, so the only way out is a link to
       the file itself, and whoever made it named that whole path. There are no folders below the point where it leaves the vault. To hold that, the folder that has the link must really lie in the vault when it is opened.

     The systems can say the path of an open file: `/proc/self/fd` on Linux, `F_GETPATH` on macOS, `GetFinalPathNameByHandle` on Windows **(open:** only read about for the last two, not tried**)**. Where that fails, the file is refused.
- **What remains**: whoever can change the vault while a request is running can decide which picture is sent, by changing a link. It can only be one that passes 3, which a link that stays would reach too. Between check and
  sending nothing can be swapped, because the open file is what is sent. A file that is itself a second name (hard link) of another cannot be told apart.
- *Tests:* a link to a picture in the vault and outside of it (both sent); a vault in a hidden folder, and one reached over a link (sent); a link to a hidden file in the vault and to one outside, to a file in a hidden folder of the vault (all refused); to a folder, to a file in `.git`, to something that is no picture under the name `a.png`, in a circle, to nothing; a folder that is a link; a pipe; `..`; a link that is changed
  between the list and the opening.
- `Range` for sound and film, or one cannot jump in them, and WebKit is known to refuse films without it **(open)**. Read in pieces, not into memory. `ETag` from size and time, with `no-cache`.
- **The access check** (ADR 0028) refuses requests of other pages. In the desktop app the page can be `notesmith-app://` and the daemon `http://127.0.0.1`. An `<img>` sends no `Origin` then, but `Sec-Fetch-Site: cross-site`, which is refused (`access.rs:137-150`, test at
  `:558`). With `crossorigin="anonymous"` it sends one, and the app's is allowed. So the app sets that on all media **with an address of the daemon**, and only there, because most sites do not
  answer it. The check itself does not change. Both kinds of window have to be tried **(open)**.
- **Other sites must not learn which files there are**, not even from how an answer comes. The access check alone cannot promise that, so every address has a proof
  (`?k=…`, a keyed hash of vault and path, with a secret of this run of the daemon) that is checked before anything is looked up. All addresses come from `file_address` in `routes/files.rs`. After a restart of the daemon the app loads the page again.
- `Resolver::address` gives a path without a host, and the app puts the daemon's address before it (`API_BASE`).

**Which files there are**: `Files` needs every path of the vault, also of images, but the daemon knows only notes, and the watcher ignores the rest (`watcher.rs:203`). A list per vault is read when
the first page is asked for, and kept. The watcher marks it as old when any file or folder comes, goes or is renamed. The page after that reads it again, off the async threads. What this takes with 50,000 files has to be measured **(open)**. The texts of embedded
notes are read from disk, each once per page, by a small store inside the resolver, and it maps the names of `Files` (Unicode form C, spaces for U+00A0) back to the real ones.

### An app that is newer than its daemon

The desktop app can be connected to a daemon that knows no page route. There is a version, `API_SCHEMA_VERSION` (`http/src/lib.rs:25`), but the app takes any difference for a mismatch (`api/core.ts:186`), so raising it would trouble old apps.
There is also a list of abilities, `GET /api/capabilities` (`docs/http-api.md:152`). It gets `"note_page": 1`, which old apps ignore.

- The app asks once for each connection, and again when it is connected anew. Without the entry, or if the answer says 404, the note is shown by **the old viewer, read only**, and a line above it says that the daemon has to be updated to change tasks here.
  If the question fails for another reason, that is an error as for any request, and no reason to take the old way.
- "Read only" means that no box can be clicked. Links, folding and the rest work as before. The editor works as before too.
- The other way round, an old app with a new daemon, the route `…/html/…` and toggling by hash stay.
- **The old viewer can go only when** a smallest version of the daemon is decided that the app works with, all versions from there on have `note_page`, and the app says "update the daemon" for older ones instead of showing notes. That is a decision for the maintainer at some release, not a part of #325.

### Going to a heading

`[[Note#Heading]]`, `[[#Heading]]` and `[[Note#^id]]` open the note but do not scroll today. Which heading a name means has rules (`Part::find` in the library), and the app must not have a second version of them. So the page request takes `?at=Heading`,
the library finds the place, and the element that starts there gets `data-ns-at` with the key. That is new and nothing depends on it, so it comes after the switch.

## 4. Safety

| Layer | After the switch, it guarantees |
|---|---|
| **The library** (`clean.rs`, `open.rs`, `style.rs`) | The first and complete one. Only listed elements, attributes and schemes of images, sounds and videos (`MEDIA`); a link leads anywhere but to a program. No script, frame, form, `svg`, `math`, `<style>`. `style` only for text, colour, size, space. No name of the app. Each part closed in itself. Bounds: 400 deep, 64 attributes, the length |
| **`safe-html.ts`** | The second, and it does not rely on the first: a remote daemon can be old or bad. DOMPurify stays. **For the new page it is narrower**: out go frames, MathML, `<style>` (`noteStyles`) and all SVG but the shapes of icons, because the new page has none from a note. The old viewer keeps its own rules as long as it is there |
| — its key | Marks and parts count only with the key of the answer |
| — its `WeakMap` | Which box is which task is known to no element, so nothing on the page can change it |
| — its links | No click follows `href` of an internal link. Outside addresses only with the schemes of the list, `rel="noopener noreferrer"`, no `target` |
| — its limits | For the whole answer: bytes, parts, tasks, nodes (section 1) |
| — `tooLarge` (210–256) | Stays, for each part. Its bounds are above those of the library, so it can only fire for a daemon that is not ours. It reads the text twice; whether that is felt on pages of many MB is measured in step 5 |
| **The daemon** | A task by the hash of the file and `mark_of`. Files by the rules above. ADR 0028 for who may ask |
| **CSP** | If all of the above fails, no script runs. **It does not change.** `img-src` and `media-src` allow `http:`, so the route works also for the desktop app |
| **CSS** | A note cannot draw outside of its area |

- **Schemes**: the library lets `file:` through in links, the app does not (`safe-html.ts`, `OUTSIDE`). The app wins, and such a link does nothing when clicked. Whether a scheme opens is the app's matter, and the
  desktop shell has the same list.
- **Classes of a note** that clash. The library drops 51 names and all that starts with `svelte-`. It cannot know the rest of the app's CSS, and that changes with time: `.ns-highlighted-code` and `cm-…` are global, for example. **The app therefore keeps only classes that it knows**:
  those of the library's markup and `language-…`. Notesmith has no CSS of users, so any other class has no use, and nothing visible is lost. This is stronger than a list of forbidden names, and the list in the library stays, for copying and for the judge.
- **Ids of a note**: DOMPurify drops those that hide something of `document`, and the library those with `__`, `fn-`, `fnref-`. The app never looks an element up by id outside of the note (no `getElementById` in `ui/app/src`), and the test for sinks gets a
  rule that it stays so.
- **Overflow**: `contain: layout paint` is on `.note-viewer` (238) and stays. It also makes that element the one that `position: fixed` counts from. Wide tables, code, images and formulas get a width of at most 100% or scroll in themselves. In an embed
  the same holds for its frame, so an embed cannot lie over the note around it.
- **WebKitGTK**: the desktop app on Linux uses the one of the system. Nothing here needs a new feature: `contain`, `crossorigin`, `DOMParser`. But all browser tests run in Chromium only (`.github/workflows/ci.yml`), so **nothing is checked in WebKit**. I recommend adding Playwright's WebKit
  for the hostile notes; it is near, but not the same. The list for trying by hand in the desktop app is in step 7.

## 5. CSS

All styles of a note are in `NoteViewer.svelte:233-508`; themes only set tokens such as `--callout-note` (`tokens-semantic.css:76-90`, `mode-default.css:75-89`). So **no theme has to change**. The rules move into a file of their own, `note.css`, under
`.note-html`, because the embedded parts need them too.

| Our name today | Name in the new page | |
|---|---|---|
| `a.wikilink` | `a.internal-link` | same colour |
| links by `href^="http"` with ↗ | `a.external-link` | |
| `.callout-note` … `.callout-quote` (13) | `.callout[data-callout="note"]` … | Today the daemon turns `hint` into `tip`. Now the page says `hint`, so each rule lists all names of its type, by the table in `callout.rs`. A test compares the two lists. Unknown ones look like `note` |
| `.callout-title` with a sign from CSS | `.callout-title` with `.callout-icon` (SVG), `.callout-title-inner`, `.callout-fold` | the drawn icons, in today's colours (decided) |
| `.callout-body`, hidden by `data-fold` | `.callout-content` | |
| `.embed`, `.embed-link` | `.internal-embed`, `.embed-title`, `.markdown-embed-content` | new: a line at the left, the title as a link to the note |
| `img.embed-image` | `.image-embed img` | `width` of `![[a.png\|300]]` works |
| – | `.file-embed`, `.mod-empty`, `.mod-generic`, `.pdf-embed` | new: card |
| `li` with `input` | `.task-list-item`, `.contains-task-list`, `data-task` | the bullet before the box stays, as today (decided) |
| `mark`, tables, code, quotes, lists | the same elements | tables get a box that scrolls |
| – | `mark[data-highlight]` | new: six colours, from those of the theme. Without a name it looks as today |
| tags as text | `a.tag` | looks like a link; what a click does is for #326. Until then nothing |
| – | `.footnotes`, `.footnote-ref`, `.footnote-backref` | small |
| – | `.math`, `.mermaid` | as code |

"Keep the look" is checked by pictures: one note with everything, taken with the old and the new page in light and dark, to be looked at by a person in step 6. No automatic comparison, as the markup differs.

## 6. Steps

Each can be merged alone. Up to step 7 nobody sees anything new: the new page is shown only with **a hidden setting in the browser** (`localStorage`, `notesmith.newPage` = `1`). From step 7 on it is shown without it, and `0` brings the old one back, with the switch "Previous reading view" in the settings of the editor. That is simpler than a setting in `vault.toml`, which
would need docs and a way out, and it lets both pages run in the same tests. It goes in step 8.

1. **Judge: can compare a page in parts** (section 1, a). No verdict changes.
   *Tests:* its own on made parts: one in a `<p>`, one in another, a wrong number, a part twice, one that is missing.
2. **Library: `write_parts`, and the adapter gives them** (b), with `data-ns-part`, `data-ns-mark`, both names forbidden for notes. Then, as a change of its own, the promotion (c).
   *Tests:* the shape of the blank-line note; a page without embeds is the same as with `write`; a note that writes the attributes itself; budgets over all parts; five deep; footnotes, `select`; the fuzz of the browser tests, on each part.
3. **Statuses from `vault.toml`**, for lists, toggling and today's `parse_note`. Useful by itself.
   *Tests:* own, changed and wrong entries; a change of the file changes the groups; the built-in ones as before.
4. **Files: the route and the list.** Nothing uses it yet.
   *Tests:* each path that must be refused, `Range`, SVG, content types, access with and without `Origin`; those of the guard in section 3; new, renamed and deleted files; times for 50,000 files. A review for security alone.
5. **The page route and toggling by place.** `task` in the toggle request; `task_hash` as before; `note_page` in the abilities.
   *Tests:* page and tasks from one text; a click on each kind of task; refused after any change of the file: above, a twin added, its line deleted, **two sections with equal tasks swapped**, and a change between two tries of `change_note`; line endings `\r\n`; properties; embeds have no marks; refusals as JSON; the time of the slowest pages, about 3 s, does not hold up other requests.
6. **The app: `note-page.ts`, `note.css`, all of section 3**, behind the hidden setting. Three changes: (a) the page, cleaning and limits, with the old viewer for a daemon without the route; (b) behaviour and look; (c) loading again after a change on disk, also of an embedded note, for which
   the event has to reach the viewer. **The boxes of the editor** are a fourth, (d): it needs nothing of the new parser, so it can be reviewed alone, but it hides behind the same setting, so that both views change on one day.
   *Tests:* unit tests with jsdom for putting together, keys, numbers that are wrong; all hostile notes and `read-only-note.spec.ts` on both pages; new hostile ones: classes with `position: fixed`, forged marks and parts, a deep page, a wide one, 100,000 empty parts, an endless answer; a daemon without the route; **a table with every status, built in, own and unknown, for which reading view and editor show the same box and ask for the same change**; folding, missing notes, double title, images. The pictures.
7. **The switch.** One change: `parse_note` takes its tasks from the tree, with them index, lists, `getNote` and toggling by hash; `SCHEMA_VERSION` 7 and new ids; the new page and the new boxes of the editor are there for all, and the setting `0` turns them off. Docs and a release note.
   *Tests:* one note with every kind of box, for which page, index, lists and the editor must agree; the line in `getNote` with properties; an old database; the vaults of the corpus. By hand: desktop app on Linux and macOS, both kinds of window, a remote vault.
   *Way back:* undo this one change. Databases are filled again, and no note on disk was changed by the switch.
8. **Cleaning up**, after a release or some days of use: the setting, its switch in the settings, and the old way in the editor. **The old viewer stays**, read only, with `duplicate-h1.ts` and its rules in `safe-html.ts`, until the conditions in "An app that is newer than its daemon" are met.
   The old route and renderer stay for that, for older apps and for copying (#327).
9. **Going to headings and blocks.** Library first, then app.

1 and 2 come first and in this order. 3 and 4 depend on nothing and can run beside them. 5 needs 2, 3 and 4; 6 needs 5; 7 needs all.

### The release note of step 7

At the top, not in a list of small things:

> **Tasks are now the same everywhere, and the same as in Obsidian.** Every box that you can click in the reading view is a task in lists, dashboards, counts and SQL, and nothing else is. So some numbers will change.
>
> - **New:** tasks in numbered lists, with `*` or `+`, in quotes, callouts and footnotes, with `` `code` `` in their line, and several on one line.
> - **Gone:** what only looked like a task: in comments, in HTML, in formulas, in text that is indented as code, and with an emoji in the box.
> - **If you have SQL of your own:** each task has a new `id`, once. `line_number` counts from the start of the file; before, the properties did not count.
> - Your notes are not changed. The index is made anew at the first start, in a file with another name: `cache-v7.sqlite`, no longer `cache.sqlite`. An older command line beside the new daemon keeps its own index, so its `vault reindex` has no effect until you update it, too.
> - The reading view is a new one, and the boxes of the editor look like its boxes.
> - **If something is wrong with the new view**, turn on **Settings → Editor → Previous reading view**, and please tell us. In the desktop app, open the settings with ⌘K → **Settings** in the window of the vault: the menu always opens those of the default server,
>   and vaults of this computer and those of other servers keep this setting apart. An editor that is open in another window meanwhile keeps its boxes until it is opened again. In the old view, only tasks of the old kind can be clicked. A later version takes this setting out.
>
> The whole list is in [Differences from Obsidian](../docs/obsidian-differences.md#tasks).

What changes in a vault can be counted before, without changing anything: `notesmith vault task-changes`. It prints numbers and reasons, nothing of the notes.

## 7. Risks

- **Wrong task changed.** The worst that can happen, as it is quiet. Against it: one `Document` for page and tasks, the hash of the whole file and `mark_of`, boxes off until the new page is there, and `getNote` as before. By hash alone, equal tasks are refused.
- **The file route** opens more of the vault to whoever can ask the daemon. Those can read all notes today. Only pictures, sound and films, and outside of the vault only where the user has put a link.
- **Two viewers for longer.** Each fix for safety in the old one is still needed until it can go.
- **Numbers in dashboards change**: more tasks, some fewer, other ids and lines. It is approved, but somebody will be surprised. The release note has to be at the top, not in a list.
- **Speed**: a page can now have the text of many notes. A normal one is short. Not measured: DOMPurify with many parts, the list of files on slow drives, two parsers for each note until #326.
- **Memory**: a page may be 128 MiB, and a browser needs many times that. The daemon asks for less: 16 MiB for a note, 16 MiB for its page and 32 MiB for the answer. Beyond it the note is shown as text.
  Of 20 kinds of notes of 16 MiB, none took more than 0.7 s, and most were refused for their number of lines or parts. Embedded notes can add up to 4 s (`examples/vault.rs`). So the daemon makes four pages at once, at most two of one vault, and a request gives up
  after 20 s of waiting and 30 s of work. What this does to the memory of a browser is for step 6.
- **WebKitGTK** is tried by hand only.
- **View and copy differ** until #327, and **links and embeds may disagree** until #326. Both should follow soon.
- **Metadata has no memory budget** (design, "Metadata needs a budget too"). `extract` does not call `metadata::extract`, so it does not matter here. It does for #326.
- **People see that things are gone**: frames, `<style>` and SVG in notes. Approved, documented, and new to users at the switch.

## 8. Decided by the user

On 2026-12-27, all five as recommended:

1. **A status in between has a dash**, in the reading view and in the editor. Clicks as today in the reading view: `[/]` becomes done, `[-]` has a tick and becomes open. A ticked box for something that is not done is misleading.
2. **Formulas and diagrams stay code for now.** Each gets an issue of its own later. Both need a large library in the app that turns text of a note into HTML or SVG, which deserves a review of its own.
3. **A PDF file is a card** with its name for now. A viewer needs a frame or another library, and the rules for frames in the app would have to be loosened.
4. **Callouts have the drawn icons** of the new page, in the colours of today. They look the same on all systems, and each type has its own.
5. **A click on a missing embed offers to create the note**, in the small window that a missing link has, and never at once.

To know: ids and line numbers of tasks in the user's own SQL change once with step 7.
