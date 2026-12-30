# Custom Instructions

## Change Tracking

- All changes to this repository must be tracked in git as commits.
- Make a commit for each logical change. Do not leave changes uncommitted at the end of a task.
- Use clear, descriptive commit messages.

## Build, Test & Validation

- **Rust workspace gates** (run after every change): `cargo fmt --all`, `cargo clippy --workspace -- -D warnings`, `tools/test-isolated.sh`. These are exactly the CI steps, and `rust-toolchain.toml` pins the toolchain CI uses — so a clean local run means a clean CI run. Do **not** work around a new lint by loosening the gate; fix it, or bump `channel` deliberately.
- **`notesmith-tauri` is excluded from the workspace** (`Cargo.toml`: `exclude = ["crates/notesmith-tauri", ...]`). The `--workspace` gates **do not** cover it. When you touch `notesmith-tauri` (or `notesmith-agent`, which it depends on), validate it separately: `cd crates/notesmith-tauri && cargo clippy -- -D warnings && cargo test && cargo fmt --all`.
- **Tests never touch the user's own folders.** `tools/test-isolated.sh` runs `cargo test --workspace` with an empty home folder and fails when something appears in it. Daemon state in a test takes `StorageDirs::under(<temporary folder>)`, and the CLI is started with `common::notesmith`. Do not set `XDG_*` or `HOME` inside a test that shares its process with others.
- **Run a single test** with `cargo test -p <crate> <test_name>` (e.g. `cargo test -p notesmith-agent select_mcp`). Per-crate suites: `cargo test -p notesmith-vault`, `-p notesmith-index`, `-p notesmith-query`, `-p notesmith-config`.
- **Frontend (`ui/app`)**: `npm run check` (svelte-check), `npx vitest run` (unit, in `src`), `npm run test:node` (unit, in `tests`), `npm run build` (adapter-static). Theme tokens: `bash scripts/check-theme-tokens.sh`.

## Obsidian Parity

