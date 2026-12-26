# ADR 0012 — Agent Transport: ACP Client + stdio/HTTP MCP

## Status

Accepted (2026-06-13). Builds on [ADR 0010](0010-agent-access-architecture.md)
and **supersedes the transport and MCP-wiring decisions of
[ADR 0011](0011-embedded-agent-chat.md)** — specifically Decision 3 (transport
abstraction), Decision 4 (active-vault MCP auto-wiring), and the entire Phase E
amendment. ADR 0011 Decisions 1, 2, 5, and 6 (desktop-only runner,
hosted = MCP-only, Notesmith does not manage model credentials, Tauri IPC) still
stand, refined where noted below.

The ADR 0011 Phase A–E implementation was **reverted during the 2026-06 agent
reset**; this ADR is the basis for the rebuild, not an incremental change to
existing code.

## Context

Multi-agent support — **Copilot CLI, Claude Code, and Codex** — is a
**non-negotiable** product requirement. The Agent Client Protocol (ACP) is the
only transport all three speak (Copilot natively; Claude/Codex via Zed adapter
binaries), so ACP is locked in.

The first agent build (ADR 0011) failed in the field for a cluster of reasons we
must not reintroduce:

- **HTTP MCP fragility.** Wiring the agent to a daemon **URL** meant: the URL had
  to be discovered and embedded in agent config; per-vault endpoints were only
  mounted at **daemon startup** (vaults added later had no endpoint until a
  restart); and Copilot's strict client rejects MCP `structuredContent` that is
  not a JSON **object** (`"expected record, received array"`), which our lenient
  test client accepted — so tests passed while the real agent failed.
- **Stale sidecar binaries** masked fixes.
- **Hand-rolled JSON-RPC** for ACP was a maintenance burden.

Two facts reshape the design:

1. The **CLI is already a remote-capable daemon HTTP client** (`--url` /
   `NOTESMITH_URL` → `daemon_client.rs`). "Remote vault" simply means "a daemon
   hosting that vault, reachable over HTTP." So both CLI and any MCP server are
   thin clients of the same daemon → same [`Ops`](0010-agent-access-architecture.md).
2. The official **Zed `agent-client-protocol` crate (v0.14)** provides the ACP
   `Client` trait (`request_permission`, `read_text_file`/`write_text_file`,
   `session_notification`, `create_terminal`/`terminal_output`, `ext_*`),
   removing the need to hand-roll the protocol.

The lesson from `obsidian-copilot` (in-process tools over `app.vault`, context
injected into the prompt) is portable: route **everything through `Ops`**, and
**inject context** rather than expose the editor as a tool.

## Decision

### Transport & topology

1. **ACP via the Zed `agent-client-protocol` crate (v0.14).** We implement the
   ACP **`Client`** trait; external binaries are the agents. The hand-rolled
   JSON-RPC transport is retired. (Supersedes ADR 0011 Decision 3 + Phase E
   transport.)
2. **MCP transport is chosen per agent from its declared `mcpCapabilities`.**
   The **HTTP** Streamable endpoint is preferred whenever the agent advertises
   HTTP MCP support — it works for both the local and remote daemon, and some
   agents (notably **GitHub Copilot**, whose ACP client supports *only* HTTP/SSE
   and silently ignores stdio servers) can use **nothing else**. A **stdio**
   bridge to the local daemon is supplied only as a **fallback** for a local
   daemon when the agent does *not* advertise HTTP MCP. In every case the
   **daemon remains the single owner** of the SQLite + Tantivy index (no second
   in-process index writer). (Supersedes ADR 0011 Decision 4; refines the
   original "stdio-local / HTTP-remote" split, which broke Copilot.)
3. **The local stdio bridge is a thin stdio↔HTTP forwarder** to the daemon's one
   MCP server — the *same* server remote uses — so there is a single MCP
   code/test surface. This bridge **already exists** from
   [ADR 0010](0010-agent-access-architecture.md) Phase 3: `notesmith mcp start
   [--read-only]` resolves the vault + daemon endpoint (local or remote via
   `NOTESMITH_URL`) and forwards over `notesmith_mcp::run_stdio_bridge`. It is
   reused as-is; the ACP `mcpServers` stdio entry launches it. The
   **startup-only endpoint-mounting bug is fixed**:
   per-vault `/mcp/<vault>` and `/mcp-ro/<vault>` routes are mounted
   **dynamically** when a vault is added, not only at daemon startup.
