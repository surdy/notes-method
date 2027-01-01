# Notesmith Vault Configuration Guide
Notesmith uses two levels of configuration:
1. **Global config** (`~/.config/notesmith/config.toml`) — daemon settings and vault registry
2. **Per-vault config** (`.notesmith/` inside the vault) — vault-specific behavior

This guide covers every config file and format Notesmith reads today.

---
## Overview
| Scope | Path | Format | Purpose |
|------|------|--------|---------|
| Global | `~/.config/notesmith/config.toml` or `$XDG_CONFIG_HOME/notesmith/config.toml` | TOML | Daemon settings, default vault, named vault registry |
| Per-vault | `<vault>/.notesmith/vault.toml` | TOML | Main vault behavior |
| Per-vault | `<vault>/.notesmith/sidebar-views.yaml` | YAML | SQL-backed sidebar views |
| Per-vault | `<vault>/.notesmith/routing.yaml` | YAML | Capture routing rules |
| Per-vault | `<vault>/.notesmith/templates/*.md` | Markdown + YAML front matter + Minijinja | Note templates (legacy `Assets/templates/*.md.j2` also loads) |
| Per-vault | `<vault>/.notesmith/skill.md` | Markdown | AI instruction file |
| Per-vault | `<vault>/.notesmith/prompts/*.md` | Markdown + YAML front matter | Agent prompt templates |
| Per-vault / Global | `.notesmith/{agents,skills,instructions}/*.md` (vault) and `~/.config/notesmith/{agents,skills,instructions}/*.md` | Markdown + YAML front matter | Custom agent personas, skills, and always-on instructions |

Vault resolution order:
1. Walk upward from `$PWD` looking for `.notesmith/vault.toml`
2. Use `--vault <name>` if provided
3. Fall back to the default vault from global config

---
## Global Configuration
File: `~/.config/notesmith/config.toml` (or `$XDG_CONFIG_HOME/notesmith/config.toml`)

```toml
default_vault = "work"

[daemon]
bind = "127.0.0.1:27183"
auto_start = true
# allowed_hosts = ["notes.example.com"]
# allowed_origins = ["chrome-extension://<id of the web clipper>"]

[vaults.work]
path = "/Users/me/Notes/work"

[vaults.personal]
path = "/Users/me/Notes/personal"
```

Fields:
- `default_vault` — vault name used when no `--vault` is specified
- `daemon.bind` — address and port for the HTTP daemon (default: `127.0.0.1:27183`)
- `daemon.auto_start` — whether CLI commands auto-start the daemon (default: `true`)
- `daemon.allowed_hosts` — host names under which the daemon may be reached, without scheme and port. `localhost`, IP addresses and a host name in `daemon.bind` are always allowed (default: empty)
- `daemon.allowed_origins` — origins of web pages and browser extensions that may use the daemon besides Notesmith's own app: scheme, host and port, compared exactly (default: empty)
- `vaults.<name>.path` — filesystem path to each vault root

The daemon follows changes of the vaults without a restart, once the file stays the same for half
a second. `config.toml` may be a link to a file in another folder. If the file is missing or has
nothing in it, for example because the disk is full, the vaults stay open, and the app cannot
add, rename or remove any until the file is back. To have no vaults, remove them in the app, or
leave the other sections in the file.

### Who may use the daemon