`crates/notesmith-parity` compares rendering and metadata extraction with saved captures of Obsidian (epic #309). `cargo test --workspace` fails when a case fails that is not a known failure, and when a note in a captured vault, or a capture, was edited. It does not notice when a case that was fixed but not yet promoted breaks again, when a change of the judge changes a verdict, or when a change mixes both sides. `tools/obsidian-parity/check-change.sh origin/main` does; run it on the committed branch. Read `crates/notesmith-parity/README.md` before touching any of this. In short:

- **One pull request, or one push to main, changes either the parser or what judges it, never both.** The parser is `notesmith-html`, `notesmith-vault`, `notesmith-index`, `notesmith-core` and `notesmith-config`, with the dependencies they are built from; the judge is `crates/notesmith-parity`, `test-fixtures/obsidian-parity` (captures, known failures), `tools/obsidian-parity`, `tools/obsidian-capture` and `.github/workflows/ci.yml`. CI enforces this. See [ADR 0026](../docs/adr/0026-obsidian-parity-gate.md).
- Captures come from `tools/obsidian-parity/refresh.sh`. Never edit them by hand.
- **The new parser is our own, `notesmith-ofm`, based on remark-parse 8** ([ADR 0027](../docs/adr/0027-own-parser-from-remark-parse-8.md), [design](../plans/ofm-parser-design.md)). So far it reads paragraphs, headings, quotes, lists, tables, code, emphasis, strikethrough, escapes, entities, wikilinks, tags, block ids, links, images, references with their definitions, and addresses, in `<…>` or without, raw HTML, of which only what is allowed gets on the page, and writes their HTML, sections, headings, properties, links and Markdown images of the vault. The reading view and tasks use it; links, tags, headings and properties of the index follow with #326, copying as HTML with #327. `tools/ofm-compare/run.sh` compares it with remark-parse 8, the npm package `yaml` and the captures, and `cargo run --release -p notesmith-ofm --example slow` looks for texts that take too long. A new rule adds its marks to both, and its loops ask for the budget of work. Before working on it, read the ADR's rules: only the listed package versions may be read, attribution is kept, time is linear and nesting bounded, and it has no `unsafe`, panics, regular expressions over HTML or file access. Obsidian's captured output decides every disagreement, and Obsidian's bundled source is never read. Work only from the committed corpus and captures: never open, list or search held-back cases or new cases that are not committed yet.
- Do not add a normalization rule to raise the score.
- A passing case is given up, and a failing one passes without a better parser, only with a reason in `test-fixtures/obsidian-parity/acknowledged.txt`.
- A difference that is to stay is a waiver in `test-fixtures/obsidian-parity/waived.txt`. Only the maintainer decides on one.

## Tauri Desktop App

The desktop shell (`crates/notesmith-tauri`) spawns the daemon as a sidecar; the daemon serves the SvelteKit frontend, and the webview loads it from the **daemon URL** (e.g. `http://127.0.0.1:27183/`), not a local asset.

- **Dev loop / which rebuild applies:**
  - Frontend-only change → `cd ui/app && npm run build`, then ⌘R in the running app.
  - Rust change in `notesmith-tauri` **or** `notesmith-agent` → `cargo tauri build` and **relaunch `Notesmith.app`**. The already-running daemon/app will **not** pick up Rust changes — a stale running daemon is a common source of "my fix didn't apply" confusion.
  - For local dev, launch via `crates/notesmith-tauri/dev-launch.sh` — it builds the frontend bundle and pins `NOTESMITH_APP_DIR`. A missing bundle / unset `NOTESMITH_APP_DIR` produces a **blank window** (the daemon resolves the wrong frontend dir).
- **IPC commands (`#[tauri::command]`):**
  - Use the **concrete `tauri::AppHandle`** — a generic `<R: Runtime>` parameter makes the proc-macro silently skip registration, surfacing as `"<cmd> not allowed. Plugin not found"` at runtime.
  - Every new command must be granted in **both** capability files — `crates/notesmith-tauri/capabilities/default.json` **and** `capabilities/vault-windows.json` — and under the **`remote` URL context** (the webview is on the daemon URL). A missing remote grant surfaces as `"<cmd> not allowed on window ... URL: http://127.0.0.1:...""`.

## Agent MCP Transport (ADR 0012)

- The desktop exposes the active vault to ACP agents over MCP with **capability-aware** transport: prefer an **HTTP** binding (`/mcp/<vault>` rw, `/mcp-ro/<vault>` ro) when the agent advertises `mcpCapabilities.http` at `initialize`; supply a local **stdio bridge** (`notesmith mcp start`) only as a fallback. **Copilot's ACP mode rejects client-supplied stdio `mcpServers`** (`Rejecting non-http/sse MCP server "<id>" from client`), so HTTP is the only binding it accepts from us; it does support stdio servers configured through its own config/SDK paths. Same rejection applies to external stdio `[[mcp.servers]]` entries in a Copilot session.
- **Read-only sessions allow their (read-only) permission requests silently** — they can only ever expose safe reads. Do not reintroduce a read-only "hard-deny". Read-write writes prompt per-call.
- Tauri **strips the target-triple** from bundled `externalBin`, so the sidecar resolves as `notesmith` (not `notesmith-<triple>`) at runtime; resolvers must check both names.
- See `docs/adr/0012-agent-transport-acp-mcp.md` for the full transport/permission policy.

## Keeping `notes-method.md` Up to Date

- `notes-method.md` is the source of truth for the notes organization method/plan.
- As the plan evolves, update `notes-method.md` to reflect the current state.
- Whenever a decision is made, an idea is added, a section is refined, or an open question is resolved, update `notes-method.md` in the same change.
- Preserve the existing structure and intent — wordsmith and reorganize as needed, but do not silently drop or reinterpret items.

## Test-Driven Development (TDD)

- All Notesmith implementation work must follow TDD: **red → green → refactor**.
- Write failing tests first that define the expected behavior, then write the minimal implementation to make them pass, then refactor.
- Tests go in the standard Rust locations: unit tests in `#[cfg(test)] mod tests` within source files, integration tests in `tests/` directories.
- Use the `golden-vault/` fixture for integration tests against real vault content.
- Use the `insta` crate for snapshot tests where appropriate (rendered output, parsed structures, routing decisions).

## Frontend–Backend Contract Testing

- When frontend code issues SQL queries against backend views (e.g., `v_backlinks`, `v_notes`, `v_tasks`), add an integration test in `tests/` that runs the **exact query** against a real SQLite database populated via the indexer. This catches column-name mismatches before they reach production.
- When adding or changing SQL views in the backend, verify that all frontend query builders (`right-rail.ts`, etc.) still reference valid columns. A grep for the view name across `ui/app/src/` is a quick sanity check.
- When frontend components depend on API response shapes (column names, JSON field names), add at least one integration test that hits the HTTP endpoint and asserts on the response structure — not just status code.
- When frontend code has loading-state guards (e.g., early returns during async fetches), ensure every exit path resets the loading flag. Prefer a `finally` block or equivalent pattern to guarantee cleanup.
- For frontend loading/race bugs, validate with a headless browser flow that asserts the user-visible state and bounds duplicate API calls. Curl-only API checks and cache-header checks are not sufficient for Svelte reactive-loop failures.

## Keeping Architectural Documents in Sync

- `CONTEXT.md`, `notes-method.md`, `README.md`, `plans/notesmith-plan.md`, and `docs/adr/` are the authoritative architecture and product references. They must stay consistent with the codebase.
- When a change renames concepts, adds/removes features, changes API surfaces, or alters configuration, update **all relevant files** in the same commit (or the same PR):
  - `CONTEXT.md` — domain glossary entries and definitions (especially the Frontend section).
  - `notes-method.md` — the notes organization method and product requirements.
  - `README.md` — high-level features list and architecture overview.
  - `plans/notesmith-plan.md` — the definitive architectural blueprint (sections, examples, tables).
  - `docs/adr/` — create a new ADR when making a significant architectural decision; update existing ADRs if a decision is superseded.
- After completing a batch of changes, grep these files for stale terminology before considering the work done.
- Preserve existing structure and intent — update surgically, do not rewrite sections unnecessarily.

## User-Facing Documentation

- When completing an issue that adds or changes CLI commands, HTTP endpoints, or SQL views, update the corresponding doc file in `docs/`.
- CLI commands go in `docs/cli.md`, HTTP endpoints in `docs/http-api.md`, SQL views in `docs/sql-views.md`.
- Create the doc file if it doesn't exist yet.
- Keep docs concise: show the command/endpoint signature, parameters, and a usage example.
- Don't document internal crate APIs or architecture — only user-facing surfaces.

## Frontend Styling — Design Tokens

- All UI colors use bare semantic tokens (`--bg-default`, `--text-default`, `--border-default`, `--accent`, `--danger-*`, `--font-mono`, etc.) declared in `ui/app/src/styles/tokens-semantic.css` and mapped in `mode-default.css` / `mode-high-contrast.css`. Components must reference these tokens — never define ad-hoc color values. The `--ns-*` compatibility tokens have been removed; do not reintroduce them.
- When adding new UI elements, use an existing semantic token (`var(--bg-default)`, `var(--text-default)`, `var(--border-default)`, etc.). If no token fits, add a new semantic token to `tokens-semantic.css` and map it per mode, then reference it.
- Do not use inline fallback values (e.g., `var(--bg-default, #1e1e1e)`) — tokens are centrally defined.
- Themes are catalog-driven: palettes live in `ui/app/src/styles/theme-catalog.json` (37+ themes), compiled by the `theme-gen` binary into `ui/app/src/styles/themes/*.css` under `[data-theme][data-tone]` selectors. The active theme is applied via `data-theme`/`data-tone`/`data-mode` attributes on `<html>` (see `theme.svelte.ts`), not CSS class overrides. There is no separate light/dark "mode" toggle — a self-contained theme plus optional follow-system dark/light pairing (`followSystem` + `darkTheme`/`lightTheme`) and a `visualMode` high-contrast overlay. New components must look correct across all themes and both visual modes.
- Split-surface themes (e.g. Manuscript) emit a dedicated `.editor-surface` ramp via `--editor-*` tokens so the editor can stay light while the outer chrome is dark.
- The global CSS reset in `app.css` sets `color: inherit; font: inherit;` on form elements. Do not remove this.
- Never leave a `<button>` or `<input>` without an explicit `color` declaration in its scoped CSS — the global reset is a safety net, not a substitute.

## CodeMirror Decorations

- Do not provide block decorations (`Decoration.widget({ block: true })`) from `ViewPlugin.decorations`; CodeMirror rejects them. Use a `StateField` with `EditorView.decorations.from(field)` and update it via state effects.
- When building decoration sets from mixed line, mark, replace, or widget decorations, prefer `Decoration.set(ranges, true)` unless the ordering is proven valid. This avoids `Ranges must be added sorted by from position and startSide` crashes.
- Validate CodeMirror decoration changes with a headless browser flow against notes containing the relevant syntax (SQL fences, frontmatter, tasks, callouts), not just TypeScript checks.

## Resilience to Malformed User Content

All `.md` content is **untrusted input**. A single malformed note must never crash the daemon, the desktop app, or any indexing pass. See [`docs/adr/0009-resilience-to-malformed-content.md`](../docs/adr/0009-resilience-to-malformed-content.md) for the full policy.

When writing or reviewing code that touches note content:

- **Isolate at the per-note boundary.** Any parse/render/index operation on a single note must catch errors locally, log `WARN note=<path> stage=<...> reason=<...>`, and continue with the next note. Never let a per-note error propagate up to startup or to a transaction that touches multiple notes.
- **Forbidden in hot paths:** `?` propagation of `serde_yaml::from_str(...)` (or any `serde_json` / `toml` parse of note-derived bytes) above the per-note boundary. Use `.ok()` and fall back to `None` / `"{}"` / empty.
- **`unwrap` / `expect` are forbidden** on values derived from file content. Allowed only for: regex compile at module init, mutex locks (programmer bugs), and test code.
- **Indexer loops use per-note savepoints**, not one big transaction. One bad note must not roll back the whole vault.
- **HTTP handlers** that accept arbitrary bodies return structured 4xx, never let parse failures become 500s (model: `routes::routing::preview`).

### Tests required for any new parser, renderer, or indexer touching note content

1. Happy-path test with well-formed input.
2. **Malformed-content test** — broken YAML/Markdown/link syntax produces a degraded-but-valid result and logs a warning. Add a fixture under `test-fixtures/malformed-vault/` if no existing fixture covers the case.
3. **No-panic test** — pathological input (e.g. unclosed code fences, nested `{{` placeholders, non-UTF-8 sequences via fuzz, deeply nested YAML) does not panic and completes in bounded time.

When fixing a resilience bug, add the offending content to `test-fixtures/malformed-vault/` as a regression fixture in the same commit. If the fix is in a crate that the Obsidian parity check counts as the parser, add the fixture with its capture in a change before the fix instead (see "Obsidian Parity"). Label related issues with `resilience`.

## Sub-Agent Delegation

- Use sub-agents (via the `task` tool) to parallelize independent work and to delegate complex implementation that benefits from a focused context window.
- For small, targeted changes (single-file edits, doc tweaks, config changes), work directly — the overhead of prompt crafting + wait time isn't worth it.

### When to delegate
- **Exploring unfamiliar code**: Launch parallel `explore` agents to research different crates/modules simultaneously.
- **Complex implementation**: Delegate multi-file feature work to a `general-purpose` agent with the highest-capability reasoning model available.
- **Running validation**: Use `task` agents for builds, tests, and lints where only pass/fail matters.
- **Researching external APIs**: Use `research` agents for crate documentation, API references, or design pattern lookups.

### Agent type → model selection
| Agent type | Default model | Use for |
|---|---|---|
| `explore` | Haiku (fast) | Codebase research, file lookups, reading multiple modules |
| `task` | Haiku (fast) | Commands: tests, builds, lints — pass/fail only |
| `general-purpose` | Best reasoning model | Multi-step implementation requiring full tooling |
| `code-review` | Sonnet | Reviewing diffs for bugs/regressions before committing |
| `research` | Default | External docs, API references, design patterns |

### Prompt quality is critical
- Sub-agents are stateless — provide complete context in every prompt.
- Include: exact file paths and line ranges, existing code patterns to follow, struct/type definitions, expected test patterns, and acceptance criteria.
- The more precise the prompt, the more likely the agent succeeds on the first attempt.