4. **The runner stays desktop-local.** The Tauri shell hosts the ACP `Client`
   impl, spawns the agent process, and streams the normalized event stream to
   the Svelte chat panel over **Tauri IPC**. (Keeps ADR 0011 Decisions 1 & 6.)

### Scope, permissions & capabilities

5. **Read-write by default, gated by per-write permission prompts.** The default
   session uses the read-write MCP server, but **every write tool is gated by an
   ACP `session/request_permission`** prompt offering three allow tiers plus
   deny: **Allow Once** (allow this single call, remember nothing), **Allow This
   Session** (allow + suppress re-prompts for this tool for the rest of the chat
   session, nothing persisted), and **Always Allow** (allow + remember in the
   session **and** persist the grant so a future session — even after a
   daemon/app restart — is pre-seeded and never re-prompts). The prompt also
   carries a **diff/preview** of the proposed change (extracted from the ACP
   `ToolCallContent::Diff`, bounded to ~8 KB per side per ADR 0009) so the user
   reviews the change before any write is applied (issue #189).

   **Persisted grants are daemon-owned and frontend-orchestrated.** They live in
   a single durable SQLite store (`agent-permissions.sqlite`) in the daemon data
   dir, scoped per-vault and keyed by `(vault, tool)`, exposed over the per-vault
   REST surface (`GET/POST /api/v/{vault}/agent/permissions`,
   `DELETE …/{tool}`). The Rust agent/ACP layer stays **HTTP-free**: it only
   (a) accepts a list of already-granted tool names to pre-seed the session
   permission state (`AcpSession::with_granted_tools`), and (b) carries the
   proposed diff in the permission request. The Svelte chat store fetches the
   persisted grants at session start (pre-seeding the session) and POSTs a new
   grant when the user picks "Always Allow"; persistence is best-effort, so a
   store failure never blocks the agent (the in-session grant still applies).
6. **A hard read-only mode** swaps the session to the **`/mcp-ro/<vault>`**
   (`ReadOnlyOps`) server, which exposes no write tools at all — a guarantee, not
   a prompt. Because the read-only scope can only ever surface safe reads (the
   daemon rejects writes server-side and no fs-write/terminal capability is
   advertised), the session **allows read-only permission requests silently**
   rather than prompting or denying — otherwise the agent could not read the
   vault at all. *(No longer: see the 2026-12-25 amendment.)*
7. **Filesystem and terminal capabilities are OFF by default.** The client
   advertises **neither** `fs/read_text_file`/`fs/write_text_file` **nor**
   `terminal`, so all vault I/O flows through MCP tools over `Ops` (single access
   path, guaranteed indexing/validation/provenance).
8. **An app-level "break-glass" setting** re-enables raw access when explicitly
   turned on. With break-glass ON, the client advertises **fs read/write**
   (**path-scoped to the vault root**; writes still trigger the permission prompt
   and are **blocked in read-only mode**) **and** the **terminal** capability
   (**cwd = vault root**, permission-gated, blocked in read-only mode). Because
   break-glass fs writes bypass `Ops` indexing, the daemon's `notify` file
   watcher reindexes the touched files afterward, so the index self-heals.

### Agents, context & configuration

9. **All three agents are wired**; **Copilot gates milestone 1.** The ACP
   transport is agent-agnostic; only the launch command + availability detection
   differ (`copilot --acp`; `npx @zed-industries/claude-code-acp`; `codex-acp`).
   Claude and Codex run through the identical code path and are verified
   opportunistically once their adapters are installed; a missing adapter yields
   a clean, actionable error.
10. **Editor/UI context is injected, not a tool.** The Tauri app (which owns
    editor state) injects a compact context block — active note path/title,
    current selection, open tabs — into the **prompt at the start of each turn**.
    The MCP server, being a separate process, exposes no `get_active_note` tool.
11. **A session preamble is injected at session start:** the vault's
    `.notesmith/skill.md` (if present) **plus** a compact auto-generated summary
    (vault name, note count, top tags/folders), kept small to control tokens.
12. **In-app model selection via ACP Session Config Options.** The agent
    advertises its models in the `session/new` result `configOptions`
    (`category: "model"`); Notesmith renders a picker from whatever the agent
    advertises (it **hardcodes no model lists**) and sets the choice. Prefer
    `configOptions`; fall back to the `models` field (not to `modes`, see the
    amendment of 2026-12-25 about modes); **degrade
    gracefully** (no picker) if an agent advertises neither. Notesmith still does
    **not** manage agent auth — each CLI handles its own login. (Refines ADR 0011
    Decision 5.)
13. **Transcripts persist per-vault in the daemon's local DB** (not as files
    inside the vault, so they neither clutter nor sync). Each vault has its own
    revisitable chat history that survives restarts; ACP child sessions are
    re-established lazily.

