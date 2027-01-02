# Notesmith HTTP API Reference

The daemon listens on `127.0.0.1:27183` by default (configurable via `--bind` or `daemon.bind` in config).

All API endpoints are unauthenticated — the daemon is designed for local use.

## Access

Every request, whatever its path and method, is checked before it is handled ([ADR 0028](adr/0028-one-access-check-for-the-daemon.md)). The daemon answers `403` when

- `Host` is not `localhost`, an IP address, the host of `daemon.bind`, or listed in `daemon.allowed_hosts` (`"error": "host_not_allowed"`);
- `Origin` is neither the address of the daemon itself (`Host`, or whatever the browser confirms with `Sec-Fetch-Site: same-origin`), nor the embedded app (`notesmith-app://localhost`, `http://notesmith-app.localhost`, `https://notesmith-app.localhost`), nor listed in `daemon.allowed_origins` (`"error": "origin_not_allowed"`);
- there is no `Origin`, but `Sec-Fetch-Site` says that another site started the request. Only links to `/app/` are answered.

Without `Sec-Fetch-Site`, `GET` requests below `/app/` are answered for every `Origin`. They are the static files of the app.

A request from another computer also needs a header; see [Requests from other computers](#requests-from-other-computers).

Every answer has `X-Content-Type-Options: nosniff` and a `Content-Security-Policy`: opened as a page in a browser, only the app runs script.

```json
{ "error": "host_not_allowed", "message": "This daemon does not know the host name 'server:27183'. …" }
```

curl, the CLI and other programs send neither `Origin` nor `Sec-Fetch-Site`. MCP clients that do send an `Origin`, such as MCP Inspector or VS Code, must be listed in `daemon.allowed_origins`. Allowed origins other than the daemon's own get CORS headers. See [Who may use the daemon](vault-configuration.md#who-may-use-the-daemon) for the settings.

Adding a vault, `POST /api/app/vaults`, is only possible from the computer on which the daemon runs, because it makes a folder readable. The same holds for deleting the files of a vault, `DELETE /api/app/vaults/{name}?delete_files=true`. The request must come from a loopback address, name one in `Host` (or `localhost`), and carry no header of a proxy: `Forwarded`, `Via`, `X-Forwarded-*`, `X-Original-*`, `X-Real-IP`, `X-Client-IP`, `X-Envoy-*`, `CF-Connecting-IP`, `True-Client-IP`, `Fly-Client-IP`, `Tailscale-*`. Otherwise the answer is `403` with `"error": "only_from_this_computer"`. See [Who may add a vault](vault-configuration.md#who-may-add-a-vault).

### Requests from other computers

A request that comes from another computer needs the header `X-Notesmith-Client-Version`. Any value will do. The Notesmith app, the command line and the web clipper send it by themselves. Your own scripts have two ways:

- On the computer of the daemon, use `http://localhost:27183` or `http://127.0.0.1:27183`. Nothing is needed there.
- Everywhere else, add the header:

```bash
curl -H 'X-Notesmith-Client-Version: 1' http://192.168.1.9:27183/api/status
```

Without it the answer is `403`:

```json
{ "error": "client_header_missing", "message": "Requests from other computers must have the header X-Notesmith-Client-Version, with any value. …" }
```

- What counts is the address that the connection comes from. Only loopback addresses, as for `127.0.0.1`, `[::1]` and `localhost`, are on the same computer, and nothing is needed there. The address of the computer in the network, such as `192.168.1.9`, counts as another computer, also when it is used on the computer itself. If the daemon runs in a container, every request from outside the container does too, also one to `localhost` on the computer that runs the container, because the connection comes in over the container's network.
- A request with an `Origin` that the daemon allows does not need the header.
- `GET` and `HEAD` do not need it for the files of the app below `/app/`, for `/ping`, and for [pictures, sounds and films](#get-apivvaultfilepathkproof), whose address has a proof of its own.
- MCP clients need nothing new: at `/mcp/{vault}` and `/mcp-ro/{vault}`, a `POST` with `Content-Type: application/json` and every request with `Mcp-Session-Id` are answered.
- A proxy on the computer of the daemon connects from a loopback address, so requests through it do not need the header.

## Note paths

Note paths are relative to the vault, with `/` between folders. The daemon answers `400` to a path

- with a folder or name that is exactly `..` (`a..b.md` is fine), a leading `/`, a backslash or a NUL character;
- into `.notesmith`, `.obsidian` or `.git`;
- of a note to create, replace, move or delete, when its name does not end in `.md`.

The answer is the same whether or not such a file exists. Paths that come from a template, a routing rule or a setting are checked in the same way. Lookups in the index, such as `related`, answer `404` instead. Symbolic links inside the vault are followed; for [pictures, sounds and films](#get-apivvaultfilepathkproof) there are more rules.

```json
{ "error": "Invalid path \"../a.md\": it must stay inside the vault folder" }
```

A request that creates, replaces or moves a note answers `409` if the folder of the note is moved or deleted at the same moment. Nothing was saved then.

A request that would change the text of a note answers `403` if the note is marked as read-only, which means that nobody has the right to write to the file. The same is true for a routing rule that would replace such a note. Nothing is changed then. Moving, renaming and deleting such a note works.

```json
{ "error": "note_read_only", "message": "nothing was saved: a.md is read-only", "path": "a.md" }
```

A request that has to read a note first answers `403` with `"error": "note_not_readable"` if the daemon may not read it.

If the folder of the note may not be written to, the answer is `403` with `"error": "folder_read_only"`. Some drives and network shares show all files as read-only. Every save, move and deletion there fails with one of these two reasons, until the drive is connected with the right to write.

A note cannot be moved into a linked folder that is on another disk or file system: `400`.

## Version Negotiation

All daemon API and admin responses include compatibility headers:

- `X-Notesmith-Server-Version` — daemon package version (for example `0.1.0`)
- `X-Notesmith-Schema-Version` — API schema version integer (currently `1`)

Rich clients should send `X-Notesmith-Client-Version` on requests, which [other computers](#requests-from-other-computers) must do, and compare the returned server version/schema before assuming compatibility.

---

## Health

### `GET /api/status`

Rich daemon status for resilient clients and diagnostics.

**Response:** `200 OK`
```json
{
  "status": "ok",
  "version": "0.1.0",
  "api_schema": 1,
  "pid": 12345,
  "started_at": "2026-05-14T19:00:00Z",
  "binary_path": "/path/to/notesmith",
  "vaults": [{
    "name": "work",
    "state": "ready",
    "notes": 421,
    "parse_warning_count": 1,
    "parse_warnings_truncated": false,
    "parse_warnings": [
      {
        "path": "Inbox/Bad.md",
        "stage": "frontmatter",
        "reason": "mapping values are not allowed in this context at line 2 column 8",
        "occurred_at": "2026-05-14T19:00:00Z"
      }
    ]
  }],
  "watchers": [{ "vault": "work", "state": "healthy", "message": null }],
  "indexes": [{ "vault": "work", "state": "healthy", "last_reindex": "2026-05-14T19:00:00Z" }],
  "resources": {
    "rss_bytes": 52428800,
    "open_fds": 47,
    "sse_connections": 2,
    "cache_size_bytes": 1048576
  }
}
```

**Notes:**
- `api_schema` is the daemon compatibility contract version.
- `vaults[*].state` is `"ready"` or `"rebuilding"`.
- `vaults[*].parse_warning_count` is the number of notes in the vault that parsed in a degraded way (e.g. valid `---` frontmatter delimiters around YAML that Obsidian cannot read either, such as one with a name twice; the note is then indexed without properties).
- `vaults[*].parse_warnings` lists up to 100 of those notes. Each entry has `path` (vault-relative), `stage` (`"frontmatter"`; `"tasks"` for a note that is too large to be parsed, so its tasks, links, tags and inline fields are in no list; or `"links"` if only its links, tags and inline fields are not, or some of them, because a part of it is nested too deep), `reason` (the parser error), and `occurred_at`.
- `vaults[*].parse_warnings_truncated` is `true` when more than 100 notes have warnings and the list was capped.
- `watchers[*].state` is `"healthy"`, `"degraded"`, or `"polling"`.
- `watchers[*].message` is present when the daemon has an operator hint (for example, a network-drive warning or automatic resync message).
- `indexes[*].state` currently returns `"healthy"`.
- `last_reindex` is derived from the cache artifact timestamp when available.

**Example:**
```bash
curl http://127.0.0.1:27183/api/status
```

### `GET /ping`

Lightweight health check alias.

**Response:** `200 OK`
```json
{ "status": "ok" }
```

### `GET /admin/logs`

Returns recent daemon log lines as plain text.

**Query parameters:**
- `tail` (optional, default: `200`, max: `1000`) — number of lines to return

**Response:** `200 OK` with `text/plain`

**Errors:**
- `404` — no daemon log file exists yet
- `500` — daemon log file could not be read

**Example:**
```bash
curl http://127.0.0.1:27183/admin/logs?tail=100
```

---

## Capabilities

### `GET /api/capabilities`

Returns server capabilities and deployment mode. Used by the frontend to determine which settings are available.

**Response:** `200 OK`
```json
{
  "deployment_mode": "desktop",
  "can_edit_global_config": true,
  "can_edit_vault_config": true,
  "can_open_local_paths": true,
  "restart_required_fields": ["daemon.bind"],
  "folder_picker": false,
  "vaults_root": null,
  "note_page": 1,
  "add_vault_refusal": null,
  "delete_vault_files_refusal": null,
  "embeddings": {
    "compiled_in": false,
    "model": "bge-small-en-v1.5",
    "dim": 384
  },
  "transcription": {
    "compiled_in": false
  }
}
```

`note_page` says that the daemon has [notes in parts](#get-apivvaultpagepath) and takes `task` in [`tasks/toggle`](#post-apivvaulttaskstoggle). Older daemons do not have the entry.

`add_vault_refusal` is the reason why `POST /api/app/vaults` would refuse this client, as text to show, or `null`. `delete_vault_files_refusal` is the same for `DELETE /api/app/vaults/{name}?delete_files=true`.

The `embeddings` block advertises process-global facts only: `compiled_in` is
`true` when the daemon was built with the `local-embed` feature (embed-capable),
and `model`/`dim` name the model an embed-capable build uses. Whether embeddings
are actually *on* is **per vault** — read `embed.enabled` from
`GET /api/v/{vault}/config`, not from here (ADR 0018 §9.3).

The `transcription` block is likewise process-global: `compiled_in` is `true`
when the daemon was built with the `local-whisper` feature (whisper.cpp
compiled in). Whether transcription is actually *on* is **per vault** — read
`transcribe.enabled` from `GET /api/v/{vault}/config`, not from here (ADR 0023).

**Example:**
```bash
curl http://127.0.0.1:27183/api/capabilities
```

---

## Vault Config

### `GET /api/v/{vault}/config`

Read the vault configuration from `.notesmith/vault.toml`. Returns the parsed config, a blake3 hash for ETag-based conflict detection, and any validation warnings. Older supported config schemas are migrated on load before the response is returned.

The response includes an `ETag` header with the config hash for use with `PUT` requests.

**Response:** `200 OK`
```json
{
  "config": {
    "schema_version": 1,
    "name": "work",
    "capture": { "folder": "", "template": "generic-note" },
    "daily": { "folder": "", "template": "daily-note", "generate_at": "06:00", "timezone": "America/Los_Angeles", "catch_up": false },
    "editor": { "live_preview": true, "default_mode": "source", "strict_line_breaks": false, "show_line_numbers": true, "hide_duplicate_h1": true, "paste_url_image_whitelist": "" },
    "git": { "enabled": true, "auto_commit_every": "5m", "auto_pull_every": "10m", "auto_push_every": "10m" },
    "hooks": {}
  },
  "hash": "a1b2c3d4...",
  "path": ".notesmith/vault.toml",
  "warnings": {}
}
```

**Headers:**
- `ETag: "a1b2c3d4..."` — blake3 hash of the raw TOML file

**Errors:**
- `404` — vault not found
- `500` — config file missing or unreadable

**Example:**
```bash
curl -i http://127.0.0.1:27183/api/v/work/config
```

### `PUT /api/v/{vault}/config`

Update the vault configuration. Requires an `If-Match` header with the current config hash (from a prior `GET`) for optimistic concurrency control.

**Request headers:**
- `If-Match: "a1b2c3d4..."` — required, config hash from prior GET

**Request body:** Full `VaultConfig` object:
```json
{
  "schema_version": 1,
  "name": "work",
  "capture": { "folder": "", "template": "generic-note" },
  "daily": { "folder": "", "template": "daily-note", "catch_up": false },
  "editor": { "live_preview": true, "default_mode": "source", "strict_line_breaks": false, "show_line_numbers": true, "hide_duplicate_h1": true, "paste_url_image_whitelist": "" },
  "git": { "enabled": false },
  "hooks": {}
}
```

**Response:** `200 OK`
```json
{
  "config": { "..." },
  "hash": "e5f6a7b8...",
  "path": ".notesmith/vault.toml",
  "warnings": {}
}
```

**Headers:**
- `ETag: "e5f6a7b8..."` — new hash after write

**Validation rules:**
- `daily.generate_at` must be `HH:MM` format (00:00–23:59)
- `daily.timezone` must be a valid IANA timezone
- `git.auto_commit_every`, `git.auto_pull_every`, `git.auto_push_every` must be duration strings like `5m`, `1h`, `30s`
- Missing capture/daily folders produce warnings (non-blocking)
- Folders must be inside the vault, and not in `.notesmith`, `.obsidian` or `.git`
- Hook scripts and job commands must be in `.notesmith/scripts/` or `.notesmith/connectors/`
- Agent jobs can only be added, changed and turned on in the file `.notesmith/vault.toml`. Turning one off, removing it, and changing `every`, `at`, `weekdays_only`, `timezone`, `after`, `timeout` and `success_when` is possible here too. See [Agent jobs](cli.md#job)
- What `vault.toml` already has for the same setting may stay

**Errors:**
- `404` — vault not found
- `409` — conflict (config was modified externally since your GET; response includes current config and hash)
- `422` — validation failed (response includes `errors` map)
- `428` — `If-Match` header missing

**Example:**
```bash
# 1. GET current config and hash
RESPONSE=$(curl -s http://127.0.0.1:27183/api/v/work/config)
HASH=$(echo "$RESPONSE" | jq -r .hash)

# 2. PUT with If-Match
curl -X PUT http://127.0.0.1:27183/api/v/work/config \
  -H "Content-Type: application/json" \
  -H "If-Match: \"$HASH\"" \
  -d '{"schema_version":1,"name":"work","capture":{"folder":"","template":"generic-note"},"daily":{"folder":"","template":"daily-note","catch_up":false},"editor":{"live_preview":true,"default_mode":"source","strict_line_breaks":false,"show_line_numbers":true,"hide_duplicate_h1":true,"paste_url_image_whitelist":""},"git":{"enabled":false},"hooks":{}}'
```

## Field Registry

### `GET /api/v/{vault}/fields`

Read `.notesmith/fields.toml` for a vault and return the parsed registry as JSON.

**Response:** `200 OK`
```json
{
  "version": 1,
  "fields": {
    "status": {
      "type": "enum",
      "description": "Customer status",
      "values": ["active", "paused", "closed"]
    },
    "customer": {
      "type": "string",
      "suggest_from": "SELECT DISTINCT value FROM v_fields WHERE key = 'customer' ORDER BY value"
    }
  }
}
```

**Errors:**
- `404` — vault not found

**Example:**
```bash
curl http://127.0.0.1:27183/api/v/work/fields
```

### `GET /api/v/{vault}/fields/{key}/suggest?q=partial`

Return autocomplete suggestions for a registered field.

Behavior:
- If the field defines `values`, the response returns values whose prefix matches `q`.
- If the field defines `suggest_from`, Notesmith runs the SQL against the vault cache and returns the first column from matching rows.
- If the field is unknown or has no suggestion source, the response is an empty array.

**Response:** `200 OK`
```json
["paused"]
```

**Errors:**
- `404` — vault not found

**Example:**
```bash
curl "http://127.0.0.1:27183/api/v/work/fields/status/suggest?q=pa"
```

### `GET /api/v/{vault}/notes`

List all notes in a vault from the SQLite cache.

**Response:** `200 OK`
```json
[
  {
    "path": "Customers/Acme Corp/Acme Corp.md",
    "title": "Acme Corp",
    "tags": ["customer"],
    "created_at": "2026-01-15",
    "updated_at": "2026-04-01",
    "mtime_unix": 0,
    "frontmatter": { "type": "customer", "tags": ["customer"], "...": "..." }
  }
]
```

`tags` are all tags of the note, as in the `tags` table: those in its properties, also if they are called `Tags`, and those in its text. `frontmatter.tags` has the same, and is empty if nothing that the note has there is a tag. It is not there if the note has neither.

`other_files` is mostly not there. A note `chart.png.md`, or one with the title `chart.png`, has there the paths of the files `chart.png` in the vault, because `[[chart.png]]` leads to one of these and not to the note. If several notes are called like that, only the first of them in the list has the paths.

### `GET /api/v/{vault}/notes/{path...}`

Fetch a single note with full metadata (body, links, tags, tasks, inline fields, blocks).

**Example:**
```bash
curl http://127.0.0.1:27183/api/v/work/notes/Customers/Acme%20Corp/Acme%20Corp.md
```

**Response:** `200 OK` — full `Note` object including `frontmatter`, `body`, `tasks`, `links`, `text_tags`, `property_tags`, `inline_fields`, `blocks`, and `hash`. All positions in it count from the start of `body`. Lists and SQL give lines from the start of the file.

- `links`, `text_tags` and `blocks` are [what Obsidian finds](obsidian-differences.md#links-tags-and-inline-fields) in the text. Those in the properties are in `property_tags` and `property_links`, which are there only if there are any; a link has `target`, `display_text` and `is_markdown`.
- `before_body` is the file up to the start of `body`: the properties with their fences, comments and line endings, or nothing. `before_body` followed by `body` is the whole file, byte for byte. Use both to edit a note as a text; `raw_frontmatter` is without the blank lines at its end.
- `blocks` has the blocks with an id, `^id`, which a link can lead to.
- `links_unknown` is there only for a note that is too large to be parsed, or has a part that is nested too deep, and says which. In the first case `links`, `text_tags`, `inline_fields` and `blocks` are empty, although the note may have some. In the second they have what was found, and there may be more.

**Errors:**
- `404` — vault or note not found

### `GET /api/v/{vault}/html/{path...}`

Render a single note body to HTML using the daemon's markdown renderer. YAML frontmatter is stripped before rendering.

**Query parameters:**

| Parameter | Description | Default |
|-----------|-------------|---------|
| `inline_styles` | When `true`, returns the note as a complete HTML document for other programs, with embedded notes and with its styles in each element. [What is in it](view-modes.md#copy-as-html), and why. | `false` |

**Example:**
```bash
curl http://127.0.0.1:27183/api/v/work/html/Customers/Acme%20Corp/Acme%20Corp.md

# Portable HTML for clipboard/email paste
curl "http://127.0.0.1:27183/api/v/work/html/Customers/Acme%20Corp/Acme%20Corp.md?inline_styles=true"
```

**Response:** `200 OK` — HTML markup as `text/html`

Without `inline_styles`, which is for the previous reading view, HTML in the note is passed through as it is, script included. A client that puts the answer into a page of its own must filter it first, as the app does.

**Errors:**
- `404` — vault or note not found
- `422` — with `inline_styles`: the note is too large for a copy (`note_not_copied`)

### `GET /api/v/{vault}/copy/{path...}`

Get a note for other programs, as **Copy as HTML** of the app puts it on the clipboard. [What is in it](view-modes.md#copy-as-html), and why. Both texts are from one reading of the file.

**Response:** `200 OK`
```json
{ "html": "<!DOCTYPE html>…", "markdown": "# Plan\n…" }
```

`html` is the same as that of `html/{path...}?inline_styles=true`, and `markdown` the note without its properties.

As for the [page](#get-apivvaultpagepath), the note that is asked for can be a symbolic link that somebody put into the vault, also to one elsewhere. What it embeds has to lie in the vault.

**Errors:**
- `404` — vault or note not found
- `422` — the note is too large for a copy (`note_not_copied`)
- `503` — too many notes are being read, or this one takes too long; try again later

### `GET /api/v/{vault}/page/{path...}`

Get a note as HTML in parts, as Obsidian would show it: the note itself, and each note that is embedded in it. The reading view of the app uses it.

**Query:** `at` — where the reader wants to be: what a link has after its first `#`, such as `Costs`, `Costs#Travel` or `^block-id`. Optional. Or `hit_rest` and `hit_text`: the place of a [search result](#search), its `hit.rest` and `hit.text`.

**Response:** `200 OK`
```json
{
  "parts": [
    { "file": "Plan.md", "frame": "", "html": "<p dir=\"auto\">… <span … data-ns-part=\"0123456789abcdef 1\"></span></p>" },
    { "file": "Sub/Costs.md", "frame": "<div …><div class=\"markdown-preview-view …\"></div></div>", "html": "…" }
  ],
  "key": "0123456789abcdef",
  "hash": "ef456...",
  "tasks": [
    { "mark": 120, "hash": "abc123...", "alike": 1, "status_char": "/", "group": "open" }
  ],
  "headings": [
    { "mark": 13, "level": 1, "text": "Plan" }
  ]
}
```

- **Read each `frame` and each `html` alone**, as a fragment, and put the trees together. Joined as text, one part can end elements of another. The first part is the note. Each other part belongs into the empty `span` with `data-ns-part="{key} {number}"`: first its `frame`, and then its `html` into the empty `.markdown-preview-view` of that. A card, such as that of a PDF file, has only a `frame`.
- `key` is another random one in each answer, so nothing in a note can pass for a part or a task.
- `file` is the path in the vault as it is on the disk. Links in a part start from there. If a folder of the path that you ask for is a link to another folder of the vault, `file` has the real one, like the list of files.
- `hash` is the blake3 hash of the whole file.
- `tasks` has all tasks of the note itself, also those in quotes and numbered lists. `mark` is the place of the character in the box, in bytes from the start of the file, and the checkbox has `data-ns-mark="{key} {mark}"`. `hash` is that of the line, and `alike` says how many tasks have such a line. `group` goes by [`[task_statuses]`](vault-configuration.md). To change a task, send its place to [`tasks/toggle`](#post-apivvaulttaskstoggle). The list is empty for a note that cannot be changed in that way: one that is a symbolic link, or lies in a folder that is a link out of the vault.
- With `at`, the element that starts at that heading, block or list item has `data-ns-at="{key}"`. The rules are those for embeds such as `![[Note#Costs]]`. If the note has no such place, no element has it, and the answer is otherwise the same. Before a block that the note has as HTML there is an empty `<span>` with it. `lines_below` says how many lines the file has below the one where the place starts, for an editor; it is there only if the place is.
- With `hit_rest` and `hit_text`, the element with `data-ns-at` is that of the last block that starts at that text or before it. If the file has changed since the search, the same text that is the nearest counts; if there are several then, `column` and `before` are `null`, as it can be another one. The answer has `lines_below`, and `"hit": { "column": 4, "before": 12 }`: how much its line has before the text, and how much text of the page is between the start of that element and the text, without embedded notes. Both are in UTF-16 code units, and `before` counts the text as a browser shows it: `&#65;` is one, and so is a line ending. If no element has the place, `before` counts from the start of the page. It is `null` if the page does not show the text, or if it has a table in HTML with something outside of its cells that would end what is around the table, such as a heading in a table in a heading. All else that is outside of the cells is before the table on the page, where a browser puts it. Without that text in the file there is no `hit`.
- `headings` has those of the note itself in their order, wherever they are, but not those that are HTML. `mark` is where the heading starts, in bytes from the start of the file, and its element has `data-ns-heading="{key} {mark}"`. `text` is what the page shows of it, up to 1,000 bytes. After 10,000 headings the list ends.
- Pictures, sounds and films have an address of the [file route](#get-apivvaultfilepathkproof), without a host and with its proof. It is good until the daemon ends, so a page from before a restart has to be asked for again.
- HTML of the note is on the page only as far as it cannot run a script or change the page around it. A client should not rely on that alone if it does not know the daemon.
- **An embedded note is only read if it really lies in the vault** and is not hidden. A symbolic link to a note elsewhere is a card with its name. The note that is asked for can be such a link.

If the page would be too large, the answer is `200 OK` with the reason, which is the end of a sentence:

```json
{ "refused": "the page of the note would be too long" }
```

That is so for notes of more than 16 MiB or 100,000 tasks, and for pages of more than 16 MiB. A page shows at most 5,000 parts and reads at most 64 MiB of embedded notes in five seconds. What is beyond that has only its name.

**Errors:**
- `400` — the path is not allowed, see [Note paths](#note-paths)
- `403` — `note_not_readable`
- `404` — vault or note not found
- `503` — the vault cannot be read now (`vault_unavailable`), or too many pages are being made at once, in all or of this vault, or this one takes too long (`too_many_pages`, with `Retry-After`)

### `GET /api/v/{vault}/file/{path...}?k={proof}`

Get a picture, sound or film of the vault, as a page needs it that shows a note. Nothing else is sent, no notes, settings or HTML, and the reading view of the app has its files from here.

| | Endings, in any case |
|---|---|
| Pictures | `avif`, `bmp`, `gif`, `jpeg`, `jpg`, `png`, `svg`, `webp` |
| Sounds | `3gp`, `flac`, `m4a`, `mp3`, `oga`, `ogg`, `opus`, `wav` |
| Films | `mkv`, `mov`, `mp4`, `ogv`, `webm` |

**Only the daemon can make the address.** `k` is a proof for this one file of this vault, made with a secret that the daemon draws anew at each start. Without the right one the answer is `403` before anything is looked up, so that other sites learn nothing about which files there are. Take the address as it is from an answer that shows a note, and do not make one yourself. After a restart of the daemon all old addresses give `403`; load the note again to get new ones.

The path has to be exactly the one on the disk, with upper and lower case, and with accents written in the same way. `Content-Type` goes by the ending and never by what is in the file.

- **Hidden files are not sent**, nor files in hidden folders of the vault. The names of these begin with a dot. It does not matter if the vault itself lies in a hidden folder.
- **A symbolic link to a file is followed, also out of the vault.** Whoever can use the daemon can see that picture. What the link leads to must have one of the endings too, and must not be hidden or in a folder `.git`, `.obsidian` or `.notesmith`. Files in a linked folder are not sent.
- A second name of the same file (a hard link) looks like any other file.
- On systems other than Linux, macOS and Windows, or if the system does not tell where an open file really is, no file is sent.

New, renamed and deleted files are followed by the watcher. Where it hears of nothing, as on some network drives, that takes up to five minutes.

**Request headers:**

- `Range` with one range, such as `bytes=0-1023`, `bytes=1024-` or `bytes=-500`: `206 Partial Content`. Several ranges and those that make no sense are ignored, and the whole file is sent. `If-Range` takes the `ETag`.
- `If-None-Match`: `304 Not Modified` if the file still has this `ETag`, which is made of its size and time.

**Response:** `200 OK` — the file, with `ETag`, `Accept-Ranges: bytes` and `Cache-Control: no-cache`. The address stays the same until the daemon ends, so a browser can keep the file. `Cross-Origin-Resource-Policy: same-origin` keeps pages of other sites from showing it. A page of an allowed origin, such as the app in the desktop shell, has to ask with `crossorigin="anonymous"`.

```bash
# $address is from an answer of the daemon: /api/v/work/file/Attachments/Plan%20of%20the%20house.png?k=…
curl "http://127.0.0.1:27183$address" -o plan.png
```

**Errors:**
- `403` — `"error": "file_address_not_valid"`: `k` is missing or wrong, or from before a restart
- `400` — the path is not allowed, see [Note paths](#note-paths)
- `404` — vault not found, or `"error": "file_not_found"`. That is the same answer for a file that is not there and for one that is not sent
- `416` — `Range` begins behind the end of the file
- `503` — the vault cannot be read now (`vault_unavailable`), or too many files are being read at once (`too_many_files`)

### `POST /api/v/{vault}/notes`

Create a new note. The server writes `{folder}/{title}.md`, defaults `folder` to the `capture.folder` config value, sets the [dates](#save-pipeline), and returns the written hash. The note starts with the properties, even if there are none in the request, and then has `content` byte for byte.

**Request body:**
```json
{
  "title": "Follow Up",
  "folder": "",
  "content": "Body text",
  "frontmatter": {
    "status": "draft"
  }
}
```

**Response:** `201 Created`
```json
{
  "path": "Follow Up.md",
  "hash": "2d7d0d..."
}
```

**Errors:**
- `409` — note already exists; `path` has its name, and it stays as it is. Of several requests for one name that arrive at once, one is successful.

### `PUT /api/v/{vault}/notes/{path...}`

Replace a note's content. It is saved as it was sent, apart from the [dates](#save-pipeline). If `expected_hash` is supplied, the write is rejected on mismatch.

**Request body:**
```json
{
  "content": "---\ntitle: Follow Up\n---\nReplaced body",
  "expected_hash": "2d7d0d..."
}
```

**Response:** `200 OK`
```json
{
  "path": "Follow Up.md",
  "hash": "9a5b62..."
}
```

**Errors:**
- `404` — vault or note not found
- `409` — write conflict

### `PATCH /api/v/{vault}/notes/{path...}`

Set properties of a note, and its [dates](#save-pipeline). `tags`, in any case of its letters, is the property that has the tags of the note: if that is written `Tags`, it is changed and keeps its name. Only a request with both `tags` and `Tags` means each of them. Only the lines of properties that get another value change. New ones go to the end of the properties, and a note without properties gets some.

**Request body:**
```json
{
  "frontmatter": {
    "owner": "me",
    "status": "active"
  },
  "expected_hash": "9a5b62..."
}
```

**Response:** `200 OK`
```json
{
  "path": "Follow Up.md",
  "hash": "35cb45..."
}
```

**Errors:**
- `404` — vault or note not found
- `409` — with `expected_hash`: the note has another text. Without it, a text that is saved at the same moment is read again and gets the fields as well; the answer is `409` only if that happens again and again
- `422` — `"error": "properties_not_changeable"`: the properties cannot be read, or not be changed without changing others. `message` says which, and nothing was saved. See [Save pipeline](#save-pipeline)

### `DELETE /api/v/{vault}/notes/{path...}`

Delete a note.

**Response:** `204 No Content`

### `POST /api/v/{vault}/notes-append/{path...}`

Append content to an existing note, and set its [dates](#save-pipeline). The content starts on a new line and gets the line endings of the note, LF or CR LF. It ends as it was sent. In a note whose lines end only with CR, the content keeps its own line endings; if a line break is needed before it, that is the content's own, or LF if it has none.

**Request body:**
```json
{
  "content": "Next line"
}
```

**Response:** `200 OK`
```json
{
  "path": "Follow Up.md",
  "hash": "0f18d0..."
}
```

**Errors:**
- `404` — vault or note not found
- `409` — the note was saved again each time the content was to be appended, so it was not

### `POST /api/v/{vault}/notes-section/{path...}`

Replace the interior of one [managed section](managed-sections.md) in place.

Only the bytes between that section's `<!-- notesmith:section:begin <id> -->`
and `<!-- notesmith:section:end <id> -->` marker lines change. Every other byte
of the note is preserved exactly — human prose (including trailing whitespace,
tabs and mixed CRLF/LF line endings), other managed sections, and the YAML
frontmatter. **This endpoint deliberately does not run the [save
pipeline](#save-pipeline)**: no `updated:` stamp. See [managed sections](managed-sections.md) for why.

Writing the same content twice is a byte-level no-op, so agent jobs can re-run
freely.

**Request body:**
```json
{
  "section_id": "briefing/meetings",
  "content": "- 09:30–10:00 [[Acme sync]] (external)",
  "append_if_missing": true,
  "expected_hash": "9a5b62..."
}
```

- `section_id` (required) — the id inside the markers.
- `content` (required) — the new interior, without the marker lines. A single
  trailing newline is added when missing; an empty string empties the section.
- `append_if_missing` (optional, default `true`) — when the marker pair is
  absent, append one complete marked block at the end of the note, separated
  from the existing final content by exactly one blank line. With `false`, a
  missing pair is a `422` instead.
- `expected_hash` (optional) — the note hash as last read. A mismatch is a
  `409` rather than a silent overwrite. The read-modify-write window is hash-
  guarded regardless.

**Response:** `200 OK`
```json
{
  "path": "Daily/2026-09-02.md",
  "hash": "35cb45...",
  "section_id": "briefing/meetings",
  "appended": false,
  "changed": true
}
```

- `appended` — `true` when the pair was absent and a whole block was appended.
- `changed` — `false` when the section already held exactly this content.

**Errors:**
- `404` — vault or note not found
- `409` — write conflict (`expected` / `actual` hashes in the body)
- `422` — the section could not be located unambiguously. The body carries a
  stable `reason` code plus `section_id`:

  | `reason` | Meaning |
  |----------|---------|
  | `section_not_found` | No marker pair for the id, and `append_if_missing` was `false` |
  | `duplicate_begin_marker` | The begin marker appears more than once |
  | `duplicate_end_marker` | The end marker appears more than once |
  | `inverted_markers` | The end marker precedes the begin marker |
  | `missing_end_marker` | A begin marker with no matching end marker |
  | `missing_begin_marker` | An end marker with no matching begin marker |
  | `invalid_section_id` | The id is empty, padded with whitespace, or contains `--` or a line break |
  | `content_contains_marker` | The replacement content itself contains a section marker line (any id) |

  Every `422` leaves the note byte-identical.

**Example:**
```bash
curl -X POST http://127.0.0.1:27183/api/v/work/notes-section/Daily/2026-09-02.md \
  -H 'Content-Type: application/json' \
  -d '{"section_id":"briefing/tasks","content":"- Nothing due."}'
```

### `POST /api/v/{vault}/notes-move/{path...}`

Move a note to another vault-relative path.

**Request body:**
```json
{
  "destination": "Customers/Acme/Follow Up.md"
}
```

**Response:** `200 OK`
```json
{
  "from": "Follow Up.md",
  "to": "Customers/Acme/Follow Up.md",
  "references_rewritten": 2,
  "notes_not_updated": [],
  "links_error": null
}
```

Links to the note, and those in it, are updated so that each leads to the same note as before. Most stay as they are, as `[[Follow Up]]` leads there wherever the note is. The last three fields are those of [`notes-rename`](#post-apivvaultnotes-renamepath).

A move never replaces anything. A move onto the same path changes nothing and answers `200`, and one that only changes the case of letters works on file systems that ignore case.

**Errors:**
- `400` — a path that is not allowed
- `404` — source note does not exist
- `409` — there is a file or folder at the destination already; both notes stay as they are

```json
{ "error": "note already exists: Customers/Acme/Follow Up.md", "path": "Customers/Acme/Follow Up.md" }
```

### `POST /api/v/{vault}/notes-rename/{path...}`

Rename a note within its current folder. The `.md` extension is added automatically; users supply only the bare name. Case-only renames (e.g. `Foo.md` → `foo.md`) are supported on case-insensitive filesystems.

After the rename succeeds, the daemon updates the links in all notes that led to this one: `[[…]]`, `![[…]]`, `[text](…)`, `[label]: …`, also in properties and in comments `%%…%%`. Code, formulas, HTML, `<!-- … -->` and links to other notes with the same name stay. Only the bytes of the link that name the note change, and a folder that the author wrote stays. If the new name alone would lead to another note, the link gets the whole path. If another note already has the new name, links that led to that get its path, so each link leads to the same note as before. See [what differs from Obsidian](obsidian-differences.md#links-tags-and-inline-fields).

The rename itself does not wait for that: if a link cannot be updated, the note has its new name all the same, and the answer says what was not updated. Each note is written as a whole or not at all.

**Request body:**
```json
{
  "name": "New Name"
}
```

**Response:** `200 OK`
```json
{
  "from": "Inbox/Old Name.md",
  "to": "Inbox/New Name.md",
  "references_rewritten": 3,
  "notes_not_updated": [],
  "links_error": null
}
```

`notes_not_updated` lists the paths of notes that may have a link which no longer leads where it did. Some could not be read or written, are marked as read-only, are not UTF-8, or were saved again and again meanwhile. In others, a link cannot say where it has to lead: one by a title that two notes have, or one to a note whose name differs from the new one only in how an accent is stored. Their other links are updated. A note that is in the vault a second time, by a symbolic link, is updated where it is, and the other place is listed if a link leads elsewhere from there. A folder that cannot be read is listed by its own path, with `/` at the end. Notes deleted meanwhile are not listed.

Symbolic links themselves are never changed. If one leads to its file no more after the rename, the notes with links to it are listed. A file outside of the vault is never changed, and updating the links does not read it; the index does, as at any other time. Where a symbolic link leads to one, it is listed if the index knows a link in it that leads elsewhere now, also one that the new name takes over.

`links_error` is `null`, or says why no links were updated at all, such as with a `#`, `^`, `[` or `]` in the new name, to which no link can lead. The note has its new name nevertheless.

A text saved while the links are rewritten is never replaced by an older one.

**Errors:**
- `400` — empty name, contains `/`, `\`, or reserved chars (`:`, `*`, `?`, `"`, `<`, `>`, `|`).
- `404` — source note does not exist.
- `409` — destination filename already exists in the same folder.

### `POST /api/v/{vault}/folders-rename/{path...}`

Rename a folder within its current parent folder. If the folder contains a same-name folder note, the daemon also renames that note to match the new folder name. Links to the notes in it are updated as after [`notes-rename`](#post-apivvaultnotes-renamepath), and so are links of these notes that begin with `./` or `../`: a link that leads to its note anyway, such as `[[Kickoff]]`, stays, and one with the old folder gets the new one.

When the answer comes, queries, search and links know the new paths. Semantic search follows with the next embedding pass, without computing the vectors again. Each note in the folder is announced with a `note.moved` event, and each whose links were updated, there or elsewhere, with `note.updated` (for a moved one after its `note.moved`); or all of them with one `cache.rebuilt` event if there are more than 100 events. The daemon does the same for folders that are renamed, moved, deleted or added outside of Notesmith.

**Request body:**
```json
{
  "name": "Globex"
}
```

**Response:** `200 OK`
```json
{
  "from": "Customers/Acme",
  "to": "Customers/Globex",
  "folder_note_from": "Customers/Acme/Acme.md",
  "folder_note_to": "Customers/Globex/Globex.md",
  "references_rewritten": 4,
  "notes_not_updated": [],
  "links_error": null
}
```

When no same-name folder note exists, `folder_note_from` and `folder_note_to` are `null`.

**Errors:**
- `400` — unsafe folder path or folder name
- `404` — vault or source folder not found
- `409` — destination folder exists, or the synced folder-note filename would collide with an existing note

### Save pipeline

What the daemon adds to a note when it saves it. All writes of notes do it, also those of agents, tasks, templates and ingestion:

- `updated` gets the time of the save, in every save, as `2026-05-09 14:30`.
- `created` gets it too if it is missing. A value that is there stays, also an empty one.

**Nothing else changes, not one byte.** Comments, the order of the properties, quotes, spaces at the ends of lines, blank lines, line endings, a byte order mark and the end of the file stay as they were sent. How the two dates are written follows the note: the quotes around the old value and a comment behind it stay. A new line goes to the end of the properties and ends like the line above it. The daemon writes LF or CR LF, never a CR alone.

A note is saved as it is, **without dates**, if

- it has no properties. An empty block, `---` and `---`, counts as some.
- its properties cannot be read, for example because a name is there twice.
- `updated` is there but is more than one value on one line: a list, a mapping, a text over several lines, or a value with an anchor, an alias or a tag. The same goes for properties that are all in `{…}`, or that end with a text below `|+`, to which a new line would add one.

The `hash` in an answer is always that of the file as it was saved.

Changing properties, with `PATCH`, routing rules, archiving or the memory tools, follows the same rule: only the lines of the properties that get another value are written. Lists in both ways of writing, texts in quotes or over several lines and empty values can all be changed, added and taken away. In rare cases that is not possible without changing something else, for example if another property refers to the value with an alias, or if all properties are in `{…}`. Then nothing is saved, and the answer says so.

A value that is there already stays as it is written, for example `1.0` if 1 is asked for, and `1e3` for 1000. Whole numbers with 64 bits or less are compared by all their digits. All other numbers have only about 16 digits in JSON: if the number in the note begins with the same ones, it stays as it is, so a change of the further digits alone has no effect. Send such a number as text, or change it in the note.

`PATCH` with what `GET` has just told in `frontmatter` changes nothing but the dates, also where JSON cannot say all that is in the note: `.inf` is `null` there, and `0x1F` is 31.

In a list, the same goes for each item: one that is there already, or that comes back as `GET` told it, stays as it is written, also at another place, and only the others are written. A list stays in brackets or on lines, as it was. A routing rule changes only the tags that it names. If it adds one to a single value, such as `tags: one`, that becomes a list.

A comment on the line of an item, or behind a single value, belongs to that item: it moves with it, and goes away only with it. A comment on a line of its own always stays, at its place among the lines, also if all items go. Where a comment would have no place, or would become a part of a text, nothing is saved, and the answer says so. The same is true if single entries change in a value like `{a: 1}` that has comments in it. After each change, the daemon looks for all comments of the note again, and saves nothing if one that should have stayed is missing or says something else.

The memory tools write only the properties that a request names. All others of the fact stay as they are, and none is added.

**The editor of the app** follows the same rule: a note is different only where something was typed, and in its dates. Every line keeps its ending, LF, CR LF or a CR alone, and a new line gets that of the line it was typed in, but never a CR alone. A byte order mark, blank lines anywhere and the end of the file stay as they are.

`POST /notes-section/{path...}` sets no date at all, so that nothing outside of the markers changes. See [managed sections](managed-sections.md).

### Hooks

Vaults can configure `.notesmith/vault.toml` hooks for `on_note_create` and `on_daily_create`. When configured, Notesmith runs the script relative to the vault root, sends a JSON payload on stdin (`event`, `vault`, `path`, optional `frontmatter`, optional `source`), and logs hook failures without failing the originating HTTP request.

---

## Capture

### `POST /api/v/{vault}/capture`

Quick-capture a note to the capture folder. Generates a timestamped filename.

**Request body:**
```json
{
  "text": "Call Sarah about the project",
  "title": "Phone Call"
}
```

Only `text` is required. `title` is optional — when provided it's used as the filename slug, otherwise the slug is derived from the first 40 characters of `text`.

**Filename format:** `{capture_folder}/{YYYY-MM-DD HH-MM-SS} - {slug}.md`

A capture never replaces a file. If the name is taken, also by a request at the same instant, the new note gets a number, such as `… - {slug} (1).md`. Use the `path` in the response.

The text is saved as it is, frontmatter included.

**Response:** `201 Created`
```json
{
  "path": "2026-05-09 16-30-00 - Phone Call.md",
  "hash": "a1b2c3..."
}
```

> **Note:** Folder listings now go through `POST /api/v/{vault}/query/sql` with `WHERE path LIKE 'folder/%'`.

---

## Web Clipper

### `POST /api/v/{vault}/clip`

Clip a web article into the vault. The daemon fetches the URL, extracts the
readable article (title, author, published date, body), converts it to
Markdown, and writes a new note with `source_url`/`source_type: article`
frontmatter and an `inbox` tag. YouTube URLs are handled as an interactive
`source_type: youtube` on this same endpoint (see **YouTube** below).

**Request body:**
```json
{
  "url": "https://example.com/some-article?utm_source=news#top",
  "tags": ["reading"]
}
```

Only `url` is required. `tags` (optional) are added alongside the mandatory
`inbox` tag. The URL is canonicalized before dedup and storage (tracking
parameters such as `utm_*`/click IDs, the fragment, and trailing slashes are
stripped, and query parameters are sorted).

**Destination:** `[clip].folder` if set, otherwise the capture folder.
**Filename format:** `{folder}/{YYYY-MM-DD HH-MM-SS} - {title-slug}.md` (with a number
at the end if that name is taken)

**Images:** when `[clip].download_images` is `true` (default), remote images in
the article are downloaded into `[clip].attachments_folder` (default
`attachments/clips`) and their links rewritten to the local copies. A failed
image download leaves that image's remote URL in place.

**Templates:** per-domain templates (`[[clip.templates]]`) can customize the
frontmatter and body per source host — see `docs/vault-configuration.md`.

**Dedup:** if a note already carries the same canonical `source_url` (checked
both for the requested URL and the post-redirect final URL), no new note is
written.

**YouTube:** a YouTube URL (`youtube.com`/`youtu.be`) is detected automatically
and clipped as `source_type: youtube` on this same endpoint (ADR 0020 §8). The
URL is canonicalized to `https://www.youtube.com/watch?v=<id>` (dropping `t`,
`list`, `index`, and tracking params) for dedup. The daemon fetches the
published caption track (a single bounded, SSRF-guarded `GET` — it never runs
Whisper) and writes a note with media provenance frontmatter (`title`,
`channel`, `published`, `duration`, `source_url`, `source_type: youtube`,
`ingested_at`, `tags`) and a timestamped transcript body. Per-domain templates
apply to `youtube.com`/`youtu.be` like any other host.

**Response:** `201 Created` — new note written
```json
{
  "path": "Inbox/2026-05-09 16-30-00 - Some Article.md",
  "hash": "a1b2c3...",
  "source_url": "https://example.com/some-article",
  "title": "Some Article",
  "images": 3,
  "duplicate": false
}
```

For a YouTube clip the response includes `source_type: "youtube"` and omits
`images`:
```json
{
  "path": "Inbox/2026-05-09 16-30-00 - Never Gonna Give You Up.md",
  "hash": "a1b2c3...",
  "source_url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
  "title": "Never Gonna Give You Up",
  "source_type": "youtube",
  "duplicate": false
}
```

**Response:** `200 OK` — URL already clipped (no write)
```json
{
  "path": "Inbox/2026-05-01 09-00-00 - Some Article.md",
  "duplicate": true
}
```

**Response:** `200 OK` — YouTube video with no published captions (non-fatal).
The daemon does not transcribe; it appends an intent row to the vault's
pending-transcription queue (ADR 0023 §5), keyed by canonical `source_url` so
repeated clips are idempotent. The colocated `notesmith transcribe --drain`
worker acquires the audio and renders the note out of process. `queued` is
`true` when a new queue row was inserted, `false` when the video was already
queued. No note is written by this request.
```json
{
  "status": "no_captions",
  "source_url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
  "video_id": "dQw4w9WgXcQ",
  "source_type": "youtube",
  "queued": true,
  "message": "no published captions; queued for transcription"
}
```

**Errors:**

| Status | Meaning |
| --- | --- |
| `400 Bad Request` | Invalid URL, or blocked by the SSRF guard (loopback, private, or link-local address) |
| `403 Forbidden` | Clipping disabled for this vault (`[clip].enabled = false`) |
| `404 Not Found` | Vault not found |
| `413 Payload Too Large` | Fetched page exceeded the size limit |
| `422 Unprocessable Entity` | Page could not be parsed into a readable article |
| `502 Bad Gateway` | Upstream fetch failed |

> The daemon fetch is bounded (timeout, max body size, redirect cap) and every
> redirect hop is re-validated against the SSRF guard.

---

## Search

### `GET /api/v/{vault}/search`

Full-text search across note titles and body content using Tantivy.

The query may embed **metadata filter tokens** — `key:value` words that scope
the search instead of matching text (quote values with spaces:
`customer:"Acme Corp"`):

- `tag:renewal` — note must carry the tag;
- `path:Meetings/` — vault-relative path prefix;
- `customer:Acme` / `stream:X` / `attendee:X` — membership in the
  corresponding wikilink list field (value auto-wrapped as `[[...]]`);
- any other `key:value` — exact frontmatter field match (e.g.
  `audience:internal`, `kind:meeting`, `status:blocked`).

Predicates AND together; repeating a key ORs its values. A token-only query
lists the filter matches. Time-like (`12:30`) and URL tokens stay text.

**Query parameters:**

| Parameter | Type | Required | Default | Description |
|-----------|------|----------|---------|-------------|
| `q` | string | yes | — | Search query, optionally with filter tokens |
| `limit` | integer | no | 20 | Maximum results |

**Example:**
```bash
curl "http://127.0.0.1:27183/api/v/work/search?q=renewal+customer:Acme&limit=5"
```

**Response:** `200 OK`
```json
[
  {
    "vault_name": "work",
    "path": "Customers/Acme Corp/Acme Corp.md",
    "title": "Acme Corp",
    "note_type": "customer",
    "score": 4.231,
    "snippet": "...working on <b>Acme</b> <b>onboarding</b> process...",
    "hit": { "rest": 1204, "text": "Acme onboarding" }
  }
]
```

Title matches are boosted 2× over body matches. Snippets contain HTML `<b>` tags around matched terms. `hit` says where the first of them is in the note: `text` is what stands there, with further terms if only a space is between them, and `rest` is how many bytes the file has from its start on. It is missing if only the title matches. The [page](#get-apivvaultpagepath) of the note can be asked for with it.

---

## Related Notes

### `GET /api/v/{vault}/related/{path...}`

Notes related to the given note (issue #201), ranked by embedding similarity
blended with link-graph proximity (direct links + shared neighbours). Backs the
Relevant section of the desktop right dock. When the vault has no usable
embeddings the ranking degrades to graph-only and `embeddings_used` is `false`.

**Query parameters:**

| Parameter | Type | Required | Default | Description |
|-----------|------|----------|---------|-------------|
| `limit` | integer | no | 10 | Maximum results (clamped to 100) |

**Example:**
```bash
curl "http://127.0.0.1:27183/api/v/work/related/Customers/Acme%20Corp/Acme%20Corp.md?limit=5"
```

**Response:** `200 OK`
```json
{
  "path": "Customers/Acme Corp/Acme Corp.md",
  "embeddings_used": true,
  "links_unknown": null,
  "unknown_notes": 0,
  "related": [
    {
      "path": "Customers/Acme Corp/Q3 Review.md",
      "title": "Q3 Review",
      "score": 0.82,
      "embedding_similarity": 0.79,
      "directly_linked": true,
      "shared_neighbors": 2
    }
  ]
}
```

| Field | Type | Description |
|-------|------|-------------|
| `embeddings_used` | boolean | `false` when the ranking is graph-only (no embedding for the active note) |
| `links_unknown` | string \| null | Why some or all links in the text of the active note are unknown, if it is too large to be parsed or has a part that is nested too deep. Otherwise null |
| `unknown_notes` | integer | How many other notes that is so for. A link from one of them can be missing here |
| `score` | number | Blended relevance score in `[0, 1]` |
| `embedding_similarity` | number \| null | Cosine similarity to the active note, or null when embeddings weren't used |
| `directly_linked` | boolean | Whether the candidate links to (or is linked from) the active note |
| `shared_neighbors` | integer | Count of shared link neighbours (bibliographic coupling + co-citation) |

**Errors:** `404 Not Found` if the vault or note does not exist.

---

## Embeddings

### `GET /api/v/{vault}/embeddings/stats`

Observability for a vault's embedding index (ADR 0018, issue #244). Reports the
scaling signals from [`docs/embeddings/05-scaling-and-monitoring.md`](embeddings/05-scaling-and-monitoring.md)
— vector count, on-disk size, and rolling search latency — so you can decide when
to move from the brute-force SQLite store to LanceDB.

Reads `embeddings.db` read-only plus the in-process metrics registry. A vault
that has never been embedded reports an empty-but-valid index (zero vectors),
not an error.

**Response:** `200 OK`
```json
{
  "vector_count": 1842,
  "db_bytes": 3145728,
  "dim": 384,
  "embedder_id": "bge-small-en-v1.5",
  "p50_ms": 12.4,
  "p95_ms": 31.8,
  "sample_count": 128,
  "last_ingest_at": 1731000000,
  "running": false,
  "notes_total": 1200,
  "notes_done": 1200,
  "started_at": 1731000000
}
```

| Field | Type | Description |
|-------|------|-------------|
| `vector_count` | integer | Stored chunk vectors for this vault |
| `db_bytes` | integer | Size of `embeddings.db` on disk |
| `dim` | integer \| null | Vector dimensionality (null if never embedded) |
| `embedder_id` | string \| null | Model that produced the vectors (null if never embedded) |
| `p50_ms` / `p95_ms` | number | Rolling search latency percentiles over the recent query window |
| `sample_count` | integer | Number of latency samples backing the percentiles |
| `last_ingest_at` | integer \| null | Unix seconds of the last `embeddings.db` write |
| `running` | boolean | Whether an embed pass is currently running for this vault (#260) |
| `notes_total` | integer | Notes the current/most-recent pass will visit (0 before the first pass) |
| `notes_done` | integer | Notes visited so far in that pass; equals `notes_total` when finished |
| `started_at` | integer \| null | Unix seconds when the current/most-recent pass began |

**Errors:** `404 Not Found` if the vault does not exist.

**Example:**
```bash
curl http://127.0.0.1:27183/api/v/work/embeddings/stats
```

---

## SQL Query

### `POST /api/v/{vault}/query/sql`

Execute read-only SQL against the SQLite cache. Only `SELECT` and `WITH` statements are allowed.

A query runs on a connection of its own, so nothing else waits for it. It sees all changes that
were saved before it started. The answer comes after 10 seconds at the latest: an error, if the
query has not ended. An answer also ends, with `truncated: true`, when its values take 32 MiB.
Up to 4 queries run at once; more wait up to 5 seconds for one of them to end. See
[the limits of a query](sql-views.md#limits-of-a-query).

**Request body:**
```json
{
  "sql": "SELECT n.title, state.value AS state FROM v_notes n JOIN v_fields note_type ON note_type.vault_name = n.vault_name AND note_type.note_path = n.path AND note_type.key = 'type' LEFT JOIN v_fields state ON state.vault_name = n.vault_name AND state.note_path = n.path AND state.key = 'state' WHERE note_type.value = 'customer' ORDER BY n.title",
  "max_rows": 10000,
  "format": "json"
}
```

**Request fields:**

| Field | Type | Required | Default | Description |
|-------|------|----------|---------|-------------|
| `sql` | string | yes | — | Read-only SQL statement |
| `max_rows` | integer | no | `10000` | Maximum rows returned before truncation |
| `format` | `json` \| `markdown` | no | `json` | Response format |

**Response (`format: "json"`):** `200 OK`
```json
{
  "columns": ["title", "state"],
  "rows": [
    ["Acme Corp", "Active"],
    ["Globex Industries", "Onboarding"]
  ],
  "row_count": 2,
  "truncated": false
}
```

**Response (`format: "markdown"`):** `200 OK`
```text
| title | state |
| --- | --- |
| Acme Corp | Active |
| Globex | Inactive |
```

**Errors:**
- `400` — non-SELECT statement attempted
- `404` — vault not found
- `422` — SQL syntax or execution error, or a query that took longer than 10 seconds or needed too much memory; `error` says which
- `503` — too many queries are running. Try again later

**Example:**
```bash
curl -s http://127.0.0.1:27183/api/v/work/query/sql \
  -H 'content-type: application/json' \
  -d '{"sql":"SELECT n.title, state.value AS state FROM v_notes n JOIN v_fields note_type ON note_type.vault_name = n.vault_name AND note_type.note_path = n.path AND note_type.key = ''type'' LEFT JOIN v_fields state ON state.vault_name = n.vault_name AND state.note_path = n.path AND state.key = ''state'' WHERE note_type.value = ''customer'' ORDER BY n.title"}'
```

```bash
curl -s http://127.0.0.1:27183/api/v/work/query/sql \
  -H 'content-type: application/json' \
  -d '{"sql":"SELECT n.title, state.value AS state FROM v_notes n JOIN v_fields note_type ON note_type.vault_name = n.vault_name AND note_type.note_path = n.path AND note_type.key = ''type'' LEFT JOIN v_fields state ON state.vault_name = n.vault_name AND state.note_path = n.path AND state.key = ''state'' WHERE note_type.value = ''customer'' ORDER BY n.title","format":"markdown","max_rows":25}'
```

See [SQL Views Reference](sql-views.md) for available views.

---

## Sidebar Config

### `GET /api/v/{vault}/sidebar-config`

Load sidebar view configuration from `.notesmith/sidebar.yaml`. Returns empty views when the file is absent (Files-only mode).

**Response:** `200 OK`
```json
{
  "views": [
    {
      "id": "workflow",
      "name": "Workflow",
      "icon": "⚡",
      "badge_query": "SELECT count(*) FROM v_notes WHERE path LIKE 'Capture/%'",
      "sections": [
        {
          "type": "recently-viewed",
          "label": "Recent",
          "mode": "both",
          "limit": 10
        },
        {
          "type": "custom-folders",
          "label": "Projects",
          "folders": ["Projects/Active", "Customers"]
        },
        {
          "type": "custom-items",
          "label": "Triage",
          "items": [
            {
              "name": "Capture",
              "icon": "⚡",
              "source": { "folder": "Capture", "recursive": true }
            }
          ]
        }
      ]
    }
  ]
}
```

**Example:**
```bash
curl http://127.0.0.1:27183/api/v/work/sidebar-config
```

### `GET /api/v/{vault}/folder-notes`

List notes in a folder with title and body snippet, for use by the sidebar middle pane.
`path` is a folder's name, not a pattern: `%` and `_` stand for themselves.

**Query parameters:**

| Parameter | Description |
|-----------|-------------|
| `path` | Folder path within the vault (required) |
| `recursive` | Include subfolders (default: `false`) |
| `limit` | Maximum results (default: 50, at most 1000) |
| `sort` | Sort field: `modified`, `created`, or `name` (default: `modified`) |
| `sort_dir` | Sort direction: `asc` or `desc` (default: `desc`) |

**Response:** `200 OK`
```json
{
  "notes": [
    {
      "path": "Capture/meeting-notes.md",
      "title": "Meeting Notes",
      "snippet": "First two lines of the note body...",
      "modified_at": "2026-05-11T10:00:00",
      "created_at": "2026-05-10T08:00:00"
    }
  ]
}
```

**Example:**
```bash
curl "http://127.0.0.1:27183/api/v/work/folder-notes?path=Capture&recursive=true&limit=20"
```

---

## Tasks

### `GET /api/v/{vault}/tasks`

List tasks from the vault with optional filters.

**Query parameters:**

| Parameter | Description |
|-----------|-------------|
| `status` | Filter by status (`todo`, `in_progress`, `blocked`, `waiting`, `on_hold`, `done`, `cancelled`, the name of a [status of the vault](vault-configuration.md#task-statuses), or the character) |
| `field` | Filter by inline field value (format: `key=value`) |
| `due_before` | Filter to tasks due before this date (`YYYY-MM-DD`) |
| `limit` | Maximum results (default: 200) |

**Response:** `200 OK`
```json
[
  {
    "task_hash": "abc123...",
    "note_path": "Projects/Migration to v2.md",
    "line_number": 12,
    "status": "in_progress",
    "status_char": "/",
    "status_group": "open",
    "text": "Testing in staging",
    "note_title": "Migration to v2",
    "fields": {
      "customer": "Acme",
      "due": "2025-03-15",
      "priority": "high"
    }
  }
]
```

What a task is, is [as in Obsidian](obsidian-differences.md#tasks). `line_number` counts from the start of the file, with the properties. Two tasks can be on one line.

**Example:**
```bash
curl "http://127.0.0.1:27183/api/v/work/tasks?status=todo&field=customer%3DAcme"
```

### `POST /api/v/{vault}/tasks`

Add a new To Do task to an existing note. All inline fields are arbitrary key-value pairs written as `[key:: value]` on the task line.

**Request body:**
```json
{
  "note_path": "Projects/Migration to v2.md",
  "description": "Follow up on SLA requirements",
  "status_char": " ",
  "fields": {
    "customer": "Acme",
    "due": "2025-02-01",
    "priority": "high"
  }
}
```

Only `note_path` and `description` are required. `fields` is an optional object of key-value pairs. `status_char` defaults to space (todo).

**Response:** `201 Created`
```json
{ "path": "Projects/Migration to v2.md", "hash": "2d7d0d..." }
```

**Errors:**
- `404` — vault or note not found
- `409` — the note was saved again each time the task was to be added, so it was not
- `422` — invalid `due` or `priority`

### `POST /api/v/{vault}/tasks/toggle`

Give a task another status. The daemon changes the character in its box and sets the [dates](#save-pipeline), and nothing else. The task is named in one of two ways.

**By the hash of its line** (blake3 of the raw line), as lists have it:
```json
{
  "note_path": "Projects/Migration to v2.md",
  "task_hash": "abc123...",
  "status": "done"
}
```

All kinds of tasks can be named so, also those in quotes and numbered lists. Several with the same line cannot be told apart, and neither can several on one line.

**By its place**, as a [page in parts](#get-apivvaultpagepath) has it. `note_hash` is the `hash` of that page, and the other three are those of the task. It works for all tasks of the page, also if several have the same line, but only as long as nobody has changed the file.
```json
{
  "note_path": "Projects/Migration to v2.md",
  "task": { "mark": 120, "hash": "abc123...", "alike": 1, "note_hash": "ef456..." },
  "status": "done"
}
```

`status` is one of the names that the list takes, or the character. It is the preferred field name. The server still accepts `new_status` for older clients.

**Response:** `200 OK`
```json
{ "path": "Projects/Migration to v2.md", "hash": "0a1b2c..." }
```

`hash` is that of the saved file. Places of tasks from before are no longer right, so get the page again.

**Errors:** nothing is written with any of them.
- `400` — the path is not allowed, see [Note paths](#note-paths)
- `403` — `note_read_only`; by place also `note_is_link` and `note_outside_vault`, because a note that is a symbolic link, or in a folder that leads out of the vault, is not changed in this way
- `404` — note not found, or no task with this hash in it
- `409` — by hash: more than one task has it (collision). By place: `note_changed`, the file is not the one that the page was made from. In both: the note was saved again each time the change was tried; `error` says which
- `422` — invalid status, one that cannot be in a box, not exactly one of `task_hash` and `task`, or by hash: the note is too large to be parsed
- `503` — `too_many_pages`, with `Retry-After`: too many changes are being made at once, in all or in this vault, or this one has not begun to save the note after 30 seconds. It is given up then. Once it saves, the answer waits for the result, however slow the drive is

---

## Templates

### `GET /api/v/{vault}/templates`

List all available templates.

**Response:** `200 OK`
```json
[
  {
    "name": "generic-note",
    "description": "A generic blank note",
    "output_path": "{% if folder %}{{ folder }}/{% endif %}{{ title | slug }}.md",
    "prompts": [
      { "name": "title", "type": "text", "field": "title", "required": true },
      { "name": "folder", "type": "text", "field": "folder", "required": false }
    ]
  }
]
```

`type` is `text` or `field-picker`. `field` is the `fields.toml` key a
`field-picker` suggests from — always present, defaulting to the prompt name, so
clients can fetch [`/fields/{key}/suggest`](#get-apivvaultfieldskeysuggestqpartial)
without inferring it. It matters when the two differ: a singular `customer`
prompt suggesting from the plural `customers` list field.

### `POST /api/v/{vault}/templates/{name}/render`

Render a template with the given prompt values without creating a file.

**Request body:**
```json
{
  "prompts": {
    "title": "Hello World",
    "folder": "Customers/Acme"
  }
}
```

**Response:** `200 OK`
```json
{
  "path": "Customers/Acme/hello-world.md",
  "content": "# Hello World\n"
}
```

**Errors:**
- `404` — template not found
- `422` — missing required prompts (returns `{ "error": "...", "missing": ["title"] }`)

### `POST /api/v/{vault}/templates/{name}/instantiate`

Render a template and create the note at the computed output path. The note is what the template gives, byte for byte, with its [dates](#save-pipeline).

An existing note is never replaced. If the name is taken, the new note gets a number, such as `Q2 Check-in (1).md`; `path` in the response is the name it has.

**Request body:**
```json
{
  "prompts": {
    "customer": "Acme",
    "title": "Q2 Check-in"
  }
}
```

**Response:** `201 Created`
```json
{
  "path": "Customers/Acme/External Meetings/2026-05-09 Q2 Check-in.md"
}
```

**Errors:**
- `404` — template not found
- `422` — missing required prompts

---

## Prompts

Static custom prompts are named, saved instruction strings sent verbatim to the
chat agent. The merged set is built from two sources:

- **Defaults** — built-in prompts seeded into the daemon config dir
  (`<config>/notesmith/prompts/*.md`) on first run; users may edit them.
- **Vault overrides** — markdown files in the vault's `_prompts/` folder.

The two sets are merged by `name`; a vault entry overrides a default of the same
name. Each prompt file is markdown with YAML frontmatter (`name`, optional
`description`) and a body. Variable substitution is not yet supported; the format
reserves a `variables` frontmatter field for future `{{variable}}` interpolation.

### `GET /api/v/{vault}/prompts`

List the merged static prompts for a vault.

**Response:** `200 OK`
```json
{
  "prompts": [
    {
      "name": "summarize",
      "description": "Concise summary of the current note.",
      "body": "Provide a concise summary of the current note...",
      "source": "default"
    }
  ]
}
```

`source` is `"default"` (config-dir default) or `"vault"` (vault `_prompts/`
override). Malformed prompt files are skipped (logged at `WARN`), so the endpoint
always returns `200` with a possibly-empty list, never a `500`.

**Errors:**
- `404` — vault not found

---

## Customizations

Discovered, user-authored **custom agents (personas)**, **skills**, and
**instructions** for the chat UI (ADR 0016). Items are `*.md` files with optional
YAML frontmatter, discovered from two scopes:

- **Project** — the vault's `.notesmith/{agents,skills,instructions}/` folders.
- **Global** — `~/.config/notesmith/{agents,skills,instructions}/` (XDG-aware).

The file stem is the item `id`; project entries override global entries by id
(project wins). Malformed files are skipped (logged at `WARN`), so the endpoint
always returns `200`, never a `500`.

### `GET /api/v/{vault}/customizations`

List the merged customization set for a vault.

**Response:** `200 OK`
```json
{
  "agents": [
    {
      "id": "researcher",
      "name": "Researcher",
      "description": "Deep research assistant.",
      "backend": "copilot",
      "model": "gpt-4o",
      "body": "You are a meticulous researcher...",
      "source": "project"
    }
  ],
  "skills": [
    { "id": "citations", "name": "Citations", "description": "Cite sources.",
      "body": "Always cite sources.", "source": "global" }
  ],
  "instructions": [
    { "id": "tone", "name": "Tone", "description": "",
      "body": "Be concise.", "source": "project" }
  ]
}
```

For an **agent** (persona), `backend` is an optional ACP agent id
(`copilot`/`claude`/…; `null` = use the session's selected agent) and `model` is
an optional model id (`null` when unset); the `body` is the persona's preamble
prompt. `source` is `"project"` or `"global"`.

**Errors:**
- `404` — vault not found

---

## Routing

### `POST /api/v/{vault}/route/preview`

Preview where a note would be routed based on `.notesmith/routing.yaml` rules.

**Request body:**
```json
{
  "path": "Capture/standup.md"
}
```

**Response:** `200 OK`
```json
{
  "path": "Capture/standup.md",
  "destination": "Customers/Acme Corp/External Meetings/standup.md",
  "rule_id": "external-meeting"
}
```

**Errors:**
- `404` — vault, routing config, or no matching rule
- `409` — note already archived
- `422` — note has no frontmatter

### `POST /api/v/{vault}/route/apply`

Apply routing rules to move notes to their destinations. Routing applies the field and tag changes of the rule, then moves the note. `move_to` sees the note with these changes.

**Request body (specific notes):**
```json
{
  "paths": ["Capture/standup.md", "Capture/idea.md"]
}
```

**Response:** `200 OK`
```json
{
  "routed": 2,
  "results": [
    {
      "from": "Capture/standup.md",
      "to": "Customers/Acme Corp/External Meetings/standup.md",
      "rule_id": "external-meeting",
      "route_log": {
        "note_path": "Customers/Acme Corp/External Meetings/standup.md",
        "from_path": "Capture/standup.md",
        "to_path": "Customers/Acme Corp/External Meetings/standup.md",
        "rule_id": "external-meeting",
        "mutations_json": {
          "set_fields": { "status": "filed" },
          "remove_fields": [],
          "add_tags": ["archived"],
          "remove_tags": ["inbox"]
        }
      }
    },
    {
      "from": "Capture/idea.md",
      "to": "General/idea.md",
      "rule_id": "note-general"
    }
  ]
}
```

A text that somebody saves at the same moment is never replaced by an older one: it is read again, and filed by the rule that matches it. With `on_exists: overwrite`, the note at the destination is replaced in one step, and stays if the move fails. The note is saved with its changes at the destination before the old one is removed, so requests that fail leave it unchanged at its old place. If the old one cannot be removed, or another program saved it again in the meantime, the answer is `500` with `"error": "old_note_left"`, and both are there.

**Errors:** as for `route/preview`, and
- `409` — there is a file at the destination already, or the note was saved again each time it was to be filed; it stays as it is

The daemon gives all notes of the request their places before it moves the first. **If one cannot be filed, none is**: if it cannot be read, has no rule, may not be changed or moved, for example because it or a folder is read-only, or if its place is taken.

- **Two notes of a request never get the same place**, whatever `on_exists` says, also if the rules write it in two ways, such as `Out/n.md` and `Out/./n.md`, or by a folder that is a link. With `rename` the second one gets a number, and otherwise the answer is `409`. `overwrite` only replaces notes that are not in the request.
- All are checked against the vault as it is before the first move. A note can go where one before it in the request was, but not into a folder that can only be made after another note has left its name. Send two requests for that.
- A note that is named twice is filed once.

**It can still stop half way** for reasons that show only when a note is moved: a full disk, a name that is too long for the file system, or another program that changes a note or a folder meanwhile. Then the notes before that one stay filed, and the answer has only the error.

---

## Daily

### `GET /api/v/{vault}/daily/{date}`

Fetch the daily note for the given date. The path is resolved through `periodic.daily`, so custom daily filenames are supported.

**Parameters:**
- `date` — Date in `YYYY-MM-DD` format

**Example:**
```bash
curl http://127.0.0.1:27183/api/v/work/daily/2025-06-15
```

**Response:** `200 OK`
```json
{
  "path": "2025-06-15.md",
  "content": "---\ndate: 2025-06-15\ntype: daily\n---\n# 2025-06-15\n...",
  "frontmatter": { "date": "2025-06-15", "type": "daily" }
}
```

**Errors:**
- `404` — vault or daily note not found

### `POST /api/v/{vault}/daily/{date}`

Create the daily note for the given date using the configured template. Idempotent — returns existing note info if already created.

**Parameters:**
- `date` — Date in `YYYY-MM-DD` format

**Example:**
```bash
curl -X POST http://127.0.0.1:27183/api/v/work/daily/2025-06-15
```

**Response:** `201 Created` (new note)
```json
{
  "path": "2025-06-15.md",
  "created": true
}
```

**Response:** `200 OK` (already exists)
```json
{
  "path": "2025-06-15.md",
  "created": false
}
```

**Errors:**
- `400` — invalid date format
- `404` — vault not found

### `GET /api/v/{vault}/periodic/{kind}/current`

Get the current periodic note for `daily`, `weekly`, `monthly`, `quarterly`, or `yearly`. A missing note is a `404` (`"error": "periodic_note_not_found"`).

### `POST /api/v/{vault}/periodic/{kind}/current`

The same, but creates the note if it is missing. No request body.

Until December 2026 `GET` created the note, and there was no `POST`. When `notesmith periodic open` and the daemon are of different ages:

- an older command with a newer daemon opens notes that exist, and fails with `404` and `periodic_note_not_found` for a missing one;
- a newer command with an older daemon always fails with `405 Method Not Allowed`.

**Query parameters:**
- `offset` — optional integer offset from the current period (`-1`, `0`, `1`, ...)

**Example:**
```bash
curl -X POST "http://127.0.0.1:27183/api/v/work/periodic/weekly/current?offset=-1"
```

**Response:** `200 OK`
```json
{
  "created": true,
  "path": "Weekly/Week 2026-W21.md",
  "content": "# 2026-W21\n...",
  "frontmatter": null,
  "period_kind": "weekly",
  "period_key": "2026-W21",
  "period_start": "2026-05-18",
  "period_end": "2026-05-24"
}
```

### `GET /api/v/{vault}/periodic/{kind}/list`

List indexed periodic notes for a kind in a date range.

**Query parameters:**
- `from` — optional start date (`YYYY-MM-DD`)
- `to` — optional end date (`YYYY-MM-DD`)

**Example:**
```bash
curl "http://127.0.0.1:27183/api/v/work/periodic/weekly/list?from=2026-05-18&to=2026-05-31"
```

**Response:** `200 OK`
```json
[
  {
    "path": "Weekly/Week 2026-W21.md",
    "period_kind": "weekly",
    "period_key": "2026-W21",
    "period_start": "2026-05-18",
    "period_end": "2026-05-24"
  }
]
```

### `POST /api/v/{vault}/daily/agent-create`

Agent daily workflow endpoint. In prompt mode, the daemon loads `.notesmith/prompts/daily-note.md`, executes its `context_queries`, renders markdown tables for each result set, replaces placeholders such as `{{ open_tasks }}` and `{{ today }}`, and returns the assembled prompt. In write mode, it writes the provided content directly as the daily note for the requested date.

**Request body (prompt mode):**
```json
{ "date": "2026-05-10" }
```

**Request body (write mode):**
```json
{
  "date": "2026-05-10",
  "content": "---\ntype: daily\ndate: 2026-05-10\n---\n# 2026-05-10\n..."
}
```

**Response:** `200 OK` (prompt mode)
```json
{
  "date": "2026-05-10",
  "prompt": "# Daily Note Prompt\n..."
}
```

**Response:** `201 Created` (write mode)
```json
{
  "path": "2026-05-10.md",
  "created": true
}
```

**Errors:**
- `400` — invalid date format
- `404` — vault or prompt template not found
- `409` — daily note already exists in write mode
- `422` — invalid SQL in a context query

### `GET /api/v/{vault}/agent-prompts/{name}`

Render a named agent prompt (issue #282): the generic sibling of the daily
`agent-create` prompt mode. The daemon loads
`.notesmith/prompts/{name}.md`, executes its `context_queries` frontmatter
against the vault index, replaces each `{{ query_name }}` placeholder with
the result as a markdown table plus `{{ today }}` with the target date, and
returns the assembled prompt. `notesmith ai prompt <name>` (and therefore
every agent-kind job) fetches its instruction here.

**Query parameters:**
- `date` — optional target date (`YYYY-MM-DD`) substituted for
  `{{ today }}`; defaults to the daemon's local date.

**Example:**
```bash
curl "http://127.0.0.1:27183/api/v/work/agent-prompts/daily-note?date=2026-08-05"
```

**Response:** `200 OK`
```json
{
  "name": "daily-note",
  "date": "2026-08-05",
  "prompt": "# Daily Note Prompt\n..."
}
```

**Errors:**
- `400` — invalid prompt name (path separators / traversal) or date format
- `404` — vault or prompt template not found
- `422` — invalid SQL in a context query

---

## Jobs

Scheduled jobs (ADR 0025, issues #280/#282) are declared per vault as
`[[jobs]]` entries in `.notesmith/vault.toml` and executed by the daemon's
generic job runner. A job is `command`-kind (connector subprocess) or
`agent`-kind (headless `notesmith ai prompt` run via the colocated CLI) —
exactly one of `command`/`agent` per entry — and may declare same-day
ordering with `after = ["other-job"]`: it only runs once every named job has
a successful run today (in the job's timezone), re-checked each scheduler
tick. An `at` fire whose day ends with unmet prerequisites is recorded as
`missed` (WARNed once, never run late on a following day); `every` jobs
simply stay blocked until the prerequisites succeed today. These endpoints
expose the runner for debuggability and manual triggers.

### `GET /api/v/{vault}/jobs`

List the vault's configured jobs with schedule, validity, live running flag,
and persisted last-run status.

**Response:**
```json
{
  "vault": "work",
  "jobs": [
    {
      "name": "calendar-sync",
      "enabled": true,
      "every": "15m",
      "weekdays_only": false,
      "command": ".notesmith/connectors/calendar-sync.py",
      "timeout": "120s",
      "valid": true,
      "running": false,
      "last_run": {
        "at": "2026-08-05T07:30:02+00:00",
        "status": "succeeded",
        "exit_code": 0,
        "duration_ms": 1874
      }
    },
    {
      "name": "daily-briefing",
      "enabled": true,
      "at": "07:30",
      "weekdays_only": true,
      "agent": { "prompt": "daily-note", "allow_writes": true },
      "after": ["calendar-sync"],
      "waiting_on": ["calendar-sync"],
      "valid": true,
      "running": false,
      "last_run": {
        "at": "2026-08-05T07:30:07+00:00",
        "status": "succeeded",
        "exit_code": 0,
        "duration_ms": 42137,
        "writes": 4,
        "sections_written": ["briefing/attention", "briefing/email", "briefing/meetings", "briefing/tasks"]
      }
    },
    {
      "name": "broken",
      "enabled": true,
      "every": "5m",
      "at": "07:30",
      "weekdays_only": false,
      "command": "sync.py",
      "valid": false,
      "config_error": "`every` and `at` are mutually exclusive; set exactly one",
      "running": false
    }
  ]
}
```

`valid: false` entries are skipped by the scheduler (with a daemon WARN);
`config_error` carries the reason (including a malformed `agent` table, an
unknown/self/cyclic `after` reference, or an entry with both or neither of
`command`/`agent`). `agent` and `after` echo the entry's configuration.
`waiting_on` (present on valid, enabled jobs with `after`) lists the
prerequisites without a successful run today — non-empty means the scheduler
is holding the job back. `last_run.status` is one of `succeeded`, `failed`,
`timed_out`, `missed` (an `at` fire forfeited because its `after`
prerequisites were never met that day), or `no_writes`; it is omitted for jobs
that have never run.

**Write attribution and `success_when` (ADR 0025 amendment).** For agent jobs
with `allow_writes = true`, the daemon attributes the run's vault writes and
adds two `last_run` fields (both omitted for command jobs and read-only agent
jobs):

- `writes` — the number of vault writes the run performed. A write-tracked run
  that exited 0 but performed **zero** writes gets `status: "no_writes"`
  (visible, but distinct from `succeeded`, and it does not advance the job's
  last-success or satisfy an `after` prerequisite). `writes` is present even on
  a `no_writes` run (as `0`).
- `sections_written` — the managed sections the run wrote via
  `update_managed_section` (sorted, deduped). Present only when the run touched
  at least one; diagnostic metadata (a *partial* briefing is not failed).

For any agent job, `last_run` can also have a `warning`: a text for the user that
does not change the status. At present it names the files in the vault with commands
that GitHub Copilot runs by itself, or says that Notesmith could not look at everything (see
[AI Agent Permissions](ai-permissions.md#what-the-agent-program-does-by-itself)).

A job may also declare `success_when = "<SELECT …>"` in its `[[jobs]]` config
(any job kind). When set, the daemon runs the SELECT against the vault index
after the run and it is **authoritative**: a non-empty / truthy result →
`succeeded`, an empty / false result → `failed`, a SQL error or non-SELECT →
`failed`. It overrides the write-attribution verdict (including `no_writes`),
while `writes` / `sections_written` are still recorded. `success_when` itself
is not echoed in this response — only its effect on `last_run.status`.

**Errors:**
- `404` — vault not found

### `POST /api/v/{vault}/jobs/{name}/run`

Manually trigger a job by name, bypassing its schedule **and its `after`
gating** (a manual trigger means the human decided). Deliberately works for
entries with a missing or invalid *schedule* as long as their
`command`/`agent` action is runnable — the connector/prompt development
workflow.

**Response:** `202 Accepted`
```json
{ "vault": "work", "job": "calendar-sync", "status": "started" }
```

The run continues in the background; observe the outcome via the `job.*`
SSE events or the jobs list. Concurrency: the daemon never runs the same job
twice at once — while a run (scheduled or manual) is in flight, this endpoint
returns `409` (the trigger is rejected, not queued).

**Errors:**
- `404` — vault or job not found
- `409` — a run of this job is already in flight
- `400` — the job has no runnable action (no `command`/`agent`, both at
  once, a malformed `agent` table, or a prompt name that is no file name), or it
  is an agent job that is turned off

---

## Event Stream

### `GET /api/v/{vault}/events`

Server-Sent Events (SSE) stream for real-time vault change notifications. Each connected client receives events for the specified vault plus any `_system` events. Multiple clients can subscribe concurrently. Global vault-registration updates are broadcast as `vaults.changed` so clients can refetch `/api/app/vaults`.

**Query parameters:**

| Parameter | Type | Description |
|-----------|------|-------------|
| `last_event_id` | integer | Optional replay cursor. Returns buffered events with IDs greater than this value before the live stream resumes. |

The daemon keeps a ring buffer of the most recent 100 SSE events. Clients may also send `Last-Event-ID` and the daemon will replay buffered events after that ID.

**Event types:**

| Event | Emitted when |
|-------|-------------|
| `note.created` | New note created |
| `note.updated` | Note content changed |
| `note.moved` | Note path changed (move, route, with its folder, or outside of Notesmith) |
| `note.deleted` | Note removed |
| `file.changed` | Files that are no notes, such as pictures, came, went or got another name |
| `task.updated` | Task added or status toggled |
| `note.captured` | New note captured |
| `daily.created` | Daily note created |
| `cache.rebuilt` | Cache rebuild completed, or more than 100 notes changed at once |
| `search.reindexed` | Search index rebuilt |
| `config.changed` | Config file modified and parsed successfully |
| `config.removed` | Config file deleted |
| `config.error` | Config file has a parse error |
| `vaults.changed` | Global vault registrations changed; refetch `/api/app/vaults` |
| `shutting_down` | Daemon is draining and preparing to exit |
| `job.started` | A job run began (`path` carries the job name) |
| `job.succeeded` | A job run exited 0 |
| `job.failed` | A job run exited non-zero, timed out, or could not be launched |

**Payload (JSON in `data:` field):**
```json
{
  "id": 41,
  "vault": "work",
  "type": "note.created",
  "path": "Follow Up.md",
  "timestamp": "2026-05-09T16:30:00.123-0700",
  "hash": "8f1c7e..."
}
```

The `hash` field is present on `note.created` and `note.updated` events and
holds the Blake3 hex digest of the saved note contents. Clients can compare
this to the hash returned by their preceding write to recognise echoes of
their own saves and suppress spurious "file changed on disk" warnings.
Events that do not announce a content change (e.g. `note.deleted`,
`note.moved`, `task.updated`) omit the field.

The `from` field is present on `note.moved` events of notes that moved with
their folder or outside of Notesmith, and holds the path that the note had
before.

`file.changed` is one event for all files that changed at once, with the field
`paths` and an empty `path`. A file with another name is there with both. If
there are more than 100, `paths` is missing, and any file can have changed. It
is not sent for hidden files, for those without an ending such as `.png`, nor if
only the content of a file is new. Notes that are called like one of the files
are not announced, but their `other_files` in the list of notes can be different:

```json
{
  "id": 42,
  "vault": "work",
  "type": "file.changed",
  "path": "",
  "timestamp": "2026-12-31T16:30:00.123-0700",
  "paths": ["Pictures/chart.png"]
}
```

Hooks do not run for `cache.rebuilt` and `file.changed`.

**Config event payloads:**

`config.changed` — Config file modified successfully:
```json
{
  "vault": "work",
  "type": "config.changed",
  "path": ".notesmith/sidebar.yaml",
  "timestamp": "2026-05-11T19:44:23.865-0700",
  "config": {
    "key": "sidebar",
    "status": "changed",
    "error": null
  }
}
```

`config.removed` — Config file deleted:
```json
{
  "vault": "work",
  "type": "config.removed",
  "path": ".notesmith/sidebar.yaml",
  "timestamp": "2026-05-11T19:44:23.865-0700",
  "config": {
    "key": "sidebar",
    "status": "removed",
    "error": null
  }
}
```

`config.error` — Config file has a parse error:
```json
{
  "vault": "work",
  "type": "config.error",
  "path": ".notesmith/sidebar.yaml",
  "timestamp": "2026-05-11T19:44:23.865-0700",
  "config": {
    "key": "sidebar",
    "status": "error",
    "error": "expected ',' or ']' at line 5 column 3"
  }
}
```

Config keys are `sidebar` (for `.notesmith/sidebar.yaml`) and `vault` (for `.notesmith/vault.toml`).

`vaults.changed` uses the standard payload shape and carries an empty `path`:
```json
{
  "vault": "work",
  "type": "vaults.changed",
  "path": "",
  "timestamp": "2026-05-14T19:44:23.865-0700"
}
```

**Example:**
```bash
curl -N http://127.0.0.1:27183/api/v/work/events
```

**Errors:**
- `404` — vault not found

---

## Admin

### `POST /admin/shutdown`

Emit a `shutting_down` SSE event for each configured vault, trigger graceful shutdown, and return `200 OK`. The daemon stops accepting new connections, ends the event streams and those on which MCP clients listen, and waits up to 30 seconds for in-flight requests before exiting. While notes are indexed it stops between two of them, and the index stays as it was. SIGTERM and Ctrl+C do the same without the event, so a client has to connect again whenever its stream ends.

**Response:** `200 OK`

**Example:**
```bash
curl -X POST http://127.0.0.1:27183/admin/shutdown
```

### `POST /admin/restart`

Same behavior as `POST /admin/shutdown`. External supervision (for example Tauri, launchd, or systemd) is responsible for starting the daemon again.

**Response:** `200 OK`

**Example:**
```bash
curl -X POST http://127.0.0.1:27183/admin/restart
```

---

## App shell

### `GET /app/*`

Serve the compiled SvelteKit app shell and static assets from the daemon.

**Example:**
```bash
open http://127.0.0.1:27183/app/
```

Nested `/app/...` routes fall back to the app's `index.html` so client-side routing works.

---

## Git

### `GET /api/v/{vault}/git/status`

Returns git working tree status for the vault.

**Response (200):**
```json
{
  "changed": ["README.md"],
  "staged": [],
  "untracked": ["new-note.md"],
  "clean": false
}
```

**Errors:**
- `400` — vault is not a git repository
- `404` — vault not found

### `POST /api/v/{vault}/git/init`

Initializes a git repository in the vault if one does not already exist. Idempotent:
calling it on an existing repository is a no-op. When a new repository is created it
scaffolds a minimal `.gitignore` (OS cruft only — notes and `.notesmith/` stay tracked)
and records an initial commit.

Enabling `[git]` in the vault config triggers this automatically (see
[vault-configuration.md](vault-configuration.md)); this endpoint is available for
explicit or scripted use.

**Response (200):**
```json
{
  "initialized": true,
  "alreadyRepo": false,
  "sha": "9f3a1c4e7b2d..."
}
```

- `initialized` — `true` when a new repository was created this call.
- `alreadyRepo` — `true` when the vault was already a repository (no changes made).
- `sha` — the initial commit sha when one was created, otherwise `null`.

**Errors:**
- `404` — vault not found
- `500` — repository initialization failed

### `GET /api/v/{vault}/git/log?limit={n}`

Returns rich commit history (newest first) with per-commit diff stats, for the
git-history UI. `limit` defaults to 50 and is clamped to 500.

**Response (200):**
```json
[
  {
    "sha": "9f3a1c4e7b2d...",
    "shortSha": "9f3a1c4",
    "author": "surdy",
    "authorEmail": "surdy@example.com",
    "timestampSecs": 1782846000,
    "subject": "notesmith: checkpoint (note-a.md, note-b.md)",
    "filesChanged": 2,
    "insertions": 14,
    "deletions": 3
  }
]
```

**Errors:**
- `400` — vault is not a git repository
- `404` — vault not found

### `GET /api/v/{vault}/git/diff/{sha}`

Returns the full file-level diff of a single commit against its first parent
(or the empty tree for a root commit). `sha` may be a full or abbreviated SHA.

**Response (200):**
```json
{
  "sha": "9f3a1c4e7b2d...",
  "files": [
    {
      "path": "note-a.md",
      "status": "modified",
      "added": 9,
      "removed": 3,
      "lines": [
        { "kind": "hunk", "oldLine": null, "newLine": null, "text": "@@ -1,6 +1,9 @@" },
        { "kind": "context", "oldLine": 1, "newLine": 1, "text": "# Title" },
        { "kind": "removed", "oldLine": 2, "newLine": null, "text": "old line" },
        { "kind": "added", "oldLine": null, "newLine": 2, "text": "new line" }
      ]
    }
  ]
}
```

- `status` — one of `modified`, `added`, `deleted`, `renamed`.
- `kind` — one of `context`, `added`, `removed`, `hunk`.

**Errors:**
- `400` — vault is not a git repository
- `404` — vault not found, or unknown commit

### `POST /api/v/{vault}/git/commit`

Stages all changed, stageable files and commits them (a "checkpoint"). Used by
the desktop inactivity-checkpoint driver (after flushing unsaved editor buffers
to disk) and for manual "commit now" actions. Requires `git.enabled` for the
vault.

**Request body (optional):**
```json
{ "message": "checkpoint: before refactor" }
```

- `message` (optional) — explicit commit message. When omitted, the vault's
  configured `commit_message` is used; if that is also unset, a message is
  generated from the changed-file list (e.g. `"Update note-a.md, note-b.md and 3 more"`).
- `include_held` (optional, default `false`) — commit the files, too, that would be listed in
  `held`. Only for files that were deleted on purpose.

**Response (200) — committed:**
```json
{ "committed": true, "sha": "abc1234...", "files": ["note-a.md", "note-b.md"], "held": [] }
```

**Response (200) — nothing to commit:**
```json
{ "committed": false, "sha": null, "files": [], "held": [] }
```

`held` lists changed files that were left out: those that are missing since the vault was
opened, and new files that look like one of them under another name. See `[git]` in the [vault configuration](vault-configuration.md#vaulttoml).

**Errors:**
- `400` — git integration is not enabled, or vault is not a git repository
- `404` — vault not found

### `POST /api/v/{vault}/git/sync`

Triggers pull (fast-forward only) then push. Returns combined result.

**Response (200):**
```json
{
  "pull": { "updated": true, "new_head": "abc1234...", "conflict": false },
  "push": { "pushed": true, "error": null }
}
```

If pull conflicts, push is skipped:
```json
{
  "pull": { "updated": false, "new_head": null, "conflict": true },
  "push": null,
  "error": "pull conflict, push skipped"
}
```

**Errors:**
- `400` — vault is not a git repository
- `404` — vault not found
---

## Sidebar Config

### `GET /api/v/{vault}/sidebar-config`

Returns the sidebar configuration with hash for conflict detection.

**Response:** `200 OK`
```json
{
  "config": { "views": [...] },
  "hash": "abc123",
  "path": ".notesmith/sidebar.yaml",
  "warnings": {}
}
```

**Headers:** `ETag: "abc123"`

### `PUT /api/v/{vault}/sidebar-config`

Updates the sidebar configuration. Requires `If-Match` header with the current config hash.

**Headers:** `If-Match: "abc123"`, `Content-Type: application/json`

**Body:** `SidebarConfig` object
```json
{
  "views": [
    {
      "id": "capture",
      "name": "Capture",
      "icon": "bolt",
      "sections": [
        { "type": "custom-folders", "label": "Capture", "folders": ["Capture"] }
      ]
    }
  ]
}
```

**Response:** `200 OK` — same shape as GET

**Errors:**
- `409` — config was modified externally (conflict); response includes current config
- `422` — validation failed; response includes field-level errors
- `428` — missing `If-Match` header

### `GET /api/v/{vault}/folders`

Returns a sorted list of all visible folders in the vault. Used for folder autocomplete.

**Response:** `200 OK`
```json
["Capture", "Daily", "Projects", "Projects/Alpha"]
```

---

## Vault Management

### `GET /api/app/vaults`

Lists all registered vaults with default indicator.

**Response:** `200 OK`
```json
[
  { "name": "work", "path": "/home/user/vaults/work", "is_default": true, "problem": null },
  { "name": "archive", "path": "/media/usb/archive", "is_default": false, "problem": "The folder /media/usb/archive does not exist. If it is on another drive, connect that." }
]
```

`problem` is the reason why the daemon does not serve the vault now, or `null`. Requests for such a vault, `/api/v/{vault}/…`, `/mcp/{vault}`, `/mcp-ro/{vault}` and its reindex, get `503` with `"error": "vault_unavailable"` and the reason as `message`. See [When the folder of a vault is missing](vault-configuration.md#when-the-folder-of-a-vault-is-missing).

After the daemon starts, and after a vault is added or renamed, a large vault can take a while [to load](vault-configuration.md#when-a-vault-takes-long-to-load). Until then the answer is `503` with `"error": "vault_loading"` and `Retry-After`. Nothing was done with the request, so any can be sent again, for example with `curl --retry 100`. Requests for `/mcp/{vault}` and `/mcp-ro/{vault}` wait for the vault for up to 20 seconds before they get this answer.

### `GET /api/app/kits`

List the vault kits built into the daemon. Not vault-scoped — kits ship with the
binary, so this is answerable before any vault exists. Clients use it to offer a
"Start from" choice when registering a vault.

**Response:** `200 OK`
```json
[
  {
    "id": "work-notes",
    "description": "Meetings, customers, streams, people and tasks. …",
    "files": 16,
    "folders": ["Inbox", "Meetings", "Streams", "Customers", "People", "Daily", "Weekly", "Quarterly", "Dashboards"]
  }
]
```

Apply one by passing its `id` as `kit` to `POST /api/app/vaults` below, or from
the CLI with [`notesmith kit apply`](cli.md#kit-apply).

---

### `POST /api/app/vaults`

Registers a new vault. Only from the computer on which the daemon runs, see [Access](#access).

**Body:**
```json
{ "name": "personal", "path": "/home/user/vaults/personal", "create": false }
```

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `name` | string | yes | Unique vault name. |
| `path` | string | yes | Absolute path **on the daemon host**. |
| `create` | bool | no (default `false`) | When `true` and `path` does not exist, the daemon creates the directory (recursively) before registering. When `false`, a missing path is rejected with `422 path_not_found`. |
| `kit` | string | no | Kit id to scaffold into the vault (e.g. `work-notes`) — `.notesmith/` config, templates, dashboards, and the folder skeleton. Omit for a bare vault. |

**Response:** `201 Created`
```json
{ "name": "personal", "status": "registered" }
```

With `"kit": "work-notes"`, the response also reports what the scaffold did.
Existing files are **never overwritten** — they come back under `skipped`:

```json
{
  "name": "personal",
  "status": "registered",
  "kit": {
    "id": "work-notes",
    "written": [".notesmith/vault.toml", ".notesmith/routing.yaml", "..."],
    "skipped": [],
    "created_dirs": ["Inbox", "Meetings", "Streams", "..."]
  }
}
```

Scaffolding happens **before** the vault goes live, so the first index pass
already sees its templates and dashboards. The same kits are installable from
the CLI — see [`notesmith kit apply`](cli.md#kit-apply).

> **Available immediately.** Registration writes the global config **and** loads
> the new vault into the daemon's live engine map (starting its filesystem
> watcher) before responding, so `/api/v/{name}/…` routes work right away — no
> polling needed. The config watcher later observes the same on-disk change and
> finds the vault already live (a no-op).

**Errors:**
- `403 only_from_this_computer` — the request came from elsewhere or through a proxy; `message` says what to do instead
- `409 vault_exists` — vault name already registered
- `422 path_not_found` — path does not exist and `create` was not `true`
- `422 path_create_failed` — `create:true` but the daemon could not create the
  directory (e.g. the parent is not writable by the daemon's user)
- `422 unknown_kit` — `kit` is not a known kit id; the response lists the
  `available` ids and the vault is **not** registered
- `422 path_not_directory` — path exists but is not a directory
- `503 config_not_whole` — `config.toml` is missing, empty, or being changed by another
  program, and the list of vaults was not changed; `message` says what to do. If that happens
  only after the folder was made, the folder stays, and the same request adds it later

### `PUT /api/app/vaults/{name}`

Renames a vault. Its folder cannot be changed with the API, only in `config.toml`. When the
answer comes, requests with the old name get `404`, and the vault is
[loaded](vault-configuration.md#when-a-vault-takes-long-to-load) with the new one.

**Body:**
```json
{ "name": "new-name" }
```

**Response:** `200 OK`
```json
{ "name": "new-name", "status": "updated" }
```

**Errors:**
- `404` — vault not found
- `409` — new name conflicts with existing vault
- `503 config_not_whole` — as for `POST /api/app/vaults`

### `DELETE /api/app/vaults/{name}`

Unregisters a vault. Does not delete files by default. When the answer comes, requests for the
vault get `404`.

**Query parameters:**
- `delete_files` (optional, default `false`) — when `true`, recursively deletes
  the vault folder on the daemon host after unregistering the vault. Only from
  the computer on which the daemon runs. Without it, every client may remove a vault.

**Response:** `204 No Content`

**Errors:**
- `403 only_from_this_computer` — `delete_files=true`, and the request came from elsewhere or through a proxy
- `404` — vault not found
- `422` — file deletion failed, or the registered path is not a directory when
  `delete_files=true`
- `503 config_not_whole` — as for `POST /api/app/vaults`

### `PUT /api/app/default-vault`

Sets the default vault.

**Body:**
```json
{ "name": "work" }
```

**Response:** `200 OK`
```json
{ "default_vault": "work" }
```

**Errors:**
- `404` — vault not found
- `503 config_not_whole` — as for `POST /api/app/vaults`

### `POST /api/app/vaults/{name}/reindex`

Triggers a full reindex of the vault cache and search index.

**Query parameters:**
- `cache_only` (optional, default: `false`) — rebuild only the SQLite cache
- `search_only` (optional, default: `false`) — rebuild only the Tantivy search index

`cache_only=true` and `search_only=true` is rejected with `422`.

**Response:** `200 OK`
```json
{ "vault": "work", "status": "reindexed", "notes": 142 }
```

**Errors:**
- `404` — vault not found
- `422` — invalid reindex mode
- `503 vault_unavailable` — the folder of the vault cannot be read now

---

## Agent transcripts

Per-vault chat history for the agent panel, persisted in the daemon's durable
store (separate from the rebuildable index cache, so it survives restarts and
reindexes — see [ADR 0012](adr/0012-agent-transport-acp-mcp.md) Decision 13).
All routes are vault-scoped: a thread created under one vault is never visible
under another.

A **thread** is `{ id, vault, title, agent, model, created_at, updated_at }`
(`agent`/`model` are optional strings). A **message** is
`{ id, thread_id, seq, role, content, created_at }` where `role` is one of
`user`, `agent`, `system` and `seq` is the 1-based per-thread order.

### `GET /api/v/{vault}/agent/threads`

List the vault's threads, most-recently-updated first. Returns `200` with a JSON
array of threads.

### `POST /api/v/{vault}/agent/threads`

Create a thread. Body: `{ "title": "…", "agent": "copilot"?, "model": "gpt-5"? }`.
Returns `201` with the created thread. `400` if `title` is empty/blank.

### `GET /api/v/{vault}/agent/threads/{thread_id}`

Fetch one thread. `200` with the thread, or `404` if it does not exist in this
vault.

### `POST /api/v/{vault}/agent/threads/{thread_id}/rename`

Body: `{ "title": "…" }`. Returns `200` with the updated thread. `400` for a
blank title, `404` if the thread is not in this vault.

### `POST /api/v/{vault}/agent/threads/{thread_id}/session`

Bind (or clear) the thread's agent ACP `sessionId` so the conversation can be
resumed via ACP `session/load` on reopen (issue #262). Body:
`{ "acp_session_id": "sess-…" }` to bind, or `{ "acp_session_id": null }` to
clear. Returns `200` with the updated thread, or `404` if the thread is not in
this vault. Threads carry `acp_session_id` (nullable) in every thread response.

### `DELETE /api/v/{vault}/agent/threads/{thread_id}`

Delete a thread and its messages (cascade). `204` on success, `404` if absent.

### `GET /api/v/{vault}/agent/threads/{thread_id}/messages`

Load a thread's messages in order. `200` with a JSON array, or `404` if the
thread is not in this vault. Corrupt stored rows are skipped, never fatal.

### `POST /api/v/{vault}/agent/threads/{thread_id}/messages`

Append a message. Body: `{ "role": "user"|"agent"|"system", "content": "…" }`.
Returns `201` with the created message. `404` if the thread is not in this
vault; an unknown `role` is a `4xx` deserialization error (never a `500`).

---

## Agent permissions

Per-vault persisted **"Always Allow"** grants for agent writes (issue #189). The
agent panel gates every write behind a permission prompt offering **Allow Once**,
**Allow This Session**, and **Always Allow**. "Always Allow" is persisted here, in
the daemon's durable store (alongside transcripts, separate from the rebuildable
index cache — see [ADR 0012](adr/0012-agent-transport-acp-mcp.md) Decision 5), so
a future session — even after a daemon/app restart — pre-seeds the grant and
does not re-prompt. Read-only sessions neither offer **Always Allow** nor use
the saved grants.

Persistence is **frontend-orchestrated**: the chat store fetches a vault's grants
at session start (to pre-seed the ACP session) and POSTs a new grant when the user
picks "Always Allow". Grants are keyed by `(vault, tool)`; all routes are
vault-scoped, so one vault's grants are never visible under another.

### `GET /api/v/{vault}/agent/permissions`

List the vault's granted tool names. Returns `200` with a JSON array of strings,
sorted ascending. Example:

```json
["append_note", "create_note"]
```

### `POST /api/v/{vault}/agent/permissions`

Persist an "Always Allow" grant. Body: `{ "tool": "create_note" }`. Idempotent —
a repeated grant is a no-op. Returns `204`. `400` if `tool` is empty/blank.

```bash
curl -X POST http://127.0.0.1:27183/api/v/work/agent/permissions \
  -H 'Content-Type: application/json' \
  -d '{ "tool": "create_note" }'
```

### `DELETE /api/v/{vault}/agent/permissions/{tool}`

Revoke a persisted grant. Returns `204` (idempotent — revoking an absent grant is
not an error).

---

## Agent access (MCP over HTTP)

The daemon hosts a [Model Context Protocol](https://modelcontextprotocol.io) server for each vault using the streamable-HTTP transport (HTTP + SSE). Agents connect directly to the daemon and reuse its live per-vault indexes — there is no separate process to launch.

Two endpoints are mounted per vault:

| Endpoint | Capabilities |
|----------|--------------|
| `/mcp/{vault}` | Full read **and** write access (all MCP tools) |
| `/mcp-ro/{vault}` | Read-only — write tools are rejected with an error |

Both expose the same tool and resource set as the stdio adapter (see [`docs/mcp.md`](mcp.md)). The read-only endpoint runs the identical handler wrapped so every mutating operation is refused; it guards against agent mistakes, not malicious actors.

### `POST /mcp/{vault}` · `POST /mcp-ro/{vault}`

Streamable-HTTP MCP session endpoint. Send JSON-RPC 2.0 messages (`initialize`, `tools/list`, `tools/call`, …) with:

- `Content-Type: application/json`
- `Accept: application/json, text/event-stream`

The `initialize` response returns an `mcp-session-id` header; include it on subsequent requests. `GET` on the same path opens the server-sent-event stream for the session.

**Errors:**
- `404` — unknown vault (the vault path segment does not resolve against the daemon's loaded vaults; vaults added after startup resolve dynamically, no restart required)

### Reverse proxy / TLS

The daemon serves plain HTTP and defers authentication under the LAN/VPN trust model (see [ADR 0010](adr/0010-agent-access-architecture.md)). Terminate TLS at a reverse proxy. Because MCP uses SSE, disable response buffering for these paths — for nginx:

```nginx
location /mcp/ {
    proxy_pass http://127.0.0.1:27183;
    proxy_set_header Host $http_host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_buffering off;
    proxy_set_header Connection '';
    proxy_http_version 1.1;
}
```

Let the proxy pass `Host` on, for every location, and set `allowed_hosts = ["notes.example.com"]` in the daemon's `[daemon]` section. nginx does so only with the `proxy_set_header Host` line above. By default it sends the address in `proxy_pass` instead. The daemon accepts that, but then it cannot see foreign host names, and the proxy has to refuse them itself: without HTTPS, a website that points its own name at the proxy could otherwise read your notes. See [Who may use the daemon](vault-configuration.md#who-may-use-the-daemon).
