# Notesmith View Modes

Notesmith gives every note tab its own view mode, following Obsidian's familiar editing model. You can switch between raw markdown editing, inline rendered editing, and fully rendered reading without losing your place.

Mode is stored per tab and persists across sessions, so each note opens the way you left it.

---

## Overview

Notesmith offers three view modes for every note tab:

| Mode | What it shows | Best for |
|------|---------------|----------|
| **Source mode** | Raw markdown in the full editor | Precise editing, frontmatter, bulk changes |
| **Live Preview** | Inline rendered markdown with editable cursor line | Everyday writing with visual feedback |
| **Reading View** | Fully rendered read-only HTML | Reviewing notes, checking tasks, presenting content |

Each tab remembers its own mode independently. If one tab is in Source mode and another is in Reading View, both stay that way across refreshes and app restarts.

---

## Switching Modes

You can change a note tab's mode in three ways:

- **Keyboard:** `⌘E` cycles through `source → live-preview → reading → source`
- **Toolbar icon:** click the mode icon on the right side of the note toolbar
- **Command palette:** `⌘K` → **Toggle View Mode**

### Toolbar icons

| Icon | Mode |
|------|------|
| `</>` | Source |
| `✏️` | Live Preview |
| `📖` | Reading View |

---

## Source Mode

Source mode is the full CodeMirror 6 editor showing raw markdown exactly as written.

### What you see

- Full syntax highlighting in the editor
- Raw markdown characters and structures
- Frontmatter exactly as stored
- Every markdown construct in its literal form

Examples of visible syntax:

- `#` for headings
- `**bold**`
- `[[wikilinks]]`
- `- [ ]` task lists
- Fenced code blocks such as ```` ```sql ````

### Best for

- Precise editing
- Complex frontmatter changes
- Large structural edits
- Bulk markdown cleanup

### SQL blocks

SQL fenced blocks (` ```sql `) still execute and render results inline while you edit.

---

## Live Preview Mode

Live Preview hides markdown syntax on lines you are not actively editing and renders the content inline. When your cursor enters a line, the raw markdown for that line appears so you can edit it directly.

### How it behaves

- Non-cursor lines render like formatted content
- The active cursor line always shows raw markdown
- Moving the cursor reveals markdown only where you are editing
- The rest of the note stays visually rendered

### Inline rendering behavior

| Markdown | Live Preview result |
|----------|---------------------|
| `# Heading` | `#` marker is hidden and the text is styled as a heading |
| `**bold**` | `**` markers are hidden and the text renders bold |
| `*italic*` or `_italic_` | Markers are hidden and the text renders italic |
| `~~done~~` | `~~` markers are hidden and the text renders with strikethrough |
| `[text](url)` | Markdown link syntax is hidden and the link text is styled |
| `` `code` `` | Backticks are hidden and the text renders with inline code styling |
| Markdown table | Rendered as an editable table; edit cell text directly. Right-click for a context menu with row operations (insert, move, duplicate, delete) and column operations (insert, move, align, duplicate, delete). |
| `---` | Replaced with a rendered horizontal rule |

### Best for

- Everyday writing
- Fast note-taking
- Editing while keeping visual feedback
- Staying close to final rendered output

### SQL blocks

SQL fenced blocks still execute and render results inline in Live Preview.

---

## Reading View

Reading View shows fully rendered HTML generated server-side by the Notesmith daemon.

### What to expect

- Fully rendered note content
- Read-only display
- No direct text editing
- Support for Obsidian Flavored Markdown constructs such as wikilinks, callouts, tags, and inline fields

For now, **Settings → Editor → Previous reading view** brings the reading view and the task boxes of earlier versions back, for all vaults on this device; a later version takes that setting out. In the desktop app, open the settings with `⌘K` → **Settings** in the window of the vault, as the menu opens those of the default server.

### HTML in notes

