# Headless Obsidian capture

Saves what a pinned Obsidian (1.16.2) makes of a folder of Markdown files: the raw HTML
it renders and the metadata it indexes. No display, no clicks, no network during the
capture.

```
tools/obsidian-capture/capture.py --out DIR --vault FOLDER
```

This captures every `.md` file in `FOLDER`, so a new test case needs only a new file.
Name some documents after the options to capture only those; the rest of the folder is
still there for links and embeds. Without `--vault` it captures the 20 formatting
fixtures in `test-fixtures/obsidian-export-vault`.

`FOLDER` is copied without its hidden files; the original is never opened. Symbolic
links and file names that are not UTF-8 are refused. So is a note `a.md` next to a folder
`a.html` or `a.json` that holds notes, because their output would collide. `DIR` must be
new or empty.

| Option | |
|---|---|
| `--jobs N` | Obsidians to run at a time. Default: half the CPUs, at most 8. Does not change the output |
| `--reading-view N` | documents to capture from Reading view as well. Default: 200 |
| `--timeout SECONDS` | limit for the capture itself, without the first-time setup. By default every launch may use up its own 60 s, so bad documents cannot end the run |
| `--work WORK` | folder that keeps what is done until the end. See [below](#stopping-and-going-on) |
| `--resume` | go on with what is in `WORK` |

## Stopping and going on

Without `--work`, a run that ends early leaves nothing. With it, `WORK` keeps the result of every
launch of Obsidian that is done, and a later run makes only the others:

```
capture.py --out DIR --vault FOLDER --work WORK            # begins; WORK must be new or empty
kill -USR1 PID                                             # pauses
capture.py --out DIR --vault FOLDER --work WORK --resume   # goes on
```

- **To pause**, send `SIGUSR1` to `capture.py`, and to no other process. It finishes the launches
  under way, which takes at most a minute, and exits with 4. If nothing was left to do, it ends as
  usual.
- **After any other end**, such as `SIGTERM`, a crash or a failure, `--resume` works too. Only the
  launches under way are lost. So are launches that timed out right before, as long as no other
  launch had followed in the same container.
- **`--resume` refuses** if this tool, Obsidian, the vault, the documents, or `--reading-view` is not
  the same as at the beginning, and names what differs. Everything in the vault counts that Obsidian
  could see, also empty folders. `--jobs` and `--timeout` may change.
- **A result is kept whole or not at all.** It appears in `WORK` in one step, with a hash. What is
  damaged all the same, say by a power cut, is made again. What would fail the run is not kept.
- **`DIR` is the same** as from one go, and also appears only at the end. Then `WORK` is deleted; if
  that fails, there is a warning, and the exit status stays as it is. All
  documents are judged only then, by the same rules. A document that failed or timed out is not tried
  again. Only the count of [10 documents that time out in a row](#what-is-rejected) begins again, as it
  does in each container.

Every launch is for one capture, in a new process with a new profile, and no result depends on
another. A container that goes on is like one more job. `test_e2e.py` captures the same documents in
one go and with two pauses, and compares them.

Every minute, a line on standard error says how many launches are done.

`WORK` must be apart from `DIR` and `FOLDER`. It holds the captured text of the notes, so treat it like
them. If the tool makes it, only its owner can read it; a folder that is there already keeps its mode.
Do not put files of your own into it. Delete it if you do not go on.

## Output

- `html/strict-off/<path>.html`, `html/strict-on/<path>.html`: `container.innerHTML`
  after `MarkdownRenderer.render`, unmodified, with Obsidian's "Strict line breaks"
  setting off and on
- `metadata/<path>.json`: what Obsidian indexed about the document
- `reading-view/<path>.html`: the sample from Reading view
- `rejected/1/...`, `rejected/2/...`: both versions of every capture that was rejected
- `capture.json`: the versions Obsidian reported, the hashes of Obsidian, of this tool
  and of the folder, the settings, everything about the environment that shapes the
  output, the documents, and what was rejected and why. The hash of the folder covers
  its visible files, not empty folders, which git does not carry. `files` holds the
  sha256 of every other file in `DIR`, so that later edits can be detected

`<path>` is the document's path without `.md`. Only `documents` in `capture.json` says
what was captured; do not go by the files.

**Exit status:** 0 if everything was captured. 3 if some captures were rejected: `DIR`
is there, but lacks them. 1 if the run failed: there is no `DIR`. 4 if it was paused: there is
no `DIR` yet.

A document may render to nothing, for example one that holds only a block comment. It
is then saved as an empty file and marked `"empty": true`. For the 20 fixtures that is
a failure.

### Notes that git cannot carry

A name such as `Bücher.md` can be written with `ü` as one character (NFC) or as `u` and a
combining mark (NFD), and Obsidian has rules for either. Git on macOS turns NFD names into NFC
when it reads a folder, so there a checkout with an NFD name never looks clean. So such notes
are not files in the repository: the hidden file `.made-notes.json` in `FOLDER` lists them, and
they are made in the copy that Obsidian sees:

```json
{"shared/Bu\u0308cher.md": "The text of the note\n"}
```

Paths must end in `.md` and not exist yet. These notes can be linked to and embedded, but are no
documents, so they have no output of their own. Obsidian calls them by the NFC name, also in
`resolvedLinks`. `capture.json` has the hash of the list as `made_notes_sha256`.

A name with a no-break space belongs there, too. Obsidian has a plain space in its place, so the
note is not found under its own name, and as a document it would fail the run.

**Do not use this for two names in one folder that differ only in case or in NFC and NFD**, which
macOS and Windows take for the same file. On Linux both can exist. For a pair in NFC and NFD,
Obsidian has no stable answer: in 96 launches it once showed the other file, and that note was
rejected. A pair that differs in case was stable, with the same file for either spelling of a link.

A name that is in two folders is fine if their paths differ in length: Obsidian takes the shorter
one, unless one is in the folder of the note with the link, or below it. With equally long paths it
takes either, and notes were rejected for that, too.

### Diagrams

The HTML holds only the drawn diagram. If there are any, `mermaid` in `capture.json`
lists their sources for each HTML and Reading view capture, as Obsidian had them in the
code block, in the order of the elements with the class `mermaid` in the HTML:

```json
"html/strict-off": {
  "empty": false,
  "ignored": [],
  "mermaid": ["flowchart LR\nA-->B\n", "pie\n\"a\" : 1\n"]
}
```

This includes diagrams in embedded notes, and invalid ones, for which Obsidian shows an
error. A source is the text between the fences, without the `>` or the indentation of a quote
or list around the block. Only line ends can differ:

- CRLF and CR become LF
- each source ends with a newline, but that of an empty block is an empty string
- in a block without a closing fence, a newline at the end of the note counts as an empty
  line. The source then ends with two newlines, and with one more for each further one

Everything else is literal: entities such as `&amp;`, tabs and blanks at the end of a line
are as in the note.

An element that the note itself contains as HTML, such as `<div class="mermaid">`, is no
diagram: Obsidian leaves it alone. It has `null` in the list, also if it stands in an
embedded note or in the title of a callout.

A document is rejected if it is unknown where any of these elements comes from, or if a
code block was replaced and it was not seen by which diagram.

### Metadata

Each file holds `cache`, `resolvedLinks` and `unresolvedLinks` for one document, with
the values the public `metadataCache` API gives. Mind that:

- keys are in Obsidian's order, which for `frontmatter` is the order in the note. Read the
  files with a JSON parser that keeps the order. Only names that are whole numbers, such
  as `2024`, always come first: JavaScript puts them there
- offsets and columns count UTF-16 code units
- `Infinity` and `NaN`, which YAML can hold and JSON cannot, are saved as
  `{"$number": "Infinity"}`, `{"$number": "-Infinity"}` and `{"$number": "NaN"}`
- a string can hold half of a surrogate pair, saved as an escape such as `"\ud83d"`.
  Some JSON parsers refuse it

### What is rejected

Every capture is made twice, in two launches that share nothing. If the two differ, the
document is rejected. So is a document whose rendering fails, never settles or takes
Obsidian down. A document is rejected as a whole, except that a problem in Reading view
costs only that capture. Whatever goes wrong before Obsidian has begun on the document
is not the document's fault and fails the run.

The run also fails when 10 different documents in a row reach the limit of 60 s for a
launch, because then something else is probably wrong. Fewer than 10 such documents never
end a run. More of them can, and that depends on `--jobs`: each container counts only its
own launches, and of N containers each makes every Nth capture in the list. So the bad
documents need not be next to each other in the folder, and the same folder can fail with
one number of jobs and lose only its bad documents with another. Any capture that ends
within the limit, even with an error, starts the count again.

A document has at most 6 launches, so a container in which every launch times out stops
after 10 minutes if it has 10 documents to go through, and after 55 minutes at the latest.
If captures that work come in between, only `--timeout` limits the run.

The comparison ignores only the following. The saved files keep all of it. `ignored` in
`capture.json` names the rules that applied to an HTML or Reading view capture, whether
or not the two really differed there. A metadata capture has no `ignored` key: nothing is
ignored in it.

- `vault-id`: the text `app://<vault_id>/`, with the id that this launch gave the vault.
  Obsidian makes up a new one at each start, and image and attachment URLs contain it.
  `capture.json` has it as `vault_id` for each capture that contains it.
- `footnote-ids`: a random number that ends all footnote ids of one render. Wherever
  `data-footnote-id="fn(?:ref)?-[^"]*-([0-9a-f]{16})"` matches, the group is the number,
  and `-<number>"` is ignored in all of the page.
- `sankey-ids`: a random prefix of the gradients in sankey diagrams. Wherever
  ` id="pele-([0-9a-z]+)-[0-9]+-sankey-` matches, including the space, the group is the
  prefix, and `pele-<prefix>-` is ignored in all of the page.
- `reading-view-height`: only in Reading view, the number of pixels in
  `<div class="markdown-preview-sizer markdown-preview-section" style="padding-bottom:
  [^;"]*; min-height: [0-9.]+px`. It is the height measured so far, which depends on the
  embed that loaded first.
- `pdf-canvas-height`: the height of the part of a PDF page that the viewer draws sharply,
  which are the two numbers after `height` in
  `<canvas aria-hidden="true" width="[0-9]+" height="[0-9]+" style="width: [0-9.]+%;
  height: [0-9.]+%; top: [0-9.]+%; left: [0-9.]+%;">`. It can differ by the 12 px of a
  scroll bar, if that comes late. The rule is listed for nearly every HTML capture with a
  PDF, because the viewer nearly always draws such a part there.
- `pdf-page-attribute-order`: whether `style="…"` comes before or after
  `data-loaded="true"` at the end of the tag `<div class="page" data-page-number="[0-9]+"
  role="region" data-l10n-id="pdfjs-page-landmark" data-l10n-args="…"`. Both must be
  there, and their values are compared. The viewer sets them in either order.

Different numbers in one page stay different: each is replaced by its rank. The two
launches use different random seeds, so output that depends on random numbers in any
other way is rejected.

Two captures cannot reveal what is the same in both. That includes output that depends
on the date, the fonts, the window size or the missing network, and output that both
times was taken too early.

A document whose HTML contains half of a surrogate pair is rejected as well, because a
UTF-8 file cannot hold it.

## Setup

x86_64 Linux, Python 3.12 or newer, and rootless podman. Nothing else is installed
on the host. The first run needs the network and does the rest itself:

1. downloads the official `obsidian-1.16.2.tar.gz` and checks its hash,
2. builds the container image from `Containerfile`, whose base image and Debian
   package archive are pinned.

Downloads are kept in `$XDG_CACHE_HOME/notesmith-obsidian-capture` (set
`NOTESMITH_CAPTURE_CACHE` to move them). Do not commit them.

## What is pinned

`pins.json` holds two hashes. The one for the download is checked when it is unpacked.
The one for the unpacked tree is checked on every run; it covers every path, its
contents, executable bits, link targets and unexpected extra files. `capture.json`
lists only the second, because that is the one each run checks.

`resources/obsidian.asar` in that tree is the app payload. It is byte-identical to the
separately released `obsidian-1.16.2.asar.gz` once unpacked (sha256 of the `.gz`:
`f0e41f71c74476dee38cd2f10cdf9b69b27e2c2482885007acd9cb8f749aa7f0`).

Each capture also asks the running app. The payload version is the public
`apiVersion`. The installer version is the `obsidian/x.y.z` part of the user agent,
which stays at the installer's version when a newer payload is loaded. A mismatch
fails the run.

Automatic updates are off (`updateDisabled`, which is what the switch in Obsidian's
settings writes), the profile starts empty, and there is no network to update from.

To move to another version, change `pins.json` (`tree_sha256` in
`capture.py` computes the second hash) and recapture everything.

## How it works

`capture.py` lists the captures to make and divides them among `--jobs` containers. Each
has only a loopback interface and its own copy of the vault with the plugin in `plugin/`
added. Inside, `driver.py` refuses to start if it finds any other interface, launches
Obsidian with Chromium's `headless` display backend, and presses "Trust author and
enable plugins". The plugin then makes one capture, and `driver.py` starts over with a
new process, profile and settings for the next. `capture.py` collects each result as soon as it
is complete. Runs can overlap.

What matters for the output:

- **Every document gets a newly started Obsidian.** MathJax, for one, remembers macros
  and equation labels, so a document could otherwise change the next one. Reloading the
  window takes half the time but is not safe: it can interrupt Obsidian while it
  rewrites its settings, and the next page then starts with an empty settings file.
- **The element is attached to the page.** Obsidian draws callout icons and diagrams
  only after insertion. A detached element gives placeholders.
- **The element is 700 px wide**, about Obsidian's readable line length. Diagrams wrap
  their text to it. Their geometry also depends on the fonts in the container image.
- **The output has settled.** Embeds, tables, diagrams and PDFs keep changing after
  `MarkdownRenderer.render` has resolved. The plugin waits until nothing is marked as
  unfinished and the HTML has not changed for 0.3 s, or 1 s if it contains a PDF. A
  change that comes later than that without any mark is missed.
- **Embedded PDFs are complete.** Obsidian shows an empty viewer, "of 0", both while it
  loads a PDF and when it cannot open it. So the plugin opens the file of every PDF viewer
  on the page itself, also in embedded notes, with the pdf.js that Obsidian offers to
  plugins. `opened_pdfs` in `capture.json` lists them for each capture that has any. The
  plugin waits until each viewer shows the right number of pages and has finished the
  pages it has begun with. It draws only those near the visible part. A file that is no
  PDF gives the empty viewer, and one with a password the question for it. A note that
  embeds a PDF without pages is rejected, because Obsidian fails on it. So is one with a
  viewer whose file cannot be found.
- **A PDF toolbar can say for good that a page is loading.** In Reading view the class
  `mod-page-loading` can stay if a PDF has several pages and they are about as high as the
  viewer or higher, which A4 pages are. That is how Obsidian leaves it, also in a pane of
  ordinary height, so it is captured like that.
- **Strict line breaks are really on or off.** `MarkdownRenderer` ignores the setting
  until Obsidian has made its first Markdown view, so the plugin makes one without a
  note. Before and after each capture it renders a two-line text in the same process, and
  the run fails if either does not show the setting.
- **Indexing has finished** before anything is rendered or saved. The `resolved` event
  does not tell: it fires after every single note. The plugin waits until every note
  has a cache entry and both link maps, and for metadata until there has also been no
  index event for 1 s. Metadata is captured for the whole folder at once, one time with
  each line break setting.
- **Diagram sources are only observed.** A Markdown post-processor that runs before
  Obsidian's own reads the source from the code block. Obsidian then replaces the block
  with the diagram in one step, and a `MutationObserver` on the parent sees which element
  took the place of which block. Elements with the class `mermaid` that are there before
  Obsidian has drawn any come from the note. Nothing of this changes the page.
- **Randomness is seeded.** The saved HTML is from the same random sequence every time.

## Reading view

The sample shows what Obsidian adds around the same content in a real note, opened in a
leaf in Reading view with strict line breaks off. It is chosen by the hash of the path,
so it stays mostly the same as a folder grows.

Obsidian draws only the sections near the visible part of a note. The plugin makes the
view 10,000,000 px high, so all of them are drawn. This makes the `padding-bottom` of
`markdown-preview-sizer`, half the height of the view, meaningless. A note that still
does not fit is rejected. So is one that takes more than 40 s to draw: 4,000 headings
with a line of text each were fine, 6,000 were not. The other captures of such a note
are kept.

Reading view only adds. In 91 documents (the notes in `test-fixtures` and
`golden-vault`), leaving out the following gives the HTML of `html/strict-off` again,
up to white space and the details of icons and diagrams, for the 87 that embed no note:

- around everything: `div.markdown-preview-view` > `div.markdown-preview-sizer`, which
  starts with an empty `div.markdown-preview-pusher`
- `div.mod-header` with the note's name in `div.inline-title` and its properties as an
  editor in `div.metadata-container`; `div.mod-footer` for backlinks
- a `div` around each block, with the class `el-` and the tag: `el-p`, `el-h2`, `el-ul`,
  `el-table`, `el-section` for the footnotes. The one for frontmatter also has
  `mod-frontmatter mod-ui`. Some white space gets a `div` without a class
- `span.heading-collapse-indicator` in headings, `span.list-collapse-indicator` and
  `span.list-bullet` in list items, `has-list-bullet` on `ul`
- `data-line` on list items, task checkboxes and `code`
- `dir` on `th` and `td`
- `is-unresolved` on links to notes that do not exist

An embedded note is a Reading view of its own, with all of these again inside
`div.markdown-embed-content`. The `span.internal-embed` also gets `show-inline-title`
and, for a section, `data-type`. After it come an empty hidden
`div.markdown-embed-content` and an "Open link" button, `div.markdown-embed-link`.

## Speed

Starting Obsidian is nearly all of the cost. A document takes 4 launches, or 6 if it is
in the Reading view sample, and each run adds 2 for metadata. The 31 notes in
`test-fixtures/obsidian-sandbox` with `--reading-view 0`, on 16 cores:

| `--jobs` | documents per minute |
|---|---|
| 1 | 9 |
| 4 | 28 |
| 8 | 46 |
| 12 | 53 |

Every launch indexes the whole folder first, which adds about 1 ms per note: a launch
takes 1.6 s with 100 notes, 2.7 s with 1,000 and 7 s with 5,000. Split a large corpus
into folders of a few hundred notes.

## Tests

```
python3 -m unittest discover tools/obsidian-capture
```

They cover everything around Obsidian (hashes, versions, timeout, missing output,
rejection) with a stub `podman`, `fake_podman.py`, and take about half a minute. Set
`NOTESMITH_CAPTURE_E2E=1` to also run real captures, which takes about four minutes
more and needs an earlier capture to have done the setup. For those, `test-plugin/`
provides code blocks that finish late, differ each time or crash.