The daemon has no login. So that not every website you visit can read and change your
notes, it answers a web page only when that is Notesmith's own app, and it refuses requests
for a host name it does not know. Command-line tools and other programs on the same computer
are not affected. On other computers, your own scripts have to
[send a header](http-api.md#requests-from-other-computers). A refused request gets `403` with a message that names the missing setting; the
daemon log has it too. Changes of both lists take effect without a restart.

You need to add something when you

| Situation | Setting |
|---|---|
| reach the daemon under a host name, for example `http://server:27183`, a Tailscale MagicDNS name, or a proxy that passes `Host` on | `allowed_hosts = ["server"]` |
| use the app in a browser through a proxy **without HTTPS** that sends its own address as `Host` (the default of nginx) or drops the port | `allowed_origins = ["http://notes.example.com"]` |
| use the [web clipper extension](../ui/extension/README.md) | `allowed_origins = ["chrome-extension://<id>"]` |
| use an MCP client that sends an origin, such as MCP Inspector or VS Code | the origin that the refusal names, for example `allowed_origins = ["http://localhost:6274"]` |
| run the frontend with `vite dev` against a daemon | `allowed_origins = ["http://localhost:5173"]` |

Proxies should pass `Host` on (for nginx `proxy_set_header Host $http_host;`). The app works
behind an HTTPS proxy that replaces it too, without any setting, because the browser confirms
that app and daemon belong together. But the daemon then cannot refuse foreign host names, so
the proxy has to.

An origin in `allowed_origins` can do everything the app can: read, change and delete
notes, and run jobs. An entry that cannot match is ignored, with an error in the log. See
[ADR 0028](adr/0028-one-access-check-for-the-daemon.md).

### Who may add a vault

Every client can read the folder of a vault. So a vault can only be added, with the app or
`POST /api/app/vaults`, on the computer on which the daemon runs. Everywhere else, and
through a proxy, the daemon answers `403`, and the app shows the reason in place of the form.
Open the app at `localhost` or `127.0.0.1`, or edit `config.toml` on that computer:

```toml
[vaults.work]
path = "/srv/notes/work"
```

The daemon takes this over without a restart. It is also the way to give a vault another
folder, to add one when `daemon.bind` is a single address of the network, and to add one in a
container ([Deploying](../deploy/README.md#add-a-vault)).

The files of a vault can only be deleted there too. Without its files, a vault can be removed
from everywhere.

A proxy on the same computer looks like a local program, unless it passes the `Host` of the
client on, or adds a header such as `X-Forwarded-For`. Tailscale Serve and Caddy do both.
**nginx does neither by default**: whoever may use such a proxy can add vaults. Set both:

```nginx
proxy_set_header Host $http_host;
proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
```

In nginx, a `location` with a `proxy_set_header` of its own takes over none of those outside it.
So repeat both lines in every such `location`.

The same holds for whatever forwards plain connections to `127.0.0.1`, such as `ssh -L` or
`tailscale serve --tcp`, and for HAProxy without `option forwardfor`: its clients count as
local when they ask for `localhost`.

### When a vault takes long to load

The daemon reads and indexes all notes of a vault when it starts, each vault on its own. It
answers after five seconds at the latest. A vault that needs longer, because it has very many or
very large notes, opens by itself when it is done. Until then, the app and the web clipper say
so and go on when it is there, the command line waits for up to ten minutes, and jobs begin
afterwards. Your own scripts get the status 503 with the code
[`vault_loading`](http-api.md#get-apiappvaults) and can try again.

Only two vaults with more than 8 MB of notes are loaded at the same time, because each needs
much memory for a moment. Smaller ones do not wait for them, and only for each other while
they have more than about 16 MB together. If you remove a vault while it is
loaded, or give it another folder, that load ends and its notes do not appear. Other changes of
`config.toml` do not wait for it either.

### When the folder of a vault is missing

The daemon starts and runs without a vault whose folder is missing, cannot be read, does not
answer within ten seconds, or is a file. The same holds for a folder that had notes and now has
neither notes nor a folder `.notesmith`, as the place of a drive that is not connected. The
daemon creates no folder and keeps the index. The log, **Settings → Vaults** and `notesmith
vault list` name the vault and the reason.

It looks at the folders every five seconds, and before it writes for a request. So a vault
closes soon after its drive is gone, and opens by itself when the drive is back, with its hooks,
daily note, jobs and git sync.

A vault without a folder `.notesmith` also closes when you delete or move away all of its notes
at once, because that looks the same as a drive that is gone. If it was on purpose, create an
empty folder `.notesmith` in the folder of the vault, for example with
`mkdir /path/to/vault/.notesmith`. Within five seconds it opens as an empty vault. A new note in
the folder does the same.

### AI agent discovery (`[agents]`)

The desktop app auto-detects external agent CLIs (Copilot, Claude, Codex,
Gemini, OpenCode) on your `PATH`. The optional `[agents]` section is the manual
escape hatch — override a built-in's launch command, add a custom ACP agent, or
turn on discovery diagnostics. Everything here is optional; omit the section to
rely purely on auto-detection.

```toml
[agents]
debug = false                          # opt-in discovery diagnostics (default off)

[agents.copilot]                       # override a built-in agent's binary
command = "/opt/copilot/bin/copilot"
args = ["--acp"]

[agents.my-agent]                      # add a custom ACP agent
display_name = "My Agent"
command = "node"
args = ["~/projects/agent/index.js", "--acp"]
enabled = true
[agents.my-agent.env]
FOO = "bar"
```

- `agents.debug` — when `true`, the discovery pipeline records a step-by-step
  trace surfaced by **Settings → AI Agent → Run diagnostics** (default `false`)
- `agents.<id>.command` — launch program; overrides a built-in or defines a
  custom agent. `~` and `$VAR`/`${VAR}` are expanded
- `agents.<id>.args` — arguments passed to `command`
- `agents.<id>.env` — extra environment variables for the agent process
- `agents.<id>.display_name` — label shown in the picker (defaults to the id)
- `agents.<id>.enabled` — set `false` to hide a built-in agent (default `true`)

A user entry always wins over auto-detection; these settings are also editable
from **Settings → AI Agent** without hand-editing the file.

When a change adds or alters a program, its arguments or its environment, the desktop app asks in
a dialog of the system before it saves, and shows exactly what will run. Allow it only if you just
made that change. The same goes for the address and the headers of an MCP server, and for the
server of a companion memory vault. Switching something off, or removing it, is not asked.

In that dialog `\n` or `\u{…}` stands for a character that cannot be seen or that changes the order
of the text, and `↩` at the end of a line means that the text goes on without a space. What is too
long to be shown completely is not saved: change fewer entries at a time, or edit `config.toml`.

### External MCP servers (`[mcp]`)

Every chat session always exposes the **active vault's notes** to the agent over
the daemon's built-in MCP endpoint (read-only vs read-write follows the chat
panel's scope toggle); those built-in tools are always on and cannot be removed.
The optional `[mcp]` section adds **external** MCP servers the agent can use
alongside the vault tools. It lives in the **global** config so a server list is
reusable across vaults.

```toml
[[mcp.servers]]                        # a stdio (command) MCP server
id = "filesystem"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "~/notes"]
display_name = "Files"
enabled = true
[mcp.servers.env]
TOKEN = "secret"

[[mcp.servers]]                        # an HTTP(S) MCP server
id = "remote-tools"
url = "https://tools.example.com/mcp"
enabled = false
[mcp.servers.headers]
Authorization = "Bearer $REMOTE_TOOLS_TOKEN"

[mcp.companion_memory]                 # optional embedded-chat memory vault
enabled = true
server_id = "memory-host"
vault = "memory"
read_only = true
```

- `mcp.servers[].id` — stable identifier and the server name surfaced to the
  agent (required)
- `mcp.servers[].command` — program for a **stdio** server; `~` and
  `$VAR`/`${VAR}` are expanded. Mutually exclusive with `url` (command wins)
- `mcp.servers[].args` — arguments passed to `command`
- `mcp.servers[].env` — extra environment variables for a stdio server
- `mcp.servers[].url` — endpoint for an **HTTP(S)** server
- `mcp.servers[].headers` — request headers the agent sends to an HTTP(S)
  server (e.g. an `Authorization` bearer credential); values support
  `$VAR`/`${VAR}` expansion at session start so secrets can stay in the
  environment. Ignored for stdio servers
- `mcp.servers[].display_name` — label shown in Settings (defaults to the id)
- `mcp.servers[].enabled` — set `false` to keep an entry configured but hide it
  from agent sessions (default `true`)
- `mcp.companion_memory.enabled` — whether embedded chat attaches one companion
  memory vault beside the active vault (default `false`)
- `mcp.companion_memory.server_id` — the id of an existing saved desktop
  connection from `servers.json`
- `mcp.companion_memory.vault` — the vault name on that saved server
- `mcp.companion_memory.read_only` — attach the companion as `/mcp-ro/<vault>`
  by default; `false` uses `/mcp/<vault>` when the chat session itself is not
  read-only (default `true`)

These servers are editable from **Settings → MCP Servers** without hand-editing
the file. The companion-memory picker reuses the desktop's saved connections and
their cached vault lists; it does not store separate credentials. Scope is
global today; per-vault overrides are deferred (ADR 0016). For a step-by-step
walkthrough of that Settings screen (including adding stdio and HTTP servers),
see the [MCP Servers guide](ai-mcp-servers.md).

---
## Per-Vault Configuration
All per-vault config lives in the `.notesmith/` directory at the vault root.

```text
my-vault/
└── .notesmith/
    ├── vault.toml
    ├── sidebar-views.yaml
    ├── routing.yaml
    ├── skill.md
    └── prompts/
```

---
## `vault.toml`
Main vault config file. `name` identifies the vault. All sections are optional with sensible defaults.

```toml
schema_version = 1
name = "work"
homepage = "Home.md"

[capture]
folder = ""                   # Default capture folder (vault root)
template = "generic-note"     # Default template for captured notes

[periodic.daily]
folder = "Daily"
template = "daily"
filename = "{{ date }}"
generate_at = "06:00"            # Auto-generate daily note at this time (optional)
timezone = "America/Los_Angeles" # Timezone for daily scheduler (optional)
catch_up = false                 # Create missed daily notes on startup (default: false)

[periodic.weekly]
folder = "Weekly"
template = "weekly"
filename = "Week {{ week }}"

[periodic.monthly]
folder = "Monthly"
template = "monthly"
filename = "{{ month }}"

[periodic.quarterly]
folder = "Quarterly"
template = "quarterly"
filename = "{{ quarter }}"

[periodic.yearly]
folder = "Yearly"
template = "yearly"
filename = "{{ year }}"

[editor]
live_preview = true               # Enable Live Preview mode (default: true)
default_mode = "source"           # Default view mode: "source", "live-preview", or "reading"
strict_line_breaks = false        # Use standard Markdown soft breaks instead of Obsidian-style single-newline breaks
show_line_numbers = true          # Show line numbers in Source and Live Preview modes (default: true)
hide_duplicate_h1 = true          # Hide a first H1 that duplicates the note title in reading/live preview
paste_url_image_whitelist = ""    # One regex per line; empty disables automatic ![]() embeds on paste

[appearance]
theme = "dark"                    # "dark", "light", "split", or legacy "system"
followSystem = false              # Follow the OS dark/light appearance
darkTheme = "dark"                # "dark" or "split" when following the system
lightTheme = "light"              # Light appearance when following the system
visualMode = "default"            # "default" or "high-contrast"

[git]
enabled = false               # Enable git integration (default: false)
auto_commit_every = "5m"      # Auto-commit interval (optional, e.g. "5m", "1h")
commit_on_inactivity = "120s" # Commit a checkpoint after this much inactivity (optional)
auto_pull_every = "10m"       # Auto-pull interval (optional)
auto_push_every = "10m"       # Auto-push interval (optional)
commit_message = "vault sync" # Custom commit message (optional)

[embed]
enabled = false               # Enable semantic (vector) search for this vault (default: false)

[hooks]
on_note_create = ".notesmith/scripts/on-create.sh"   # Script to run when a note is created (optional)
on_daily_create = ".notesmith/scripts/on-daily.sh"   # Script to run when a daily note is created (optional)
```

All folders for notes, documents and images (`capture`, `daily`, `periodic`, `clip`, `ingest`, `transcribe`) are relative to the vault and must be inside it, but not in `.notesmith`, `.obsidian` or `.git`. A folder outside, such as `../Other` or `/home/me/Other`, no longer works: nothing is saved there. To keep notes elsewhere, put a symbolic link to that folder into the vault.

Top-level fields:
- `schema_version` — vault config schema version. Existing files without this field default to `1`, and daemon/runtime loads reject newer unknown versions.
- `name` — vault identifier used in CLI and API output
- `homepage` — vault-relative path to the home note

`[capture]`:
- `folder` — default capture folder (default: `""`, meaning the vault root)
- `template` — default template for captured notes (default: `generic-note`)

`[appearance]`:
- `theme` — manual theme: `dark`, `light`, or `split` (default config value: `system`)
- `followSystem` — follow the operating-system appearance
- `darkTheme` — theme used for the dark system appearance: `dark` or `split`
- `lightTheme` — theme used for the light system appearance: `light`
- `visualMode` — `default` or the `high-contrast` overlay

Older theme names are accepted and normalized when loaded: retired dark themes become `dark`,
retired light themes become `light`, and `manuscript` becomes `split`.

`[periodic.<kind>]`:
- `folder` — folder for this periodic kind
- `template` — optional template name used when creating notes for this kind
- `filename` — Minijinja filename template (without `.md`)
- `generate_at` — local time for scheduled creation (daily only)
- `timezone` — IANA timezone for the scheduler (daily only)
- `catch_up` — create missed daily notes on startup (daily only, default: `false`)

Supported kinds are `daily`, `weekly`, `monthly`, `quarterly`, and `yearly`.
Legacy `[daily]` settings are still read and mapped to `periodic.daily` for backward compatibility.

`[editor]`:
- `live_preview` — enable Live Preview mode (default: `true`)
- `default_mode` — `source`, `live-preview`, or `reading` (default: `source`)
- `strict_line_breaks` — require standard Markdown line breaks; when `false`, single newlines render as line breaks like Obsidian (default: `false`)
- `show_line_numbers` — show line numbers in Source and Live Preview editor modes (default: `true`)
- `hide_duplicate_h1` — hide a first H1 that duplicates the note title in reading view and live preview (default: `true`)
- `paste_url_image_whitelist` — newline-delimited regex patterns that turn pasted URLs into image embeds when they match; empty disables the behavior (default: empty string)

`[git]`:
- `enabled` — enable per-vault git integration (default: `false`)
- `auto_commit_every` — auto-commit interval such as `5m` or `1h` (local, no remote needed)
- `commit_on_inactivity` — commit a checkpoint once the working tree has been idle for this long, e.g. `120s` or `2m` (local, no remote needed). The desktop editor flushes unsaved buffers to disk before committing; the daemon also runs a headless fallback based on file modification times.
- Files that are missing when the vault is opened are not committed as deleted until none of them has arrived for ten minutes. The folder may still be copied, or a cloud drive may still fetch it. A new file that looks like a missing one under another name waits with it; with thousands of missing files, a moved one can be committed under its new name first. What you delete or rename while the vault is open is committed as usual. If you deleted files while the daemon was not running, **Commit now** in the history lists them and can commit them at once
- `auto_pull_every` — auto-pull interval (remote sync)
- `auto_push_every` — auto-push interval (remote sync)
- `commit_message` — commit message used by automatic commits. When unset, a message is generated from the changed-file list (e.g. `Update note-a.md, note-b.md and 3 more`).

**Local-only versioning:** The three intervals are independent, and syncing is
entirely optional. To keep local snapshots without any remote, set `enabled = true`
and `auto_commit_every`, and leave `auto_pull_every`/`auto_push_every` unset — no
`origin` remote is required. `auto_pull_every` and `auto_push_every` are the only
fields that talk to a remote (they use `origin`).

Git integration auto-initializes the repository for you: when you set `enabled =
true` on a vault that isn't a git repository yet, the daemon runs `git init`,
scaffolds a minimal `.gitignore` (OS cruft only — notes and `.notesmith/` stay
tracked), and records an initial commit. This happens automatically on save (and is
idempotent — an existing repository is left untouched). You can also trigger it
explicitly via `POST /api/v/{vault}/git/init` (see
[http-api.md](http-api.md)).

```toml
[git]
enabled = true
auto_commit_every = "15m"
commit_message = "notesmith: {{ operation }}"
# auto_pull_every / auto_push_every omitted → local-only, no remote sync
```

`[embed]`:
- `enabled` — enable semantic (vector) search for this vault (default: `false`).
  When `true`, the daemon runs incremental embed passes to keep the vault's
  `embeddings.db` fresh and serves hybrid (lexical + semantic) search; when
  `false`, the vault is lexical-only and no embedding work is scheduled. The flag
  is per-vault and read fresh each pass, so toggling it takes effect within one
  worker interval without a daemon restart. Semantic search additionally requires
  a build with embedding support compiled in (see
  [ai-semantic-search.md](ai-semantic-search.md)); on a build without it, the flag
  has no effect. See [ADR 0018](adr/0018-embedding-and-vector-search.md) §9.

`[hooks]`:
- `on_note_create` — script to run when a note is created
- `on_periodic_create` — script to run when a periodic note is created
- `on_daily_create` — legacy alias for `on_periodic_create`

`[clip]` — web clipper ([ADR 0020](adr/0020-web-clipper.md)); see the
[`POST /clip` endpoint](http-api.md#web-clipper):
- `enabled` — accept web clips via `POST /clip` (default: `true`).
- `folder` — folder clips are written to; when empty, the capture folder is used.
- `download_images` — download remote article images into the vault and rewrite
  links to the local copies (default: `true`).
- `attachments_folder` — where downloaded clip images are stored (default:
  `attachments/clips`).
- `[[clip.templates]]` — ordered per-domain templates. The most specific matching
  `match` (host suffix) wins; a `match = "*"` entry is the fallback. Each template
  may set `frontmatter` (a table of extra frontmatter keys → minijinja value
  templates) and/or a `body` minijinja template. Template context: `title`,
  `author`, `published`, `excerpt`, `site_name`, `source_url`, `host`,
  `ingested_at`, `tags`, and `content` (the extracted Markdown).

```toml
[clip]
enabled = true
folder = "Inbox"
download_images = true
attachments_folder = "attachments/clips"

[[clip.templates]]
match = "*"
body = "# {{ title }}\n\n[Source]({{ source_url }}) · {{ site_name }}\n\n{{ content }}"

[[clip.templates]]
match = "arxiv.org"
[clip.templates.frontmatter]
category = "paper"
```

- `[task_statuses]` — what the character in the box of a task means, on top of the
  [statuses that are there anyway](#task-statuses).

### Task statuses

A task is an item of a list with a box, `- [ ] text` or `1. [ ] text`, [as in Obsidian](obsidian-differences.md#tasks). The character in the box is its status. These are always there:

| Box | Name | Label | Group |
|---|---|---|---|
| `[ ]` | `todo` | Todo | open |
| `[/]` | `in_progress` | In Progress | open |
| `[b]` | `blocked` | Blocked | open |
| `[w]` | `waiting` | Waiting | open |
| `[h]` | `on_hold` | On Hold | open |
| `[x]` | `done` | Done | done |
| `[-]` | `cancelled` | Cancelled | done |

`[X]` is the same as `[x]`. Any other character counts as open. `[task_statuses]` adds statuses, or changes these:

```toml
[task_statuses]
"!" = { label = "Needs Review", group = "open", icon = "alert" }
"c" = { label = "Closed", group = "done" }
"-" = { group = "open" }          # Cancelled tasks count as open; label and icon stay
```

- **The key** is the single character in the box. `[`, `]`, tabs and characters that cannot be seen are not
  possible. Better do not use an emoji: Obsidian takes most of them for text, and so does Notesmith.
- **`label`** has at most 64 characters. It also gives the status its name for `notesmith task`, the HTTP API
  and agents: small letters, with `_` between words, so `needs_review` here. If the name is taken, such as
  `done`, or would be a single letter, the status goes by its character.
- **`group`** is `"open"` or `"done"`. Lists, counts, `status_group` in [SQL](sql-views.md), and a click on the box go by
  it: a click makes an open task `[x]` and a done one `[ ]`. So `[ ]` stays open and `[x]` stays done.
- **`icon`** is optional: a name of at most 32 letters, digits, `-` and `_`. The app does not show it yet.
- A status of your own needs a label and a group. For one of the table, what you leave out stays as it is.

A change counts at once, also for the tasks that are there, without a restart. Without the file, only the table counts. If
another program writes to the index at that moment, such as `notesmith vault reindex`, it can take up to five minutes. A note that is open in the reading view shows
it when it is opened again. An entry with a mistake is left out, with a warning in the log and in the `warnings` of
[`GET /api/v/{vault}/config`](http-api.md), and the others count. There can be 64.

---
## `sidebar-views.yaml`
Custom sidebar views with SQL-powered data sources.

```yaml
views:
  - id: all-notes
    name: All Notes
    icon: 📄
    data_source: "SELECT path, title, updated_at FROM v_notes ORDER BY path"

  - id: tasks
    name: Tasks
    icon: ✅
    data_source: "SELECT note_path AS path, text AS title, status_group FROM v_tasks ORDER BY status_group, note_path, line_number"
    group_by: status_group

  - id: recent
    name: Recent
    icon: 🕐
    data_source: "SELECT path, title, updated_at FROM v_notes ORDER BY updated_at DESC LIMIT 30"

  - id: capture
    name: Capture
    icon: ⚡
    data_source: "SELECT path, title FROM v_notes WHERE path LIKE 'Capture/%' ORDER BY path"
    badge_query: "SELECT COUNT(*) as count FROM v_notes WHERE path LIKE 'Capture/%'"
```

Fields:
- `id` — unique identifier for the view
- `name` — display name in the sidebar
- `icon` — emoji icon shown next to the name
- `data_source` — SQL query returning at least `path` and `title`
- `group_by` — optional column name used to group results
- `badge_query` — optional SQL query returning a `count` column

Rules:
- `data_source` must return at least `path` and `title`.
- `badge_query` must return a `count` column.
- Views should query public SQL views: `v_notes`, `v_fields`, `v_tasks`, `v_task_fields`, `v_backlinks`, and `v_periodic`.
- See [SQL Views Reference](sql-views.md) for view schemas.

---
## `routing.yaml`
Rules for automatically routing captured notes to their destination folders. See [CLI docs](cli.md) for `notesmith route` commands.

```yaml
version: 1
defaults:
  on_exists: rename

rules:
  - id: route-meeting
    auto: false
    when:
      all:
        - path: "Inbox/**"
        - tags_include: [meeting]
        - field.customer: "*"
        - field.meeting_type: external
        - not:
            tags_include: [archived]
    then:
      move_to: "Customers/{{ field.customer | unwikilink }}/Meetings/{{ filename }}"
      set_fields:
        status: filed
      remove_fields: [temp_notes]
      add_tags: [archived]
      remove_tags: [inbox]
```

Fields:
- `version` — schema version (always `1`)
- `defaults.on_exists` — collision policy for existing destinations (`skip`, `overwrite`, `rename`)
- `rules[].id` — unique rule identifier
- `rules[].auto` — opt a rule into auto-routing (defaults to `false`)
- `rules[].when` — recursive predicate tree using `all`, `any`, `not`, `field.<key>`, `field_exists`, `tags_include`, `tags_exclude`, and `path`. Tags are those in the properties of the note, as the index has them: without `#`, and also if they are called `Tags` or are one text and no list
- `rules[].then.move_to` — destination path template
- `rules[].then.set_fields` / `remove_fields` — frontmatter mutations
- `rules[].then.add_tags` / `remove_tags` — tag mutations

Behavior:
- Rules are evaluated top-to-bottom; first match wins.
- `field.<key>: "*"` means the field exists and is non-empty.
- `field_exists` matches even when the field value is empty.
- `move_to` is rendered with Minijinja using `field.*`, `filename`, `tags`, and legacy top-level field names.
- Routing applies configured mutations, then moves the note. Archive semantics (`archived` / `archived-at`) belong to `archive_note`, not to filing.

Available Minijinja filters:
- `unwikilink` — strips `[[` / `]]`
- `slug` — makes a filename-friendly slug
- `year` — extracts the year from an ISO `YYYY-MM-DD` date
- `month` — extracts the month from an ISO `YYYY-MM-DD` date

`year` / `month` reject any value that is not an ISO date, which fails the rule
rather than producing a malformed destination. A note whose `date` is missing or
unparseable therefore stays put for triage.

---
## Templates
Templates live in `.notesmith/templates/` as Minijinja markdown files. Legacy `Assets/templates/*.md.j2` templates are still loaded.

```text
.notesmith/
└── templates/
    ├── generic-note.md
    ├── daily-note.md
    └── stream.md
```

Each template starts with YAML front matter metadata followed by the markdown body:

```markdown
---
name: generic-note
description: A generic blank note
output_path: "{% if folder %}{{ folder }}/{% endif %}{{ title | slug }}.md"
prompts:
  - name: title
    type: text
    required: true
  - name: folder
    type: text
    required: false
context_queries:
  open_tasks: "SELECT text, note_path FROM v_tasks WHERE status_group = 'open' LIMIT 20"
pre_render_hook: ".notesmith/scripts/template-context.sh"
---
# {{ title }}
```

Template metadata fields:
- `name` — template identifier used in CLI and API
- `description` — optional human-readable description
- `output_path` — Minijinja expression for the output file path. If there is a note at that path, the new one gets a number behind its name
- `prompts` — list of user inputs required to render the template
- `prompts[].name` — prompt identifier
- `prompts[].type` — `text` (free input) or `field-picker` (searchable list of the field's existing values; a value not in the list is still accepted, so a new customer can be named on first use)
- `prompts[].field` — for `field-picker`, the `fields.toml` key to suggest from; defaults to the prompt name. Set it when they differ — e.g. a singular `customer` prompt suggesting from the plural `customers` list field
- `prompts[].required` — whether the prompt is required
- `prompts[].default` — optional default value used when the prompt is omitted

Suggestions come from the field's `values` or `suggest_from` query (see [Field Registry](#field-registry)). If neither yields anything — a fresh vault, or an unregistered field — the prompt degrades to a text input rather than blocking.
- `context_queries` — map of template variable names to read-only SQL queries; each result becomes an array of row objects. A query that fails or takes longer than 10 seconds gives an empty array and a warning in the daemon's log; at most 10,000 rows are used
- `pre_render_hook` — optional script path, relative to the vault root; it receives the current context as JSON on stdin and returns extra context JSON on stdout. It must lie in `.notesmith/scripts/` and cannot be a note, an image or a settings file, because other programs may write templates and those files. A template that names another file is refused

The hook is invoked as `sh <script>` with the vault root as its working
directory, so the configured file must be shell — a script in another language
needs a shell shim that `exec`s it. Its keys are merged over the context, so
namespace them to avoid clobbering a prompt value. It runs *after* prompts are
collected and validated, which means it can fill the body and the output path
but cannot supply a value for a `required` prompt. Anything that goes wrong —
a missing script, a non-zero exit, unparseable stdout, or a timeout (10s) —
is logged and contributes no context, so the template must still render
without it.

---
## Hooks
Hook scripts run as subprocesses when certain events occur. Configure them in `vault.toml` under `[hooks]`.

Whoever edits `vault.toml` may name any script. The settings of the app and `PUT /api/v/{vault}/config` take only scripts in `.notesmith/scripts/` or `.notesmith/connectors/` for hooks and job commands, and keep the ones that `vault.toml` already has. Agent jobs, `[[jobs]]` with `agent`, can only be added, changed and turned on in `vault.toml`; see [`job`](cli.md#job) for what they may do.

Scripts receive a JSON payload on stdin:

```json
{
  "event": "on_note_create",
  "vault": "work",
  "path": "New Note.md",
  "frontmatter": { "type": "note" },
  "source": "api"
}
```

Hook failures are logged but do not fail the originating operation.

If more than 100 notes change in one round, for example after a `git pull`, no hooks run for them. Hooks run one after the other, and up to 100,000 changes wait for their turn.

---
## Skill File
`.notesmith/skill.md` is an AI instruction file that tells AI agents how to interact with the vault. Print it with:

```bash
notesmith skill print
```

It typically contains command cheat sheets, vault structure, note type schemas, and common workflow recipes.

---
## Agent Prompts
`.notesmith/prompts/` contains prompt templates for agent-driven workflows. The daily note prompt (`daily-note.md`) can include YAML front matter with `context_queries` — SQL queries whose results are injected as markdown tables.

> **Not the same as slash-command prompts.** The chat panel's `/` slash commands
> are a separate feature whose vault overrides live in `<vault>/_prompts/` (no
> `.notesmith` prefix). See [Slash Commands & Custom Prompts](ai-slash-commands.md).

```yaml
---
context_queries:
  - name: open_tasks
    sql: "SELECT text, note_title FROM v_tasks WHERE status_group = 'open'"
---
# Daily Note Prompt
Today's date: {{ today }}
### Open Tasks
{{ open_tasks }}
```

Fields:
- `context_queries` — list of SQL queries whose results are injected into the prompt, each with at most 10,000 rows. A query that fails or takes longer than 10 seconds fails the prompt
- `context_queries[].name` — variable name for the rendered markdown table
- `context_queries[].sql` — read-only SQL query to execute

---
## Customizations (personas / skills / instructions)

The chat panel auto-discovers user-authored **custom agents (personas)**,
**skills**, and **instructions** from two scopes (ADR 0016):

| Scope   | Location                                                |
|---------|---------------------------------------------------------|
| Project | `<vault>/.notesmith/{agents,skills,instructions}/`      |
| Global  | `~/.config/notesmith/{agents,skills,instructions}/`     |

Each item is a single `*.md` file. The **file name (stem)** is its id; a project
file overrides a global file with the same id. Malformed files are skipped (the
panel still works without any customizations).

**Frontmatter:**

- **Agent (persona)** — `name`, `description`, optional `backend` (a discovered
  agent id: `copilot`/`claude`/`codex`/…), optional `model`, and optional
  `access` (`read-only` to run the persona without write access; defaults to
  `read-write`). The **body** is the persona's system/preamble prompt. A persona
  is not a separate CLI — it runs on top of one of your installed agents.
- **Skill** / **Instruction** — `name`, `description`; the body is the content.
  Discovered **instructions** are always applied to the session preamble.

```markdown
---
name: Researcher
description: Deep research assistant.
backend: copilot
model: gpt-4o
access: read-only
---
You are a meticulous researcher. Cite sources and prefer primary references.
```

**Read-only personas:** add `access: read-only` to a persona that should only
search and answer, never modify the vault. Selecting it in the chat puts the
session in read-only mode automatically; omit `access` (or use `read-write`) for
personas that can create and edit notes (each write still prompts).

**Using a persona:** pick it from the chat composer's mode dropdown, or type a
leading `@<persona-id>` mention in the composer followed by your message —
e.g. `@researcher summarize this note`. Routing is **session-switch**: the
persona stays active for the rest of the conversation until you change it. See
the [AI Chat Panel guide](ai-chat.md) for where the persona dropdown lives.

---
## Vault Directory Structure
A typical Notesmith vault:

```text
my-vault/
├── .notesmith/
│   ├── vault.toml              # Vault configuration
│   ├── routing.yaml            # Routing rules
│   ├── sidebar-views.yaml      # Sidebar view definitions
│   ├── skill.md                # AI skill file
│   ├── agents/                 # Custom agent personas (*.md)
│   ├── skills/                 # Reusable skills (*.md)
│   ├── instructions/           # Always-on instructions (*.md)
│   └── prompts/
│       └── daily-note.md       # Agent daily prompt
├── Assets/
│   └── templates/              # Note templates (.md.j2)
├── Capture/                    # Optional dedicated capture folder
├── Daily/                      # Optional dedicated daily folder
├── Customers/                  # Per-customer folders
│   └── Acme Corp/
│       ├── Acme Corp.md        # Customer index note
│       ├── Account Info/
│       ├── External Meetings/
│       ├── Internal Meetings/
│       └── Streams/
└── General/                    # Non-customer notes
```