A note can come from anywhere: a web clip, a shared vault, another server. So Reading View only shows HTML that cannot run a script or change the app around it. What stays, and what is different from Obsidian, is in [Differences from Obsidian](obsidian-differences.md#html-written-in-a-note).

The previous reading view has other rules:

| In a note | Result |
|-----------|--------|
| Text and layout such as `<details>`, `<br>`, `<kbd>`, `<table>`, `style="…"`, SVG and MathML | shown |
| Pictures, sound and video | shown |
| `<style>` | applies to this note only. Rules other than plain ones, `@media` and `@supports` are dropped, and so are selectors that could look at the rest of the page: `:has()`, `&`, and `:is()`, `:where()` or `:not()` with more than one element in them, such as `:is(ul li)` |
| `<iframe>` with an `https://` address of another site | shown, but it cannot leave its frame. Other frames are dropped |
| Links to other sites | open in the browser, or in another tab of it. The windows of the desktop app never leave the app |
| `mailto:`, `tel:`, `sms:`, `obsidian:`, `notesmith:` and `zotero:` links | open the program that the system has for them. Links with any other scheme do nothing |
| Links to a path, such as `[text](Other%20note.md)` | open that note |
| Elements with more than 200 attributes, or nested more than 500 deep | the note is shown as text, with the reason |
| Scripts, event handlers such as `onclick`, and links that run script | dropped |
| Forms, buttons and other controls, `<object>`, `<embed>`, `<base>`, `<meta>` | dropped; their text stays |

### Copy as HTML

**Copy as HTML** in the command palette, and `notesmith copy-html`, make a page of the note for other programs, such as a mail or a word processor. The app saves the note first; if it cannot, it copies the last saved text and says so. It has the text that Reading View shows, also that of embedded notes, with styles of its own. It is for others, so some things are not as in Reading View:

| In the note | In the copy |
|-------------|-------------|
| Links to notes and to headings | only their text |
| Links to other sites, and `mailto:`, `tel:` and `sms:` | stay, also those into a private network, such as `http://192.168.1.5`, `http://nas` and `http://nas.local`. Those with any other scheme are only text, and so are those that lead to the computer of the reader itself, or could: `http://localhost` and `http://127.0.0.1` in any spelling |
| Pictures of the vault, and those that the note itself has in a `data:` address | are in the copy, up to 5 MB each and 20 MB together. They look the same, but have only what is needed for that: not where and when a photo was taken, the camera, names, comments, or smaller pictures inside. What somebody hides in a picture on purpose can stay, such as in the points themselves or in a colour that none of them has. The file in the vault stays as it is |
| Larger pictures, those from outside of the vault, files that are no picture inside or cannot be read for sure (such as broken ones, AVIF that moves, and BMP with a colour profile or with one of the longer headers of OS/2), and SVG with more than plain shapes, colours and text (such as scripts, animations, pictures in it, or parts that are used again) | their name, or the text that the note has for them |
| Sound, PDF and other files of the vault | the same |
| Pictures from the web | stay, and load from there when the copy is shown. As nobody has to click for that, those from a private network are left out too, and only their text is there |
| Tasks | ☐, or ☑ for every other status |
| Callouts and `<details>` that are folded | open |
| Formulas and Mermaid diagrams | their source |
| Buttons, fields, sound and video | only their text; of sound and video from the web the address |
| Properties, comments, progress bars, and what is hidden, also by styles that make it too pale or too small to read | left out |
| Text of which a style may take the colour or the size, because browsers disagree on it | left out in doubt |
| Pictures, sound and video that surely have no size by the styles of the note: with a width or height under 3 pixels, or in a box with a width of 0 | left out |
| Text in a field, a table, a block of code or a moving line (`<marquee>`) that has no width by the styles of the note, and no space around its text | left out, as these cut off what does not fit |
| Pictures that have no room for another reason, such as in a narrow column of a table or beside a wide margin | stay. The copy does not work out how the page is laid out |
| What only blends in with what is behind it, such as white text on white, and what a picture itself shows in a place that nobody can see | stays: check a note from somebody else before you pass it on |

As plain text, for programs that take no HTML, the copy is the Markdown of the note without its properties. That is the text as it was written, so comments and hidden text are in it.

A copy has no address of Notesmith and no folder of the computer in it, but for what the text of the note says.

### Links to headings and blocks

A link such as `[[Note#Heading]]`, `[[#Heading]]` or `[[Note#^block-id]]` goes to that place of the note, by the same rules as an embed. If the place is in something that is folded, such as a callout, that is opened. If there is no such place, the note is only opened. A note that is open in Source mode or Live Preview, or was not open yet, is shown there from the line of that place on, also from a link in one of these two modes. In these two modes, a link to a place in the note that is open itself saves the note first, as only the daemon knows the places; if it cannot be saved, the link goes nowhere. If the editor has a text of the note that is not saved yet, the line is followed into that text; if the changes could also have changed where the place is, such as a new heading above it, the note is only opened. The previous reading view only opens the note.

### Outline and search results

The outline (**TOC** in the right panel) has the headings of the note itself, with the text that the page shows, also those in callouts, quotes, lists and footnotes. A click goes there. In a long note that is still being drawn, it goes there as soon as that heading is on the page. Headings of embedded notes and headings that are written as HTML are not in the outline.

A result under **Content matches** in the search box opens the note at the text that was found, and marks it: in Reading View on the page, and in the other two modes as a selection. What is folded around it is opened. If the page does not show that text, such as a comment or the address of a link, it goes to the block that it is in, or to the one before it. If the text of the note has changed so that it is not sure which of several such texts was found, it goes to the line and marks none. If only the title or the properties of a note match, the note is only opened. In both views, whoever scrolls, types or goes to another place while Notesmith still looks for this one stays there. The same goes for the previous reading view, which also has no outline.

### Interactive task checkboxes

Task checkboxes remain interactive in Reading View. Clicking a checkbox sends an update request to the daemon, then re-renders the note. A checkbox that a note has in HTML, without a task, cannot be clicked.

| Markdown marker | Status |
|-----------------|--------|
| `- [ ]` | todo |
| `- [/]` | in progress |
| `- [x]` | done |
| `- [b]` | blocked |
| `- [w]` | waiting |
| `- [h]` | on hold |
| `- [-]` | cancelled |

### Best for

- Reviewing notes
- Checking off tasks
- Reading long-form content
- Presenting polished note output

---

## Auto-Save Behavior

Notesmith saves editor content before switching into Reading View.

- **Live Preview → Reading View:** current edits are auto-saved first
- **Source → Reading View:** current edits are preserved before rendering
- Toggling modes does not drop unsaved work

You can move between editing and reading without worrying about losing changes.

---

## Per-Tab Persistence

View mode is stored per note tab, not globally.

- Each tab keeps its own mode
- Different tabs can stay in different modes at the same time
- Modes survive browser refresh
- Modes survive app restart
- Persistence uses `localStorage`
- New tabs default to **Source mode**

This makes it easy to keep an editing tab open next to a read-only reference tab.