### Tool exposure

- **All MCP tools are eager-loaded** (the ~13 `Ops`-backed tools). We do **not**
  design for ACP "tool search" / lazy tool discovery: this is a dedicated notes
  agent where the vault tools are used in nearly every session, the token saving
  is negligible (~1–2% of context), and lazy discovery reintroduces the
  "I don't have any Notesmith tools" false-negative we already hit.

## Consequences

- ✅ **Kills the bug classes that broke the first build.** Routing every agent
  through the daemon's MCP server (HTTP, with the local stdio bridge as a
  fallback) removes the URL-in-config and (with dynamic mounting) the
  startup-only endpoint problem. The strict `structuredContent`-must-be-an-object
  fix is **still required** at the MCP server and is re-applied in Phase 1.
- ✅ **One MCP server, one ACP client.** A single MCP implementation serves local
  and remote; the Zed crate owns the protocol; behavior is uniform across agents.
- ✅ **Remote works** via direct HTTPS MCP, reusing the same `Ops`; agent and
  model selection are agent-advertised, not hardcoded.
- ⚠️ **Remote write-capable MCP is unauthenticated** — it relies entirely on the
  reverse-proxy / VPN / network perimeter (consistent with ADR 0010, auth
  deferred). Misconfiguring the perimeter exposes vault writes.
- ⚠️ **Break-glass widens the blast radius** (raw fs + shell). It is contained by
  being an explicit app-level opt-in, vault-root path scoping, the permission
  prompt, and the read-only-mode block — but it is real and should be off by
  default.
- ⚠️ **Claude/Codex are not verified end-to-end** at milestone 1; only the
  graceful-error path is exercised until their adapters are installed.
- **Resilience policy ([ADR 0009](0009-resilience-to-malformed-content.md))
  applies** to the agent stream, tool I/O, and any vault content the agent
  surfaces: malformed input must degrade, never panic the desktop shell or the
  daemon.

## Suggested phasing

- **1 — MCP backend foundation.** Re-apply the `structuredContent`
  object-wrapping fix; mount per-vault `/mcp/<vault>` + `/mcp-ro/<vault>` routes
  **dynamically** (fix the startup-only bug); integration tests that run the
  exact MCP tool calls against a real indexed vault (including the strict-client
  contract).
- **2 — stdio bridge (mostly done).** The `notesmith mcp start [--read-only]`
  stdio↔HTTP forwarder already exists (ADR 0010 Phase 3,
  `notesmith_mcp::run_stdio_bridge`). Phase 2 reduces to **reusing** it as the
  ACP `mcpServers` stdio command and confirming it passes the strict-client
  contract end-to-end after the Phase 1 fix — no new bridge to build.
- **3 — ACP client on the crate.** Rebuild `notesmith-agent` on
  `agent-client-protocol` v0.14: implement the `Client` trait (permission
  prompts, fs read/write gated by break-glass, `session_notification` →
  normalized events), session lifecycle, the three-agent launch table +
  availability detection. **Copilot verified end-to-end.**
