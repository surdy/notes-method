# Notesmith CLI Reference

Notesmith ships a single user-facing binary: **`notesmith`**. The workspace also includes two developer-only helper binaries: **`theme-gen`**, for precomputing theme CSS from the catalog JSON, and **`notesmith-parity`**, for comparing the output with Obsidian.

```
notesmith [--vault <name|path>] [--url <daemon-url>] [--format text|json] <command>
```

**Global flags:**

| Flag | Description | Default |
|------|-------------|---------|
| `--vault <name\|path>` | Override vault detection (name from config or path) | auto-detect |
| `--url <daemon-url>` | Target a daemon base URL (e.g. `https://host:8443`) instead of the local daemon. Also settable via the `NOTESMITH_URL` env var (the flag wins). A remote daemon is used as-is and never auto-started; terminate TLS with a reverse proxy. The daemon must know the host name ([`allowed_hosts`](vault-configuration.md#who-may-use-the-daemon)), unless the proxy replaces it. Reverse-proxy subpaths are supported (`https://host/notesmith`). A daemon on another computer that is newer than this command line may want a [header](http-api.md#requests-from-other-computers) that only a newer command line sends. | local daemon |
| `--format text\|json` | Output format | `text` (JSON when piped) |

`--url` / `NOTESMITH_URL` applies to all daemon-backed commands (query, note, search, reindex, task, capture, template, route, daily, periodic, clip, url-open, ai, and `mcp start`). The `daemon` lifecycle subcommands always manage the **local** daemon and ignore the override.

If something other than a Notesmith daemon answers at the address, remote or local, these commands fail with `what answers at <address> is not a Notesmith daemon`, and do nothing.

---

## theme-gen (developer tool)

Generate ramp-based theme CSS from `ui/app/src/styles/theme-catalog.json` into `ui/app/src/styles/themes/`.

```bash
cargo run --bin theme-gen -- --catalog ui/app/src/styles/theme-catalog.json --output ui/app/src/styles/themes/
```

| Flag | Description |
|------|-------------|
| `--catalog <path>` | Theme catalog JSON file to read |
| `--output <dir>` | Directory where generated `*.css` files are written |

On success the binary prints `Generated N theme files`.

---

## notesmith-parity (developer tool)

Compare rendering and metadata extraction with saved captures of Obsidian.

```bash
cargo run -p notesmith-parity -- report
```

See [`crates/notesmith-parity/README.md`](../crates/notesmith-parity/README.md) for the other commands and for how to read the report.

---

## daemon

### `daemon start`

Start the Notesmith HTTP daemon. Loads all configured vaults, builds caches, and starts the Axum server.

```bash
notesmith daemon start [--bind 127.0.0.1:27183]
```

| Flag | Description | Default |
|------|-------------|---------|
| `--bind <addr>` | Bind address for the HTTP server | `127.0.0.1:27183` |

The daemon answers web pages only when they are Notesmith's own app, and only under a host name it knows. To use another host name than `localhost` or an IP address, or to allow another page or browser extension, set `allowed_hosts` or `allowed_origins`: see [Who may use the daemon](vault-configuration.md#who-may-use-the-daemon).

The daemon indexes all registered vaults on startup and watches for file changes.
It also writes daily-rotated daemon logs to the platform log directory (`~/Library/Logs/Notesmith/` on macOS, `$XDG_STATE_HOME/notesmith/` or `~/.local/state/notesmith/` on Linux) and retains the last 7 days.
On startup it also runs SQLite/Tantivy integrity checks and automatically rebuilds corrupted cache artifacts from markdown files.
The cache of a vault is the file `cache-v<number>.sqlite`, with the number of the version of its tables. When a new version of Notesmith changes the tables, it builds a new file beside the old one, so an older and a newer Notesmith do not get in each other's way. The old file is deleted when the vault is opened again after the new one was filled. Up to number 6 the file was named `cache.sqlite`.
A corrupt cache is kept next to the new one as `cache-v<number>.sqlite.corrupt.<YYYYMMDDhhmmss>`, and can be deleted. The empty files that end in `.sqlite.lock` belong to the caches; leave them in place.

When the folder of a vault is missing or cannot be read, the daemon runs without that vault and [opens it later](vault-configuration.md#when-the-folder-of-a-vault-is-missing).

When the cache or the search index of a vault cannot be used, the daemon starts without that vault and logs the reason:

- **Another process keeps it locked.** The daemon waits up to 5 seconds, for all vaults together. It tries the vault again later, at least once a minute, and loads it as soon as the other process is done.
- **Any other error.** Check the permissions of the file named in the log and the free space on the disk. If that does not help, stop Notesmith and delete that file (`cache-v<number>.sqlite`) or folder (`tantivy`). It is rebuilt from the notes, which are not touched.

Daemon-backed CLI commands auto-start the daemon when `[daemon].auto_start = true` (the default). Set `auto_start = false` to require manual `notesmith daemon start`.

### `daemon stop`

Gracefully stop the running daemon.

```bash
notesmith daemon stop
```

Sends a shutdown request to the daemon via `POST /admin/shutdown`. If the daemon is not running, prints a message and exits cleanly.

### `daemon restart`

Stop the running daemon and start a new one.

```bash
notesmith daemon restart [--bind 127.0.0.1:27183]
```

| Flag | Description | Default |
|------|-------------|---------|
| `--bind <addr>` | Bind address for the restarted daemon | `127.0.0.1:27183` |

Useful after code updates or config changes that require a fresh daemon.
Any unapplied fact-memory `preview_token`s become invalid after restart and
must be regenerated from a new preview.

### `daemon status`

Show daemon status as JSON.

```bash
notesmith daemon status
```

If the daemon is running, prints the full status response (vaults, uptime, version). If not, prints "Daemon is not running."

---

## Desktop app

The Notesmith desktop shell wraps the daemon-served web UI in a native Tauri window. It auto-starts the daemon if needed, discovers the live daemon via the Notesmith lockfile, and exposes tray/menu actions for opening the app, quick capture, and quitting.

```bash
# Run the desktop shell during development
cd crates/notesmith-tauri && cargo tauri dev

# Compile the Rust side without the Tauri CLI
cd crates/notesmith-tauri && cargo check

# Build a distributable app bundle
cd crates/notesmith-tauri && cargo tauri build
```

> Building with `cargo tauri ...` requires the Tauri CLI (`cargo install tauri-cli`) and platform tooling such as Xcode command line tools on macOS.

### Desktop launch flags

The desktop binary accepts a small set of flags before any Tauri-specific arguments:

| Flag | Description |
|------|-------------|
| `--no-restore` | Skip the per-vault window restore on launch. Opens a single window on the default vault instead of replaying `windows.json`. The file is **not deleted** — only ignored for this launch. Useful when a saved window position has become problematic (e.g. a stale monitor layout). |

`windows.json` lives in the platform app-config directory (`~/Library/Application Support/com.notesmith.desktop/windows.json` on macOS) and stores `{ vault, x, y, w, h }` for every currently-open vault window. It is rewritten atomically on window create, move, resize, real close, and app quit.

---

## mcp

### `mcp start`

Bridge a stdio-only MCP client (such as Claude Desktop) to a daemon's HTTP MCP
endpoint. The command resolves the target vault, resolves a daemon base URL
(the global `--url` / `NOTESMITH_URL` when set, otherwise the local daemon,
auto-started on demand), then runs a transparent stdio↔HTTP proxy. There is no
embedded vault engine; every request is forwarded to the daemon, which owns the
live indexes.

```bash
notesmith [--url <daemon-url>] mcp start [--vault <name>] [--read-only]
```

| Flag | Description |
|------|-------------|
| `--vault <name>` | Target vault. Taken as-is so it can name a vault hosted only on a remote daemon; otherwise detected from the working directory. |
| `--read-only` | Bridge to the daemon's read-only endpoint, where write tools are rejected. |

The bridge connects to `<daemon>/mcp/<vault>` (or `<daemon>/mcp-ro/<vault>` with
`--read-only`), where `<daemon>` is the global `--url` / `NOTESMITH_URL` target
or the local daemon. See [`docs/mcp.md`](mcp.md) for the tool/resource surface.

---

## vault

### `vault list`

List all registered vaults from `~/.config/notesmith/config.toml`.

```bash
notesmith vault list
```

A vault whose folder is missing or cannot be read has a second line with the reason; with
`--format json` that is `problem`. This looks at the folders itself, without the daemon.

### `vault detect`

Show which vault would be selected for the current directory.

```bash
notesmith vault detect
```

Detection order:
1. Walk upward from `$PWD` looking for `.notesmith/vault.toml`
2. Honor `--vault <name>` flag
3. Fall back to default vault from global config

### `vault info`

Show vault configuration summary (name, root, capture/daily/editor/git settings, including editor line-number visibility).

```bash
notesmith vault info
```

### `vault reindex`

Rebuild the SQLite cache and Tantivy search index from scratch.

```bash
notesmith vault reindex
```

Output: `Reindexed 42 notes for work into ~/.cache/notesmith/work/cache-v7.sqlite`

### `vault task-changes`

Notesmith reads tasks as Obsidian does (see [Tasks](obsidian-differences.md#tasks)). Older versions did not. This command counts which tasks of a vault came and went with that, and why. **It only reads**: no note, no index and no setting is changed. It looks at the folder itself, without the daemon, and starts none, so `--url` has no effect.

```bash
notesmith vault task-changes                  # the detected vault
notesmith vault task-changes work             # by its name
notesmith vault task-changes ~/Notes --notes  # a folder, with each note and line
```

| Argument | Description |
|----------|-------------|
| `[VAULT\|FOLDER]` | Name of a vault from the config, or a folder. The folder need not be a vault. The global `--vault` does the same. |
| `--notes` | Also list the note, the line and the reason of each change. The text of the tasks is not shown. |

```
work: 1200 notes
Tasks as Notesmith has counted them so far: 340
Tasks as in Obsidian: 352

New: 15, 9 of them open
     11  in a numbered list, `1. [ ]` (6 open, in 4 notes)
      4  in a callout (3 open, in 2 notes)

Gone: 3, 3 of them open
      3  in a comment (3 open, in 1 note)

In both, but not the same: 0

To see the notes and lines, add --notes.
Nothing was changed: this command only reads.
```

- A task that has several reasons is counted once.
- Which tasks are open follows [`[task_statuses]`](vault-configuration.md) of the vault. A folder without a `vault.toml` has the statuses that Notesmith comes with.
- "Another line number" counts tasks that stay, but whose `line_number` in [SQL](sql-views.md) became another one.
- Notes that could not be read, or that were deleted or renamed while the command ran, are not in the counts. The output says how many there are.
- A note can be a symbolic link to a file outside of the folder. Such a note is counted, because the index has it too, and the output says how many there are. Folders that are links are not entered.
- `--format json` has the same numbers, and with `--notes` also `changes`, `too_large_notes`, `outside_paths`, `unreadable_paths` and `missing_paths`.

### `vault index-changes`

Notesmith finds links, tags and inline fields in the text of notes as Obsidian does, and reads the properties as it does (see [Links, tags and inline fields](obsidian-differences.md#links-tags-and-inline-fields)). Older versions did not. This command counts what the index of a vault lost and what is new in it with that, and why. **It only reads**: no note, no index and no setting is changed. It looks at the folder itself, without the daemon, and starts none, so `--url` has no effect.

```bash
notesmith vault index-changes                  # the detected vault
notesmith vault index-changes work             # by its name
notesmith vault index-changes ~/Notes --notes  # a folder, with each note and line
```

| Argument | Description |
|----------|-------------|
| `[VAULT\|FOLDER]` | Name of a vault from the config, or a folder. The folder need not be a vault. The global `--vault` does the same. |
| `--notes` | Also list the note, the line and the reason of each change. Names of links and tags are not shown. |

```
work: 1200 notes

Links, `[[a]]`: 5210 so far, 5204 as in Obsidian: 7 lost, 1 new, 2 not the same
      7  lost: in HTML (in 3 notes)
      1  new: behind something that looked like code (in 1 note)
      2  other: says something else (in 1 note)
…
Tags, once for each note: 830 so far, 842 as in Obsidian: 2 lost, 14 new, 0 not the same
      2  lost: in a formula (in 1 note)
     14  new: with letters beyond A to Z, or a digit at its start (in 9 notes)
…
Where they lead: 5611 links could lead to a note, 58 otherwise than so far
     41  counted for several notes, and leads to one of them now (in 20 notes)
     17  led to no note, and leads to one now (in 12 notes)

To see the notes and lines, add --notes.
Nothing was changed: this command only reads.
```

- "Where they lead" is about [the one note that a link leads to](sql-views.md#where-a-link-leads). Before, a link counted for all notes with the name, so the others lose a backlink. A link to its own note led nowhere before. Links to other files that are there, such as `![[chart.png]]`, were among those that lead nowhere, and are not any more. "Leads to another file now" is for a name such as `chart.png`, if there is a note `chart.png.md` and a picture `chart.png`.
- There is one such part each for links, embeds, Markdown links to files, links to elsewhere, tags and inline fields in the text, and for properties, links in them, and tags that are only there. What is in the properties has the number 1 as its line.
- A tag counts once in each note, as in the index. If a note has it in another place too, in the text or in the properties, it is not lost. So a tag of the text can become one that is only in the properties without a change in the list.
- If Obsidian reads no properties in a note, for example because a name is there twice, all of them are lost, and the daemon has a warning for the note.
- "Too large" are notes that Notesmith cannot read as Obsidian does. All that they had is lost, and the index says that it is unknown.
- "Nested too deep" are notes with a part that has [more levels](obsidian-differences.md) than Notesmith reads. The index has the rest, and says that something may be missing.
- A note can be a symbolic link to a file outside of the folder. Such a note is counted, because the index has it too, and the output says how many there are. Folders that are links are not entered.
- `--format json` has the same numbers, and with `--notes` also `changes`, `too_large_notes`, `links_that_lead_elsewhere`, `too_deep_paths`, `outside_paths`, `unreadable_paths` and `missing_paths`.

---

## kit

Install a blessed vault configuration — `.notesmith/` config, templates,
dashboards, and the folder skeleton. Runs entirely on the local filesystem, so
it works before a daemon exists.

### `kit list`

```bash
notesmith kit list
```

### `kit show`

List the folders and files a kit installs, without writing anything.

```bash
notesmith kit show work-notes
```

### `kit apply`

```bash
notesmith kit apply work-notes                      # into the detected vault
notesmith kit apply work-notes --path ~/vaults/work # into a specific directory
notesmith kit apply work-notes --dry-run            # preview only
notesmith kit apply work-notes --force              # overwrite existing files
```

| Flag | Description |
|------|-------------|
| `--path <DIR>` | Target directory (created if missing). Defaults to the detected vault. |
| `--name <NAME>` | Vault name written into `vault.toml`. Defaults to the detected vault name, else the directory name. |
| `--dry-run` | Report what would change; write nothing. |
| `--force` | Overwrite files that already exist. |

**Existing files are never overwritten** without `--force` — they are reported
as skipped — so applying a kit to a populated vault is safe, and re-applying is
a no-op. Output marks each path `+` (written) or `=` (left alone):

```text
Applied kit 'work-notes' to /Users/me/vaults/work (vault name: work)
  + Inbox/
  + Meetings/
  + .notesmith/vault.toml
  = .notesmith/routing.yaml (exists, left alone)
```

The `work-notes` kit is the schema documented in
[the Work Notes kit](example-work-notes-kit.md); its files are byte-identical to
the `golden-vault/` fixture, so what you install is what the test suite covers.

---

## reindex

### `reindex`

Ask the daemon to rebuild one vault or all registered vaults.

```bash
notesmith reindex [--vault work] [--cache-only | --search-only]
```

| Flag | Description | Default |
|------|-------------|---------|
| `--vault <name>` | Reindex one registered vault | all registered vaults |
| `--cache-only` | Rebuild only the SQLite cache | rebuild both |
| `--search-only` | Rebuild only the Tantivy search index | rebuild both |

The CLI auto-starts the daemon when needed unless `[daemon].auto_start = false`.

---

## query

### `query sql`

Execute read-only SQL against the daemon's SQLite cache. The CLI auto-starts the daemon when needed unless `[daemon].auto_start = false`.

```bash
notesmith query sql "SELECT title, updated_at FROM v_notes LIMIT 10"
```

Text output renders a formatted table, with a last line that says so if there were more rows. JSON output returns the full `QueryResult` object. See [the limits of a query](sql-views.md#limits-of-a-query).

**Examples:**

```bash
# List active customers
notesmith query sql "SELECT n.title, state.value AS state FROM v_notes n JOIN v_fields note_type ON note_type.vault_name = n.vault_name AND note_type.note_path = n.path AND note_type.key = 'type' LEFT JOIN v_fields state ON state.vault_name = n.vault_name AND state.note_path = n.path AND state.key = 'state' WHERE note_type.value = 'customer' AND state.value = 'Active'"

# Find open tasks
notesmith query sql "SELECT text, note_path FROM v_tasks WHERE status_group = 'open'" --format json | jq '.'

# Count notes by type
notesmith query sql "SELECT value AS type, COUNT(*) AS count FROM v_fields WHERE key = 'type' GROUP BY value ORDER BY count DESC"
```

---

## embed

Run the embedding worker or benchmark the vector-search latency curve. The
worker is the sole writer of each vault's `embeddings.db` (ADR 0018 §2); the
daemon also runs it on an interval, but it is fully runnable by hand.

### `embed`

Run one incremental embedding pass over one or all vaults: changed notes are
re-embedded, unchanged notes skipped, deleted notes pruned.

```bash
notesmith embed                 # all registered vaults
notesmith --vault work embed    # a single vault
notesmith embed --format json
```

> Real semantic vectors require building with `--features local-embed` (a local
> `fastembed` model). Without it, a non-semantic `HashEmbedder` placeholder is
> used so the pipeline runs offline.

### `embed bench`

Measure this host's brute-force k-NN latency curve so the decision to switch the
vector store (SQLite brute-force → sqlite-vec / LanceDB) stays **data-triggered**
(ADR 0018 §5, feeds the monitoring thresholds in issue 244). Inserts synthetic
vectors at increasing scales, times k-NN, and reports the vector count at which
p95 latency first crosses 150 ms (warn) and 300 ms (switch).

```bash
notesmith embed bench
notesmith embed bench --dim 384 --scales 50000,100000,250000,500000,1000000 --queries 50
notesmith embed bench --baseline --format json
```

| Flag | Description | Default |
|------|-------------|---------|
| `--dim <N>` | Synthetic vector dimension | 384 |
| `--scales <list>` | Comma-separated vector counts to measure | `50000,…,1000000` |
| `--k <N>` | Neighbours retrieved per query | 10 |
| `--queries <N>` | Queries sampled per scale | 50 |
| `--baseline` | Also embed + search the target vault as a real-content baseline | off |

> Run with `cargo run --release` (or an installed release binary) for
> representative numbers — debug builds are several times slower.

---

## ingest

Run the drop-folder ingestion worker over one or all vaults (ADR 0022, #263).
Each vault's raw drop folder (`[ingest] raw_dir`, default `raw/`) is scanned for
documents an external tool dropped in; each is extracted into a
provenance-tracked sidecar note under `[ingest] notes_dir` (default
`ingested/`). Raw files are **never moved, renamed, or deleted** (keep-in-place
invariant). Like `embed`, it runs one incremental pass and is fully runnable by
hand.

### `ingest`

```bash
notesmith ingest                 # all registered vaults
notesmith --vault work ingest    # a single vault
notesmith ingest --format json
```

Each pass is incremental and content-hash driven:

- **new** documents are extracted into a fresh sidecar note (`status: ingested`)
- **unchanged** documents (same content hash) are skipped
- **changed** documents are re-extracted (reingested). What you wrote into the
  note stays, see below
- **kept**: the document changed, and you had changed the text of its note. The
  note keeps your text, and the new one is in a second note beside it
- a document's note is named after it, without the extension. If another note has
  that name (one of yours, or the one of `report.docx` next to `report.pdf`), the
  new note gets a number, such as `report (1).md`. It keeps that name in later
  passes: `source_path` in its frontmatter says which document it belongs to
- a **renamed** raw file (same content at a new path) moves its note without
  re-extraction
- **failed** documents could not be read (then their note has `status: failed`), or
  their note could not be saved. The next pass tries again
- **unsupported** file types (`status: unsupported`) are recorded once and not
  retried while unchanged
- **orphaned** notes (raw file removed) are reported, never deleted

#### Your additions to the notes

You can write into the notes that are made from documents. If the document
changes or is renamed, nothing of it is lost:

- **Properties that you add** stay as they are written.
- **Properties of the ingestion** get the new values. If you have changed the
  `title` or the `status`, yours stays. The same goes for a `page_count` or
  `chapter_count` that is not a number, and for a `reason` that you wrote. What
  has a comment on its line is not taken away. One that you have taken away does
  not come back, except for `status` and `reason` when the document cannot be read any
  more. `source_path`, `source_hash`,
  `source_mtime`, `ingested_at`, `text_hash` and `reason_hash` always get the new value, as the
  next pass needs them to know the document again.
- **The text** is replaced only if it is still the one that the ingestion wrote.
  `text_hash` says which one that was. Other line endings, and empty lines at the
  end, do not count as a change.
- **If you have changed the text**, the note stays, and the new text goes into a
  second note beside it: `talk (new text).md` for `talk.md`. Its property
  `belongs_to` is a link to your note, and `new_text_from` names the document.
  You can take over what you need and delete it: another one comes only when the
  document changes again. If you leave the second note as it is, it gets the next
  text too. If you change it, it stays, and a further one is made.
- A note from before `text_hash` was written counts as changed, because nobody can
  say whether it was. So the next version of its document makes a second note.
- If you change or remove `source_path`, or if the properties cannot be read any
  more, nobody knows which document the note is about. It stays as it is, and the
  document gets a new note.
- If a changed document cannot be read, your text stays. A text of the ingestion
  is replaced by the heading and the `reason`. If you have given the note a
  `status` of your own, the text stays in both cases.
- If a renamed document takes its note along, a second note stays where it is, and
  its two properties name the new places.

A note is only replaced or deleted if nobody has saved it since it was read. If
somebody saves it all the time, the document counts as failed, and the next pass
tries again. So does one whose note cannot be saved, for example because it is
read-only: nothing is written for it then, and the other documents go on. If only
its second note was saved, the reason says where that is.

If you change `source_path` in a note during the pass, the note stays as it is too. A
changed document counts as failed then, and the next pass makes a new note for it. A
renamed document gets its own new note at once. If you rename the note itself during the
pass, the document counts as failed. The reason says where the note was, and the next pass
goes on with it under its new name. In a linked folder, where notes are not searched for,
the document gets a new note, and the renamed one stays as it is. The same goes for a
second note that is to get a new text.

If you move, rename or delete a second note just while a pass is at work on its document,
that may be noticed only when the document changes again: `new_text_from` can go on naming
the old file, or there is one second note more. What you wrote is never lost by it.

A note
whose properties cannot be changed safely, for example because all of them are in
`{…}`, stays as it is except for its `source_hash`, and the new text goes into a
second note. A name that is too long for ` (new text)` is cut for the second note.

Only one pass is at work on a vault at a time. If you run `notesmith ingest` while the
daemon does, it waits up to 10 seconds. Then it ends with an error that says so; the
other vaults are done all the same, and no document counts as failed.

Each pass also appends one greppable line per **state-changing** action to a
per-vault append-only ledger at `raw/log.md` (#264):

```
## [2026-07-15T09:12:00Z] ingest | ingested/talk.md | status=ingested | source=raw/talk.pdf | hash=abc123def456
```

Status tokens are `ingested | reingest | kept | renamed | failed | unsupported`. An
entry with `kept` ends with ` | new_text=` and the path of the second note, and one with
`failed` ends with ` | reason=` and the error. In names and reasons, a `|` is written as
`\u{7c}`, a line break as `\n`, other control characters in the same way, and `\` as
`\\`, so that each entry is one line, and ` | ` is only between its fields. If a failed
document is in place of the note, it is not known where its note is: it can have been
renamed, moved or deleted during the pass, or it was never made. The reason says more.

The JSON output lists the notes with their second ones in `new_texts`, and all failed
documents with the reason in `errors`. The text output has a line for each.
Steady-state no-ops (unchanged files) are intentionally **not** logged, so the
ledger stays a meaningful audit trail rather than a per-tick heartbeat. The
ledger is purely derived observability — deleting `log.md` is always safe (it
resumes on the next state change) and it is never re-ingested.

Configure per vault in `.notesmith/vault.toml`:

```toml
[ingest]
enabled = false      # when true, the daemon auto-runs a pass on an interval
raw_dir = "raw"      # drop folder scanned for documents
notes_dir = "ingested"  # where sidecar notes are written
```

When `[ingest] enabled = true`, the daemon supervises a per-vault scheduler that
shells out to `notesmith ingest --vault <name>` on an interval (default 300s,
override with `NOTESMITH_INGEST_INTERVAL_SECS`) — keeping heavy extraction out of
the interactive daemon process (ADR 0022 §7). The flag is re-read each tick, so
toggling it takes effect within one interval without a daemon restart. The
`notesmith ingest` command remains fully runnable by hand regardless of the flag.

Supported document types match `read_document` (PDF, EPUB; ADR 0019 §8). Ingested
notes are ordinary Markdown, so the embedding worker picks them up automatically
on its next pass.

---

## transcribe

Transcribe a local audio file into a timestamped Markdown note using the local
speech-to-text engine (ADR 0023, #271). The real engine (whisper.cpp via
`whisper-rs`) is compiled in only with `--features local-whisper`; lean builds
fall back to a stub that produces an empty transcript (mirroring how `embed`
falls back without `--features local-embed`).

### `transcribe <AUDIO> [--output FILE] [--tag TAG ...]`

```bash
notesmith transcribe interview.wav                 # print the note to stdout
notesmith transcribe interview.wav --output note.md # write the note to a file
notesmith transcribe interview.wav --tag voice --tag meeting
notesmith transcribe interview.wav --format json
```

- `<AUDIO>` — path to the audio file. WAV is decoded natively (downmixed to
  mono, resampled to 16 kHz). Other containers are out of scope for now (ADR
  0023 §6).
- `--output FILE` — write the rendered note to `FILE` instead of stdout.
- `--tag TAG` — extra tag added after the mandatory `inbox` tag (repeatable).
- `--format json` — emit `{ source, language, segments, compiled_in, output,
  note }` instead of the raw note.

The note carries ADR 0019 §3 media-provenance frontmatter (`title`,
`source_url`, `source_type: audio`, `duration`, detected `language`,
`ingested_at`, `tags`) followed by a `[M:SS] text` timestamped transcript body.

The real engine loads a whisper.cpp GGML model from
`NOTESMITH_WHISPER_MODEL_DIR` (a directory containing a `ggml-*.bin` file); when
unset or empty, the stub is used.

### `transcribe --from-vtt <PATH|-> [...]`

Render an **already existing** WebVTT transcript into a note. No speech-to-text
runs, so this works identically in lean builds.

This is the entry point connectors use (ADR 0025's 2026-09-04 amendment). A
Teams meeting transcript arrives as VTT, and a subprocess connector cannot call
the shared Rust renderer directly — without this it would have to reimplement
the body format and drift from it.

```bash
# The connector shape: VTT on stdin, vault-specific keys merged in.
workiq fetch -u "/me/onlineMeetings/$ID/transcripts/$TID/content?\$format=text/vtt" \
  | jq -r . \
  | notesmith transcribe --from-vtt - \
      --title "Acme Q3 sync" \
      --source "teams:$EVENT_ID" \
      --frontmatter '{"event_id":"'"$EVENT_ID"'","event":"[[2026-08-04 0930 Acme Q3 sync]]"}'

notesmith transcribe --from-vtt meeting.vtt --output note.md
```

- `<PATH>` — the VTT file, or `-` to read stdin. **Prefer stdin from a
  connector**: transcript content then never touches disk.
- `--title T` — note title. Defaults to the file stem, or empty for stdin.
- `--source S` — `source_url`, the dedup key. Defaults to the path, or `stdin`
  for a pipe, so a connector should pass a stable external identifier.
- `--source-type T` — defaults to `teams`, the only VTT producer we have.
- `--frontmatter JSON` — a JSON object merged into the rendered frontmatter.
  This is how vault-specific keys (`event_id`, meeting and customer wikilinks)
  reach the note without core learning the vault's model (ADR 0025 Decision 5).
  Keys already rendered are replaced; new keys are appended. A non-object, or
  invalid JSON, is an error rather than a silently dropped `event_id`.
- `--tag TAG`, `--output FILE`, `--format json` — as above; the JSON payload is
  `{ source, segments, speakers, output, note, body }`. `body` is the rendered
  transcript *without* the frontmatter fence — a connector builds its own
  vault-model frontmatter and POSTs the two separately, so taking `body`
  directly saves it slicing the note apart on a `---` that a quoted frontmatter
  value could also contain. `transcript-sync.py` depends on this field.

The note carries `kind: transcript` (ADR 0025's one Transcript Note concept)
ahead of the usual media-provenance keys, and a `[M:SS] Name: text` body when
the VTT attributes cues to speakers — Teams puts a `<v Speaker>` voice tag on
every cue. Cues are emitted in source order and never sorted, because Teams cue
intervals can overlap.

A VTT that yields no cues is an error: rendering an empty note would look like
success and leave the meeting silently untranscribed.

> The audio and YouTube paths still emit no `kind`, so their shipped note shape
> is unchanged. Applying ADR 0025's "`kind: transcript` regardless of origin" to
> those two is a vault migration, tracked separately.

### `transcribe --drain [--vault NAME] [--format json]`

Drain each vault's pending-transcription queue into notes instead of
transcribing a single file (ADR 0023 §4/§5). This is the worker the daemon
spawns on an interval when `[transcribe] enabled = true`, but it is runnable by
hand.

```bash
notesmith transcribe --drain                 # drain every registered vault
notesmith transcribe --drain --vault work    # drain one vault
notesmith transcribe --drain --format json   # machine-readable report
```

- `--vault NAME` — restrict the pass to one vault (default: all registered
  vaults, alphabetically).
- `--format json` — emit `[{ vault, transcribed, failed, skipped, notes }]`
  instead of a text summary.

Each drained item becomes a note under the vault's `[transcribe] notes_dir`
(default `transcribed/`). If there is a note with the same name, the new one gets
a number. YouTube items with no captions are acquired by
downloading the audio-only stream and transcribing it — this requires a build
with the `youtube-audio` feature (and `local-whisper` for a real transcript);
lean builds report such items as `failed` with an `Unsupported` reason and retry
them on later passes. A per-item failure is retried under an attempt cap; it
never aborts the pass (resilience policy, ADR 0009).

---

## job

Scheduled jobs (ADR 0025) are declared per vault as `[[jobs]]` entries in
`.notesmith/vault.toml` and executed by the daemon's generic job runner. A job
is either `command`-kind (an executable relative to the vault root) or
`agent`-kind (a headless `notesmith ai prompt` run with a named prompt from
`.notesmith/prompts/`, #282) — exactly one of `command`/`agent` per entry.

```toml
[[jobs]]
name = "calendar-sync"
enabled = true
every = "15m"                  # interval schedule
command = ".notesmith/connectors/calendar-sync.py"
timeout = "120s"               # default 120s; process killed on expiry

[[jobs]]
name = "email-digest"
at = "07:30"                   # time-of-day schedule, catch-up on wake
weekdays_only = true
timezone = "America/Vancouver" # optional IANA name; default local time
command = ".notesmith/connectors/email-digest.py"

[[jobs]]
name = "daily-briefing"
at = "07:30"
weekdays_only = true
after = ["calendar-sync"]      # same-day ordering (see below)
agent = { prompt = "daily-note", allow_writes = true }
```

`every` and `at` are mutually exclusive; an entry with both, neither, or any
other invalid setting is skipped with a daemon WARN (visible in `job list` as
`invalid:`), never a crash. Commands run with cwd = vault root and env
`NOTESMITH_API_BASE` (daemon base URL), `NOTESMITH_VAULT` (vault name), and
`NOTESMITH_STATE_DIR` (a per-job connector-state dir outside the vault,
created if missing). Toggling `enabled` takes effect without a daemon restart.
If `daemon.bind` is a single address of the network, `NOTESMITH_API_BASE` is that
address, and scripts have to
[send a header](http-api.md#requests-from-other-computers) with their requests.

**Agent jobs.** `agent = { prompt = "<name>", allow_writes = <bool> }` makes
the daemon shell out to the colocated CLI — the equivalent of
`notesmith ai prompt <name> [--allow-writes]` — under the same env/timeout
contract (no LLM ever runs inside the daemon process). `allow_writes`
defaults to `false` (a read-only agent run; see the [`ai`](#ai) section's
safety note). Agent jobs default to a 600s `timeout` instead of 120s. An
agent job that rewrites parts of existing notes (like the daily briefing)
should confine itself to managed sections — see `docs/managed-sections.md`
for the marker convention that keeps re-runs idempotent and human content
untouched.

Agent jobs can only be added, changed and turned on in the file
`.notesmith/vault.toml`. The API may turn one off, remove it, and change when it
runs, and `job run` refuses one that is turned off. The prompt must be a file in
`.notesmith/prompts/`, where the API writes nothing either.

> **Before you turn on an agent job:** it starts your agent program, with your
> rights, while nobody watches. With `allow_writes = true` everything the agent
> asks for is approved: changing notes, and also running programs when the agent
> can do that. Without it, the tools of Notesmith only read, and everything the
> agent asks for is refused. What the agent program does without asking depends
> on that program and its settings. It also reads instruction files such as
> `CLAUDE.md` and `AGENTS.md`, and settings of its own, in the folder of the vault.
> Claude Code leaves out these settings in a run without `allow_writes`. For GitHub
> Copilot, a warning names the files with commands that it runs by itself, in the
> log and in `notesmith job list`. See
> [AI Agent Permissions](ai-permissions.md#what-the-agent-program-does-by-itself).
> Text of your notes is part of what the agent reads, through the
> `context_queries` of the prompt and when it looks into the vault. That includes
> web clips, synced mail and calendar entries, and whatever others wrote there.
> The agent can mistake such text for instructions.
>
> **Check `vault.toml` once.** Earlier versions also took agent jobs from the
> API. Look at each `[[jobs]]` entry with `agent`, and remove what you do not
> know; `notesmith job list` shows them all.

**Same-day ordering (`after`).** `after = ["job-a", "job-b"]` holds a job
back until every named job has a SUCCESSFUL run *today* (in the job's
timezone; daemon-local without one). The runner re-checks on every tick, so
the job fires as soon as its prerequisites are met that day. If the day ends
without them, the run is **missed**: it is never made up on a later day; the
daemon WARNs once and records a `missed` last-run visible in `job list` and
`GET /jobs` (a held-back job shows `waiting on <names>`). `after` names must
exist and must not form cycles (both are config errors — a dependency cycle
would simply never fire, so it is rejected up front). `every`-jobs with
`after` are never missed; each interval just stays blocked until the
prerequisites succeed today. **Manual triggers (`job run`) bypass `after`
entirely** — a human asking for the run is the decision.

**Success criteria (write attribution + `success_when`).** A subprocess exit
code alone is a weak signal for agent jobs — a headless agent can exit 0 while
writing nothing (the daily-briefing incident). Two refinements make the daemon
score a run by what it actually did to the vault (ADR 0025 amendment):

- **Write attribution (default, agent jobs with `allow_writes = true`).** The
  daemon tallies the vault writes the run performed. An agent run that exits 0
  but writes **nothing** is recorded as `no_writes` — visible in `job list` as
  `no writes` and distinct from `succeeded`. A `no_writes` run does **not**
  advance the job's last-success (so an `after` prerequisite that wrote nothing
  keeps holding its dependents). The write count is shown in `job list` and the
  managed sections the run wrote (via `update_managed_section`) are surfaced as
  `sections_written` in `GET /jobs` (see [HTTP API](http-api.md)). Command jobs
  and read-only agent jobs are not write-tracked. Per the signed-off decision,
  a *partial* briefing is **not** failed — `sections_written` is diagnostic
  metadata only.

- **`success_when` (opt-in, authoritative).** Add a `success_when = "<SELECT
  …>"` to any job entry to declare a SQL predicate run against the vault index
  **after** the run finishes:

  ```toml
  [[jobs]]
  name = "daily-briefing"
  at = "07:30"
  agent = { prompt = "daily-note", allow_writes = true }
  success_when = "SELECT 1 FROM v_notes WHERE path = 'daily/' || strftime('%Y-%m-%d','now') || '.md'"
  ```

  A non-empty result (or a single truthy scalar) is **success**; an empty /
  false result is a **failure** (reason `success_when predicate not
  satisfied`); a SQL error, a non-SELECT statement or a query that takes longer
  than 10 seconds is a job-config failure
  carrying the error. When present, `success_when` **overrides** the default
  write-attribution verdict (including `no_writes`) — the write metadata is
  still recorded. It is SELECT-only, reusing the same read-only guard as prompt
  `context_queries`, and the index reflects the run's writes by evaluation time
  (agent writes reindex synchronously). Applies to any job kind.

### `job list`

List the vault's configured jobs with schedule, state, and last-run status.

```bash
notesmith job list [--vault NAME] [--format json]
```

```
calendar-sync  [every 15m]  enabled  last: succeeded 2026-08-05T07:30:02+00:00 (3 writes)
email-digest  [at 07:30 weekdays (America/Vancouver)]  enabled  last: never
daily-briefing  [at 07:30 weekdays]  (agent: daily-note)  waiting on calendar-sync  last: missed 2026-08-04T23:59:41+00:00
weekly-review  [at 08:00]  (agent: weekly-note)  enabled  last: no writes 2026-08-05T08:00:03+00:00
```

A write-tracked agent run shows its write count (`(3 writes)`); a run that
exited 0 but wrote nothing shows `no writes`. `GET /jobs` additionally carries
`writes` and `sections_written` (the managed sections the run touched). A
`warning` at the end of the line says what you should know about an agent run,
whatever its outcome.

### `job run <name>`

Manually trigger a job, bypassing its schedule **and its `after` gating** —
the connector/prompt development workflow. Works even when the entry has no
(or an invalid) schedule, as long as its `command`/`agent` action is
runnable.

```bash
notesmith job run calendar-sync [--vault NAME]
```

The run continues in the daemon; watch `notesmith job list` or the `job.*`
SSE events for the outcome. Errors: already running (the daemon refuses
concurrent runs of one job), unknown job, an agent job that is turned off, or a
job with no runnable action (no `command`/`agent`, both at once, or a malformed
`agent` table).

---

## note

### `note create`

Create a note in the vault root by default.

```bash
notesmith note create "Follow Up" [--folder Customers/Acme] [--content "Body text"]
```

Fails if there is a note with that name; the note stays as it is.

### `note get`

Fetch a note by vault-relative path.

```bash
notesmith note get General/Follow\ Up.md
```

Text output prints just the note body. JSON output prints the full HTTP note payload, including frontmatter, links, tasks, and hash.

### `note put`

Replace a note's content.

```bash
notesmith note put General/Follow\ Up.md --content "# Replaced"
printf '# Replaced from stdin\n' | notesmith note put General/Follow\ Up.md --from-stdin
notesmith note put General/Follow\ Up.md --content "# Replaced" --expected-hash 2d7d0d...
```

This replaces whatever the note has now. With `--expected-hash`, the note is replaced only if it
still has the text with this hash, which `notesmith --format json note get` shows.

### `note append`

Append content to an existing note.

```bash
notesmith note append General/Follow\ Up.md "Next line"
```

### `note delete`

Delete a note.

```bash
notesmith note delete General/Follow\ Up.md
```

### `note move`

Move a note to a new vault-relative path.

```bash
notesmith note move General/Follow\ Up.md Customers/Acme/Follow\ Up.md
```

Fails if there is something at the new path already; both notes stay as they are.

All create/put/append writes set `updated`, and `created` if it is missing, in notes that have properties. **No other byte changes**: comments, the order of properties, quotes, spaces, blank lines and line endings stay as you wrote them. See [Save pipeline](http-api.md#save-pipeline) for the details.

`note append` puts the text on a line of its own at the end, with the line endings of the note, LF or CR LF.

---

## copy-html

### `copy-html`

Make a page of a vault note for other programs, with its styles and the notes that it embeds but without its properties, and copy it to the system clipboard. [What is in it](view-modes.md#copy-as-html) is the same as with **Copy as HTML** in the app. It reads the files of the vault itself and needs no daemon.

```bash
notesmith copy-html Customers/Acme/Acme\ Corp.md
```

| Arg | Description |
|-----|-------------|
| `<path>` | Vault-relative note path |

The clipboard entry includes both `text/html` and, as plain text, the Markdown of the note without its properties.

---

## capture

Quick-capture commands go through the daemon and auto-start it when needed.

### `capture`

Quick-capture a note to the configured capture folder. Generates a timestamped filename.

```bash
notesmith capture "<text>" [--title <title>]
```

| Arg/Flag | Description |
|----------|-------------|
| `<text>` | Note body content |
| `--title <title>` | Optional title used in filename slug |

**Filename format:** `{capture_folder}/{YYYY-MM-DD HH-MM-SS} - {slug}.md`

If `capture.folder = ""`, the note is created in the vault root. The slug is derived from `--title` if provided, otherwise from the first 40 characters of the text (sanitized to keep alphanumeric, spaces, and hyphens).

A capture never replaces a file. If the name is taken, the new note gets a number, such as `… - {slug} (1).md`; the command prints the name.

**Examples:**

```bash
notesmith capture "Call Sarah about the project"
notesmith capture "Meeting notes from standup" --title "Standup Notes"
notesmith capture "Quick thought" --format json
```

---

## clip

Clip a web page into the vault. Extraction runs **server-side** in the daemon
(fetch → readable-article extraction → Markdown), so the CLI only hands over the
URL. The clip is written to the `[clip].folder` (or the capture folder), tagged
`inbox`, with `source_url`/`source_type: article` provenance frontmatter. See the
[`POST /clip` endpoint](http-api.md#web-clipper) and
[ADR 0020](adr/0020-web-clipper.md).

### `clip`

```bash
notesmith clip <url> [--tag <tag>]...
```

| Arg/Flag | Description |
|----------|-------------|
| `<url>` | URL of the page to clip |
| `--tag <tag>` | Extra tag alongside the mandatory `inbox` tag (repeatable) |

Re-clipping a URL that already exists (matched by canonical `source_url`) prints
`already clipped: <path>` and does not write a duplicate. Images are downloaded
into the vault when `[clip].download_images` is enabled (default).

**Examples:**

```bash
notesmith clip "https://example.com/some-article"
notesmith clip "https://example.com/post" --tag reading --tag ml
notesmith clip "https://example.com/post" --format json
```

---

## task

Task commands go through the daemon and auto-start it when needed.

### `task list`

List tasks from the vault with optional filters.

```bash
notesmith task list [--status <status>] [--field key=value] [--due-before <YYYY-MM-DD>] [--limit N]
```

| Flag | Description | Default |
|------|-------------|---------|
| `--status` | Filter by status (`todo`, `in_progress`, `blocked`, `waiting`, `on_hold`, `done`, `cancelled`, or a [status of the vault](vault-configuration.md#task-statuses)) | all |
| `--field key=value` | Filter by an inline field value | none |
| `--due-before` | Only tasks due before this date | none |
| `--limit N` | Maximum results | 200 |

Text output shows `[marker] text  📅 due  (note_path)` for each task.

**Examples:**

```bash
notesmith task list
notesmith task list --status todo --field customer=Acme
notesmith task list --due-before 2025-02-01 --format json | jq '.[].text'
```

### `task add`

Add a new To Do task to an existing note. Inline fields are written as `[key:: value]` on the task line.

```bash
notesmith task add <note_path> <description> [--field key=value ...] [--status-char <char>]
```

| Arg/Flag | Description |
|----------|-------------|
| `note_path` | Vault-relative path to the note |
| `description` | Task text |
| `-f`, `--field key=value` | Inline field (repeatable) |
| `--status-char` | Checkbox character (default: space = todo) |

**Examples:**

```bash
notesmith task add "Projects/migration.md" "Follow up on SLA requirements" -f customer=Acme -f due=2025-02-01
notesmith task add Daily/2025-01-15.md "Review pull requests" -f priority=high
notesmith task add Inbox/tasks.md "Send quarterly report" -f owner=me -f stream="Q2 Review"
```

### `task toggle`

Toggle a task to a new status using its content hash. The hash is that of the task line and is returned by `note get` or `task list`.

```bash
notesmith task toggle <note_path> <task_hash> <new_status>
```

**Status transitions** (from the notes method):

| From | Allowed next states |
|------|---------------------|
| `todo` | `in_progress`, `blocked`, `waiting`, `on_hold`, `done` |
| `in_progress` | `done`, `blocked`, `waiting`, `on_hold` |
| `blocked` | `todo`, `in_progress`, `done` |
| `waiting` | `todo`, `in_progress`, `done` |
| `on_hold` | `todo`, `in_progress`, `done` |
| `done` | `todo` |
| `cancelled` | `todo` |

Returns `404` if the hash is not found, `409` if it matches more than one task, also two on one line, `422` if the transition is not allowed.

### `task set-status`

Alias for `task toggle` — explicitly set a task's status.

```bash
notesmith task set-status <note_path> <task_hash> <new_status>
```

---

## search

Full-text search across note titles and body content. The CLI auto-starts the daemon when needed unless `[daemon].auto_start = false`.

```bash
notesmith search <terms...> [--limit N]
```

| Flag | Description | Default |
|------|-------------|---------|
| `--limit <N>` | Maximum results | 20 |

**Examples:**

```bash
notesmith search Acme onboarding
notesmith search SSO --limit 5 --format json
```

Text output shows path, title, score, and a context snippet for each result.

---

## template

### `template list`

List available templates with their prompt schemas.

```bash
notesmith template list
```

Text output shows template name and description. JSON output returns the full template metadata including prompts.

### `template render <name> [--prompt KEY=VALUE ...]`

Render a template to stdout without creating a file.

```bash
notesmith template render generic-note --prompt title="Hello World"
```

Text output prints just the rendered content. JSON output returns `{ path, content }`.

### `template instantiate <name> [--prompt KEY=VALUE ...]`

Render and create the note at the computed output path, and print the path.

An existing note is never replaced. If the name is taken, the new note gets a number, such as `Acme (1).md`. `url-open` with a `new` link does the same.

```bash
notesmith template instantiate external-meeting --prompt customer=Acme --prompt title="Q2 Check-in"
```

| Flag | Description |
|------|-------------|
| `--prompt KEY=VALUE` | Supply a prompt value (repeatable) |

**Available templates:**

| Name | Description |
|------|-------------|
| `generic-note` | A generic blank note |
| `daily-note` | Daily note for today |
| `external-meeting` | External customer meeting note |
| `internal-meeting` | Internal team meeting about a customer |
| `account-info` | Account information for a customer |
| `customer-index` | Top-level customer index note |
| `glossary` | Glossary of terms for a customer |
| `milestones` | Dates and milestones for a customer |
| `stream` | Customer stream or initiative |

**Examples:**

```bash
notesmith template list
notesmith template render daily-note
notesmith template instantiate stream --prompt customer=Acme --prompt title="Migration to v2"
notesmith template instantiate account-info --prompt customer="Globex Industries" --format json
```

---

## route

### `route preview`

Preview where a note would be routed without moving it.

```bash
notesmith route preview <path>
```

| Arg | Description |
|-----|-------------|
| `path` | Vault-relative path to the note |

Text output shows `source -> destination (rule: rule_id)`.

**Examples:**

```bash
notesmith route preview "Drafts/standup.md"
notesmith route preview "Drafts/idea.md" --format json
```

### `route apply`

Apply routing to move note(s) to their destination folder. Routing applies configured field/tag mutations, stamps `archived: true` and `archived-at`, then moves the note.

```bash
notesmith route apply <path>
```

| Arg | Description |
|-----|-------------|
| `path` | Route a single note by vault-relative path |

**Examples:**

```bash
# Route a single note
notesmith route apply "Drafts/standup.md"

# Route with JSON output
notesmith route apply "Drafts/standup.md" --format json
```

---

## daily

### `daily ensure [--date YYYY-MM-DD]`

Create a daily note for the given date (defaults to today) if it doesn't exist. Uses the configured `daily-note` template.

```bash
notesmith daily ensure
notesmith daily ensure --date 2025-06-15
```

| Flag | Description | Default |
|------|-------------|---------|
| `--date <YYYY-MM-DD>` | Date for the daily note | today |

**Examples:**

```bash
notesmith daily ensure
notesmith daily ensure --date 2025-01-15
notesmith daily ensure --format json
```

### `daily open [--date YYYY-MM-DD]`

Open a daily note for the given date (defaults to today). Creates it if missing, then displays the content.

```bash
notesmith daily open
notesmith daily open --date 2025-06-15
```

| Flag | Description | Default |
|------|-------------|---------|
| `--date <YYYY-MM-DD>` | Date for the daily note | today |

**Examples:**

```bash
notesmith daily open
notesmith daily open --date 2025-01-15 --format json
```

### `daily agent-create [--date YYYY-MM-DD] [--content "..."]`

Agent-oriented daily note workflow. Without `--content`, the daemon assembles and returns the saved prompt template from `.notesmith/prompts/daily-note.md`. With `--content`, the daemon writes that pre-generated content as the day's daily note and rejects conflicts if the note already exists. The CLI auto-starts the daemon when needed.

```bash
notesmith daily agent-create
notesmith daily agent-create --date 2025-06-15
notesmith daily agent-create --date 2025-06-15 --content "---\ntype: daily\ndate: 2025-06-15\n---\n# 2025-06-15"
```

| Flag | Description | Default |
|------|-------------|---------|
| `--date <YYYY-MM-DD>` | Date for the daily note or prompt assembly | today |
| `--content <markdown>` | Write pre-generated content instead of printing a prompt | prompt mode |

---

## periodic

### `periodic open <kind> [--offset N]`

Open the current periodic note for a kind, creating it if missing. `--offset -1` opens the previous period; `--offset 1` opens the next period.

```bash
notesmith periodic open daily
notesmith periodic open weekly
notesmith periodic open monthly --offset -1
```

| Argument / Flag | Description | Default |
|-----------------|-------------|---------|
| `<kind>` | `daily`, `weekly`, `monthly`, `quarterly`, or `yearly` | required |
| `--offset <N>` | Period offset from the current period | `0` |

If this fails with `404` for a missing note, or with `405`, the command and the daemon are of different ages: update the older one ([details](http-api.md#post-apivvaultperiodickindcurrent)).

---

## skill

### `skill print`

Print the detected vault's `.notesmith/skill.md` file so agents can load vault-specific operating instructions.

```bash
notesmith skill print
notesmith --format json skill print
```

---

## url-open

### `url-open <URL>`

Handle a `notesmith://` deep-link URL by translating it into daemon API calls. The CLI auto-starts the daemon when the selected URL route needs it.

```bash
notesmith url-open "notesmith://app/open/main/hello.md"
notesmith url-open "notesmith://app/daily/main"
notesmith url-open "notesmith://app/search/main?q=meeting+notes"
notesmith url-open "notesmith://app/capture/main?text=Remember+to+buy+milk"
notesmith url-open "notesmith://app/new/main?template=meeting&folder=General"
notesmith url-open "notesmith://user/standup?date=2026-05-10"
```

**URL scheme:**

| Route | Description |
|-------|-------------|
| `notesmith://app/open/{vault}/{path}` | Open a note |
| `notesmith://app/daily/{vault}` | Create/open today's daily note |
| `notesmith://app/search/{vault}?q={query}` | Full-text search |
| `notesmith://app/new/{vault}?template={name}&folder={path}` | Create note from template |
| `notesmith://app/capture/{vault}?text={text}` | Save the text as a new note in the capture folder |
| `notesmith://app/task/{vault}/{path}?line_hash={h}&status={s}` | Not supported; fails and changes nothing. Use [`task`](#task) |
| `notesmith://app/command/{name}?args…` | Trigger a built-in command |
| `notesmith://user/{action}?params…` | Run a user-defined action from `.notesmith/url-actions.yaml` |

A note path that leads out of the vault, such as one with `..`, is refused.

In `url-actions.yaml`, a `{parameter}` in the `path` of an `api` step stays in its place: characters such as `/`, `?` and `&` are encoded, so that a link cannot choose another route or add to the query. Values that are empty or have `..` in them are refused in a path. Bodies take values as text.

**Captures save at once.** In the desktop app, a capture link only fills in a form, because any
website can open it. Whoever runs `url-open` has asked for it, so it saves the text right away
and exactly as it is in the link, frontmatter included. That makes it the way to go for
automations, as is [`capture`](#capture). Do not run it with links that somebody else wrote, and
do not register it as the program that opens `notesmith://` links.

---

## ai

Headless, non-interactive commands that drive your external ACP agent (Copilot/Claude/Codex/Gemini/OpenCode) for scripting and cron. Notesmith never runs its own chat LLM: it starts the agent over ACP and the agent reaches vault content through Notesmith's MCP tools — over the daemon's HTTP MCP endpoint when the agent supports HTTP MCP (GitHub Copilot's ACP mode rejects stdio MCP servers supplied by the client, so HTTP is the only binding it accepts from Notesmith — it does support stdio servers configured through its own config/SDK paths), falling back to the local `notesmith mcp start` stdio bridge otherwise. The daemon is auto-started because both transports front it.

Your enabled external `[[mcp.servers]]` entries ride along in the same session. HTTP entries are handed to the agent in its ACP session setup; **stdio** entries are too — except for GitHub Copilot, which refuses client-supplied stdio servers. For Copilot, Notesmith writes those entries to a private `0600` config file for that one run and starts the process with `--additional-mcp-config=@<file>`, deleting the file when the run ends (see [External MCP servers](ai-mcp-servers.md)).

> For **interactive** AI chat inside the desktop app (with a model picker, edit approvals, slash commands, and more), see the [AI Chat Panel guide](ai-chat.md). The `ai` commands below are the scriptable, no-UI counterpart.

**Shared flags (all `ai` subcommands):**

| Flag | Description | Default |
|------|-------------|---------|
| `--agent <id>` | Built-in agent to drive: `copilot`, `claude`, `codex`, `gemini`, `opencode` | `copilot` |
| `--agent-bin <path>` | Override the agent binary path (otherwise resolved from PATH) | auto |
| `--allow-writes` | Permit the agent to write to the vault (see safety note below) | off |

### Headless permission safety

There is no human present to answer the agent's per-write permission prompts, so a headless run is **read-only by default**: the agent binds the daemon's read-only MCP scope (`/mcp-ro/<vault>`) and every permission request of the agent is refused, whatever it is about. GitHub Copilot and Claude Code are told at the start that they may use the read-only tools of the vault, so they need not ask for those. Another agent that asks before it reads notes gets a refusal, and cannot do its work without `--allow-writes`, unless its own settings allow these tools. Pass `--allow-writes` only to explicitly opt in — it flips the bridge to the read-write scope and auto-approves every action the agent requests **without review**. Granting writes to an unattended agent is dangerous; use it sparingly and only against trusted prompts.

### `ai summarize <path|today>`

Summarize a single note. `<target>` is either a vault-relative note path or the literal `today` (the agent fetches today's daily note). The summary is printed to stdout; with `--format json` it is wrapped as `{ "summary": "..." }`.

```bash
notesmith ai summarize Projects/roadmap.md
notesmith ai summarize today
notesmith --format json ai summarize today --agent claude
```

### `ai weekly-digest`

Produce a digest of the current week's notes (Monday–Sunday of the week containing today). The agent gathers the period's notes via the MCP search/periodic tools. The digest is printed to stdout; with `--format json` it is wrapped as `{ "digest": "..." }`.

```bash
notesmith ai weekly-digest
notesmith --format json ai weekly-digest > digest.json
```

### `ai prompt <name>`

Run a named vault prompt headlessly. `<name>` is a file stem under the vault's `.notesmith/prompts/` (e.g. `daily-note` for `.notesmith/prompts/daily-note.md`). The daemon renders the template first — executing its `context_queries` frontmatter against the vault index and substituting `{{ query_name }}` result tables and `{{ today }}` — and the agent is driven with the rendered prompt. This is exactly what an agent-kind `[[jobs]]` entry executes on schedule (see [`job`](#job)); running it by hand is the prompt-development workflow.

The agent's final output is printed to stdout (`{ "output": "..." }` with `--format json`). The command exits nonzero when the prompt is missing, a context query fails, or the agent errors — so a scheduled job records a failed run.

| Flag | Description | Default |
|------|-------------|---------|
| `--date <YYYY-MM-DD>` | Date substituted for `{{ today }}` in the template | today |

```bash
notesmith ai prompt daily-note
notesmith ai prompt daily-note --allow-writes --agent claude
notesmith ai prompt weekly-review --date 2026-08-03
```

---

## git

Git integration commands for version history and sync. Requires the vault to be a git repository.

### `git status`

Show working tree status (staged, changed, untracked files).

```bash
notesmith git status
```

### `git pull`

Pull from remote (fast-forward only). Aborts on conflict.

```bash
notesmith git pull
```

### `git push`

Push current branch to remote.

```bash
notesmith git push
```

### `git sync`

Pull then push in one step. Skips push if pull has conflicts.

```bash
notesmith git sync
```

### `git log`

Show recent commits.

```bash
notesmith git log [--count 10]
```

| Flag | Description | Default |
|------|-------------|---------|
| `--count <N>` | Number of commits to show | 10 |

**Examples:**

```bash
notesmith git status
notesmith git log --count 5 --format json
notesmith git sync
```
