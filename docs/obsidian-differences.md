# Differences from Obsidian

Notesmith is getting a new parser, `notesmith-ofm`, which is to show and index notes as Obsidian 1.16.2 does ([epic #309](https://github.com/surdy/notes-method/issues/309)). It is compared with the real Obsidian on thousands of notes. This page lists where the two differ **on purpose**. Any other difference is a mistake to be fixed.

The app does not use the new parser yet ([#325](https://github.com/surdy/notes-method/issues/325) to [#327](https://github.com/surdy/notes-method/issues/327)), so this describes what is to come. None of it changes a note on disk.

The maintainer decided all of these on 2026-12-26. A new one needs such a decision too.

## Summary

### HTML written in a note

| # | In the note | Obsidian | Notesmith |
|---|---|---|---|
| 1 | `<iframe>`, also a video from YouTube | shows the other page in the note | shows a link to it |
| 2 | `style="…"` | all of it counts | only text, colour, size and space count |
| 3 | names that the app itself acts on, such as the class `internal-link`, `data-href`, or those of task checkboxes | stay | go |
| 4 | an image with an address that starts with `file:`, in Markdown too | tries to show it | no image, only its text |
| 5 | `<form>` | stays | goes; its fields and text stay |
| 6 | `<dialog>` | stays | goes; its text stays |
| 7 | `rel` of a link | can be set by the note | is always `noopener nofollow` |
| 8 | an `id` or a `name` that starts with `__`, and `name` on an image | stay | go |
| 9 | `<svg>`, `<math>`, `<template>`, `<noscript>`, `<xmp>`, `<plaintext>` | some are shown | go, with all that is in them |
| 10 | a value in quotes that goes on over a blank line, `<div title="a`, blank line, `b">c</div>` | shows `c` | shows `b">c` |

Image files with the ending `.svg`, formulas in `$…$` and Mermaid diagrams are not affected by 9.

Images, sound and video from the web load as soon as a note is open. That is **as in Obsidian**, and was decided at the same time.

### Other notes

| # | In the note | Obsidian | Notesmith |
|---|---|---|---|
| 11 | an embedded base, `![[a.base]]` | a table that can be used | a card with the name of the file |
| 12 | very deep nesting: more than 400 quotes, 200 callouts or 100 links in one another | goes on, though the page is no longer right at such a depth | the rest is shown as text or not nested any further |
| 13 | the line right below the title of a callout that is inside something else, such as a quote or a task | the page is right, but the position in the file that is recorded for a link, tag or item there can be wrong | records the right position |

### Tasks

What counts as a task will be **as in Obsidian**. This is a change from Notesmith today:

- **New:** tasks in numbered lists, with `*` or `+`, in quotes and callouts, and with `` `code` `` in their line. They will also be in dashboards and counts.
- **Gone:** tasks in comments, in HTML and in formulas, and those with an emoji in the box, such as `- [🎉]`.

Notesmith's own statuses and inline fields, `[key:: value]`, stay. Obsidian does not have those.

## Why these were chosen

Three questions decided. Can a note from somebody else do harm? Does copying Obsidian here help anybody? And what is lost for a normal note?

Notes come from many places: shared vaults, clipped web pages, agents. Notesmith shows them inside an app that can read and change all notes, so a note must not be able to run something, to imitate the app, or to reach out of its own page. Where Obsidian lets more through than that, safety comes first.

1. **Frames.** A frame runs the scripts of another site while the note is open, can send requests into the user's network, and can draw what it likes inside the note. A link leaves the choice to the reader. Sites that the user allows could come later.
2. **Styles.** With all of CSS a note can lay an invisible or faked element over the app's own buttons, or load something from the web unseen. Colour, size and space are what people use in notes.
3. **Names of the app.** The app recognizes its own links and checkboxes by such names. A note that has them could make a link that shows one note and opens another, or a checkbox that changes another task.
4. **Images from `file:`.** A page has no business with files of the computer outside of the vault. Images in the vault work as always.
5. **Forms.** A form can send a request with the rights of the app, or take the window to another page.
6. **Dialogs.** Browsers lay an open dialog over the text around it.
7. **`rel`.** With other values, the page that a link opens could steer the window that it came from, or learn where the reader came from.
8. **`__` and `name`.** Browsers make such names variables of the page. The app looks for one of them, `__TAURI__`, to know where it runs.
9. **`svg`, `math` and the like.** Browsers read the content of these elements by other rules, and most known ways around filters for HTML use that. What is lost are drawings pasted into a note as code; there are three other ways to have a drawing or a formula.
10. **A value over a blank line.** It does no harm, is very rare and nearly always a typing mistake. It would take a special rule for this one text.
11. **Bases.** The table is a feature of its own with filters, formulas and views, not a matter of reading Markdown. A card says that something is there and what it is.
12. **Depth.** Browsers stop nesting elements at 512, so such a page is broken in Obsidian too. The limit also keeps a small hostile note from using up memory and time. No normal note comes near it.
13. **Wrong positions.** Notesmith will use positions to update links when a note is renamed. With wrong ones it could change the wrong text. Here the mistake is Obsidian's, and copying it would put notes at risk.

**Tasks** follow Obsidian because the page and the lists of tasks must agree. Today a box can be visible that the lists do not know, and a hidden line can count as a task. With one rule for both, each box that can be clicked is a task, and each task can be seen. Whoever uses a vault in both apps finds the same tasks.

## Limits

These keep one note from using up memory or time, for the same reason as 12. Obsidian has none that are known. Normal notes do not reach them.

- A page is at most 64 MiB, and embedded notes together at most half of that. An embedded note that does not fit is a card with its name.
- A link of more than 64 KiB, or with more than 30 accents on one letter, finds no file.
- In HTML of a note, an element keeps 64 attributes, and 400 elements can be in one another.

## What is not compared

Some things are drawn by other programs. The comparison checks what they are given, not the drawing: formulas (MathJax), diagrams (Mermaid), colours of code, and the viewer for PDF files with its height.

## Where this is checked

- The rules in detail, with the notes that show them: [`plans/ofm-parser-design.md`](../plans/ofm-parser-design.md)
- How the comparison works: [`crates/notesmith-parity`](../crates/notesmith-parity/README.md) and [ADR 0026](adr/0026-obsidian-parity-gate.md)
