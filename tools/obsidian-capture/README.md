# Headless Obsidian capture

Renders Markdown files with a pinned Obsidian (1.16.2) and saves the raw HTML.
No display, no clicks, no network during the capture.

```
tools/obsidian-capture/capture.py --out DIR
```

This captures the 20 formatting fixtures in `test-fixtures/obsidian-export-vault`.
`DIR` must be new or empty. It receives:

- `html/<path in vault>.html`: `container.innerHTML` after `MarkdownRenderer.render`, unmodified
- `capture.json`: the versions Obsidian reported, the hashes of Obsidian and of this
  tool, everything about the environment that shapes the output, and the documents

Other documents: `--vault FOLDER DOCUMENT...`. The folder is copied without its hidden
files; the original is never opened. Symbolic links are refused. `--timeout SECONDS`
(default 60, plus 5 per document) limits the capture itself, not the first-time setup.

The exit status is 0 only if every document was rendered. A failed run leaves no `DIR`.
A document may render to nothing, for example one that holds only a block comment. It
is then saved as an empty file and marked `"empty": true`. For the 20 fixtures that is
a failure.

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

`capture.py` copies the vault, adds the plugin in `plugin/`, and starts a container
with only a loopback interface. Inside, `driver.py` refuses to start if it finds any
other interface, launches Obsidian with Chromium's `headless` display backend, and
presses "Trust author and enable plugins". The plugin then renders one document, and
`driver.py` starts over with a new process, profile and settings for the next. Each run
has its own container and vault copy, so runs can overlap.

What matters for the output:

- **Every document gets a newly started Obsidian.** MathJax, for one, remembers macros
  and equation labels, so a document could otherwise change the next one. Reloading the
  window takes half the time but is not safe: it can interrupt Obsidian while it
  rewrites its settings, and the next page then starts with an empty settings file.
- **The element is attached to the page.** Obsidian draws callout icons and diagrams
  only after insertion. A detached element gives placeholders.
- **The element is 700 px wide**, about Obsidian's readable line length. Diagrams wrap
  their text to it. Their geometry also depends on the fonts in the container image.
- **The output has settled.** Embedded tables and PDFs keep changing after
  `MarkdownRenderer.render` has resolved.
- **Randomness is seeded.** Obsidian adds a random suffix to footnote ids, so the
  plugin gives every document the same random sequence. The saved HTML is not edited.

Known limit: an image stored in the vault gets an `app://<id>/...` URL, and the id
is new each time Obsidian starts. Captures of such documents differ in that id. None
of the 20 fixtures contains one.

## Tests

```
python3 -m unittest discover tools/obsidian-capture
```

They cover everything around Obsidian (hashes, versions, timeout, missing output)
with a stub `podman`, and take about five seconds. Set `NOTESMITH_CAPTURE_E2E=1` to
also run real captures, which takes about 25 seconds more and needs an earlier capture
to have done the setup.