- **4 — MCP wiring + scope.** Pass the active vault as a `session/new`
  `mcpServers` entry (HTTP preferred per agent `mcpCapabilities.http`, local
  stdio bridge as fallback — Decision 2); read-only vs read-write via
  endpoint choice; per-write permission prompts (allow once / allow always
  session-scoped / deny); the app-level break-glass setting (fs + terminal).
- **5 — Context injection.** Per-turn editor context block; session-start
  preamble (`skill.md` + compact vault summary).
- **6 — Model selection.** Render the `configOptions` model picker (fallback to
  `models`); wire the setter; graceful degrade.
- **7 — Transcript persistence.** Per-vault transcript store in the daemon DB;
  reopen/revisit UI; lazy ACP session re-establishment.
- **8 — Chat UI.** Svelte panel: message stream, tool-call cards, agent picker,
  model picker, read-only/read-write toggle, permission prompt UI, and the
  break-glass toggle in Settings.
- **9 — Claude/Codex end-to-end** (opportunistic, as adapters are installed).

## Alternatives considered

- **HTTP MCP for local only (no stdio fallback).** Rejected: not every agent
  supports HTTP MCP, so a local stdio bridge is retained as a fallback. The
  bridge still forwards to the daemon over HTTP, so it adds no second in-process
  index writer.
- **Embed `LocalOps` directly in the bridge.** Rejected: a second in-process
  index writer alongside the running desktop daemon risks SQLite/Tantivy
  corruption.
- **Keep the hand-rolled ACP JSON-RPC transport.** Rejected: ongoing maintenance
  burden; the Zed crate is the canonical implementation and tracks the spec.
- **CLI-over-terminal + shipped skills as the primary agent surface.** Rejected
  as primary: weaker scoping (grants terminal access), shell-escaping hazards on
  note content, and uneven skill formats across agents. The CLI remains the
  human/scripting/remote-ops surface and a fallback transport; a thin
  `skill.md` is still shipped as the session preamble.
- **ACP "tool search" / lazy MCP tool discovery.** Rejected for our scale (see
  *Tool exposure*).
- **Per-daemon/per-vault bearer-token auth on remote MCP now.** Deferred: stays
  consistent with ADR 0010's deferred-auth posture; the perimeter is the
  boundary until ADR 0010 Phase 5.

## References

- [ADR 0010 — Agent Access Architecture](0010-agent-access-architecture.md)
  (daemon-hosted MCP, the `Ops` layer, the read-only endpoint).
- [ADR 0011 — Embedded Agent Chat](0011-embedded-agent-chat.md) (the
  desktop-only runner and chat UI this ADR rebuilds the transport for).
- [ADR 0009 — Resilience to malformed content](0009-resilience-to-malformed-content.md).
- [ADR 0006 — Crate per domain](0006-crate-per-domain.md) (the `notesmith-agent`
  crate).
