//! Agent Client Protocol (ACP) transport (ADR 0012).
//!
//! ACP is a JSON-RPC 2.0 protocol spoken over a child process's stdio, framed
//! as newline-delimited JSON. This module drives any ACP-speaking agent through
//! the official Zed [`agent_client_protocol`] crate: the crate owns the wire
//! protocol (framing, request/response correlation, dispatch), and this module
//! only maps the protocol's typed messages onto Notesmith's normalized
//! [`AgentEvent`] stream and answers the agent's inbound callbacks.
//!
//! The session lifecycle is:
//!
//! 1. `initialize` — negotiate the protocol version and advertise client
//!    capabilities (filesystem / terminal are advertised only when the opt-in
//!    local-I/O break-glass is on; Phase 4).
//! 2. `session/new` — open a session carrying the absolute working directory
//!    (`cwd`) and the per-vault MCP servers (`mcpServers`); the agent replies
//!    with a `sessionId`.
//! 3. `session/prompt` — one per user turn. The agent streams `session/update`
//!    notifications (assistant text chunks, tool calls/updates) and finally
//!    answers the request with a `stopReason`.
//!
//! While a prompt is in flight the agent may call back with
//! `session/request_permission`. Every session resolves these through the
//! permission policy (allow once / allow always-session / deny), a read-only one
//! too: the agent program has tools of its own, which the read-only scope does
//! not limit, and nothing in a request says reliably which tool it is about.
//!
//! Per ADR 0009 the mapping is tolerant: unrecognized updates are ignored and a
//! malformed turn becomes an [`AgentEvent::Error`] on the stream rather than a
//! panic.
//!
//! The public [`AcpSession`] keeps a pull-based shape (`send` / `next_event`):
//! the crate's connection lifecycle is owned by a background driver task, and
//! user messages and normalized events are bridged in and out over channels.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::schema::{
    ClientCapabilities, ContentBlock, CreateTerminalRequest, EnvVariable, FileSystemCapabilities,
    Implementation, InitializeRequest, KillTerminalRequest, LoadSessionRequest, McpServer,
    McpServerStdio, Meta, NewSessionRequest, PermissionOption, PermissionOptionKind, PromptRequest,
    ProtocolVersion, ReadTextFileRequest, ReleaseTerminalRequest, RequestPermissionOutcome,
    RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome, SessionId,
    SessionNotification, SessionUpdate, SetSessionConfigOptionRequest, TerminalOutputRequest,
    TextContent, ToolCallContent, ToolCallStatus, WaitForTerminalExitRequest,
    WaitForTerminalExitResponse, WriteTextFileRequest,
};
use agent_client_protocol::{
    AcpAgent, Agent, Client, ConnectionTo, JsonRpcRequest, JsonRpcResponse, LineDirection,
    UntypedMessage,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::acp_client::{LocalIoHandler, await_exit};
use crate::claude_md::{NOT_READ, vault_instructions};
use crate::context::{EditorContext, VaultSummary, assemble_preamble};
use crate::diag_log::AgentDiagnosticsLog;
use crate::error::AgentError;
use crate::event::{AgentEvent, ToolCall, ToolResult};
use crate::folder_commands::{FolderCommands, copilot_commands, starts_program};
use crate::mcp::{McpBinding, ServerApproval};
use crate::mode::{ModeWatch, is_unasked};
use crate::model::{ModelPicker, parse_model_picker};
use crate::permission::{
    DenyAll, DiffPreview, PermissionDecider, PermissionRequest, PermissionState, resolve_permission,
};
use crate::session::AgentSession;
use crate::spawn_mcp::SpawnMcpConfig;
use crate::vault_files::within;

/// Client name advertised to the agent during `initialize`.
const CLIENT_NAME: &str = "notesmith";

/// Name surfaced to the agent's process table for the spawned transport.
const AGENT_SERVER_NAME: &str = "notesmith-agent";

/// Default binary that speaks ACP natively (GitHub Copilot CLI).
pub const DEFAULT_COPILOT_BIN: &str = "copilot";

/// npm package providing the Claude Code ACP adapter (run via `npx`).
pub const CLAUDE_ACP_PACKAGE: &str = "@zed-industries/claude-code-acp";

/// Default binary providing the Codex ACP adapter.
pub const DEFAULT_CODEX_ACP_BIN: &str = "codex-acp";

/// Default binary for the Gemini CLI, which speaks ACP behind
/// `--experimental-acp`.
pub const DEFAULT_GEMINI_BIN: &str = "gemini";

/// The result the driver reports back to the first [`AcpSession::send`] so a
/// spawn/handshake failure surfaces as a synchronous error rather than only on
/// the event stream.
type HandshakeResult = Result<(), AgentError>;

/// A one-shot slot used to report the handshake outcome exactly once, whether
/// it completes inside the connection's `main_fn` or the transport fails to
/// spawn before `main_fn` ever runs.
type ReadySlot = Mutex<Option<oneshot::Sender<HandshakeResult>>>;

/// Build a one-time context preamble steering the agent to the Notesmith MCP
/// tools. It is prepended to the first prompt of a session so the agent prefers
/// vault-aware tools over guessing at the filesystem.
///
/// The wording adapts to the session: the active vault name (so the agent knows
/// which vault it is in and prefers this vault's tools over any other MCP
/// server, issue #259), whether the vault MCP endpoint is wired, and whether
/// the agent also has scoped local filesystem/terminal access.
pub(crate) fn session_preamble(
    vault_name: Option<&str>,
    has_mcp: bool,
    local_io: bool,
    has_companion_memory: bool,
) -> String {
    let vault = vault_name
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("this vault");
    let mut text = format!(
        "You are an assistant operating inside the Notesmith vault `{vault}` (a \
         directory of Markdown notes).",
    );
    if has_mcp {
        text.push_str(&format!(
            " To read, search, or modify notes in the `{vault}` vault, use its \
             built-in Notesmith MCP tools (for example `vault_search`, \
             `search_notes`, `get_note`, `list_notes`, `query_sql`, and \
             `list_tasks`); they are vault-aware and respect the vault's indexes \
             and read-only scope. These built-in tools are the authoritative \
             source for questions about the `{vault}` vault — always prefer them, \
             and only use a different MCP server if the user explicitly asks. If \
             a search returns no results, broaden the query or try another \
             built-in tool for this vault before concluding that nothing exists; \
             do NOT answer from another vault or server. When your answer refers \
             to a specific note, cite it as a wikilink containing its exact \
             vault-relative path, e.g. `[[work/Zero-downtime Postgres cutover.md]]`, \
             so the user can click it to open the note.",
        ));
    }
    if has_companion_memory {
        text.push_str(&format!(
            " When you use the companion fact-memory server, call \
             `memory_recall` with `scope: vault:{vault}` by default so recall \
             includes this project's facts. User-scoped facts are included \
             automatically. Omit or override that scope only when the user asks \
             for cross-project/global recall.",
        ));
    }
    if local_io {
        text.push_str(
            " You also have scoped filesystem and terminal access to this vault \
             directory for anything the Notesmith tools do not cover; prefer the \
             Notesmith tools when they apply.",
        );
    } else {
        text.push_str(
            " You do NOT have shell or direct filesystem access in this session, \
             so do not attempt to run shell commands or read files from disk \
             directly — use the Notesmith tools instead.",
        );
    }
    text
}

/// Advertise the filesystem/terminal client capabilities for the break-glass
/// matrix (ADR 0012, Decisions 7–8):
///
/// - break-glass **off** (`local_io = false`, the default): advertise neither —
///   the agent reaches the vault through the Notesmith MCP tools only;
/// - break-glass **on**, read-write: advertise `fs/read` + `fs/write` +
///   `terminal`, all scoped to the vault directory;
/// - break-glass **on**, read-only: advertise `fs/read` only — writes and the
///   terminal stay blocked, matching the read-only scope.
fn initialize_request(local_io: bool, read_only: bool) -> InitializeRequest {
    let read = local_io;
    let write = local_io && !read_only;
    let terminal = local_io && !read_only;
    InitializeRequest::new(ProtocolVersion::V1)
        .client_capabilities(
            ClientCapabilities::new()
                .fs(FileSystemCapabilities::new()
                    .read_text_file(read)
                    .write_text_file(write))
                .terminal(terminal),
        )
        .client_info(Implementation::new(CLIENT_NAME, env!("CARGO_PKG_VERSION")))
}

/// Build the `session/new` request for `cwd`, wiring the active vault's MCP
/// server (when present) into the `mcpServers` array. The binding selects the
/// transport: a stdio bridge subprocess for local sessions, or an HTTP(S)
/// endpoint for remote daemons. Any `extra` bindings (user-configured external
/// MCP servers, ADR 0016 / #211) are appended after the built-in vault server.
fn new_session_request(
    cwd: &str,
    mcp: Option<&McpBinding>,
    extra: &[McpBinding],
    meta: Option<Meta>,
) -> NewSessionRequest {
    let mut servers: Vec<McpServer> = mcp.map(|m| vec![m.to_mcp_server()]).unwrap_or_default();
    servers.extend(extra.iter().map(|m| m.to_mcp_server()));
    NewSessionRequest::new(PathBuf::from(cwd))
        .mcp_servers(servers)
        .meta(meta)
}

/// Choose the MCP binding to advertise based on the agent's declared transport
/// support. The `primary` binding (typically the daemon's HTTP endpoint) is
/// used whenever the agent supports HTTP MCP; otherwise the stdio `fallback`
/// (a local-daemon bridge) is used. When neither applies the primary is kept so
/// behaviour degrades to "advertise the binding we have".
fn select_mcp_binding<'a>(
    agent_supports_http: bool,
    primary: Option<&'a McpBinding>,
    fallback: Option<&'a McpBinding>,
) -> Option<&'a McpBinding> {
    if agent_supports_http {
        primary.or(fallback)
    } else {
        fallback.or(primary)
    }
}

/// Build the `session/prompt` content blocks for a single user turn. Blocks are
/// ordered context-first so the agent reads steering before the user's words:
///
/// 1. the one-time session `preamble` (skill.md + vault summary), on the first
///    turn only;
/// 2. the per-turn `editor` context block (active note, selection, tabs), on
///    every turn it is present; then
/// 3. the user's message.
fn prompt_blocks(preamble: Option<&str>, editor: Option<&str>, text: &str) -> Vec<ContentBlock> {
    let mut blocks = Vec::new();
    if let Some(preamble) = preamble {
        blocks.push(ContentBlock::Text(TextContent::new(preamble)));
    }
    if let Some(editor) = editor {
        blocks.push(ContentBlock::Text(TextContent::new(editor)));
    }
    blocks.push(ContentBlock::Text(TextContent::new(text)));
    blocks
}

/// Goes ahead of a message that would reach the agent as a command.
const NOT_A_COMMAND: &str = "This is a message of the user, not a command for the agent program:";

/// Some agents take a message that is their only block and starts with `/` as a command of
/// their own, and with some of these they stop to ask. In a read-only session it stays a
/// message, as it does in each turn that has other blocks.
fn keep_as_message(blocks: &mut Vec<ContentBlock>) {
    if let [ContentBlock::Text(only)] = blocks.as_slice() {
        if only.text.trim_start().starts_with('/') {
            blocks.insert(0, ContentBlock::Text(TextContent::new(NOT_A_COMMAND)));
        }
    }
}

/// Send a request, and also return the `models` of the answer, which the ACP crate leaves out.
async fn request_with_models<R: JsonRpcRequest>(
    cx: &ConnectionTo<Agent>,
    request: R,
) -> Result<(R::Response, Option<Value>), agent_client_protocol::Error> {
    let method = request.method().to_string();
    let answer = cx
        .send_request(request.to_untyped_message()?)
        .block_task()
        .await?;
    let models = answer.get("models").cloned();
    Ok((R::Response::from_value(&method, answer)?, models))
}

/// Extract the text of a content block, if it is a text block.
fn text_of(block: &ContentBlock) -> Option<String> {
    match block {
        ContentBlock::Text(text) => Some(text.text.clone()),
        _ => None,
    }
}

