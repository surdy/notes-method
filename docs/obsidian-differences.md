# Differences from Obsidian

Notesmith has a new parser, `notesmith-ofm`, which is to show and index notes as Obsidian 1.16.2 does ([epic #309](https://github.com/surdy/notes-method/issues/309)). It is compared with the real Obsidian on thousands of notes. This page lists where the two differ **on purpose**. Any other difference is a mistake to be fixed.

The reading view, **Copy as HTML** (which Obsidian does not have, see [what is in it](view-modes.md#copy-as-html)), [tasks](#tasks), and the [links, tags, inline fields and properties](#links-tags-and-inline-fields) that the index has, with the note that each link leads to, go by it, and so does what renaming changes. Not yet the editor ([#326](https://github.com/surdy/notes-method/issues/326)): for that this describes what is to come. Only renaming and moving change notes on disk, namely the links to what was renamed.

The maintainer decided all of these from 2026-12-26 to 2026-12-30. A new one needs such a decision too. The numbers stay as they are, so new ones are at the end of a table.

## Summary

### HTML written in a note

| # | In the note | Obsidian | Notesmith |
|---|---|---|---|
| 1 | `<iframe>`, also a video from YouTube | shows the other page in the note | shows a link to it; nothing for a frame without a real address, such as `src=""`, `src="about:blank"` or only a `srcdoc` |
| 2 | `style="…"` | all of it counts | only text, colour, size, space, the bullets of lists, text in at most four columns and how an image fits (`object-fit`) count, and sizes only up to about 1,000 pixels; nothing negative, calculated or measured by the window; [which others go](#styles-that-go) |
| 3 | names that the app itself acts on, such as the class `internal-link`, `data-href`, or those of task checkboxes | stay | go |
| 4 | an image with an address that starts with `file:`, in Markdown too | tries to show it | no image, only its text |
| 5 | `<form>` | stays | goes; its fields and text stay |
| 6 | `<dialog>` | stays | goes; its text stays |
| 7 | `rel` of a link | can be set by the note | is always `noopener nofollow` |
| 8 | an `id` or a `name` that starts with `__`, `notesmithCaptures` or `requestIdleCallback`, which are names that the app itself looks for, and `name` on an image | stay | go |
| 9 | `<svg>`, `<math>`, `<template>`, `<noscript>`, `<xmp>`, `<plaintext>` | some are shown | go, with all that is in them |
| 10 | broken HTML, wherever it would otherwise affect something outside of its place; [the cases](#broken-html) | as a browser repairs it | tidied up in another way, so it can look different |
| 15 | anything but choices in a dropdown, `<select>`, such as bold text or an image | nearly all of it stays | only `<option>`, `<optgroup>` and `<hr>` stay; of the rest only the text |
| 21 | a comment, `<!-- … -->`, and a `<` right before a letter, a digit, `_`, `/` or `!` that starts no tag, in the same paragraph, heading, item, cell or any other HTML element, with no other element there, such as `I <3 this <!-- c -->` | hides all of it, the text too | shows the text |
| 22 | an `id` or a `name` that browsers also use for something of their own, such as `title`, `name`, `links`, `images` or `part` | goes | stays, so a link to that place works |
| 23 | attributes that do something by themselves or to something else in the app: `autoplay`, `popovertarget`, `popovertargetaction`, `command`, `commandfor`, `usemap`, `ismap`, `pattern`, `for`, any `tabindex` but 0 and -1, `aria-live`, `aria-modal`, `aria-owns`, and the values `alert`, `log`, `status`, `timer`, `marquee`, `dialog`, `alertdialog` and `application` of `role` | stay | go; the element and its text stay |
| 24 | the name of an element of a drawing as a tag outside of `<svg>`, such as `copy <path> to` or `a <text>b</text> c` | drops the element with all that is in it, which can be the rest of the paragraph | drops only the tag; the text stays |
| 25 | a style on something around a table, such as `<div style="color:#888; margin: 0 auto">` | is written anew by the browser: `color: rgb(136, 136, 136); margin: 0px auto` | stays as the author wrote it |
| 26 | a `dir` with a value other than `ltr`, `rtl` and `auto`, such as `dir="left"` | stays | goes |
| 27 | text in columns inside of text in columns, more than two levels deep | in columns on each level | in columns on the outer two levels; further in only `columns` and `column-count` go, and the text is all there |
| 27 | very much text or a very long table in columns ([how much](#limits)) | in columns | not in columns, the inner ones first; the text is all there |
| 27 | columns that would be higher than about 20 million pixels, such as 15 KB of text with letters 1,000 pixels high | in columns, if the browser ever ends | not in columns |
| 28 | a comment or a `\` in a style, such as `color: red/* x */` and `color: r\65 d` | stay | are left out, with the same meaning: `color: red`. A style goes if its value cannot be written without a `\`, such as `font-family: a\ b` |

Image files with the ending `.svg`, formulas in `$…$` and Mermaid diagrams are not affected by 9.

Images, sound and video from the web load as soon as a note is open. That is **as in Obsidian**, and was decided at the same time.

#### Broken HTML

These are the cases of 10 that are known:

- a heading that starts inside another heading
- a link that starts inside another link, in a table but outside of its cells, or after a `<marquee>` that was not closed and that something around it has ended: only the outer link stays. In a cell, and in a `<marquee>` that is closed, both links stay.
- a link that is not closed around more than eight blocks
- a table in HTML that starts inside a paragraph, such as `a <table>…</table>`: Notesmith ends the paragraph before the table, as any browser does with a standard page, and Obsidian has the table inside it. Text that is in the table but outside of its cells is in the same line as `a` in Obsidian, and in a line of its own in Notesmith, between `a` and the table. The order is the same.
- an unknown tag, or an `<object>`, that ends while formatting inside it is still open, such as `<x><b>a</x>b`: what looks the same can be in one element here and in two there.
- a comment, a `<style>` or a `<title>` that starts in the title of a callout that can be folded, and is not closed: the callout has nothing below its title in both, but here it still counts as folded.
- a value in double quotes without its second `"`, such as `<div title="a`, a blank line and more text: Obsidian shows nothing of the text up to the next `"` of its page, which can be one of its own, such as that of a link or a heading, or of all of it. Notesmith shows that text, unless the next `"` is one that is typed in the note: up to there it is a part of the value, as in Obsidian.

### Other notes

| # | In the note | Obsidian | Notesmith |
|---|---|---|---|
| 12 | an embedded base, `![[a.base]]` | a table that can be used | a card with the name of the file |
| 13 | very deep nesting: more than 400 quotes, 200 lists, 199 callouts or 133 callouts in titles in one another. A link inside of 100 others is still a link, a deeper one is not | goes on much further | what is deeper is shown as text |
| 14 | what is found in some places, such as a link, a tag or an item: on the line right below the title of a callout that is inside something else, such as a quote or a task; on the first line of a list, quote, callout or footnote that starts right after a closed comment, on the line with the `%%` that closes it; on the first line of a `%%` comment that is a block of its own, such as `%%[[a]]`; and on the first line of a list, quote, callout or footnote at the start of a file with two byte order marks | what is seen is right, but the position in the file that is recorded can be wrong, and so can the text that the page keeps for a heading there (`data-heading`) | records the right position and the right text, always |
| 16 | a block of code with the language `base` or `query` | a live table, or a live list of what a search finds | the text of the block, as code |
| 17 | only with strict line breaks on: a web address in capitals that begins a line below another one, which does not end with two spaces or a `\`, with formatting, a link or another address right behind it, such as `HTTP://EXAMPLE.COM[[Note]]` | no link for the address; what is behind it works | all of it is plain text |
| 18 | half of a character in the properties, written as a code, such as `"\ud83d"`, which is the first half of an emoji | keeps the half, which cannot be shown | has the sign `�` in its place |
| 19 | a task that is not done but has something in its box, such as `- [/]` or `- [?]` | its box has a tick | its box has a dash; done and cancelled ones, `- [x]` and `- [-]`, have the tick |
| 20 | a Markdown image whose address holds the file itself, `data:`, but does not say that it is an image, such as `![](data:text/html,a)` | keeps the address | no image, only its text; those with `data:image/` stay |
| 29 | a link inside a longer text of a property, such as `about: see [[A]] and [[B]]` | text; only a property, or an item in one, that is a link as a whole counts | counts as a link, in the index and in lists of links, and gets the new name if the note is renamed |
| 30 | a whole number in the properties with more than about 16 digits, beyond 2^53, such as `id: 1234567890123456789` | rounded, to `1234567890123456800` | stays exactly as it is written |
| 31 | a link such as `[[Ada Lovelace]]` where no file has this name, but a note has it as its `title` | leads nowhere, and a click makes a new note | leads to that note |
| 32 | a note is renamed, and another one has a link to it in its properties | the properties are written anew: quotation marks, comments, empty lines and the form of lists change | only the name in the link changes; comments, quotation marks, lists, line endings and a byte order mark stay |
| 33 | a note is renamed, and a link to it has its folder, such as `[[projects/Plan]]` | the shortest link that leads there, such as `[[New Plan]]`, which can add a folder or drop it | the folder stays as it was written: `[[projects/New Plan]]`. One is added only if the link would lead to another note without it |
| 34 | a note gets a name with `#`, `^`, `[` or `]` | links get that name, and lead nowhere from then on | says so before; if you go on, the note gets its name and the links stay as they are |
| 35 | a note is renamed, and another one has its address in a definition, such as `[plan]: Plan.md` | the definition stays, and leads nowhere | has the new name too |

### Tasks

What counts as a task is **as in Obsidian**: on the page, in the index, in lists and counts, in SQL, for agents and for the command line. Before, Notesmith took each line for one that begins with `- [ ] `. So there are:

- **New:** tasks in numbered lists, with `*` or `+`, in quotes and callouts, with `` `code` `` in their line, and with a tab or several spaces where one is usual. Also several on one line, as in `- [ ] - [ ] text`. In the reading view they can all be clicked.
- **Gone:** tasks in comments, in HTML and in formulas; lines that are indented so far that they are code or go on with the text before; and those with most emoji in the box, such as `- [🎉]`. A few old signs such as `☀` still work there. Rarely also: those behind a special space such as a no-break space, and those in a note that is too large to be parsed, with about a million tasks or four million lines. The daemon names such a note in its warnings. A task inside of more than 200 lists is none either (difference 13), and nothing warns about that.
- **Another number:** `line_number` counts from the start of the file. Before, the properties did not count. The `id` of each task in SQL is another one, once.

To see what this changes in a vault, run [`notesmith vault task-changes`](cli.md#vault-task-changes). It only reads.

Notesmith's own statuses and inline fields, `[key:: value]`, stay. In the reading view a click does what it does today: `[/]` becomes done, and what is done or cancelled becomes open. Obsidian does not have those. Dates and signs in the text of a task, such as `📅 2026-01-02`, are text, as before. In a task, only a field that is really something else no longer counts, such as the link `[[a:: b]]`, or `\[a:: b]`, where the backslash says that it is text.

**How a task looks:** the bullet or the number of the list is before the box, as in Notesmith today. Obsidian shows only the box.

### Links, tags and inline fields

What is a link or a tag in the text of a note is **as in Obsidian**: in the index, in SQL, for agents, in the statistics and in the panel beside a note. Before, Notesmith searched for them with patterns. So there are:

- **New:** tags with letters beyond A to Z, such as `#über`, or with a digit at their start, such as `#2a`; tags right behind formatting, as in `*#a*`; images of the vault in Markdown, `![a](b.png)`, which are embeds; Markdown links with spaces in `<…>`; and what is behind a single `` ` `` that looked like the start of code.
- **Gone:** those in HTML, `<!-- … -->` too, in formulas and in code that is only indented; tags right behind a bracket, as in `(#a)`, which are text for Obsidian; and all of a note that is too large to be parsed. **Those in `%%…%%` stay**, as in Obsidian.
- **Not the same:** the address of a Markdown link is the name of the file, `b c.md` and not `b%20c.md`. `[[a\|b]]` in a table leads to `a`. A `mailto:` or another address of a program is one to elsewhere, and not to a file. An embed of a part, `![[a#b]]`, counts for the note `a`.
- **Another number:** `line_number` of a link counts from the start of the file, as with tasks. Before, the properties did not count.

**A note that is too large to be parsed is not one without links.** The index says that they are unknown: `links_unknown` in [`v_notes`](sql-views.md#v_notes), `unknown` in the [statistics](mcp.md#vault_stats), where it is no orphan, a line in the panel beside a note, and a warning of the daemon. **The same goes for a note with a part that is nested too deep** (number 13 above): the index has what was found, and says that there may be more.

**Properties** are read as Obsidian reads them, too. So there are:

- **New:** the properties of a note with a byte order mark at its start, or with spaces behind the last `---`. A tag in `tags: one`, or under `Tags`, in any case of its letters. A Markdown link to a file, such as `up: "[a](b.md)"`.
- **Gone:** all properties of a note in which Obsidian cannot read them, for example because a name is there twice. The daemon names the note in its warnings. In `tags`, what is no tag for Obsidian: a text with a space or a comma, or of digits only, such as `project x` or `"2024"`. The text itself stays in the property.
- **Not the same:** `1.0` is the number `1`, and `010` is `10`, as in Obsidian. Whoever needs the zeros writes quotation marks, `"010"`.
- **As before:** a link inside a longer text counts (number 29 above), and so do all digits of a large whole number (30). `tag` is not `tags`.

Properties count even if the text of the note is too large to be parsed.

Inline fields, `[key:: value]`, are Notesmith's own and stay. A field no longer counts if its bracket is that of something else, such as the link `[[a:: b]]`, `[a:: b](c)`, or `\[a:: b]`, or if it is in a formula.

To see what this changes in a vault, run [`notesmith vault index-changes`](cli.md#vault-index-changes). It only reads. Notes are not changed; the index is made anew once.

### Styles that go

Decided on 2026-12-30: these go. All were tried in the app, in Chromium and WebKit.

| Style | Why |
|---|---|
| `height`, `max-height` and the logical `block-size`, `max-block-size`, but not on images, sound, video, `<hr>` and some fields | with a low one, text runs over the title of an embedded note behind it, or one embedded note lies over the next |
| `line-height` below the size of the text, and any with a unit or a `%`, such as `24px` or `150%`, also in `font`; plain numbers from 1 to 10 and `normal` count | lines lie over one another. With a unit all text inside has lines of the same height, also text that is larger, so nobody can say from the style alone whether they are high enough |
| `aspect-ratio` | makes a note hundreds of thousands of pixels high, whatever the limit for sizes is |
| `zoom` | makes text larger than the limit for sizes |
| `float` | puts text beside the title of the next embedded note, as if it belonged to it |
| `outline`, `box-shadow` | paint behind the title of an embedded note, which cannot be read if it has the same colour |
| `writing-mode` | text can run out of its place into the margin |
| `font-size-adjust` | could make text larger than the limit for sizes; not seen in the test |
| `display` | is about where things are, not about text, colour, size or space; no harm was seen |

These go too, by the same reasons. They were found later, by tries and measurements in WebKit:

| Style | Why |
|---|---|
| a text of more than 20 letters in place of the bullets of a list | each item has it again, and a long list then stops the window |
| `text-shadow` in a unit that goes by the size of the text, such as `em`; more than four shadows | beside large text the shadow is far away, over other text; many of them take WebKit half a minute |
| `text-wrap: balance` and `text-wrap: pretty` | WebKit takes up to 70 times as long for long paragraphs |

And these, which are rare in notes. A `*` stands for all names that begin so, and a name also stands for its spellings with `-webkit-`, `-moz-`, `-ms-` or `-o-` before it, such as `-moz-columns`. Styles that count do so only under their plain name, so `-webkit-border-radius` goes, too.

| Group | Styles | What is seen in Notesmith |
|---|---|---|
| Boxes beside one another, and gaps under their old names | `flex*`, `order`, `grid*`, `justify-*`, `align-*`, `place-*`, `-webkit-box-*` | nothing more than without `display`, which goes already |
| Columns, beyond the two that count | `column-width`, `column-height`, `column-wrap`, `column-rule*`, `column-fill`, `column-span`; `columns` and `column-count` without a plain number from 1 to 4 | text in one column; columns without a line between them or a heading across |
| Lines and signs on text | `text-decoration-thickness`, `text-decoration-skip`, `text-decoration-inset`, a number in `text-decoration`, `text-underline-offset`, `text-emphasis*`, `-webkit-text-stroke*`, `-webkit-text-fill-color` | the usual line, no dots over letters, no outline of letters |
| Details of fonts | `font-feature-settings`, `font-variation-settings`, `font-synthesis*`, `font-palette`, `font-optical-sizing`, `font-language-override`, `font-variant-emoji`, `font-width`, `font-smooth`, `-webkit-font-smoothing`, `-moz-osx-font-smoothing`, `text-rendering`, `text-size-adjust` | hardly anything |
| Details of lines | `text-overflow`, `line-clamp`, `text-orientation`, `text-combine-upright`, `text-box*`, `text-autospace`, `text-spacing-trim`, `text-align-all`, `hyphenate-*`, `hanging-punctuation`, `ruby-*`, `quotes` | hardly anything; all lines are there |
| Colours of the app's own parts and of drawings | `caret-color`, `color-scheme`, `scrollbar-color`, `print-color-adjust`, `forced-color-adjust`, `-webkit-tap-highlight-color`, `fill*`, `stroke*`, `stop-*`, `flood-*`, `lighting-color`, `paint-order`, `color-interpolation*`, `marker*`, `vector-effect`, `shape-rendering`, `text-anchor`, `dominant-baseline`, `alignment-baseline`, `baseline-shift` | nothing in text; fields look as in the rest of the app |
| Details of backgrounds and borders | `background-size`, `background-position*`, `background-repeat*`, `background-clip`, `background-origin`, `background-attachment`, `background-blend-mode`, `border-image*`, `box-decoration-break`; inside of `background` they count | a gradient or an edge of another form |
| Tables | `caption-side`, `table-layout`, `empty-cells` | the title of a table above it, and widths by what is in the cells |
| Counting, and text that a style writes | `counter-*`, `content`, `initial-letter*`, `orphans`, `widows` | hardly anything |
| Images | `object-position`, `image-rendering`, `image-orientation` | the middle of a cut image; no hard pixels |
| Fields and the pointer | `appearance`, `resize`, `field-sizing`, `cursor`, `scrollbar-width`, `scrollbar-gutter` | the usual fields and the usual pointer |
| Places and layers | `position*`, `top`, `right`, `bottom`, `left`, `inset*`, `z-index`, `clear`, `isolation`, `transform*`, `translate`, `scale`, `rotate`, `perspective*`, `backface-visibility`, `offset*`, `shape-outside`, `shape-margin`, `shape-image-threshold`, `margin-trim`, `anchor-*`; `vertical-align` with a number | everything is where it would be without them |
| Hiding and cutting | `overflow`, `overflow-x`, `overflow-y`, `overflow-block`, `overflow-inline`, `overflow-clip-margin`, `overflow-anchor`, `overscroll-behavior*`, `clip`, `clip-path`, `clip-rule`, `visibility`, `content-visibility`, `mask*`, `contain`, `contain-*`, `container*`, `-webkit-text-security` | all of the text; something wide does not scroll by itself, only a table does |
| Effects | `filter`, `backdrop-filter`, `mix-blend-mode` | the plain colours |
| Movement and scrolling | `transition*`, `animation*`, `scroll-*`, `timeline-scope`, `view-timeline*`, `view-transition-*`, `will-change` | nothing moves |
| Everything at once | `all` | the other styles of the element |
| Clicks, print and speech | `pointer-events`, `user-select`, `touch-action`, `-webkit-user-drag`, `-webkit-user-modify`, `-webkit-touch-callout`, `break-*`, `page-break-*`, `page`, `size`, `speak*` | nothing |
| What browsers do not know | `--*`, `mso-*`, `tab-stops`, `panose-1`, `ime-mode`, `layout-grid*`, `-webkit-margin-*`, `-webkit-padding-*` | nothing; the last two are old names, whose space is missing |

Of styles that count, these values go:

| Value | Why |
|---|---|
| `text-shadow` that is more than about 20 pixels away or wide | it lies over other text |
| units that go by a container, such as `cqw`, `cqh`, `cqi`, `cqb`, `cqmin` and `cqmax` | without a container they go by the window |
| the units `cap`, `ic`, `rlh`, `rcap`, `rch`, `rex` and `ric` | rare, and how large they are depends on the font |
| `-webkit-fill-available`, and gradients with such a start, such as `-webkit-linear-gradient` | old spellings, with others that count |
| what no browser can read, such as `color: #ggg`, `width: 1fr`, or a `"` alone with no readable declaration behind it | it has no effect in Obsidian either |

A declaration with a comment or a `\` in it counts by what a browser reads in it, so `color: r\65 d` is `color: red`, and is written so (28). Not decided is what is right for a quote that is not closed and takes a readable declaration with it, as in `";color: red`.

Gradients count, but at most four in one `background`, and on one page about 200, or 20 that repeat or are laid as tiles: they are painted again and again where they lie over one another, and WebKit then takes seconds.

## Why these were chosen

Three questions decided. Can a note from somebody else do harm? Does copying Obsidian here help anybody? And what is lost for a normal note?

Notes come from many places: shared vaults, clipped web pages, agents. Notesmith shows them inside an app that can read and change all notes, so a note must not be able to run something, to imitate the app, or to reach out of its own page. Where Obsidian lets more through than that, safety comes first.

1. **Frames.** A frame runs the scripts of another site while the note is open, can send requests into the user's network, and can draw what it likes inside the note. A link leaves the choice to the reader. Sites that the user allows could come later. A frame without a real address is empty until a script fills it, or has its page in the note itself, so there is nothing that a link could lead to.
2. **Styles.** With all of CSS a note can lay an invisible or faked element over the app's own buttons, or load something from the web unseen. Colour, size and space are what people use in notes. Decided on 2026-12-29: negative numbers, `calc()`, `var()` and other functions that are not a colour (`color-mix()`, `color()` and `light-dark()` are one and stay, and so do gradients in a background), and units of the window such as `vw` and `vh` go as well, also inside a colour, so `lab(50% -20 30)` and `hsl(-20deg 50% 50%)` do not count either. A negative space can put a text over other parts of the page. How large a calculated value or one of the window is, only the browser knows, so the limit could not be kept. Only the style goes, the text itself always stays. Decided on 2026-12-30: the [other styles that go](#styles-that-go) do so first of all because a note from somebody else must not cover the app, and most of them so that text stays readable; they are rare in notes, and the note itself is never changed. Also decided on 2026-12-30, about all the others that were found: text in columns and `object-fit` count, because their loss is plain to see and they stay inside their own box; at most four columns, as more of them are too narrow to read. So do names of fonts that begin with `-`, such as `-apple-system`, which are common in clipped pages, and declarations with a comment or a `\`. The rest goes for one of three reasons. It can cover, move or hide other parts of the page or slow it down: places, layers, cutting, effects, movement, shadows far away, and numbers in `vertical-align`. It says how something looks that belongs to the app: fields, the pointer, bars. Or a reader sees next to nothing of it, and each kind that counts has to be tried and kept safe: details of fonts, lines and backgrounds, and what has no effect in a note at all.
3. **Names of the app.** The app recognizes its own links and checkboxes by such names. A note that has them could make a link that shows one note and opens another, or a checkbox that changes another task.
4. **Images from `file:`.** A page has no business with files of the computer outside of the vault. Images in the vault work as always.
5. **Forms.** A form can send a request with the rights of the app, or take the window to another page.
6. **Dialogs.** Browsers lay an open dialog over the text around it.
7. **`rel`.** With another value, the page that a link opens could steer the window that it came from. One value for all links is simple to rely on. It also means that a note cannot ask for `noreferrer`.
8. **`__` and `name`.** Browsers make such names variables of the page. The app and the libraries in it look for some of them: for `__TAURI__` to know where it runs, for `notesmithCaptures` to take texts from links, and for `requestIdleCallback` to colour the text in the editor. A note that has such a name could break that.
9. **`svg`, `math` and the like.** Browsers read the content of these elements by other rules, and most known ways around filters for HTML use that. What is lost are drawings pasted into a note as code; there are three other ways to have a drawing or a formula.
10. **Broken HTML.** Notesmith writes the HTML of a note anew, so that a browser has nothing left to repair. Otherwise a note could change what is behind it on the page, for example turn the app's own text into a link. Some cases cannot be written that way and still look the same. The rule is for broken HTML only: what is valid, and notes without HTML, look as in Obsidian unless this page says otherwise.
11. **A value over a blank line** was a difference until 2026-12-30. It is as in Obsidian now, and the number stays free.
12. **Bases.** The table is a feature of its own with filters, formulas and views, not a matter of reading Markdown. A card says that something is there and what it is.
13. **Depth.** The limit keeps a small hostile note from using up memory and time. Browsers also stop nesting elements at 512, so a page of so many quotes or callouts comes apart in Obsidian too. No normal note comes near it.
14. **Wrong positions.** Notesmith will use positions to update links when a note is renamed. With wrong ones it could change the wrong text. In these places the mistake is Obsidian's, and copying it would put notes at risk. So this is the rule for all of them, also for those that are found later: where Obsidian records a wrong position, Notesmith records the right one.
15. **Dropdowns.** Only the newest browsers keep other elements in a dropdown; older ones drop them and read what follows in another way. HTML that two browsers read differently is a known way around filters. This can be looked at again when all of them agree.
16. **Live blocks.** As with 12: a table or a search that is kept up to date is a feature of its own. The text of the block stays readable, and works again in Obsidian. The output of Obsidian that Notesmith is compared with has `query` as code, too, because the list is only added in its window.
17. **Addresses in capitals.** Obsidian reads such a line in two ways. With strict line breaks off, which is how it comes, and in its own index, what is right behind the address belongs to it, and Notesmith does the same. Only with the setting on, and after an ordinary line ending, it reads the line in another way. To copy both, Notesmith would have to read such notes twice, for something that hardly ever occurs.

18. **Half a character.** The language that Notesmith is written in keeps only text that is valid, and half a character is not. No program shows it as anything useful. Only the page and the index have the sign; the file keeps what was written.
19. **Tasks in between.** A tick says "done", and a click on such a box is what makes it done. The editor has the dash already for the statuses that Notesmith knows, such as `[/]`.
20. **`data:` addresses.** Such an address can hold a file of any kind, a web page with scripts too. In an image a browser does not run it, so this is for caution: nothing else that reads the page can take it for something to open. What is lost is an image whose address names another kind, or none, which a browser may still have shown. In HTML, `<img>`, `<audio>` and `<video>` keep all `data:` addresses, as sound and video need other kinds.
21. **Text that disappears.** In Obsidian this looks like a precaution, against a comment that is read in two ways. Notesmith writes each tag anew and no comment at all, so nothing is left that could be read in two ways. And copying it would let text of the reader disappear without a word.
22. **`id` and `name` of browsers.** Obsidian drops them because a page could take an element for something that belongs to the browser. An `id` never replaces a name that the browser has, and a `name` could only do so on a form, a frame, an embedded object or an image, where Notesmith leaves it out. So there is no harm in them, and without them a link to such a place, such as `[up](#title)`, leads nowhere. In the app, the `name` of a field has a prefix, as it only groups fields, and elements other than fields, `details` and `a` lose theirs, as it does nothing there.
23. **Attributes that do something.** Opening a note must not start a sound, and a click on a word in it must not press a button of the app: `for`, `command` and `popovertarget` act on whatever has that `id`, and an `id` of a note can be the same as one of the app. `usemap` and `ismap` change where a click on an image leads. A `pattern` is run by the browser, and one that is made for it can stop the window for minutes. Another `tabindex` would put a note before the app for those who use the keyboard. With the `aria` names and the roles a note could talk over the app in a screen reader, or tell it that the app is not there. What people write to describe something, such as `aria-label`, `lang`, `width` or `align`, stays. A `<label>` around its field works without `for`. Attributes that have no effect where they stand, such as `method` or `src` on a `<div>`, go too.
24. **Names from drawings.** Words such as `path`, `text`, `line`, `image`, `filter` and `view` in `<…>` are mostly placeholders that somebody wrote in a note. Obsidian drops what follows without a word. Outside of a drawing such a tag does nothing for a browser, so the text can stay without any risk.
25. **Styles as they were written.** Obsidian does not mean to change them. It lets what is around a table scroll, and with that its browser writes the whole style anew. Both say the same and look the same, and with the author's own words a copied page is what was written.
26. **Directions that do not exist.** No browser does anything with such a value, so nothing changes for the reader, and an attribute without an effect is not kept elsewhere either, see 23.
27. **Columns inside of columns.** With each level the browser has to try the layout of all that is inside several times over, so the time multiplies: twelve levels freeze the window for 40 seconds. Further in only the columns go. This is done by the app and not by the library, so the page of the library still has them all. For the same reason there is a limit for all columns of a page together: every change of the width of the window lays them out again, and that shall take no more than about two seconds. A table counts for much more than text, as the browser of the desktop app lays out each of its cells again and again: 2,100 rows took it about four seconds. Columns that are too high go because Chromium cannot count so many pixels, and never ends. If a page has much text such as `W W W W`, its letters are not moved nearer to one another (kerning): 6 KB of that in columns took Chromium 39 seconds, and now less than a tenth of one. The same goes for much text in columns in a font, a spacing or a case that a style sets, as nobody knows how its letters fit. Small capitals are slow without kerning too: there a long paragraph is parted into several, and the inner columns go sooner. If something in a paragraph with such a slow style also says in which order letters are, such as `<bdo>` or `unicode-bidi`, a part could show them in another order than the whole. So that paragraph stays in one piece: all of its columns go if it has more than about 9,000 letters, and without columns a very long one takes longer to show. In usual text, a `<bdi>` changes nothing about the columns.
28. **Comments and backslashes in styles.** With them a note could try to hide a style that has to go, such as one that loads something. Nobody sees them on the page, and a browser reads the same without them. So the page says plainly what counts, and the note itself keeps them. A single declaration goes, and the others stay, if what it means cannot be written without a `\`: a name with a sign that no name can have otherwise, such as the space in `font-family: a\ b` or the `%` in `width: 50\%`, which is no percentage for a browser; a word that would be a number without it, such as `1\65 3`; and a text in quotation marks that has a `\`, a `;` or a line ending in it, or both kinds of quotation marks. All of these are very rare. `\-a`, `Caf\e9` and `"a\"b"` stay.

29. **Links in the text of a property.** Notesmith has always counted them, and people and agents write sentences into properties, such as a summary that names two notes. Without this, such a note would vanish from the backlinks of the others. For the same reason such a link gets the new name when the note is renamed: it would lead nowhere from then on. Obsidian reads the same file as ever; only its own list of links is shorter.

30. **Large whole numbers.** A rounded number is a wrong one. Numbers that long are mostly IDs, for which somebody searches, and which lead to nothing or to something else if a digit changes. The note itself is not changed either way, neither here nor in Obsidian.

31. **Links by title.** Notesmith shows notes by their `title`, so people write links with it, and these have always worked here. The name of a file comes first, so each link that leads somewhere in Obsidian leads to the same note here. Only links that would lead nowhere get a target this way.

32. **Properties when a note is renamed.** Renaming one note can change hundreds of others that you did not open. Whoever compares versions, as with Git, should see the link there and nothing else, and a comment in the properties is not to be lost.

33. **Folders in links.** A folder in a link was written on purpose, and is often there because another note has the same name or may get it. A rename is about the name, so nothing else changes.

34. **Names that no link can have.** These signs mean something in a link: what is behind `#` is a heading, and `]]` is its end. A link that stays as it is says at least which note was meant, and is right again if the note gets its old name back.

35. **Definitions.** A definition is the address of a link that is written elsewhere in the note, and it leads to the note in the reading view as any other. Without this, such a link would lead nowhere after the rename.

**Tasks** follow Obsidian because the page and the lists of tasks must agree. Before, a box could be visible that the lists did not know, and a hidden line could count as a task. With one rule for both, each box that can be clicked is a task, and each task can be seen. Whoever uses a vault in both apps finds the same tasks.

## Not there yet

Some things of Obsidian are still missing. They were left for later, each as work of its own, because they need large libraries or looser rules in the app:

- **Formulas and Mermaid diagrams** are not drawn. What was written is shown instead.
- **PDF files** in a note are a card with the name, without a viewer.

## Limits

These keep one note from using up memory or time, for the same reason as 13. Normal notes do not reach them. The ones that somebody could notice:

- **The page of a note** is at most 16 MiB in the reading view, and so is the note, with at most 100,000 tasks. If it would be larger, or if a note is made so that reading it takes far too long, Notesmith says so instead of showing it.
- **Embedded notes**: a page shows at most 5,000 of them, reads at most 64 MiB for them, and has limits on memory and work. One that does not fit is a card with its name. If the room for the page or the work is used up, those after it are cards too.
- **Properties** that are nested some hundred deep, or that repeat themselves by references without end, are not read. The rest of the note is.
- **Links**: one of more than 64 KiB finds no file. With more than 30 accents on one letter, a different way to write the same letters may not be recognized.
- **Text in columns** (27): an article of more than about 850 KB, a list of more than 500 KB or a table of more than 1,100 rows is not in columns. For columns inside of columns, the inner ones go from about 500 KB, 200 KB or 900 rows on. Text in small capitals, with a shadow, or with a style for its direction counts for about twice as much. All that is in columns on a page counts together.
- **HTML in a note**: 400 elements in one another, 64 attributes for an element, and a limit on how often a browser would have to start an element again that was not closed.

The exact numbers are in [`plans/ofm-parser-design.md`](../plans/ofm-parser-design.md).

## What is not compared

Some things are drawn by other programs. The comparison checks what they are given, not the drawing: formulas (MathJax), diagrams (Mermaid), colours of code, and the viewer for PDF files with its height.

## Where this is checked

- The rules in detail, with the notes that show them: [`plans/ofm-parser-design.md`](../plans/ofm-parser-design.md)
- How the comparison works: [`crates/notesmith-parity`](../crates/notesmith-parity/README.md) and [ADR 0026](adr/0026-obsidian-parity-gate.md)