- Zed `agent-client-protocol` crate v0.14 — the ACP `Client` implementation.
- [agentclientprotocol.com](https://agentclientprotocol.com) — Session Config
  Options (model selection), MCP servers, filesystem & terminal capabilities.

## Amendment (2026-09-02) — scoping the Copilot stdio claim

Decision 2 describes GitHub Copilot as an ACP client that "supports *only*
HTTP/SSE and silently ignores stdio servers". Real-machine verification
(`plans/work-integrations-post-fix-rerun-handoff.md`) shows that claim is too
broad, and wrong about the failure mode. The empirically correct statement is:

> **Copilot's ACP mode rejects stdio MCP servers supplied by the ACP client.**
> On Copilot CLI `1.0.83-1`, `copilot --acp` logs
> `Rejecting non-http/sse MCP server "<id>" from client` during `session/new`
> — an explicit refusal, not silence, and the server subprocess is never
> spawned. Copilot *does* support stdio MCP servers configured through its own
> paths (its own config file and the Copilot SDK); the Copilot CLI `1.0.25`
> changelog even states that ACP clients may supply stdio servers. Runtime
> behaviour and changelog disagree; treat it as an ACP-mode gap or Copilot bug
> until upstream confirms the intended contract.

**Nothing about the decision changes.** HTTP remains the preferred and primary
transport for the vault binding for the reasons already recorded — it removes a
subprocess, it works unchanged against a remote daemon, and it is the daemon's
native transport. The stdio bridge remains the fallback for agents that do not
advertise HTTP MCP. Only the justification is narrowed: Copilot needs the HTTP
binding because *its ACP client* will not accept a client-supplied stdio
server, not because Copilot lacks stdio MCP support altogether.

The practical consequence for users is in the *external* `[[mcp.servers]]`
surface rather than the vault binding: a stdio-only external server (e.g.
`workiq mcp`) reaches Claude/Codex/Gemini/OpenCode sessions but is rejected in
Copilot sessions. That caveat is documented in
[`docs/ai-mcp-servers.md`](../ai-mcp-servers.md).

Tracked upstream as
[copilot-cli#3889](https://github.com/github/copilot-cli/issues/3889) (open
since 2026-06-23; no maintainer response as of 2026-09-03; independently
reproduced on 1.0.52 through 1.0.83). Root cause per third-party analysis:
Copilot's ACP `initialize` advertises `mcpCapabilities` of http and sse only,
omitting stdio — the one transport the ACP spec marks mandatory — while its
own v1.0.25 changelog claims ACP clients may supply all three. We do not file
or comment upstream; re-test against new Copilot releases when it matters. A
known ecosystem workaround is `--additional-mcp-config=@<file>` at Copilot
spawn time (process-scoped — which matches one-session-per-process headless
runs).

## Addendum (2026-09-03) — Notesmith injects stdio externals at Copilot spawn

The workaround named at the end of the amendment above is now **implemented**,
so the user-facing consequence recorded there no longer holds: external stdio
`[[mcp.servers]]` entries do reach Copilot sessions.

Field-validated on 2026-09-03 against Copilot CLI `1.0.83-3`
(`plans/work-integrations-phase3-remaining-results.md`, Section 6): Copilot
accepts `--additional-mcp-config=@/absolute/path/config.json` at spawn, the
stdio server it describes starts, and it **coexists** with the ACP-supplied
HTTP Notesmith binding in the same session — the agent called a tool from each
in one turn, and no `Rejecting non-http/sse MCP server` line appeared.

What Notesmith does when a session is built for an agent whose descriptor sets
`rejects_client_stdio_mcp` (today only `copilot`) and whose extra MCP bindings
include stdio entries (`crates/notesmith-agent/src/spawn_mcp.rs`):

1. Writes a per-session JSON config describing those stdio servers —
   `{"mcpServers": {"<name>": {"type": "local", "command", "args", "tools":
   ["*"], "deferTools": "never", "disableToolCache": true, "timeout":
   55000}}}`, plus an `"env"` object when the binding carries environment
   variables.
2. Appends `--additional-mcp-config=@<absolute path>` to that session's spawn
   arguments.
3. Omits those stdio bindings from the `session/new` / `session/load`
   `mcpServers` array, where they would only be refused. HTTP externals and the
   vault binding are unchanged, and agents without the flag behave exactly as
   before.

`timeout` is 55000 ms deliberately: it sits just under Copilot's hard 60s MCP
initialization budget ([copilot-cli#4421](https://github.com/github/copilot-cli/issues/4421)),
so a slow server times out as one dead server rather than tripping Copilot's
global budget and failing the whole session start.

The generated file may contain credentials (a server's `env`), so it is created
`0600`, is never logged, and is deleted when the session is dropped — its
lifetime is the process it configures, matching the process-scoped nature of
the flag.

The decision is still unchanged: HTTP remains the vault binding's preferred
transport, and this affects only the *external* server surface. #3889 stays
open; if Copilot later accepts client-supplied stdio servers, the capability
flag is the single place to turn this off.

The full narrative — the limitation, the two times it bit the project, and the
mechanism — is written up in
[`docs/copilot-acp-stdio-workaround.md`](../copilot-acp-stdio-workaround.md).

## Amendment (2026-12-25) — read-only sessions ask as well

Decision 6 allowed every permission request of a read-only session silently,
because such a session could only ask for safe reads. That was wrong: agent
programs have tools of their own, and ask for these with the same
`session/request_permission`. A read-only session now resolves requests as any
other: the user is asked, and a headless run refuses.

To read notes without a prompt for each, the vault's read-only MCP server is
allowed **before** the session starts, never by looking at a request. A request
does not name the server reliably: its title and its input come from the agent,
and Copilot sends the plain tool name. The programs themselves know which server
a tool belongs to, and the descriptor says how to tell them
(`AgentDescriptor::server_approval`):

- Copilot gets the launch argument `--allow-tool=<server>`;
- the Claude Code adapter gets `_meta.claudeCode.options.allowedTools`
  (`mcp__<server>`) in `session/new` and `session/load`;
- other agents, and commands of the user, are not told and ask.

The rule goes by the name of the server, and the configuration of the agent, some
of which is in the vault folder, can define servers as well. So each session
gives the server a random name (`notesmith-<12 hex digits>`), without the name of
the vault, which could contain the `__` at which Claude Code splits its rules. It
applies only if the session **and** the binding
are read-only.

Saved "Always Allow" grants do not count in a read-only session, and its prompt
does not offer to save one. A grant goes by a title that the agent sends, and it
was given in a session that may write. Such a session also answers the agent with
"once" at most and remembers "Allow This Session" itself, and refuses if the agent
offers only a permanent option, because the Claude Code
adapter saves an "always" in `.claude/settings.local.json` of the vault.

What the agent's own settings in the vault folder allow is still not asked (see
the amendment on these settings below).

A request belongs to the session, mode, and window that it came from. The desktop
bridge refuses it when that session ends, which it also does when the window is
destroyed or loads another page, also while the agent still starts. There is no time
limit for the user's answer. The page chooses the id of a session and listens for its
events before it starts the agent, so it also shows what the agent asks while it
creates or loads a session. A session that the page has ended does not start any more,
also if the command to end it comes first. If the user refuses there and the agent cannot load the
session, the start fails with that reason. A new session would take the place of the
saved one.

Only the window that started a session can use it: commands and answers are checked
for their window. Events are sent to that window so that they do not show up in the
others. That is no protection from a page that listens for them on purpose. All windows
show the pages of the app.

## Amendment (2026-12-25) — local writes replace only what was read

`fs/write_text_file` carries the whole new text and nothing about the text it was
made from, so a write could undo what the user saved meanwhile. The client now
remembers for each session which files the agent has read or written (a hash, and
which lines it got), and refuses to replace a file that is unknown, known only in
part, or changed since. New files are allowed.

The agent's client runs in the desktop app and most other writes in the daemon, so
the lock for changes in `notesmith-vault` now also holds between processes: before
the lock of the process it takes an advisory `flock` on the folder of the file.
Folders that cannot be locked are changed without it, and a process waits two
seconds at most, so that one that hangs does not stop the others. Only changes in the
same folder wait meanwhile, and the async runtime goes on with other tasks.

A read of some lines returns them with their line ends as they are in the file, the
last one too, so that all parts together are the text that may be replaced.

## Amendment (2026-12-25) — local files without the settings folders

`fs/read_text_file` and `fs/write_text_file` refuse everything in `.notesmith`,
`.obsidian` and `.git`, at any depth. These folders hold scripts and hooks that
other programs run. The path is checked as it was sent and again without links,
with the rule for names that the note API uses (`is_reserved_folder`), and once more
where it counts: on the file that was opened, and under the lock right before a file
is replaced. A file with several names is compared with the files in the first levels
of the settings folders right in the vault. A full search of the vault for links is
not made, as each access would need it. A terminal
cannot start in one of these folders either, but what a command then does cannot
be limited here. The setting for local access therefore stays off by default.

## Amendment (2026-12-25) — the agent's own settings in the vault folder

The agent program runs in the vault folder and reads its own settings there. Rules
and hooks in them can allow actions, and the client then gets no request.

For Claude Code, a read-only session leaves them out. `session/new` and
`session/load` carry `_meta.claudeCode.options.settingSources: ["user"]`, so the
settings of the project and the local ones do not count, nor do its `.mcp.json`,
skills, commands, sub-agents, plugins and rules. The settings of the user still do.
`CLAUDE.md` is left out with them, so the client reads the instruction files of the
vault folder with their imports and passes the text as `_meta.systemPrompt.append`.
An option that keeps `CLAUDE.md` and leaves out the settings does not exist. An
adapter that does not know these fields ignores them. Read-write sessions stay as
they are, since the user approves there and may keep rules for that.

The adapter reads the same settings files a second time, itself, and `settingSources`
does not change that. It uses their rules for its own `mcp__acp__` tools, which work
with the files and the terminal of the client: a `deny` counts, and an `allow` counts
too, without a request. It offers such a tool only if the client has the capability for
it. A read-only session has at most `fs.readTextFile`, and that tool needs no request in
any case; the client checks the path. **A read-only session must therefore never
advertise `fs.writeTextFile` or `terminal`**, even if it would refuse the calls. The
adapter also takes `model` from there. This was tried with version 0.16.2.

What the client reads for this in the vault can change while it looks, so the file that
was opened is checked and not only its path, with the same code as for the agent's file
access. Only ordinary files are opened. This text goes out without a question, so its rules
are stricter than those for the agent's file access: a file with more than one name is left
out, and so is one that a link with the name of a settings folder leads to, if that link is
in one of the folders from the vault down to the file. What cannot be checked is left out
too. The client is no Markdown parser, so an import that could be in code is not followed
either, and is named. A link in another part of the vault is not noticed, since finding it would take a search
through the whole vault. The look has its own thread and a limit of five
seconds; after that the session starts, and the agent is told that the text is missing.

Copilot has no such option. The client looks for files with commands in the places
where Copilot reads them, and the desktop app, the CLI and the result of a job name
them. This informs and does not block, and finding nothing proves nothing. The search
has limits, and when one is reached the user is told that not everything was looked at.
Each start of an agent looks again, a change of the mode included.

Both go by the agent, also when the user has set another command for it. For an
agent that the user added, the name of the program decides.

## Amendment (2026-12-25) — modes are no models

Decision 12 took the `modes` of an agent as its models when it had no model option. With
`claude-code-acp` these are its permission modes, so the model picker, or a persona's
`model`, could end the asking, also in a read-only session. **The client now never sends
`session/set_mode`, and does not offer modes.**

The adapter does report its models, in the field `models` of the answers to `session/new`
and `session/load`, and takes a choice with `session/set_model`. The ACP crate knows
neither, so `model.rs` reads the field from the raw answer and the client sends the request
as an untyped message. The adapter checks no value, so the client only sends one that is in
the list. Copilot 1.0.129 reports the same field and also a model option; the option goes
first.

A read-only session depends on an agent that asks. The client therefore looks at the mode
that the agent reports (`mode.rs`: the current mode, the option for modes, and the
`allow_all` option of Copilot):

- One function (`ModeWatch::hear`) gets each line of the agent before anything else does,
  also lines that the ACP crate does not understand. So no kind of message can be forgotten.
  It keeps the reports by session. An answer belongs to the session of its request, and what
  names no session counts for ours. If an agent reports for more than 100 sessions before
  ours is there, the start is refused.
- At the start, a session in a mode that does not ask is refused. Copilot keeps such a mode
  in the saved conversation. What the agent reports while it replays the conversation
  counts too, unless it reports something else later. No new session takes its place, since the caller would save
  its id over the old one.
- During the session, a change to such a mode ends the session at once, whatever request is
  open, and also if the agent changes back right away. The client does not set the
  mode back: the agent could have acted already, and the user should know.
- An answer to a request is never an option that is such a mode.
- Copilot changes its mode by commands in a message that has only one text block. In a
  read-only session a message that starts with `/` gets a block in front of it.
- `COPILOT_ALLOW_ALL` is set to `false` for the agent, since Copilot does not report it.

An older desktop app still gives the modes as models to a page from a newer daemon. The
new app marks its list with `realModels`, and the page shows no other list. Names would not
do, since each agent has its own.

The modes are known by name. An unknown one counts as a mode that asks, because the default
modes of other agents have names that we cannot tell apart from that.