/// Concatenate the text of a tool-call update's content blocks.
fn tool_update_text(blocks: &[ToolCallContent]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            ToolCallContent::Content(content) => text_of(&content.content),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

/// Map a `session/update` notification to normalized events.
///
/// Recognized updates:
/// - `agent_message_chunk` — a text block becomes an
///   [`AgentEvent::AgentMessageDelta`].
/// - `tool_call` — becomes an [`AgentEvent::ToolCall`].
/// - `tool_call_update` — a terminal status (`completed`/`failed`) becomes an
///   [`AgentEvent::ToolResult`]; non-terminal updates are ignored.
///
/// Any other update (thoughts, plans, commands, config, usage) yields no event.
fn map_session_update(update: SessionUpdate) -> Vec<AgentEvent> {
    match update {
        SessionUpdate::AgentMessageChunk(chunk) => text_of(&chunk.content)
            .map(|text| vec![AgentEvent::AgentMessageDelta { text }])
            .unwrap_or_default(),
        SessionUpdate::ToolCall(call) => {
            let name = if call.title.is_empty() {
                "tool".to_string()
            } else {
                call.title
            };
            vec![AgentEvent::ToolCall(ToolCall {
                id: Some(call.tool_call_id.to_string()),
                name,
                args: call.raw_input.unwrap_or_else(|| json!({})),
            })]
        }
        SessionUpdate::ToolCallUpdate(update) => match update.fields.status {
            Some(ToolCallStatus::Completed) | Some(ToolCallStatus::Failed) => {
                let is_error = update.fields.status == Some(ToolCallStatus::Failed);
                let content = update
                    .fields
                    .content
                    .as_deref()
                    .map(tool_update_text)
                    .unwrap_or_default();
                vec![AgentEvent::ToolResult(ToolResult {
                    id: Some(update.tool_call_id.to_string()),
                    content,
                    is_error,
                })]
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Decide how to answer a `session/request_permission` callback given the
/// resolved allow/deny outcome. `allow` selects an allow option (preferring the
/// "always" polarity when `prefer_always`, otherwise "once"); a deny selects a
/// reject option, preferring "once". Falls back to cancelling when the agent
/// offered no matching option.
pub(crate) fn select_permission_option(
    options: &[PermissionOption],
    allow: bool,
    prefer_always: bool,
) -> RequestPermissionOutcome {
    let order: [PermissionOptionKind; 2] = match (allow, prefer_always) {
        (true, true) => [
            PermissionOptionKind::AllowAlways,
            PermissionOptionKind::AllowOnce,
        ],
        (true, false) => [
            PermissionOptionKind::AllowOnce,
            PermissionOptionKind::AllowAlways,
        ],
        (false, _) => [
            PermissionOptionKind::RejectOnce,
            PermissionOptionKind::RejectAlways,
        ],
    };
    let pick = order
        .iter()
        .find_map(|kind| options.iter().find(|option| option.kind == *kind));
    match pick {
        Some(option) => RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
            option.option_id.clone(),
        )),
        None => RequestPermissionOutcome::Cancelled,
    }
}

/// Extract the prompt context (tool name + kind + proposed diff) from an
/// inbound `session/request_permission` request. The tool name is the per-tool
/// "allow always" key, so a missing/empty title falls back to the tool kind and
/// then a stable placeholder. The first `Diff` content block (if any) becomes a
/// bounded [`DiffPreview`] so the UI can show a preview before deciding (issue
/// #189).
fn permission_request_info(req: &RequestPermissionRequest) -> PermissionRequest {
    let kind = req.tool_call.fields.kind.as_ref().map(|kind| {
        serde_json::to_value(kind)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| "other".to_string())
    });
    let tool = req
        .tool_call
        .fields
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .map(str::to_string)
        .or_else(|| kind.clone())
        .unwrap_or_else(|| "tool".to_string());
    let diff = permission_request_diff(req);
    PermissionRequest { tool, kind, diff }
}

/// Maximum characters of either side of a diff preview retained in a permission
/// request. A pathological tool call must never hand the UI a megabyte of
/// content (ADR 0009); the preview is for a human glance, not a full apply.
const DIFF_PREVIEW_CAP: usize = 8 * 1024;

/// Truncate `text` to [`DIFF_PREVIEW_CAP`] characters (char-boundary safe),
/// appending an ellipsis marker when truncated.
fn cap_diff_text(text: &str) -> String {
    if text.chars().count() <= DIFF_PREVIEW_CAP {
        return text.to_string();
    }
    let head: String = text.chars().take(DIFF_PREVIEW_CAP).collect();
    format!("{head}\n… (truncated)")
}

/// Pull the first `Diff` content block out of a permission request, bounding
/// both texts. Returns `None` when the request carries no diff (e.g. a command
/// run or a plain content tool call).
fn permission_request_diff(req: &RequestPermissionRequest) -> Option<DiffPreview> {
    req.tool_call
        .fields
        .content
        .iter()
        .flatten()
        .find_map(|block| match block {
            ToolCallContent::Diff(diff) => Some(DiffPreview {
                path: diff.path.to_string_lossy().into_owned(),
                old_text: diff.old_text.as_deref().map(cap_diff_text),
                new_text: cap_diff_text(&diff.new_text),
            }),
            _ => None,
        })
}

/// Answer a `session/request_permission` callback using the session permission
/// policy: an already-granted tool is allowed silently; anything else is
/// delegated to the `decider` (allow once / allow always / deny), with "allow
/// always" remembered on `state` for the rest of the session.
///
/// An agent that is told "always" may save that in settings of its own, where it
/// outlives the session. A read-only session therefore never chooses such an
/// option, and answers the later requests itself. If the agent offers no other way
/// to allow, the request is refused. The same holds for an answer that is a mode in which the
/// agent does not ask.
///
/// Also returns why a request was refused that the user allowed.
async fn answer_permission(
    req: &RequestPermissionRequest,
    state: &PermissionState,
    decider: &Arc<dyn PermissionDecider>,
    read_only: bool,
) -> (RequestPermissionOutcome, Option<String>) {
    let info = permission_request_info(req);
    let already_always = state.is_always(&info.tool);
    let decision = if already_always {
        None
    } else {
        Some(decider.decide(info.clone()).await)
    };
    let resolution = resolve_permission(already_always, decision);
    let mut options = req.options.clone();
    if read_only {
        options.retain(|option| {
            let allows_once = option.kind == PermissionOptionKind::AllowOnce;
            option.kind != PermissionOptionKind::AllowAlways
                && !(allows_once && is_unasked(&option.option_id.0))
        });
    }
    let can_allow = options.iter().any(|option| {
        matches!(
            option.kind,
            PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways
        )
    });
    if resolution.allow && !can_allow {
        let reason = if read_only {
            "the agent can only allow it permanently, which a read-only session does not do"
        } else {
            "the agent offered no way to allow it"
        };
        return (
            select_permission_option(&options, false, false),
            Some(format!("\"{}\" was refused: {reason}.", info.tool)),
        );
    }
    if resolution.remember {
        state.remember(&info.tool);
    }
    let outcome = select_permission_option(&options, resolution.allow, resolution.remember);
    (outcome, None)
}

/// Report the handshake outcome through the ready slot, at most once.
fn signal_ready(slot: &ReadySlot, result: HandshakeResult) {
    if let Ok(mut guard) = slot.lock() {
        if let Some(tx) = guard.take() {
            let _ = tx.send(result);
        }
    }
}

/// Maximum characters of note/event text retained in a wire-log detail. The
/// diagnostics log also hard-caps every field, but truncating here keeps a
/// chatty agent from even handing the log a megabyte of prompt content.
const WIRE_TEXT_PREFIX: usize = 200;

/// A short, single-line prefix of `text` (trimmed, char-boundary safe), with an
/// ellipsis when truncated.
fn wire_prefix(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= WIRE_TEXT_PREFIX {
        Some(trimmed.to_string())
    } else {
        let head: String = trimmed.chars().take(WIRE_TEXT_PREFIX).collect();
        Some(format!("{head}…"))
    }
}

/// A compact `(summary, detail)` for an outgoing prompt. The summary records the
/// length only; the detail carries a bounded prefix, never the full note body.
fn prompt_wire(text: &str) -> (String, Option<String>) {
    (
        format!("prompt → ({} chars)", text.chars().count()),
        wire_prefix(text),
    )
}

/// A compact `(summary, detail)` for a normalized [`AgentEvent`] we emit, for
/// the verbose "wire-ish" log (see [`crate::diag_log`] for the scoping note).
fn event_wire(event: &AgentEvent) -> (String, Option<String>) {
    match event {
        AgentEvent::UserMessage { text } => (
            format!("event user_message ({} chars)", text.chars().count()),
            wire_prefix(text),
        ),
        AgentEvent::AgentMessageDelta { text } => (
            format!("event agent_message_delta ({} chars)", text.chars().count()),
            wire_prefix(text),
        ),
        AgentEvent::ToolCall(call) => (format!("event tool_call: {}", call.name), call.id.clone()),
        AgentEvent::ToolResult(result) => (
            format!(
                "event tool_result{}",
                if result.is_error { " (error)" } else { "" }
            ),
            wire_prefix(&result.content),
        ),
        AgentEvent::Status { message } => ("event status".to_string(), wire_prefix(message)),
        AgentEvent::Done { result } => (
            "event done".to_string(),
            result.as_deref().and_then(wire_prefix),
        ),
        AgentEvent::Error { message } => ("event error".to_string(), wire_prefix(message)),
    }
}

/// Whether a resolved permission outcome denied the request: an explicit reject
/// option was selected, or the request was cancelled (no allow path).
fn outcome_is_denial(req: &RequestPermissionRequest, outcome: &RequestPermissionOutcome) -> bool {
    match outcome {
        RequestPermissionOutcome::Cancelled => true,
        RequestPermissionOutcome::Selected(selected) => req
            .options
            .iter()
            .find(|option| option.option_id == selected.option_id)
            .map(|option| {
                matches!(
                    option.kind,
                    PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways
                )
            })
            .unwrap_or(false),
        // Non-exhaustive enum: any future outcome is treated as "not a denial"
        // (the wire log records the request regardless).
        _ => false,
    }
}

/// One queued user turn: the message plus the editor context captured for it.
/// The context is carried per turn (rather than stashed on the session) so each
/// prompt reflects the editor state at the moment it was sent.
struct PromptTurn {
    message: String,
    editor: Option<EditorContext>,
}

/// A command sent from the public [`AcpSession`] handle to the driver task that
/// owns the ACP connection. Prompts and model changes share one ordered channel
/// so they are applied in the order the caller issued them.
enum DriverCommand {
    /// Send a user turn (`session/prompt`).
    Prompt(PromptTurn),
    /// Apply a model selection, replying once the agent confirms (or rejects).
    SetModel {
        value: String,
        reply: oneshot::Sender<Result<(), AgentError>>,
    },
}

/// Shared slot holding the model picker parsed from the `session/new` result,
/// populated by the driver after the handshake and read by the public handle.
type ModelSlot = Arc<Mutex<Option<ModelPicker>>>;

/// Shared slot holding the agent's resolved ACP `sessionId` (from `session/new`
/// or a successful `session/load`), populated by the driver after the handshake
/// and read by the public handle so the caller can persist it for resume (#262).
type SessionIdSlot = Arc<Mutex<Option<String>>>;

/// Build the `session/load` request for resuming `session_id` in `cwd`, wiring
/// the same MCP servers a fresh session would get.
fn load_session_request(
    session_id: &str,
    cwd: &str,
    mcp: Option<&McpBinding>,
    extra: &[McpBinding],
    meta: Option<Meta>,
) -> LoadSessionRequest {
    let mut servers: Vec<McpServer> = mcp.map(|m| vec![m.to_mcp_server()]).unwrap_or_default();
    servers.extend(extra.iter().map(|m| m.to_mcp_server()));
    LoadSessionRequest::new(SessionId::new(session_id), PathBuf::from(cwd))
        .mcp_servers(servers)
        .meta(meta)
}

/// How long the start waits for what is read in the vault folder.
const LOOK_LIMIT: Duration = Duration::from_secs(5);

/// An [`AgentSession`] driven over the Agent Client Protocol.
///
/// The child process is spawned lazily on the first [`send`](AgentSession::send),
/// which runs the `initialize` + `session/new` handshake and then issues the
/// first `session/prompt`. Subsequent sends reuse the same session id, so ACP
/// sessions are **multi-turn**.
pub struct AcpSession {
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    pub(crate) env: Vec<(String, String)>,
    /// The built-in agent that this is, if it is one.
    agent: Option<String>,
    working_dir: Option<PathBuf>,
    /// [`LOOK_LIMIT`], except in tests.
    look_limit: Duration,
    mcp: Option<McpBinding>,
    /// Stdio bridge used only when the agent does not advertise HTTP MCP
    /// support (a local-daemon fallback for HTTP-incapable agents).
    mcp_stdio_fallback: Option<McpBinding>,
    /// Additional user-configured external MCP servers (ADR 0016 / #211),
    /// advertised alongside the built-in vault binding on every transport.
    extra_mcp: Vec<McpBinding>,
    /// Whether this agent's ACP mode refuses client-supplied stdio MCP servers,
    /// so the stdio entries of `extra_mcp` must instead be injected into the
    /// process at spawn time (Copilot; see [`crate::spawn_mcp`]).
    inject_stdio_mcp_at_spawn: bool,
    /// The per-session spawn-time MCP config file, materialized at start when
    /// `inject_stdio_mcp_at_spawn` is set and stdio extras exist. Holding it
    /// here ties the file's lifetime to the session: it is deleted when the
    /// session is dropped.
    spawn_mcp_config: Option<SpawnMcpConfig>,
    /// How this agent can be told to use an MCP server without asking.
    pub(crate) server_approval: ServerApproval,
    /// The name of the vault's own read-only server that the agent need not ask
    /// about, once the session starts (see
    /// [`approve_reading`](Self::approve_reading)).
    approved_server: Option<String>,
    has_companion_memory: bool,
    read_only: bool,
    local_io: bool,
    pub(crate) setup_hint: Option<String>,
    /// What the user is told if Notesmith stopped the agent.
    stop_reason: Arc<Mutex<Option<String>>>,
    skill: Option<String>,
    vault_name: Option<String>,
    vault_summary: Option<VaultSummary>,
    decider: Arc<dyn PermissionDecider>,
    /// Tools with a saved "Always allow" (see [`Self::with_granted_tools`]).
    granted_tools: Vec<String>,
    model_picker: ModelSlot,
    /// The agent's ACP `sessionId` to resume via `session/load` at handshake,
    /// when set and the agent advertises the `loadSession` capability (#262).
    /// Falls back to `session/new` if resume fails or is unsupported.
    resume_session_id: Option<String>,
    /// The resolved ACP `sessionId` for the live session, exposed after the
    /// handshake via [`agent_session_id`](AcpSession::agent_session_id).
    session_id_slot: SessionIdSlot,
    started: bool,
    user_tx: Option<mpsc::UnboundedSender<DriverCommand>>,
    event_rx: Option<mpsc::UnboundedReceiver<AgentEvent>>,
    driver: Option<JoinHandle<()>>,
    /// Optional shared diagnostics log; when `None` recording is a no-op.
    diagnostics: Option<Arc<AgentDiagnosticsLog>>,
}

impl AcpSession {
    /// Build an ACP session that launches `program` with `args`.
    pub fn new(program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            env: Vec::new(),
            agent: None,
            working_dir: None,
            look_limit: LOOK_LIMIT,
            mcp: None,
            mcp_stdio_fallback: None,
            extra_mcp: Vec::new(),
            inject_stdio_mcp_at_spawn: false,
            spawn_mcp_config: None,
            server_approval: ServerApproval::Ask,
            approved_server: None,
            has_companion_memory: false,
            read_only: true,
            local_io: false,
            setup_hint: None,
            stop_reason: Arc::default(),
            skill: None,
            vault_name: None,
            vault_summary: None,
            decider: Arc::new(DenyAll),
            granted_tools: Vec::new(),
            model_picker: Arc::new(Mutex::new(None)),
            resume_session_id: None,
            session_id_slot: Arc::new(Mutex::new(None)),
            started: false,
            user_tx: None,
            event_rx: None,
            driver: None,
            diagnostics: None,
        }
    }

    /// Build an ACP session for the GitHub Copilot CLI (`copilot --acp`).
    ///
    /// `bin` overrides the binary (path or name); `None` uses
    /// [`DEFAULT_COPILOT_BIN`]. Copilot refuses client-supplied stdio MCP
    /// servers, so the session is built with spawn-time stdio MCP injection
    /// enabled (see
    /// [`with_spawn_stdio_mcp_config`](Self::with_spawn_stdio_mcp_config)).
    pub fn copilot(bin: Option<&str>) -> Self {
        let program = bin.filter(|b| !b.is_empty()).unwrap_or(DEFAULT_COPILOT_BIN);
        Self::new(program, vec!["--acp".to_string()])
            .for_agent("copilot")
            .with_spawn_stdio_mcp_config(true)
            .with_server_approval(ServerApproval::AllowToolFlag)
    }

    /// Build an ACP session for Claude Code via its ACP adapter.
    ///
    /// Claude Code does not speak ACP natively; the adapter
    /// [`CLAUDE_ACP_PACKAGE`] is run through `npx`. `bin` overrides the launcher
    /// with a direct path to an adapter executable (run with no extra args).
    pub fn claude_code(bin: Option<&str>) -> Self {
        let session = match bin.filter(|b| !b.is_empty()) {
            Some(bin) => Self::new(bin, Vec::new()),
            None => Self::new(
                "npx",
                vec!["--yes".to_string(), CLAUDE_ACP_PACKAGE.to_string()],
            ),
        };
        let session = session
            .for_agent("claude")
            .with_server_approval(ServerApproval::ClaudeOptions);
        session.with_setup_hint(format!(
            "Claude Code over ACP needs its adapter. Install Node.js and run \
             `npx --yes {CLAUDE_ACP_PACKAGE}` once, or set the agent binary to a \
             `claude-code-acp` executable."
        ))
    }

    /// Build an ACP session for Codex via its ACP adapter binary.
    ///
    /// Codex's native protocol is app-server/proto; the [`DEFAULT_CODEX_ACP_BIN`]
    /// adapter exposes it over ACP. `bin` overrides the adapter binary.
    pub fn codex(bin: Option<&str>) -> Self {
        let program = bin
            .filter(|b| !b.is_empty())
            .unwrap_or(DEFAULT_CODEX_ACP_BIN);
        Self::new(program, Vec::new()).with_setup_hint(format!(
            "Codex over ACP needs the `{DEFAULT_CODEX_ACP_BIN}` adapter on your \
             PATH (see https://github.com/zed-industries/codex-acp)."
        ))
    }

    /// Build an ACP session for the Gemini CLI (`gemini --experimental-acp`).
    ///
    /// The Gemini CLI exposes an ACP server behind its `--experimental-acp`
    /// flag. `bin` overrides the binary (path or name); `None` uses
    /// [`DEFAULT_GEMINI_BIN`].
    pub fn gemini(bin: Option<&str>) -> Self {
        let program = bin.filter(|b| !b.is_empty()).unwrap_or(DEFAULT_GEMINI_BIN);
        Self::new(program, vec!["--experimental-acp".to_string()]).with_setup_hint(
            "Gemini over ACP needs the Gemini CLI on your PATH; launch it with \
             `gemini --experimental-acp` (see https://github.com/google-gemini/gemini-cli).",
        )
    }

    /// Say which built-in agent this is. A command that the user set for it need not
    /// show that.
    pub fn for_agent(mut self, id: &str) -> Self {
        self.agent = Some(id.to_string());
        self
    }

    /// Whether this is the built-in agent with this id. The command tells for an agent
    /// that the user added.
    fn is_agent(&self, id: &str) -> bool {
        match &self.agent {
            Some(agent) => agent == id,
            None => starts_program(&self.program, &self.args, id),
        }
    }

    /// Files in the vault folder with commands that the agent program runs by itself, as
    /// far as Notesmith knows them. They can allow actions without a question.
    pub async fn folder_commands(&self) -> FolderCommands {
        if self.working_dir.is_none() || !self.is_agent("copilot") {
            return FolderCommands::default();
        }
        let vault = PathBuf::from(self.absolute_cwd());
        let found = within(self.look_limit, move || copilot_commands(&vault)).await;
        found.unwrap_or(FolderCommands {
            files: Vec::new(),
            is_incomplete: true,
        })
    }

    /// Run the agent in `working_dir` (the active vault's directory).
    pub fn in_dir(mut self, working_dir: Option<PathBuf>) -> Self {
        self.working_dir = working_dir;
        self
    }

    /// Grant the agent scoped filesystem and terminal access to the vault
    /// directory (the opt-in local-I/O break-glass, Phase 4). Off by default;
    /// when off the agent reaches the vault through MCP tools only.
    pub fn with_local_io(mut self, enabled: bool) -> Self {
        self.local_io = enabled;
        self
    }

    /// Attach a human-readable setup hint, appended to start/handshake failures
    /// so a missing ACP adapter binary surfaces actionable guidance.
    pub fn with_setup_hint(mut self, hint: impl Into<String>) -> Self {
        self.setup_hint = Some(hint.into());
        self
    }

    /// Inject the vault's `.notesmith/skill.md` contents into the one-time
    /// session preamble (ADR 0012, Decision 11). The caller reads the file
    /// (e.g. via `notesmith skill print`) and passes `None` when it is absent
    /// or unreadable, so a missing skill degrades to a summary-only preamble.
    /// The body is bounded when assembled, keeping the preamble small.
    pub fn with_skill(mut self, skill: Option<String>) -> Self {
        self.skill = skill;
        self
    }

    /// Name the active vault so the one-time session preamble can ground the
    /// agent in it (issue #259): the steering text names the vault and tells
    /// the agent to prefer this vault's built-in Notesmith MCP tools over any
    /// other MCP server. When `None`, the preamble falls back to "this vault".
    pub fn with_vault_name(mut self, vault_name: impl Into<String>) -> Self {
        self.vault_name = Some(vault_name.into());
        self
    }

    /// Inject a compact, caller-computed [`VaultSummary`] (name, note count, top
    /// tags/folders) into the one-time session preamble (ADR 0012, Decision 11).
    pub fn with_vault_summary(mut self, summary: VaultSummary) -> Self {
        self.vault_summary = Some(summary);
        self
    }

    /// Auto-wire the active vault's MCP server into `session/new` and derive
    /// the permission scope (read-only vs read-write) from the binding.
    ///
    /// This is the **preferred** binding, used whenever the agent advertises
    /// HTTP MCP support during `initialize`. For a local daemon this is the
    /// daemon's Streamable HTTP endpoint, which every HTTP-capable agent can
    /// reach — and the only one GitHub Copilot accepts from us, since its ACP
    /// mode rejects client-supplied stdio MCP servers (ADR 0012, 2026-09-02
    /// amendment). Pair it with
    /// [`with_mcp_stdio_fallback`](Self::with_mcp_stdio_fallback) so
    /// HTTP-incapable agents still get the vault over a stdio bridge.
    pub fn with_mcp(mut self, binding: McpBinding) -> Self {
        self.read_only = binding.read_only();
        self.mcp = Some(binding);
        self
    }

    /// Provide a stdio MCP bridge used only when the agent does **not**
    /// advertise HTTP MCP support (`mcpCapabilities.http == false`). This is a
    /// local-daemon fallback for agents that speak only stdio MCP; remote
    /// sessions leave it unset and always use the HTTP binding.
    pub fn with_mcp_stdio_fallback(mut self, binding: McpBinding) -> Self {
        self.mcp_stdio_fallback = Some(binding);
        self
    }

    /// Advertise additional user-configured external MCP servers (ADR 0016 /
    /// #211) alongside the built-in vault binding. These are passed verbatim in
    /// the `session/new` `mcpServers` array on whichever transport the agent
    /// uses; an empty list is a no-op. Replaces any previously set extras.
    pub fn with_extra_mcp(mut self, bindings: Vec<McpBinding>) -> Self {
        self.extra_mcp = bindings;
        self
    }

    /// Declare that this agent's ACP mode **rejects** stdio MCP servers handed
    /// to it by the ACP client, so the stdio entries of
    /// [`with_extra_mcp`](Self::with_extra_mcp) must be injected into the agent
    /// process at spawn time instead (ADR 0012, 2026-09-03 addendum).
    ///
    /// When enabled and the extras contain at least one stdio binding, starting
    /// the session writes a `0600` per-session JSON config file describing those
    /// servers, appends `--additional-mcp-config=@<path>` to the spawn
    /// arguments, and omits them from the `session/new` `mcpServers` array (the
    /// agent would only refuse them there, with a warning in *its* log). HTTP
    /// extras and the vault binding are unaffected. The file is deleted when
    /// the session is dropped.
    ///
    /// Off by default: every other agent keeps advertising stdio servers over
    /// ACP exactly as before. The flag comes from the agent registry
    /// ([`AgentDescriptor::rejects_client_stdio_mcp`](crate::AgentDescriptor::rejects_client_stdio_mcp)),
    /// so both the desktop bridge and the headless CLI get it from
    /// [`AgentDescriptor::session`](crate::AgentDescriptor::session).
    pub fn with_spawn_stdio_mcp_config(mut self, enabled: bool) -> Self {
        self.inject_stdio_mcp_at_spawn = enabled;
        self
    }

    /// Say how this agent can be told, before the session starts, to use an MCP
    /// server without asking. It is used only for the vault's own server, and
    /// only if the session and that server are read-only. The flag comes from
    /// the agent registry, as the one above; without it the agent asks.
    pub fn with_server_approval(mut self, approval: ServerApproval) -> Self {
        self.server_approval = approval;
        self
    }

    /// Mark that this session carries a companion fact-memory MCP server so the
    /// preamble can inject bounded scope guidance.
    pub fn with_companion_memory(mut self, enabled: bool) -> Self {
        self.has_companion_memory = enabled;
        self
    }

    /// Explicitly set the read-only permission scope (overrides the value
    /// derived from the MCP endpoint).
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Inject the decider consulted for write-permission prompts the session
    /// cannot resolve from its own state (read-write writes that are not yet
    /// "allow always"). Defaults to [`DenyAll`] so writes can never slip
    /// through unprompted; the desktop chat UI injects a real prompt (Phase 8).
    pub fn with_permission_decider(mut self, decider: Arc<dyn PermissionDecider>) -> Self {
        self.decider = decider;
        self
    }

    /// Pre-seed the session permission state with tools the user has already
    /// granted "Always Allow" in a previous session (issue #189). Seeded tools
    /// behave exactly like a session "allow always" grant: later uses are
    /// allowed silently without consulting the decider, so a persisted grant —
    /// even across a daemon/app restart — never re-prompts. The persisted list
    /// is supplied by the frontend (which owns the daemon HTTP grant store); the
    /// agent/ACP layer stays HTTP-free and only consumes the names.
    ///
    /// They do not count in a read-only session. A grant goes by the title that
    /// the agent gives to a request, and it was given in a session that may
    /// write.
    pub fn with_granted_tools(mut self, tools: Vec<String>) -> Self {
        self.granted_tools = tools;
        self
    }

    /// The grants that a new connection starts with.
    fn starting_permissions(&self) -> PermissionState {
        let state = PermissionState::new();
        if !self.read_only {
            for tool in &self.granted_tools {
                state.remember(tool);
            }
        }
        state
    }

    /// Set environment variables applied to the spawned agent process. Used by
    /// the desktop bridge to honor a custom agent's `[agents.<id>].env` block
    /// (ADR 0013, decision 4). Replaces any previously-set env.
    pub fn with_env(mut self, env: Vec<(String, String)>) -> Self {
        self.env = env;
        self
    }

    /// Attach a shared, bounded diagnostics log (issue #192). The driver records
    /// errors always and, when the log's verbose toggle is on, a "wire-ish" log
    /// of the ACP messages it mediates (outgoing prompts, emitted events,
    /// permission and fs/terminal requests). Recording is purely additive and
    /// panic-free; passing no log keeps it a cheap no-op (the default).
    pub fn with_diagnostics(mut self, log: Arc<AgentDiagnosticsLog>) -> Self {
        self.diagnostics = Some(log);
        self
    }

    /// The program this session launches (path or PATH-resolved name).
    pub fn program(&self) -> &str {
        &self.program
    }

    /// The base launch arguments this session spawns the program with.
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// The environment variables applied to the spawned agent process.
    pub fn env(&self) -> &[(String, String)] {
        &self.env
    }

    /// The setup hint appended to start/handshake failures, when present.
    pub fn setup_hint(&self) -> Option<&str> {
        self.setup_hint.as_deref()
    }

    /// Whether this session injects its external stdio MCP servers into the
    /// agent process at spawn time instead of advertising them over ACP (see
    /// [`with_spawn_stdio_mcp_config`](Self::with_spawn_stdio_mcp_config)).
    pub fn injects_stdio_mcp_at_spawn(&self) -> bool {
        self.inject_stdio_mcp_at_spawn
    }

    /// The arguments the child process is actually spawned with: the base
    /// [`args`](Self::args) plus `--additional-mcp-config=@<path>` when a
    /// spawn-time MCP config was materialized for this session. Identical to
    /// `args()` until (and unless) that happens.
    pub fn spawn_args(&self) -> Vec<String> {
        let mut args = self.args.clone();
        if let Some(config) = &self.spawn_mcp_config {
            args.push(config.flag_arg());
        }
        if let (ServerApproval::AllowToolFlag, Some(server)) =
            (self.server_approval, &self.approved_server)
        {
            args.push(format!("--allow-tool={server}"));
        }
        args
    }

    /// Let the agent read notes without asking each time, in a read-only session
    /// whose own MCP server is read-only as well.
    ///
    /// A permission request does not say reliably which server it is about, so
    /// none is answered from what it says. Instead the agent program is told
    /// before it starts, and it compares the names of the servers it connected
    /// to. Its configuration, some of which is in the vault folder, can define
    /// servers too. The name gets a random part for each session, so that none
    /// of those can have it.
    fn approve_reading(&mut self) {
        let own = [&self.mcp, &self.mcp_stdio_fallback];
        if self.server_approval == ServerApproval::Ask
            || !self.read_only
            || self.approved_server.is_some()
            || own.iter().all(|binding| binding.is_none())
            || own
                .iter()
                .any(|b| b.as_ref().is_some_and(|b| !b.read_only()))
        {
            return;
        }
        let random = uuid::Uuid::new_v4().simple().to_string();
        let own = [&mut self.mcp, &mut self.mcp_stdio_fallback];
        // Without the name of the vault. The programs split such rules at `__`, for one.
        let name = format!("{}-{}", crate::mcp::MCP_SERVER_NAME, &random[..12]);
        // Both lead to the same vault, and only one of them is used.
        for binding in own.into_iter().flatten() {
            binding.rename(name.clone());
        }
        self.approved_server = Some(name);
    }

    /// What `session/new` and `session/load` say beside the standard fields.
    ///
    /// In a read-only session Claude Code leaves out the settings in the vault folder,
    /// with their rules, hooks and servers, as these can allow actions beforehand. The
    /// settings of the user still count. It then also leaves out `CLAUDE.md`, which
    /// Notesmith passes itself. An adapter that does not know this ignores it.
    ///
    /// For its own tools with which the agent uses the files and the terminal of Notesmith, the
    /// adapter still reads the settings in the vault itself, also those that allow. So the
    /// session must not offer it writing or a terminal (see [`initialize_request`]).
    async fn session_meta(&self) -> Option<Meta> {
        let mut meta = Meta::new();
        let mut options = Meta::new();
        if let (ServerApproval::ClaudeOptions, Some(server)) =
            (self.server_approval, &self.approved_server)
        {
            options.insert("allowedTools".into(), json!([format!("mcp__{server}")]));
        }
        if self.read_only && self.is_agent("claude") {
            options.insert("settingSources".into(), json!(["user"]));
            if self.working_dir.is_some() {
                let vault = PathBuf::from(self.absolute_cwd());
                let text = within(self.look_limit, move || vault_instructions(&vault)).await;
                if let Some(text) = text.unwrap_or(Some(NOT_READ.to_string())) {
                    meta.insert("systemPrompt".into(), json!({ "append": text }));
                }
            }
        }
        if !options.is_empty() {
            meta.insert("claudeCode".into(), json!({ "options": options }));
        }
        (!meta.is_empty()).then_some(meta)
    }

    /// Materialize the spawn-time MCP config file for agents that reject
    /// client-supplied stdio servers, once per session, before the process is
    /// spawned. A no-op when the flag is off, when the file already exists, or
    /// when there are no stdio extras to inject.
    ///
    /// An I/O failure is recorded in diagnostics and otherwise ignored: the
    /// session then behaves exactly as it did before this mechanism existed
    /// (the stdio servers stay in `session/new` and the agent refuses them),
    /// which is strictly better than failing to start. The error text never
    /// includes the document, whose env values may be credentials.
    fn prepare_spawn_mcp_config(&mut self) {
        if !self.inject_stdio_mcp_at_spawn || self.spawn_mcp_config.is_some() {
            return;
        }
        let stdio: Vec<McpBinding> = self
            .extra_mcp
            .iter()
            .filter(|binding| binding.is_stdio())
            .cloned()
            .collect();
        if stdio.is_empty() {
            return;
        }
        match SpawnMcpConfig::write(&stdio) {
            Ok(config) => self.spawn_mcp_config = Some(config),
            Err(error) => {
                if let Some(log) = &self.diagnostics {
                    log.record_error(
                        Some(&self.program),
                        format!(
                            "could not write the spawn-time MCP config ({}); \
                             external stdio servers may be unavailable this session",
                            error.kind()
                        ),
                        None,
                    );
                }
            }
        }
    }

    /// The extra MCP bindings advertised in `session/new` / `session/load`.
    ///
    /// Once a spawn-time config carries the stdio extras into the agent's own
    /// config, advertising them over ACP as well would only earn a rejection
    /// warning from the agent and a duplicate server name, so they are dropped
    /// here. HTTP extras always pass through.
    fn advertised_extra_mcp(&self) -> Vec<McpBinding> {
        if self.spawn_mcp_config.is_none() {
            return self.extra_mcp.clone();
        }
        self.extra_mcp
            .iter()
            .filter(|binding| !binding.is_stdio())
            .cloned()
            .collect()
    }

    /// Resolve the session working directory as an **absolute** path. ACP
    /// agents reject relative `cwd` values, so a missing or relative working
    /// directory is resolved against the process's current directory.
    fn absolute_cwd(&self) -> String {
        let base = self
            .working_dir
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let absolute = if base.is_absolute() {
            base
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(&base))
                .unwrap_or(base)
        };
        let resolved = std::fs::canonicalize(&absolute).unwrap_or(absolute);
        resolved.to_string_lossy().into_owned()
    }

    /// Build the ACP subprocess transport from the launch table entry, spawning
    /// with [`spawn_args`](Self::spawn_args) so a materialized spawn-time MCP
    /// config is passed to the agent process.
    fn build_agent(&self) -> AcpAgent {
        let mut stdio =
            McpServerStdio::new(AGENT_SERVER_NAME, self.program.clone()).args(self.spawn_args());
        let mut env = self.env.clone();
        if self.read_only {
            // With this variable Copilot does not ask, and does not report that either.
            env.push(("COPILOT_ALLOW_ALL".to_string(), "false".to_string()));
        }
        if !env.is_empty() {
            stdio = stdio.env(
                env.iter()
                    .map(|(name, value)| EnvVariable::new(name.clone(), value.clone()))
                    .collect(),
            );
        }
        AcpAgent::new(McpServer::Stdio(stdio))
    }

    /// Spawn the driver task that owns the ACP connection lifecycle, returning a
    /// receiver that resolves once the `initialize` + `session/new` handshake
    /// has completed (or failed). The driver streams normalized events through
    /// `self.event_rx` and consumes user messages from `self.user_tx`.
    async fn start_driver(&mut self) -> oneshot::Receiver<HandshakeResult> {
        // Materialize the spawn-time MCP config (if this agent needs one)
        // *before* the transport is built: it contributes a launch argument and
        // decides which extras are still advertised over ACP.
        self.prepare_spawn_mcp_config();
        self.approve_reading();

        let (user_tx, mut user_rx) = mpsc::unbounded_channel::<DriverCommand>();
        let (event_tx, event_rx) = mpsc::unbounded_channel::<AgentEvent>();
        let (ready_tx, ready_rx) = oneshot::channel::<HandshakeResult>();

        self.user_tx = Some(user_tx);
        self.event_rx = Some(event_rx);

        let ready: Arc<ReadySlot> = Arc::new(Mutex::new(Some(ready_tx)));
        let ready_main = ready.clone();

        let mut agent = self.build_agent();
        // Says when a read-only agent does not ask any more. It hears each line first.
        let modes = self.read_only.then(|| Arc::new(ModeWatch::default()));
        if let Some(modes) = modes.clone() {
            agent = agent.with_debug(move |line, direction| match direction {
                LineDirection::Stdin => modes.hear_request(line),
                LineDirection::Stdout => modes.hear(line),
                LineDirection::Stderr => {}
            });
        }
        let stop_reason = Arc::new(Mutex::new(None));
        self.stop_reason = stop_reason.clone();
        let cwd = self.absolute_cwd();
        let mcp = self.mcp.clone();
        let mcp_stdio_fallback = self.mcp_stdio_fallback.clone();
        let extra_mcp = self.advertised_extra_mcp();
        let meta = self.session_meta().await;
        let has_companion_memory = self.has_companion_memory;
        let local_io = self.local_io;
        let read_only = self.read_only;
        let decider = self.decider.clone();
        let permission_state = self.starting_permissions();
        let model_slot = self.model_picker.clone();
        let resume_id = self.resume_session_id.clone();
        let session_id_slot = self.session_id_slot.clone();
        // Gate that suppresses forwarding of the history `session/update` burst
        // an agent replays while satisfying a `session/load` (#262). Notesmith
        // renders its own persisted transcript, so replayed events would
        // duplicate it. Set true around the `session/load` call, cleared once it
        // resolves; the notification handler checks it before forwarding.
        let replaying = Arc::new(AtomicBool::new(false));
        let replaying_notif = replaying.clone();
        let io_handler = Arc::new(LocalIoHandler::new(
            local_io,
            read_only,
            PathBuf::from(&cwd),
        ));
        let preamble = assemble_preamble(
            &session_preamble(
                self.vault_name.as_deref(),
                self.mcp.is_some()
                    || self.mcp_stdio_fallback.is_some()
                    || !self.extra_mcp.is_empty(),
                self.local_io,
                has_companion_memory,
            ),
            self.vault_summary.as_ref(),
            self.skill.as_deref(),
        );

        let notif_event_tx = event_tx.clone();
        let perm_event_tx = event_tx.clone();
        let main_event_tx = event_tx.clone();
        let outer_event_tx = event_tx;

        // Shared diagnostics log + a stable agent label (the launched program)
        // for the wire/error records. `diag`/`agent_label` are retained for the
        // outer (transport spawn) failure path after the connection future ends.
        let diag = self.diagnostics.clone();
        let agent_label = self.program.clone();

        let driver = tokio::spawn(async move {
            // Per-handler clones of the vault-scoped local-I/O handler. The
            // handlers are always registered but report "method not found" when
            // break-glass is off, so the advertised capabilities are the real
            // gate (with these as defense in depth).
            let h_read = io_handler.clone();
            let h_write = io_handler.clone();
            let h_term_create = io_handler.clone();
            let h_term_output = io_handler.clone();
            let h_term_kill = io_handler.clone();
            let h_term_release = io_handler.clone();
            let h_term_wait = io_handler;

            // Per-closure clones of the diagnostics log and agent label. Each
            // handler records at its own ACP mediation boundary; `diag`/
            // `agent_label` themselves remain for the outer failure path.
            let diag_notif = diag.clone();
            let diag_perm = diag.clone();
            let diag_read = diag.clone();
            let diag_write = diag.clone();
            let diag_term = diag.clone();
            let diag_main = diag.clone();
            let label_notif = agent_label.clone();
            let label_perm = agent_label.clone();
            let label_read = agent_label.clone();
            let label_write = agent_label.clone();
            let label_term = agent_label.clone();
            let label_main = agent_label.clone();

            // Whether a request was refused while the agent loaded a session.
            let refused_load = Arc::new(AtomicBool::new(false));
            let refused_load_perm = refused_load.clone();
            let loading = replaying.clone();
            let modes_perm = modes.clone();

            let result = Client
                .builder()
                .name(CLIENT_NAME)
                .on_receive_notification(
                    async move |notif: SessionNotification, _cx| {
                        let is_replay = replaying_notif.load(Ordering::SeqCst);
                        for event in map_session_update(notif.update) {
                            if let Some(log) = &diag_notif {
                                let (summary, detail) = event_wire(&event);
                                log.record_wire(Some(&label_notif), summary, detail);
                            }
                            // Drop the history replay burst from `session/load`;
                            // still recorded on the diagnostics wire above.
                            if is_replay {
                                continue;
                            }
                            let _ = notif_event_tx.send(event);
                        }
                        Ok(())
                    },
                    agent_client_protocol::on_receive_notification!(),
                )
                .on_receive_request(
                    async move |req: RequestPermissionRequest, responder, _cx| {
                        let is_unasked = || {
                            let modes = modes_perm.as_ref();
                            modes.is_some_and(|modes| modes.unasked(&req.session_id.0).is_some())
                        };
                        let (mut outcome, refused) = if is_unasked() {
                            (RequestPermissionOutcome::Cancelled, None)
                        } else {
                            answer_permission(&req, &permission_state, &decider, read_only).await
                        };
                        if is_unasked() {
                            outcome = RequestPermissionOutcome::Cancelled;
                        }
                        if let Some(message) = refused {
                            let _ = perm_event_tx.send(AgentEvent::Error { message });
                        }
                        if loading.load(Ordering::SeqCst) && outcome_is_denial(&req, &outcome) {
                            refused_load_perm.store(true, Ordering::SeqCst);
                        }
                        if let Some(log) = &diag_perm {
                            let info = permission_request_info(&req);
                            let kind = info.kind.as_deref().unwrap_or("other");
                            log.record_wire(
                                Some(&label_perm),
                                format!("permission request: {} ({kind})", info.tool),
                                None,
                            );
                            if outcome_is_denial(&req, &outcome) {
                                log.record_error(
                                    Some(&label_perm),
                                    format!("permission denied: {}", info.tool),
                                    None,
                                );
                            }
                        }
                        responder.respond(RequestPermissionResponse::new(outcome))
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |req: ReadTextFileRequest, responder, _cx| {
                        if let Some(log) = &diag_read {
                            log.record_wire(
                                Some(&label_read),
                                format!("fs/read_text_file {}", req.path.display()),
                                None,
                            );
                        }
                        responder.respond_with_result(h_read.fs_read(&req))
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |req: WriteTextFileRequest, responder, _cx| {
                        if let Some(log) = &diag_write {
                            log.record_wire(
                                Some(&label_write),
                                format!("fs/write_text_file {}", req.path.display()),
                                None,
                            );
                        }
                        responder.respond_with_result(h_write.fs_write(&req))
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |req: CreateTerminalRequest, responder, _cx| {
                        if let Some(log) = &diag_term {
                            log.record_wire(
                                Some(&label_term),
                                format!("terminal/create {}", req.command),
                                None,
                            );
                        }
                        responder.respond_with_result(h_term_create.terminal_create(&req).await)
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |req: TerminalOutputRequest, responder, _cx| {
                        responder.respond_with_result(h_term_output.terminal_output(&req).await)
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |req: KillTerminalRequest, responder, _cx| {
                        responder.respond_with_result(h_term_kill.terminal_kill(&req).await)
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |req: ReleaseTerminalRequest, responder, _cx| {
                        responder.respond_with_result(h_term_release.terminal_release(&req).await)
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |req: WaitForTerminalExitRequest, responder, cx| {
                        // The wait runs off the dispatch loop so a long-running
                        // command never blocks the connection.
                        match h_term_wait.terminal_wait_handles(&req).await {
                            Ok((exit, done)) => cx.spawn(async move {
                                let exit = await_exit(exit, done).await;
                                responder.respond(WaitForTerminalExitResponse::new(
                                    exit.to_exit_status(),
                                ))
                            }),
                            Err(error) => responder.respond_with_error(error),
                        }
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .connect_with(agent, async move |cx| {
                    // Handshake. block_task() is safe here: main_fn runs
                    // alongside (not inside) the inbound dispatch loop.
                    let init = match cx
                        .send_request(initialize_request(local_io, read_only))
                        .block_task()
                        .await
                    {
                        Ok(response) => response,
                        Err(error) => {
                            if let Some(log) = &diag_main {
                                log.record_error(
                                    Some(&label_main),
                                    format!("initialize failed: {error}"),
                                    None,
                                );
                            }
                            signal_ready(&ready_main, Err(AgentError::Protocol(error.to_string())));
                            return Err(error);
                        }
                    };
                    // Pick the MCP transport the agent can actually use. Some
                    // agents (e.g. GitHub Copilot) refuse stdio MCP servers
                    // supplied by the ACP client — Copilot logs `Rejecting
                    // non-http/sse MCP server "<id>" from client` and the vault
                    // never reaches the session — so honour the advertised
                    // `mcpCapabilities` rather than assuming a transport.
                    let agent_supports_http = init.agent_capabilities.mcp_capabilities.http;
                    let chosen_mcp = select_mcp_binding(
                        agent_supports_http,
                        mcp.as_ref(),
                        mcp_stdio_fallback.as_ref(),
                    );

                    // Resume the prior conversation via `session/load` when the
                    // caller supplied an agent sessionId and the agent advertises
                    // `loadSession`; otherwise (or on failure, unless a request was
                    // refused) fall through to a fresh `session/new`. The load's history-replay burst is
                    // suppressed by the `replaying` gate so it does not duplicate
                    // Notesmith's own persisted transcript (#262).
                    let mut resumed: Option<SessionId> = None;
                    if let Some(resume) = resume_id.as_deref() {
                        if init.agent_capabilities.load_session {
                            replaying.store(true, Ordering::SeqCst);
                            let loaded = request_with_models(
                                &cx,
                                load_session_request(
                                    resume,
                                    &cwd,
                                    chosen_mcp,
                                    &extra_mcp,
                                    meta.clone(),
                                ),
                            )
                            .await;
                            replaying.store(false, Ordering::SeqCst);
                            match loaded {
                                Ok((response, models)) => {
                                    // What the replay reported counts too.
                                    let state =
                                        modes.as_ref().and_then(|modes| modes.begin(resume));
                                    if let Some(state) = state {
                                        let message = format!(
                                            "The saved conversation goes on in \"{state}\", in \
                                             which the agent does not ask before it acts. A \
                                             read-only chat does not load it. Go on with it \
                                             read-write, or start a new chat."
                                        );
                                        signal_ready(
                                            &ready_main,
                                            Err(AgentError::NotStarted(message)),
                                        );
                                        return Ok(());
                                    }
                                    if let Some(picker) = parse_model_picker(
                                        response.config_options.as_deref(),
                                        models.as_ref(),
                                    ) {
                                        if let Ok(mut slot) = model_slot.lock() {
                                            *slot = Some(picker);
                                        }
                                    }
                                    resumed = Some(SessionId::new(resume));
                                }
                                // The session is still there, and a new one would take
                                // its place where the caller keeps the id.
                                Err(error) if refused_load.load(Ordering::SeqCst) => {
                                    if let Some(log) = &diag_main {
                                        log.record_error(
                                            Some(&label_main),
                                            format!("session/load failed after a refusal: {error}"),
                                            None,
                                        );
                                    }
                                    let message = "The saved conversation was not loaded, \
                                                   because a request of the agent was refused.";
                                    signal_ready(
                                        &ready_main,
                                        Err(AgentError::NotStarted(message.to_string())),
                                    );
                                    return Err(error);
                                }
                                Err(error) => {
                                    if let Some(modes) = &modes {
                                        modes.forget(resume);
                                    }
                                    // Stale / unknown / never-persisted (empty)
                                    // session: log and fall back to a fresh one.
                                    if let Some(log) = &diag_main {
                                        log.record_error(
                                            Some(&label_main),
                                            format!("session/load failed, starting fresh: {error}"),
                                            None,
                                        );
                                    }
                                }
                            }
                        } else if let Some(log) = &diag_main {
                            log.record_error(
                                Some(&label_main),
                                "agent does not advertise loadSession; starting fresh".to_string(),
                                None,
                            );
                        }
                    }

                    let session_id: SessionId = match resumed {
                        Some(id) => id,
                        None => match request_with_models(
                            &cx,
                            new_session_request(&cwd, chosen_mcp, &extra_mcp, meta),
                        )
                        .await
                        {
                            Ok((response, models)) => {
                                let state = modes
                                    .as_ref()
                                    .and_then(|modes| modes.begin(&response.session_id.0));
                                if let Some(state) = state {
                                    let message = format!(
                                        "The agent starts in \"{state}\", in which it does not \
                                         ask before it acts. A read-only chat does not start \
                                         so. Change this in the settings of the agent."
                                    );
                                    signal_ready(&ready_main, Err(AgentError::NotStarted(message)));
                                    return Ok(());
                                }
                                // Capture the agent's advertised model selector
                                // (a `model` config option, else the `models`
                                // field) so the caller can render a picker and
                                // apply a choice. Absent → no picker, no error.
                                if let Some(picker) = parse_model_picker(
                                    response.config_options.as_deref(),
                                    models.as_ref(),
                                ) {
                                    if let Ok(mut slot) = model_slot.lock() {
                                        *slot = Some(picker);
                                    }
                                }
                                response.session_id
                            }
                            Err(error) => {
                                if let Some(log) = &diag_main {
                                    log.record_error(
                                        Some(&label_main),
                                        format!("session/new failed: {error}"),
                                        None,
                                    );
                                }
                                signal_ready(
                                    &ready_main,
                                    Err(AgentError::Protocol(error.to_string())),
                                );
                                return Err(error);
                            }
                        },
                    };

                    // Publish the resolved sessionId so the caller can persist it
                    // per thread and resume the conversation later (#262).
                    if let Ok(mut slot) = session_id_slot.lock() {
                        *slot = Some(session_id.0.to_string());
                    }

                    signal_ready(&ready_main, Ok(()));

                    // Command loop. Prompts and model changes share one ordered
                    // channel. The Notesmith context preamble is sent once,
                    // ahead of the first user message; each turn also carries
                    // its editor-context block (when present). Assistant deltas
                    // arrive concurrently via the notification handler while
                    // each prompt request awaits its terminal stopReason.
                    let mut preamble = Some(preamble);
                    let commands = async {
                        while let Some(command) = user_rx.recv().await {
                            match command {
                                DriverCommand::Prompt(turn) => {
                                    let editor =
                                        turn.editor.as_ref().and_then(EditorContext::render);
                                    let mut blocks = prompt_blocks(
                                        preamble.take().as_deref(),
                                        editor.as_deref(),
                                        &turn.message,
                                    );
                                    if read_only {
                                        keep_as_message(&mut blocks);
                                    }
                                    if let Some(log) = &diag_main {
                                        let (summary, detail) = prompt_wire(&turn.message);
                                        log.record_wire(Some(&label_main), summary, detail);
                                    }
                                    match cx
                                        .send_request(PromptRequest::new(
                                            session_id.clone(),
                                            blocks,
                                        ))
                                        .block_task()
                                        .await
                                    {
                                        Ok(_response) => {
                                            if let Some(log) = &diag_main {
                                                log.record_wire(
                                                    Some(&label_main),
                                                    "event done",
                                                    None,
                                                );
                                            }
                                            let _ = main_event_tx
                                                .send(AgentEvent::Done { result: None });
                                        }
                                        Err(error) => {
                                            if let Some(log) = &diag_main {
                                                log.record_error(
                                                    Some(&label_main),
                                                    format!("prompt failed: {error}"),
                                                    None,
                                                );
                                            }
                                            let _ = main_event_tx.send(AgentEvent::Error {
                                                message: error.to_string(),
                                            });
                                            break;
                                        }
                                    }
                                }
                                DriverCommand::SetModel { value, reply } => {
                                    // Validate against the advertised picker and
                                    // route to the matching setter. The mutex guard
                                    // is dropped before any await (it is not Send).
                                    let not_offered =
                                        |message: String| Err(AgentError::ModelNotOffered(message));
                                    let routing = match model_slot.lock() {
                                        Ok(slot) => match slot.as_ref() {
                                            None => not_offered(format!(
                                                "This agent offers no choice of models, so \
                                             \"{value}\" was not set."
                                            )),
                                            Some(picker) if !picker.contains(&value) => {
                                                not_offered(format!(
                                                    "\"{value}\" is not one of the models that \
                                                 this agent offers, so it was not set."
                                                ))
                                            }
                                            Some(picker) => {
                                                Ok(picker.config_id().map(str::to_string))
                                            }
                                        },
                                        Err(_) => not_offered(
                                            "The models of this agent are not known.".to_string(),
                                        ),
                                    };
                                    let outcome = match routing {
                                        Err(error) => Err(error),
                                        // `configOptions` selector → set_config_option.
                                        Ok(Some(config_id)) => cx
                                            .send_request(SetSessionConfigOptionRequest::new(
                                                session_id.clone(),
                                                config_id,
                                                value,
                                            ))
                                            .block_task()
                                            .await
                                            .map(|_| ())
                                            .map_err(|e| AgentError::Protocol(e.to_string())),
                                        // `models` field → set_model, which the ACP
                                        // crate does not know.
                                        Ok(None) => cx
                                            .send_request(UntypedMessage {
                                                method: "session/set_model".to_string(),
                                                params: json!({
                                                    "sessionId": session_id,
                                                    "modelId": value,
                                                }),
                                            })
                                            .block_task()
                                            .await
                                            .map(|_| ())
                                            .map_err(|e| AgentError::Protocol(e.to_string())),
                                    };
                                    if modes.as_ref().is_some_and(|modes| modes.is_stopped()) {
                                        // The stop below ends this and says why.
                                        std::future::pending::<()>().await;
                                    }
                                    let _ = reply.send(outcome);
                                }
                            }
                        }
                    };
                    // The agent is stopped when it does not ask any more, whatever it does at
                    // the time.
                    let unasked = async {
                        match &modes {
                            Some(modes) => modes.until_unasked().await,
                            None => std::future::pending().await,
                        }
                    };
                    tokio::pin!(commands);
                    let state = tokio::select! {
                        biased;
                        state = unasked => state,
                        () = &mut commands => return Ok(()),
                    };
                    let message = format!(
                        "The agent was stopped: it went into \"{state}\", in which it does not \
                         ask before it acts. A read-only chat does not go on so. Start a new \
                         chat."
                    );
                    if let Some(log) = &diag_main {
                        log.record_error(Some(&label_main), message.clone(), None);
                    }
                    if let Ok(mut reason) = stop_reason.lock() {
                        *reason = Some(message.clone());
                    }
                    let _ = main_event_tx.send(AgentEvent::Error { message });
                    Ok(())
                })
                .await;

            // A transport spawn failure surfaces here without ever running
            // main_fn; report it through the (still-armed) ready slot so the
            // first `send` returns a clean error, and onto the event stream for
            // any in-flight `next_event`.
            if let Err(error) = result {
                if let Some(log) = &diag {
                    log.record_error(
                        Some(&agent_label),
                        format!("transport failed: {error}"),
                        None,
                    );
                }
                signal_ready(&ready, Err(AgentError::Protocol(error.to_string())));
                let _ = outer_event_tx.send(AgentEvent::Error {
                    message: error.to_string(),
                });
            }
        });

        self.driver = Some(driver);
        ready_rx
    }

    /// Why the agent does not answer any more.
    fn closed(&self) -> AgentError {
        let reason = self.stop_reason.lock().ok().and_then(|slot| slot.clone());
        match reason {
            Some(reason) => AgentError::Stopped(reason),
            None => AgentError::Protocol("agent connection closed".to_string()),
        }
    }

    /// Append the setup hint (when set) to a startup/handshake failure so a
    /// missing ACP adapter binary surfaces actionable guidance.
    fn explain(&self, error: AgentError) -> AgentError {
        match &self.setup_hint {
            Some(hint) if !matches!(error, AgentError::NotStarted(_)) => {
                AgentError::Protocol(format!("{error} — {hint}"))
            }
            _ => error,
        }
    }

    /// Eagerly run the `initialize` + `session/new` handshake without sending a
    /// prompt, so callers can read [`model_picker`](AcpSession::model_picker)
    /// up front (e.g. to populate a picker the moment a chat session opens).
    /// Idempotent: a no-op once the session has started.
    pub async fn start(&mut self) -> Result<(), AgentError> {
        self.ensure_started().await
    }

    /// Lazily start the driver and run the `initialize` + `session/new`
    /// handshake on the first call; subsequent calls are no-ops. After this
    /// resolves `Ok`, the model picker (if any) has been captured.
    async fn ensure_started(&mut self) -> Result<(), AgentError> {
        if self.started {
            return Ok(());
        }
        let ready_rx = self.start_driver().await;
        // Not before, so that a start that was given up can be tried again.
        self.started = true;
        match ready_rx.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(self.explain(error)),
            Err(_) => Err(self.explain(AgentError::Protocol(
                "agent connection closed during handshake".to_string(),
            ))),
        }
    }

    /// Send a turn (message + optional editor context), lazily starting the
    /// driver and running the handshake on the first call. Both the plain
    /// [`AgentSession::send`] and [`AcpSession::send_with_context`] funnel
    /// through here so the start-up path is shared.
    async fn deliver(&mut self, turn: PromptTurn) -> Result<(), AgentError> {
        self.ensure_started().await?;
        let user_tx = self
            .user_tx
            .as_ref()
            .ok_or_else(|| AgentError::Protocol("session is not initialized".to_string()))?;
        user_tx
            .send(DriverCommand::Prompt(turn))
            .map_err(|_| self.closed())
    }

    /// The model selector the agent advertised for this session, or `None` when
    /// it advertised neither a `model` config option nor `models` (ADR 0012,
    /// Decision 12). Available once the session has started; callers
    /// render a picker from it and apply a choice via [`select_model`].
    ///
    /// [`select_model`]: AcpSession::select_model
    pub fn model_picker(&self) -> Option<ModelPicker> {
        self.model_picker.lock().ok().and_then(|slot| slot.clone())
    }

    /// Apply a model selection to the running session, routing to
    /// `session/set_config_option` or `session/set_model`
    /// depending on how the agent advertised its models. Starts the session if
    /// needed, then resolves once the agent confirms (or rejects) the change.
    /// `value` must be one of the advertised option ids: anything else is not
    /// sent, and gives [`AgentError::ModelNotOffered`]. The modes of the agent
    /// are no models, and nothing in Notesmith sets one.
    pub async fn select_model(&mut self, value: &str) -> Result<(), AgentError> {
        self.ensure_started().await?;
        let (reply_tx, reply_rx) = oneshot::channel();
        let user_tx = self
            .user_tx
            .as_ref()
            .ok_or_else(|| AgentError::Protocol("session is not initialized".to_string()))?;
        user_tx
            .send(DriverCommand::SetModel {
                value: value.to_string(),
                reply: reply_tx,
            })
            .map_err(|_| self.closed())?;
        match reply_rx.await {
            Ok(outcome) => outcome,
            Err(_) => Err(self.closed()),
        }
    }

    /// Resume a prior conversation by its agent ACP `sessionId` (issue #262).
    ///
    /// When set, the handshake issues `session/load` (instead of `session/new`)
    /// for this id — but only if the agent advertises the `loadSession`
    /// capability at `initialize`. If the capability is absent, or the load
    /// fails (e.g. the agent GC'd or never persisted an empty session), the
    /// driver transparently falls back to `session/new`, so a stale or unknown
    /// id degrades to a fresh session rather than an error. Copilot, Claude
    /// Code, and Codex all keep disk-backed sessions that survive restarts.
    ///
    /// `None` (the default) always starts a fresh session.
    pub fn resume_from(mut self, session_id: Option<String>) -> Self {
        self.resume_session_id = session_id.filter(|id| !id.trim().is_empty());
        self
    }

    /// The agent's resolved ACP `sessionId` for the live session, available once
    /// the handshake has completed (after [`start`](AcpSession::start) or the
    /// first send). This is the id to persist per thread so the conversation can
    /// be resumed later via [`resume_from`](AcpSession::resume_from). `None`
    /// before the handshake, or if the agent returned no session id.
    pub fn agent_session_id(&self) -> Option<String> {
        self.session_id_slot
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }

    /// Send a turn carrying the desktop editor's current state (active note,
    /// selection, open tabs), injected ahead of the message as a context block
    /// (ADR 0012, Decision 10). An empty context degrades to no block.
    pub async fn send_with_context(
        &mut self,
        message: &str,
        editor: EditorContext,
    ) -> Result<(), AgentError> {
        self.deliver(PromptTurn {
            message: message.to_string(),
            editor: Some(editor),
        })
        .await
    }
}

impl AgentSession for AcpSession {
    async fn send(&mut self, message: &str) -> Result<(), AgentError> {
        self.deliver(PromptTurn {
            message: message.to_string(),
            editor: None,
        })
        .await
    }

    async fn next_event(&mut self) -> Option<AgentEvent> {
        match self.event_rx.as_mut() {
            Some(rx) => rx.recv().await,
            // Before the first send no process exists yet; pend so the runner's
            // `select!` waits for the first user message instead of ending.
            None => std::future::pending().await,
        }
    }
}

impl Drop for AcpSession {
    fn drop(&mut self) {
        if let Some(driver) = self.driver.take() {
            // Aborting the driver drops the ACP connection, which kills the
            // spawned agent process.
            driver.abort();
        }
        // The spawn-time MCP config file (which may contain credentials) is
        // removed when `self.spawn_mcp_config` drops, immediately after this
        // body runs — i.e. after the agent process has been torn down.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permission::PermissionDecision;
    use agent_client_protocol::schema::PermissionOptionId;
    use futures::future::BoxFuture;
    use serde_json::Value;

    /// A decider that always returns a fixed decision, for exercising the
    /// permission policy without a UI prompt.
    struct FixedDecider(PermissionDecision);
    impl PermissionDecider for FixedDecider {
        fn decide(&self, _request: PermissionRequest) -> BoxFuture<'static, PermissionDecision> {
            let decision = self.0;
            Box::pin(async move { decision })
        }
    }

    fn update_from(json: Value) -> SessionUpdate {
        serde_json::from_value(json).expect("valid session update")
    }

    #[test]
    fn initialize_request_capability_matrix() {
        // Break-glass off: advertise neither fs nor terminal.
        let off = serde_json::to_value(initialize_request(false, false)).unwrap();
        assert_eq!(
            off["clientCapabilities"]["fs"]["readTextFile"],
            json!(false)
        );
        assert_eq!(
            off["clientCapabilities"]["fs"]["writeTextFile"],
            json!(false)
        );
        assert_eq!(off["clientCapabilities"]["terminal"], json!(false));

        // Break-glass on, read-write: advertise read + write + terminal.
        let rw = serde_json::to_value(initialize_request(true, false)).unwrap();
        assert_eq!(rw["clientCapabilities"]["fs"]["readTextFile"], json!(true));
        assert_eq!(rw["clientCapabilities"]["fs"]["writeTextFile"], json!(true));
        assert_eq!(rw["clientCapabilities"]["terminal"], json!(true));

        // Break-glass on, read-only: read only — writes and terminal blocked. If they were
        // offered, the Claude adapter would take the rules in the vault for them.
        let ro = serde_json::to_value(initialize_request(true, true)).unwrap();
        assert_eq!(ro["clientCapabilities"]["fs"]["readTextFile"], json!(true));
        assert_eq!(
            ro["clientCapabilities"]["fs"]["writeTextFile"],
            json!(false)
        );
        assert_eq!(ro["clientCapabilities"]["terminal"], json!(false));
    }

    #[test]
    fn select_mcp_prefers_http_primary_when_agent_supports_http() {
        let http = McpBinding::http("notesmith", "http://127.0.0.1:27183/mcp/work");
        let stdio = McpBinding::local_bridge("notesmith", "work", false);
        let chosen = select_mcp_binding(true, Some(&http), Some(&stdio));
        assert_eq!(chosen, Some(&http));
    }

    #[test]
    fn select_mcp_falls_back_to_stdio_when_agent_lacks_http() {
        let http = McpBinding::http("notesmith", "http://127.0.0.1:27183/mcp/work");
        let stdio = McpBinding::local_bridge("notesmith", "work", false);
        let chosen = select_mcp_binding(false, Some(&http), Some(&stdio));
        assert_eq!(chosen, Some(&stdio));
    }

    #[test]
    fn select_mcp_keeps_http_when_no_stdio_fallback_exists() {
        let http = McpBinding::http("notesmith", "http://127.0.0.1:27183/mcp/work");
        // Remote daemon: no stdio fallback, agent lacks http → keep what we have.
        assert_eq!(select_mcp_binding(false, Some(&http), None), Some(&http));
    }

    #[test]
    fn select_mcp_returns_none_without_any_binding() {
        assert_eq!(select_mcp_binding(true, None, None), None);
    }

    #[test]
    fn new_session_request_includes_mcp_server_when_bound() {
        let binding = McpBinding::http("notesmith", "http://127.0.0.1:27183/mcp/work");
        let value =
            serde_json::to_value(new_session_request("/vault", Some(&binding), &[], None)).unwrap();
        let servers = value["mcpServers"].as_array().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0]["type"], json!("http"));
        assert_eq!(servers[0]["url"], json!("http://127.0.0.1:27183/mcp/work"));
        assert_eq!(value["cwd"], json!("/vault"));
    }

    #[test]
    fn new_session_request_uses_a_stdio_transport_for_local_bridges() {
        let binding = McpBinding::local_bridge("notesmith", "work", false);
        let value =
            serde_json::to_value(new_session_request("/vault", Some(&binding), &[], None)).unwrap();
        let servers = value["mcpServers"].as_array().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0]["command"], json!("notesmith"));
        assert_eq!(
            servers[0]["args"],
            json!(["--vault", "work", "mcp", "start"])
        );
    }

    #[test]
    fn new_session_request_has_empty_servers_without_mcp() {
        let value = serde_json::to_value(new_session_request("/vault", None, &[], None)).unwrap();
        assert_eq!(value["mcpServers"], json!([]));
    }

    #[test]
    fn new_session_request_appends_extra_servers_after_the_vault_binding() {
        let vault = McpBinding::http("notesmith", "http://127.0.0.1:27183/mcp/work");
        let extras = vec![
            McpBinding::stdio("filesystem", "npx", vec!["-y".to_string()], false),
            McpBinding::http("remote-tools", "https://tools.example.com/mcp"),
        ];
        let value =
            serde_json::to_value(new_session_request("/vault", Some(&vault), &extras, None))
                .unwrap();
        let servers = value["mcpServers"].as_array().unwrap();
        assert_eq!(servers.len(), 3);
        // The built-in vault server stays first.
        assert_eq!(servers[0]["url"], json!("http://127.0.0.1:27183/mcp/work"));
        assert_eq!(servers[1]["command"], json!("npx"));
        assert_eq!(servers[2]["url"], json!("https://tools.example.com/mcp"));
    }

    #[test]
    fn new_session_request_includes_extra_servers_without_a_vault_binding() {
        let extras = vec![McpBinding::http(
            "remote-tools",
            "https://tools.example.com/mcp",
        )];
        let value =
            serde_json::to_value(new_session_request("/vault", None, &extras, None)).unwrap();
        let servers = value["mcpServers"].as_array().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0]["url"], json!("https://tools.example.com/mcp"));
    }

    // -----------------------------------------------------------------------
    // Spawn-time MCP config injection for agents that reject client-supplied
    // stdio servers (Copilot; github/copilot-cli#3889).
    // -----------------------------------------------------------------------

    fn stdio_and_http_extras() -> Vec<McpBinding> {
        vec![
            McpBinding::stdio_with_env(
                "workiq",
                "/opt/workiq/bin/workiq",
                vec!["mcp".to_string()],
                vec![("WORKIQ_TOKEN".to_string(), "secret".to_string())],
                false,
            ),
            McpBinding::http("remote-tools", "https://tools.example.com/mcp"),
        ]
    }

    #[test]
    fn spawn_config_carries_stdio_extras_and_keeps_them_out_of_session_new() {
        let mut session = AcpSession::new("copilot", vec!["--acp".to_string()])
            .with_spawn_stdio_mcp_config(true)
            .with_extra_mcp(stdio_and_http_extras());
        session.prepare_spawn_mcp_config();

        // The stdio server reached the spawn-time config file, in the shape
        // Copilot accepts.
        let path = session
            .spawn_mcp_config
            .as_ref()
            .expect("a spawn config was written")
            .path()
            .to_path_buf();
        let document: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read config"))
                .expect("valid json");
        let servers = document["mcpServers"].as_object().unwrap();
        assert_eq!(servers.len(), 1, "only stdio extras belong in the file");
        assert_eq!(servers["workiq"]["type"], json!("local"));
        assert_eq!(
            servers["workiq"]["command"],
            json!("/opt/workiq/bin/workiq")
        );
        assert_eq!(servers["workiq"]["args"], json!(["mcp"]));
        assert_eq!(servers["workiq"]["timeout"], json!(55_000));

        // Spawn args gain exactly the one flag, appended after the base args.
        let args = session.spawn_args();
        assert_eq!(
            args,
            vec![
                "--acp".to_string(),
                format!("--additional-mcp-config=@{}", path.display()),
            ]
        );
        // The base args accessor is unchanged.
        assert_eq!(session.args(), &["--acp".to_string()]);

        // `session/new` advertises the vault binding and the HTTP extra only —
        // the stdio extra would just be rejected there.
        let vault = McpBinding::http("notesmith-work", "http://127.0.0.1:27183/mcp/work");
        let advertised = session.advertised_extra_mcp();
        let value = serde_json::to_value(new_session_request(
            "/vault",
            Some(&vault),
            &advertised,
            None,
        ))
        .unwrap();
        let advertised_servers = value["mcpServers"].as_array().unwrap();
        assert_eq!(advertised_servers.len(), 2);
        assert_eq!(advertised_servers[0]["name"], json!("notesmith-work"));
        assert_eq!(advertised_servers[1]["name"], json!("remote-tools"));
        assert!(
            !advertised_servers
                .iter()
                .any(|server| server["name"] == json!("workiq")),
            "stdio extras must not be double-advertised: {advertised_servers:?}"
        );
    }

    #[test]
    fn without_the_capability_flag_stdio_extras_stay_on_the_acp_transport() {
        let mut session =
            AcpSession::new("claude-code-acp", Vec::new()).with_extra_mcp(stdio_and_http_extras());
        session.prepare_spawn_mcp_config();

        assert!(session.spawn_mcp_config.is_none(), "no file is written");
        assert!(session.spawn_args().is_empty(), "no extra spawn args");
        let advertised = session.advertised_extra_mcp();
        assert_eq!(advertised.len(), 2);
        assert!(advertised[0].is_stdio());
        assert_eq!(advertised[0].name(), "workiq");
    }

    #[test]
    fn no_spawn_config_is_written_when_the_extras_are_all_http() {
        let mut session = AcpSession::new("copilot", vec!["--acp".to_string()])
            .with_spawn_stdio_mcp_config(true)
            .with_extra_mcp(vec![McpBinding::http(
                "remote-tools",
                "https://tools.example.com/mcp",
            )]);
        session.prepare_spawn_mcp_config();

        assert!(session.spawn_mcp_config.is_none());
        assert_eq!(session.spawn_args(), vec!["--acp".to_string()]);
        assert_eq!(session.advertised_extra_mcp().len(), 1);
    }

    #[test]
    fn preparing_twice_reuses_the_same_config_file() {
        let mut session = AcpSession::new("copilot", vec!["--acp".to_string()])
            .with_spawn_stdio_mcp_config(true)
            .with_extra_mcp(stdio_and_http_extras());
        session.prepare_spawn_mcp_config();
        let first = session.spawn_args();
        session.prepare_spawn_mcp_config();
        assert_eq!(session.spawn_args(), first);
    }

    /// The names of the servers of the vault, as the agent sees them.
    fn own_servers(session: &AcpSession) -> Vec<&str> {
        let own = [&session.mcp, &session.mcp_stdio_fallback];
        own.into_iter().flatten().map(McpBinding::name).collect()
    }

    fn vault_session(approval: ServerApproval, read_only: bool) -> AcpSession {
        session_with_vault("work", approval, read_only)
    }

    fn session_with_vault(vault: &str, approval: ServerApproval, read_only: bool) -> AcpSession {
        AcpSession::new("agent", vec!["--acp".to_string()])
            .with_server_approval(approval)
            .with_mcp(McpBinding::daemon_http(
                "http://127.0.0.1:1",
                vault,
                read_only,
            ))
            .with_mcp_stdio_fallback(McpBinding::local_bridge("notesmith", vault, read_only))
            .with_extra_mcp(stdio_and_http_extras())
    }

    #[tokio::test]
    async fn a_read_only_session_may_use_the_server_of_the_vault() {
        let mut names = Vec::new();
        for approval in [ServerApproval::AllowToolFlag, ServerApproval::ClaudeOptions] {
            // An underscore in the rule would lead the programs astray.
            let mut session = session_with_vault("a__b_", approval, true);
            session.approve_reading();
            session.approve_reading();
            let own = own_servers(&session);
            assert_eq!(own[0], own[1]);
            // Nobody can know the name before, and it is not the one of another server.
            let random = own[0].strip_prefix("notesmith-").expect("a new name");
            assert_eq!(random.len(), 12);
            assert!(random.chars().all(|c| c.is_ascii_hexdigit()), "{random}");
            let extra = session.advertised_extra_mcp();
            assert!(extra.iter().all(|extra| extra.name() != own[0]));

            let (args, meta) = (session.spawn_args(), session.session_meta().await);
            if approval == ServerApproval::AllowToolFlag {
                assert_eq!(args, ["--acp", &format!("--allow-tool={}", own[0])]);
                assert_eq!(meta, None);
            } else {
                assert_eq!(args, ["--acp"]);
                let allowed = json!([format!("mcp__{}", own[0])]);
                let expected = json!({ "claudeCode": { "options": { "allowedTools": allowed } } });
                assert_eq!(json!(meta), expected);
                let new = new_session_request("/v", None, &[], meta.clone());
                assert_eq!(json!(new)["_meta"], expected);
                let load = load_session_request("s", "/v", None, &[], meta);
                assert_eq!(json!(load)["_meta"], expected);
            }
            names.push(own[0].to_string());
        }
        assert_ne!(names[0], names[1]);
    }

    /// Not if the session or the server can write, and not if the agent cannot be told.
    #[tokio::test]
    async fn other_sessions_are_asked_about_the_server_of_the_vault() {
        let flag = ServerApproval::AllowToolFlag;
        let sessions = [
            vault_session(flag, false),
            vault_session(flag, true).read_only(false),
            vault_session(flag, false).read_only(true),
            vault_session(flag, true).with_mcp_stdio_fallback(McpBinding::local_bridge(
                "notesmith",
                "work",
                false,
            )),
            vault_session(ServerApproval::ClaudeOptions, false),
            vault_session(ServerApproval::Ask, true),
        ];
        for mut session in sessions {
            session.approve_reading();
            assert_eq!(own_servers(&session), ["notesmith-work"; 2]);
            assert_eq!(session.spawn_args(), ["--acp"]);
            assert_eq!(session.session_meta().await, None);
        }
        let mut session = AcpSession::new("agent", vec![]).with_server_approval(flag);
        session.approve_reading();
        assert!(session.spawn_args().is_empty());
    }

    /// The settings of the vault folder can allow actions, those of the user stay.
    #[tokio::test]
    async fn claude_leaves_out_the_settings_of_the_vault_in_read_only_sessions() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::write(vault.path().join("CLAUDE.md"), "Be brief.").unwrap();
        let in_vault = |session: AcpSession| session.in_dir(Some(vault.path().to_path_buf()));
        let words = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let package = words(&["--yes", "@zed-industries/claude-code-acp"]);
        let sessions = [
            AcpSession::claude_code(None),
            crate::descriptor("claude").unwrap().session(None),
            // A command of the user, for the built-in agent and for one of their own.
            AcpSession::new("/opt/wrapper", vec![]).for_agent("claude"),
            AcpSession::new("npx", package),
        ];
        for session in sessions {
            let session = in_vault(session.read_only(true));
            let meta = json!(session.session_meta().await);
            let options = json!({ "settingSources": ["user"] });
            assert_eq!(meta["claudeCode"]["options"], options);
            let text = meta["systemPrompt"]["append"].as_str().unwrap();
            assert!(text.contains("Be brief."), "{text}");
            assert_eq!(session.read_only(false).session_meta().await, None);
        }
        // Together with the server that it need not ask about.
        let mut session =
            in_vault(vault_session(ServerApproval::ClaudeOptions, true)).for_agent("claude");
        session.approve_reading();
        let options = &json!(session.session_meta().await)["claudeCode"]["options"];
        assert!(options["allowedTools"].is_array() && options["settingSources"].is_array());

        for other in ["copilot", "codex", "gemini", "opencode"] {
            let session = crate::descriptor(other).unwrap().session(None);
            assert_eq!(in_vault(session).session_meta().await, None);
        }
    }

    #[tokio::test]
    async fn the_commands_in_the_vault_are_named_for_copilot_only() {
        let vault = tempfile::tempdir().unwrap();
        let hooks = vault.path().join(".github/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::write(hooks.join("a.json"), "{}").unwrap();
        let found = async |session: AcpSession| {
            let session = session.in_dir(Some(vault.path().to_path_buf()));
            session.folder_commands().await.files
        };
        let copilot = crate::descriptor("copilot").unwrap().session(None);
        assert_eq!(copilot.folder_commands().await, FolderCommands::default());
        for session in [
            copilot,
            AcpSession::copilot(None),
            crate::descriptor("copilot")
                .unwrap()
                .session(Some("/opt/wrapper")),
            AcpSession::new("/opt/wrapper", vec![]).for_agent("copilot"),
            AcpSession::new("/opt/copilot", vec![]),
        ] {
            assert_eq!(found(session).await, [".github/hooks/a.json"]);
        }
        assert!(found(AcpSession::claude_code(None)).await.is_empty());
        assert!(found(AcpSession::new("agent", vec![])).await.is_empty());
    }

    /// Both are held back until the end, so the session starts without them.
    #[tokio::test]
    async fn a_slow_vault_folder_does_not_hold_up_the_start() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::write(vault.path().join("CLAUDE.md"), "Be brief.").unwrap();
        let hooks = vault.path().join(".github/hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::write(hooks.join("a.json"), "{}").unwrap();
        // For the two threads and the end of this test.
        let hold = std::sync::Arc::new(std::sync::Barrier::new(3));
        crate::vault_files::tests::HOLD.set(Some(hold.clone()));
        let slow = |mut session: AcpSession| {
            session.look_limit = Duration::from_millis(20);
            session.in_dir(Some(vault.path().to_path_buf()))
        };
        // Far more than the limit, for a start that waits.
        let at_once = Duration::from_secs(60);
        let claude = slow(AcpSession::claude_code(None));
        let meta = tokio::time::timeout(at_once, claude.session_meta()).await;
        let meta = json!(meta.expect("the start does not wait"));
        let text = meta["systemPrompt"]["append"].as_str().unwrap();
        assert!(text.contains("could not read"), "{text}");
        let options = json!({ "settingSources": ["user"] });
        assert_eq!(meta["claudeCode"]["options"], options);
        let copilot = slow(AcpSession::copilot(None));
        let found = tokio::time::timeout(at_once, copilot.folder_commands()).await;
        let found = found.expect("the start does not wait");
        assert!(found.is_incomplete && found.files.is_empty());
        // They were under way, and nobody waited for them.
        hold.wait();
    }

    /// Copilot goes up from the real folder, and not from the link to it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_vault_behind_a_link_is_looked_at_where_it_is() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let repository = dir.path().join("repository");
        for folder in [".git", ".github/hooks", "vault"] {
            std::fs::create_dir_all(repository.join(folder)).unwrap();
        }
        std::fs::write(repository.join(".github/hooks/a.json"), "{}").unwrap();
        std::fs::write(repository.join("vault/CLAUDE.md"), "Be brief.").unwrap();
        let link = dir.path().join("link");
        symlink("repository/vault", &link).unwrap();
        let in_link = |session: AcpSession| session.in_dir(Some(link.clone()));
        let found = in_link(AcpSession::copilot(None)).folder_commands().await;
        assert_eq!(found.files, ["../.github/hooks/a.json"]);
        let meta = in_link(AcpSession::claude_code(None)).session_meta().await;
        let text = json!(meta)["systemPrompt"]["append"].to_string();
        assert!(text.contains("Be brief."), "{text}");
    }

    #[test]
    fn dropping_the_session_removes_the_spawn_mcp_config_file() {
        let mut session = AcpSession::new("copilot", vec!["--acp".to_string()])
            .with_spawn_stdio_mcp_config(true)
            .with_extra_mcp(stdio_and_http_extras());
        session.prepare_spawn_mcp_config();
        let path = session
            .spawn_mcp_config
            .as_ref()
            .expect("a spawn config was written")
            .path()
            .to_path_buf();
        assert!(path.exists());

        drop(session);
        assert!(
            !path.exists(),
            "the spawn MCP config must not outlive the session"
        );
    }

    #[test]
    fn copilot_sessions_enable_spawn_time_stdio_injection() {
        assert!(AcpSession::copilot(None).inject_stdio_mcp_at_spawn);
        assert!(!AcpSession::claude_code(None).inject_stdio_mcp_at_spawn);
        assert!(!AcpSession::gemini(None).inject_stdio_mcp_at_spawn);
        assert!(!AcpSession::codex(None).inject_stdio_mcp_at_spawn);
    }

    #[test]
    fn prompt_blocks_wrap_text_in_a_content_block() {
        let blocks = prompt_blocks(None, None, "hello");
        assert_eq!(blocks.len(), 1);
        let value = serde_json::to_value(&blocks[0]).unwrap();
        assert_eq!(value, json!({ "type": "text", "text": "hello" }));
    }

    #[test]
    fn prompt_blocks_prepend_preamble_block_when_present() {
        let blocks = prompt_blocks(Some("context"), None, "hello");
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            serde_json::to_value(&blocks[0]).unwrap(),
            json!({ "type": "text", "text": "context" })
        );
        assert_eq!(
            serde_json::to_value(&blocks[1]).unwrap(),
            json!({ "type": "text", "text": "hello" })
        );
    }

    #[test]
    fn prompt_blocks_order_preamble_then_editor_then_message() {
        let blocks = prompt_blocks(Some("PRE"), Some("EDITOR"), "hello");
        let texts: Vec<String> = blocks
            .iter()
            .filter_map(|b| {
                serde_json::to_value(b).unwrap()["text"]
                    .as_str()
                    .map(str::to_string)
            })
            .collect();
        assert_eq!(texts, vec!["PRE", "EDITOR", "hello"]);
    }

    #[test]
    fn prompt_blocks_carry_editor_context_without_a_preamble() {
        // Later turns: the preamble is gone but editor context still rides along.
        let blocks = prompt_blocks(None, Some("EDITOR"), "hello");
        let texts: Vec<String> = blocks
            .iter()
            .filter_map(|b| {
                serde_json::to_value(b).unwrap()["text"]
                    .as_str()
                    .map(str::to_string)
            })
            .collect();
        assert_eq!(texts, vec!["EDITOR", "hello"]);
    }

    #[test]
    fn session_preamble_steers_to_mcp_and_reflects_local_io() {
        let with_mcp = session_preamble(Some("work"), true, false, false);
        assert!(with_mcp.contains("Notesmith MCP tools"));
        assert!(with_mcp.contains("do not attempt to run shell commands"));

        let with_io = session_preamble(Some("work"), true, true, false);
        assert!(with_io.contains("scoped filesystem and terminal access"));
    }

    #[test]
    fn session_preamble_names_the_vault_and_prefers_its_tools() {
        // Grounding fix (issue #259): the preamble must name the active vault
        // and steer the agent to prefer this vault's built-in tools over any
        // other MCP server, and not give up / cross vaults on an empty search.
        let p = session_preamble(Some("embed-test"), true, false, false);
        assert!(p.contains("`embed-test`"), "preamble names the vault: {p}");
        assert!(
            p.contains("only use a different MCP server if the user explicitly asks"),
            "preamble prefers built-in tools: {p}"
        );
        assert!(
            p.contains("before concluding that nothing exists"),
            "preamble discourages first-empty-result surrender: {p}"
        );

        // No vault name still produces a valid, generic preamble.
        let generic = session_preamble(None, true, false, false);
        assert!(generic.contains("this vault"));
    }

    #[test]
    fn session_preamble_asks_for_clickable_note_citations() {
        // Clickable note links: the agent must cite referenced notes as
        // `[[vault-relative path]]` wikilinks so the chat UI can open them.
        let p = session_preamble(Some("embed-test"), true, false, false);
        assert!(
            p.contains("cite it as a wikilink"),
            "preamble steers wikilink citations: {p}"
        );
        assert!(
            p.contains("[[work/Zero-downtime Postgres cutover.md]]"),
            "preamble shows a vault-relative wikilink example: {p}"
        );
    }

    #[test]
    fn session_preamble_adds_companion_memory_scope_guidance() {
        let p = session_preamble(Some("notes-method"), true, false, true);
        assert!(p.contains("memory_recall"), "mentions memory recall: {p}");
        assert!(
            p.contains("scope: vault:notes-method"),
            "defaults companion memory to the active vault scope: {p}"
        );
        assert!(
            p.contains("User-scoped facts are included automatically"),
            "explains user-scope inclusion: {p}"
        );
        assert!(
            p.contains("cross-project/global recall"),
            "explains when to omit or override scope: {p}"
        );
    }

    #[test]
    fn agent_message_chunk_maps_to_a_delta() {
        let update = update_from(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "hello" },
        }));
        assert_eq!(
            map_session_update(update),
            vec![AgentEvent::AgentMessageDelta {
                text: "hello".to_string()
            }]
        );
    }

    #[test]
    fn non_text_content_chunk_is_ignored() {
        let update = update_from(json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "image", "data": "AAAA", "mimeType": "image/png" },
        }));
        assert!(map_session_update(update).is_empty());
    }

    #[test]
    fn tool_call_maps_to_a_tool_call_event() {
        let update = update_from(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "toolu_1",
            "title": "Read",
            "rawInput": { "path": "note.md" },
        }));
        assert_eq!(
            map_session_update(update),
            vec![AgentEvent::ToolCall(ToolCall {
                id: Some("toolu_1".to_string()),
                name: "Read".to_string(),
                args: json!({ "path": "note.md" }),
            })]
        );
    }

    #[test]
    fn completed_tool_update_maps_to_a_tool_result() {
        let update = update_from(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "toolu_1",
            "status": "completed",
            "content": [
                { "type": "content", "content": { "type": "text", "text": "done" } }
            ],
        }));
        assert_eq!(
            map_session_update(update),
            vec![AgentEvent::ToolResult(ToolResult {
                id: Some("toolu_1".to_string()),
                content: "done".to_string(),
                is_error: false,
            })]
        );
    }

    #[test]
    fn failed_tool_update_sets_the_error_flag() {
        let update = update_from(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "toolu_1",
            "status": "failed",
        }));
        let events = map_session_update(update);
        assert_eq!(events.len(), 1);
        match &events[0] {
            AgentEvent::ToolResult(result) => assert!(result.is_error),
            other => panic!("expected a tool result, got {other:?}"),
        }
    }

    #[test]
    fn in_progress_tool_update_yields_no_event() {
        let update = update_from(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "toolu_1",
            "status": "in_progress",
        }));
        assert!(map_session_update(update).is_empty());
    }

    #[test]
    fn unknown_update_kinds_are_ignored() {
        let update = update_from(json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": { "type": "text", "text": "thinking" },
        }));
        assert!(map_session_update(update).is_empty());
    }

    fn option(id: &str, kind: &str) -> PermissionOption {
        serde_json::from_value(json!({ "optionId": id, "name": id, "kind": kind }))
            .expect("valid option")
    }

    fn selected_id(outcome: &RequestPermissionOutcome) -> Option<PermissionOptionId> {
        match outcome {
            RequestPermissionOutcome::Selected(selected) => Some(selected.option_id.clone()),
            _ => None,
        }
    }

    #[test]
    fn allow_outcome_selects_an_allow_option() {
        let options = vec![option("yes", "allow_once"), option("no", "reject_once")];
        let outcome = select_permission_option(&options, true, false);
        assert_eq!(
            selected_id(&outcome).map(|id| id.0.to_string()),
            Some("yes".to_string())
        );
    }

    #[test]
    fn deny_outcome_selects_a_reject_option() {
        let options = vec![option("yes", "allow_once"), option("no", "reject_once")];
        let outcome = select_permission_option(&options, false, false);
        assert_eq!(
            selected_id(&outcome).map(|id| id.0.to_string()),
            Some("no".to_string())
        );
    }

    #[test]
    fn option_selection_prefers_once_then_always() {
        let options = vec![option("a", "allow_always"), option("b", "allow_once")];
        let outcome = select_permission_option(&options, true, false);
        assert_eq!(
            selected_id(&outcome).map(|id| id.0.to_string()),
            Some("b".to_string())
        );
    }

    #[test]
    fn option_selection_prefers_always_when_remembering() {
        let options = vec![option("b", "allow_once"), option("a", "allow_always")];
        let outcome = select_permission_option(&options, true, true);
        assert_eq!(
            selected_id(&outcome).map(|id| id.0.to_string()),
            Some("a".to_string())
        );
    }

    #[test]
    fn option_selection_with_no_matching_option_is_cancelled() {
        let options = vec![option("yes", "allow_once")];
        let outcome = select_permission_option(&options, false, false);
        assert!(matches!(outcome, RequestPermissionOutcome::Cancelled));
    }

    fn permission_req(json: Value) -> RequestPermissionRequest {
        serde_json::from_value(json).expect("valid permission request")
    }

    #[test]
    fn permission_request_info_keys_on_the_tool_title() {
        let req = permission_req(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1", "title": "create_note", "kind": "edit" },
            "options": [],
        }));
        let info = permission_request_info(&req);
        assert_eq!(info.tool, "create_note");
        assert_eq!(info.kind.as_deref(), Some("edit"));
    }

    #[test]
    fn permission_request_info_falls_back_to_kind_then_placeholder() {
        let by_kind = permission_req(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1", "kind": "execute" },
            "options": [],
        }));
        assert_eq!(permission_request_info(&by_kind).tool, "execute");

        let placeholder = permission_req(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1" },
            "options": [],
        }));
        assert_eq!(permission_request_info(&placeholder).tool, "tool");
    }

    #[test]
    fn permission_request_info_extracts_a_diff_preview() {
        let req = permission_req(json!({
            "sessionId": "s",
            "toolCall": {
                "toolCallId": "t1",
                "title": "Write",
                "kind": "edit",
                "content": [
                    {
                        "type": "diff",
                        "path": "notes/todo.md",
                        "oldText": "old line",
                        "newText": "new line"
                    }
                ]
            },
            "options": [],
        }));
        let info = permission_request_info(&req);
        let diff = info.diff.expect("diff preview extracted");
        assert_eq!(diff.path, "notes/todo.md");
        assert_eq!(diff.old_text.as_deref(), Some("old line"));
        assert_eq!(diff.new_text, "new line");
    }

    #[test]
    fn permission_request_info_has_no_diff_without_a_diff_block() {
        let req = permission_req(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1", "title": "run", "kind": "execute" },
            "options": [],
        }));
        assert!(permission_request_info(&req).diff.is_none());
    }

    #[test]
    fn diff_preview_caps_oversized_new_text() {
        let huge = "x".repeat(DIFF_PREVIEW_CAP + 5_000);
        let req = permission_req(json!({
            "sessionId": "s",
            "toolCall": {
                "toolCallId": "t1",
                "title": "Write",
                "content": [
                    { "type": "diff", "path": "big.md", "newText": huge }
                ]
            },
            "options": [],
        }));
        let diff = permission_request_info(&req).diff.expect("diff preview");
        // Capped to the bound plus the short truncation marker — never the full
        // megabyte the agent supplied (ADR 0009).
        assert!(diff.new_text.chars().count() <= DIFF_PREVIEW_CAP + 32);
        assert!(diff.new_text.ends_with("… (truncated)"));
    }

    #[tokio::test]
    async fn with_granted_tools_auto_allows_seeded_tools() {
        // A session seeded with a persisted grant (issue #189) auto-allows that
        // tool without consulting the decider — even a deny-everything decider.
        let state = AcpSession::new("copilot", vec![])
            .with_granted_tools(vec!["Write".into()])
            .read_only(false)
            .starting_permissions();
        assert!(state.is_always("Write"));
        assert!(!state.is_always("create_note"));

        let req = permission_req(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1", "title": "Write" },
            "options": [
                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                { "optionId": "no", "name": "Reject", "kind": "reject_once" },
            ],
        }));
        let deny: Arc<dyn PermissionDecider> = Arc::new(FixedDecider(PermissionDecision::Deny));
        let (outcome, _) = answer_permission(&req, &state, &deny, false).await;
        assert_eq!(
            selected_id(&outcome).map(|id| id.0.to_string()),
            Some("yes".to_string())
        );
    }

    #[tokio::test]
    async fn saved_grants_do_not_count_in_a_read_only_session() {
        // Whichever is set first.
        for session in [
            AcpSession::new("copilot", vec![])
                .with_granted_tools(vec!["Write".into()])
                .read_only(true),
            AcpSession::new("copilot", vec![])
                .read_only(true)
                .with_granted_tools(vec!["Write".into()]),
        ] {
            assert!(!session.starting_permissions().is_always("Write"));
        }
    }

    #[tokio::test]
    async fn a_read_only_session_does_not_let_the_agent_save_a_grant() {
        let req = permission_req(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1", "title": "run" },
            "options": [
                { "optionId": "always", "name": "Always", "kind": "allow_always" },
                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                { "optionId": "no", "name": "Reject", "kind": "reject_once" },
            ],
        }));
        let state = PermissionState::new();
        let always: Arc<dyn PermissionDecider> =
            Arc::new(FixedDecider(PermissionDecision::AllowAlways));
        let deny: Arc<dyn PermissionDecider> = Arc::new(FixedDecider(PermissionDecision::Deny));
        // The second request is answered by what this session remembers.
        for decider in [&always, &deny] {
            let (outcome, _) = answer_permission(&req, &state, decider, true).await;
            assert_eq!(
                selected_id(&outcome).map(|id| id.0.to_string()),
                Some("yes".to_string())
            );
        }
    }

    #[tokio::test]
    async fn a_read_only_session_never_chooses_a_permanent_option() {
        let req = permission_req(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1", "title": "run" },
            "options": [
                { "optionId": "always", "name": "Always", "kind": "allow_always" },
                { "optionId": "no", "name": "Reject", "kind": "reject_once" },
            ],
        }));
        for decision in [
            PermissionDecision::AllowOnce,
            PermissionDecision::AllowAlways,
        ] {
            for (read_only, choice) in [(true, "no"), (false, "always")] {
                let state = PermissionState::new();
                let decider: Arc<dyn PermissionDecider> = Arc::new(FixedDecider(decision));
                let (outcome, refused) = answer_permission(&req, &state, &decider, read_only).await;
                let id = selected_id(&outcome).map(|id| id.0.to_string());
                assert_eq!(id.as_deref(), Some(choice));
                // The user allowed it, and learns why it does not happen.
                assert_eq!(refused.is_some_and(|why| why.contains("run")), read_only);
                assert!(!(read_only && state.is_always("run")));
            }
        }
        // Nothing to explain when the user refused.
        let deny: Arc<dyn PermissionDecider> = Arc::new(FixedDecider(PermissionDecision::Deny));
        let (_, refused) = answer_permission(&req, &PermissionState::new(), &deny, true).await;
        assert_eq!(refused, None);
    }

    #[tokio::test]
    async fn answer_permission_asks_about_everything_not_granted() {
        let req = permission_req(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1", "title": "list_notes" },
            "options": [
                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                { "optionId": "no", "name": "Reject", "kind": "reject_once" },
            ],
        }));
        let state = PermissionState::new();
        for (decision, expected) in [
            (PermissionDecision::Deny, "no"),
            (PermissionDecision::AllowOnce, "yes"),
        ] {
            let decider: Arc<dyn PermissionDecider> = Arc::new(FixedDecider(decision));
            let (outcome, _) = answer_permission(&req, &state, &decider, false).await;
            assert_eq!(
                selected_id(&outcome).map(|id| id.0.to_string()),
                Some(expected.to_string())
            );
        }
        assert!(!state.is_always("list_notes"));
    }

    #[tokio::test]
    async fn answer_permission_remembers_allow_always_per_tool() {
        let req = permission_req(json!({
            "sessionId": "s",
            "toolCall": { "toolCallId": "t1", "title": "create_note" },
            "options": [
                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                { "optionId": "always", "name": "Always", "kind": "allow_always" },
                { "optionId": "no", "name": "Reject", "kind": "reject_once" },
            ],
        }));
        let state = PermissionState::new();
        let decider: Arc<dyn PermissionDecider> =
            Arc::new(FixedDecider(PermissionDecision::AllowAlways));

        let (first, _) = answer_permission(&req, &state, &decider, false).await;
        assert_eq!(
            selected_id(&first).map(|id| id.0.to_string()),
            Some("always".to_string())
        );
        assert!(state.is_always("create_note"));

        // A later prompt for the same tool is allowed silently — the decider
        // (which here would still allow) is bypassed, and "once" is selected
        // because the grant is already recorded.
        let deny: Arc<dyn PermissionDecider> = Arc::new(FixedDecider(PermissionDecision::Deny));
        let (second, _) = answer_permission(&req, &state, &deny, false).await;
        assert_eq!(
            selected_id(&second).map(|id| id.0.to_string()),
            Some("yes".to_string())
        );
    }

    #[test]
    fn copilot_builds_acp_launch() {
        let session = AcpSession::copilot(None);
        assert_eq!(session.program, "copilot");
        assert_eq!(session.args, vec!["--acp".to_string()]);
    }

    #[test]
    fn copilot_honors_binary_override() {
        let session = AcpSession::copilot(Some("/opt/copilot"));
        assert_eq!(session.program, "/opt/copilot");
    }

    #[test]
    fn claude_code_launches_the_adapter_via_npx() {
        let session = AcpSession::claude_code(None);
        assert_eq!(session.program, "npx");
        assert_eq!(
            session.args,
            vec!["--yes".to_string(), CLAUDE_ACP_PACKAGE.to_string()]
        );
        assert!(session.setup_hint.is_some());
    }

    #[test]
    fn claude_code_binary_override_runs_directly() {
        let session = AcpSession::claude_code(Some("claude-code-acp"));
        assert_eq!(session.program, "claude-code-acp");
        assert!(session.args.is_empty());
    }

    #[test]
    fn codex_launches_the_default_adapter_binary() {
        let session = AcpSession::codex(None);
        assert_eq!(session.program, DEFAULT_CODEX_ACP_BIN);
        assert!(session.setup_hint.is_some());
    }

    #[test]
    fn codex_honors_binary_override() {
        let session = AcpSession::codex(Some("/opt/codex-acp"));
        assert_eq!(session.program, "/opt/codex-acp");
    }

    #[test]
    fn gemini_launches_with_experimental_acp() {
        let session = AcpSession::gemini(None);
        assert_eq!(session.program, "gemini");
        assert_eq!(session.args, vec!["--experimental-acp".to_string()]);
        assert!(session.setup_hint.is_some());
    }

    #[test]
    fn gemini_honors_binary_override() {
        let session = AcpSession::gemini(Some("/opt/gemini"));
        assert_eq!(session.program, "/opt/gemini");
        assert_eq!(session.args, vec!["--experimental-acp".to_string()]);
    }

    #[test]
    fn explain_appends_setup_hint_when_present() {
        let session = AcpSession::codex(None);
        let explained = session.explain(AgentError::Protocol("boom".to_string()));
        assert!(explained.to_string().contains("codex-acp"));
        assert!(explained.to_string().contains("boom"));
    }

    #[test]
    fn explain_is_a_noop_without_a_hint() {
        let session = AcpSession::new("x", Vec::new());
        let explained = session.explain(AgentError::Protocol("boom".to_string()));
        assert_eq!(explained.to_string(), "agent protocol error: boom");
    }

    #[test]
    fn with_mcp_derives_scope_from_binding() {
        let read_only = AcpSession::new("x", Vec::new())
            .with_mcp(McpBinding::http("notesmith", "http://x/mcp-ro/work"));
        assert!(read_only.read_only);

        let read_write = AcpSession::new("x", Vec::new())
            .with_mcp(McpBinding::http("notesmith", "http://x/mcp/work"));
        assert!(!read_write.read_only);

        let local = AcpSession::new("x", Vec::new()).with_mcp(McpBinding::local_bridge(
            "notesmith",
            "work",
            true,
        ));
        assert!(local.read_only);
    }

    #[test]
    fn absolute_cwd_is_always_absolute() {
        let session = AcpSession::new("x", Vec::new()).in_dir(Some(PathBuf::from(".")));
        assert!(PathBuf::from(session.absolute_cwd()).is_absolute());
    }

    #[test]
    fn with_env_stores_environment_variables() {
        let session = AcpSession::new("x", Vec::new()).with_env(vec![
            ("FOO".to_string(), "bar".to_string()),
            ("BAZ".to_string(), "qux".to_string()),
        ]);
        assert_eq!(
            session.env,
            vec![
                ("FOO".to_string(), "bar".to_string()),
                ("BAZ".to_string(), "qux".to_string()),
            ]
        );
    }

    #[test]
    fn with_env_defaults_to_empty() {
        let session = AcpSession::new("x", Vec::new());
        assert!(session.env.is_empty());
    }
}
