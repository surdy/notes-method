//! Integration tests for [`AcpSession`] against a fake ACP agent.
//!
//! ACP (Agent Client Protocol) is JSON-RPC 2.0 over newline-delimited JSON on a
//! child process's stdio. These tests drive a small Python "agent" that speaks
//! just enough of the protocol — `initialize`, `session/new`, `session/prompt`
//! with streamed `session/update` notifications, and a `session/request_permission`
//! callback — so the spawn → handshake → prompt → stream → terminal pipeline is
//! exercised end-to-end without depending on a real agent binary.

use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use notesmith_agent::{
    AcpSession, AgentDiagnosticsLog, AgentError, AgentEvent, AgentSession, DiagKind, EditorContext,
    McpBinding, PermissionDecider, PermissionDecision, PermissionRequest, ServerApproval,
    VaultSummary,
};
use serde_json::json;

/// A fake ACP agent. Reads newline-delimited JSON-RPC requests on stdin and:
/// - answers `initialize` and `session/new` (returning `sessionId`),
/// - on `session/prompt`, streams an `agent_message_chunk` then answers with a
///   `stopReason`. When the prompt text contains `PERMISSION`, it first issues a
///   `session/request_permission` request and echoes the chosen optionId back as
///   an assistant chunk so the test can assert the scope decision.
const FAKE_AGENT: &str = r#"
import sys, json

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

pending = {}
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "fake-session"}})
    elif method == "session/prompt":
        text = msg["params"]["prompt"][-1]["text"]
        if "PERMISSION" in text:
            # Ask the client to approve; reuse a fixed request id (100). The
            # shape mirrors a real ACP `session/request_permission` request
            # (sessionId + toolCall + named options), which the typed client
            # must deserialize before it can answer.
            send({
                "jsonrpc": "2.0", "id": 100, "method": "session/request_permission",
                "params": {
                    "sessionId": "fake-session",
                    "toolCall": {"toolCallId": "perm-1", "title": "create_note"},
                    "options": [
                        {"optionId": "yes", "name": "Allow", "kind": "allow_once"},
                        {"optionId": "always", "name": "Always", "kind": "allow_always"},
                        {"optionId": "no", "name": "Reject", "kind": "reject_once"},
                    ],
                },
            })
            pending[100] = mid
            continue
        send({
            "jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "fake-session", "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "ACK:" + text},
            }},
        })
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
    elif mid in pending and "result" in msg:
        # Response to our permission request: echo the chosen option, then finish.
        prompt_id = pending.pop(mid)
        choice = msg["result"]["outcome"].get("optionId", "cancelled")
        send({
            "jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "fake-session", "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "CHOICE:" + choice},
            }},
        })
        send({"jsonrpc": "2.0", "id": prompt_id, "result": {"stopReason": "end_turn"}})
"#;

fn fake_agent_session(read_only: bool) -> AcpSession {
    let session = AcpSession::new(
        "python3",
        vec!["-u".to_string(), "-c".to_string(), FAKE_AGENT.to_string()],
    );
    session.read_only(read_only)
}

/// A decider that always returns a fixed decision, standing in for the desktop
/// chat UI's permission prompt (Phase 8).
struct FixedDecider(PermissionDecision);
impl PermissionDecider for FixedDecider {
    fn decide(&self, _request: PermissionRequest) -> BoxFuture<'static, PermissionDecision> {
        let decision = self.0;
        Box::pin(async move { decision })
    }
}

fn fake_agent_session_with_decider(read_only: bool, decision: PermissionDecision) -> AcpSession {
    fake_agent_session(read_only).with_permission_decider(Arc::new(FixedDecider(decision)))
}

async fn drain_until_done(session: &mut AcpSession) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    while let Some(event) = session.next_event().await {
        let done = matches!(event, AgentEvent::Done { .. } | AgentEvent::Error { .. });
        events.push(event);
        if done {
            break;
        }
    }
    events
}

#[tokio::test]
async fn handshake_then_prompt_streams_a_delta_and_done() {
    let mut session = fake_agent_session(true);
    session.send("hello").await.expect("send prompt");

    let events = drain_until_done(&mut session).await;
    assert_eq!(
        events,
        vec![
            AgentEvent::AgentMessageDelta {
                text: "ACK:hello".to_string()
            },
            AgentEvent::Done { result: None },
        ]
    );
}

#[tokio::test]
async fn acp_session_is_multi_turn_on_one_session_id() {
    let mut session = fake_agent_session(true);

    session.send("first").await.expect("first send");
    let first = drain_until_done(&mut session).await;
    assert!(first.contains(&AgentEvent::AgentMessageDelta {
        text: "ACK:first".to_string()
    }));

    // A second prompt reuses the same session (no re-handshake) and completes.
    session.send("second").await.expect("second send");
    let second = drain_until_done(&mut session).await;
    assert!(second.contains(&AgentEvent::AgentMessageDelta {
        text: "ACK:second".to_string()
    }));
    assert!(second.contains(&AgentEvent::Done { result: None }));
}

#[tokio::test]
async fn read_write_with_allow_decider_approves_a_write() {
    // A read-write session prompts per write; an "allow once" decision lets the
    // write through (CHOICE:yes).
    let mut session = fake_agent_session_with_decider(false, PermissionDecision::AllowOnce);
    session.send("please PERMISSION").await.expect("send");

    let events = drain_until_done(&mut session).await;
    assert!(events.contains(&AgentEvent::AgentMessageDelta {
        text: "CHOICE:yes".to_string()
    }));
}

#[tokio::test]
async fn read_write_denies_writes_without_an_explicit_grant() {
    // The default decider denies, so a read-write write is refused until the
    // user explicitly approves it (CHOICE:no).
    let mut session = fake_agent_session(false);
    session.send("please PERMISSION").await.expect("send");

    let events = drain_until_done(&mut session).await;
    assert!(events.contains(&AgentEvent::AgentMessageDelta {
        text: "CHOICE:no".to_string()
    }));
}

#[tokio::test]
async fn a_read_only_session_asks_as_well() {
    // Without somebody to ask, as in a job, everything is refused.
    for (mut session, choice) in [
        (fake_agent_session(true), "CHOICE:no"),
        (
            fake_agent_session_with_decider(true, PermissionDecision::Deny),
            "CHOICE:no",
        ),
        (
            fake_agent_session_with_decider(true, PermissionDecision::AllowOnce),
            "CHOICE:yes",
        ),
        // The agent does not get to save it.
        (
            fake_agent_session_with_decider(true, PermissionDecision::AllowAlways),
            "CHOICE:yes",
        ),
        // A saved grant answers only in a session that may write.
        (
            fake_agent_session(true).with_granted_tools(vec!["create_note".into()]),
            "CHOICE:no",
        ),
        (
            fake_agent_session(false).with_granted_tools(vec!["create_note".into()]),
            "CHOICE:yes",
        ),
    ] {
        session.send("please PERMISSION").await.expect("send");
        let events = drain_until_done(&mut session).await;
        assert!(
            events.contains(&AgentEvent::AgentMessageDelta {
                text: choice.to_string()
            }),
            "expected {choice}, got {events:?}"
        );
    }
}

/// A fake agent that tells how it was started and what the session was opened with.
const SETUP_AGENT: &str = r#"
import sys, json

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

opened = None
for line in sys.stdin:
    msg = json.loads(line)
    method, mid = msg.get("method"), msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "protocolVersion": 1,
            "agentCapabilities": {"loadSession": True, "mcpCapabilities": {"http": True}},
        }})
    elif method in ("session/new", "session/load"):
        opened = {"method": method, "args": sys.argv[1:], "meta": msg["params"].get("_meta"),
                  "servers": [server["name"] for server in msg["params"]["mcpServers"]]}
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "fake-session"}})
    elif method == "session/prompt":
        send({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": "fake-session", "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": json.dumps(opened)},
            }}})
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
"#;

#[tokio::test]
async fn an_agent_is_told_that_it_may_read_the_vault_when_it_starts() {
    let args = ["-u", "-c", SETUP_AGENT].map(String::from).to_vec();
    for resume in [None, Some("earlier".to_string())] {
        for approval in [ServerApproval::AllowToolFlag, ServerApproval::ClaudeOptions] {
            let mut session = AcpSession::new("python3", args.clone())
                .with_server_approval(approval)
                .with_mcp(McpBinding::daemon_http("http://127.0.0.1:1", "work", true))
                .with_extra_mcp(vec![McpBinding::http(
                    "other",
                    "http://127.0.0.1:1/mcp-ro/x",
                )])
                .resume_from(resume.clone());
            session.send("hello").await.expect("send");
            let opened = echoed_prompt(&mut session).await;
            let opened: serde_json::Value = serde_json::from_str(&opened).unwrap();

            let method = resume.as_ref().map_or("session/new", |_| "session/load");
            assert_eq!(opened["method"], method);
            let own = opened["servers"][0].as_str().unwrap();
            assert!(
                own.starts_with("notesmith-") && own != "notesmith-work",
                "{own}"
            );
            assert_eq!(opened["servers"][1], "other");
            let (flag, meta) = match approval {
                ServerApproval::AllowToolFlag => (vec![format!("--allow-tool={own}")], None),
                _ => (vec![], Some(vec![format!("mcp__{own}")])),
            };
            assert_eq!(opened["args"], serde_json::json!(flag));
            let allowed = &opened["meta"]["claudeCode"]["options"]["allowedTools"];
            assert_eq!(*allowed, serde_json::json!(meta));
        }
    }
}

/// A fake agent that echoes the *full* prompt back — the joined text of every
/// content block — as an assistant chunk, so a test can assert exactly what
/// context the client injected into each turn.
const ECHO_PROMPT_AGENT: &str = r#"
import sys, json

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "fake-session"}})
    elif method == "session/prompt":
        joined = "\u0000".join(b.get("text", "") for b in msg["params"]["prompt"])
        send({
            "jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "fake-session", "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": joined},
            }},
        })
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
"#;

fn echo_prompt_session() -> AcpSession {
    AcpSession::new(
        "python3",
        vec![
            "-u".to_string(),
            "-c".to_string(),
            ECHO_PROMPT_AGENT.to_string(),
        ],
    )
}

/// Drain to `Done` and return the single echoed prompt (joined block texts).
async fn echoed_prompt(session: &mut AcpSession) -> String {
    drain_until_done(session)
        .await
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::AgentMessageDelta { text } => Some(text),
            _ => None,
        })
        .expect("the echo agent emits one delta per turn")
}

#[tokio::test]
async fn first_turn_injects_preamble_with_skill_and_summary() {
    let mut session = echo_prompt_session()
        .with_skill(Some("Always tag meeting notes with #meeting.".to_string()))
        .with_vault_summary(VaultSummary {
            name: "Research".to_string(),
            note_count: 87,
            top_tags: vec!["#idea".to_string()],
            top_folders: vec!["daily/".to_string()],
        });

    session.send("hello there").await.expect("send");
    let prompt = echoed_prompt(&mut session).await;

    // Preamble carries the bounded vault summary and the skill body, ahead of
    // the user's message (which is the final block).
    assert!(prompt.contains("Vault \"Research\": 87 notes."));
    assert!(prompt.contains("Always tag meeting notes with #meeting."));
    assert!(prompt.contains(".notesmith/skill.md"));
    assert!(prompt.ends_with("hello there"));
}

#[tokio::test]
async fn preamble_is_sent_once_and_editor_context_rides_each_turn() {
    let mut session = echo_prompt_session().with_skill(Some("SKILLDOC".to_string()));

    // Turn 1: preamble + editor context + message.
    session
        .send_with_context(
            "first",
            EditorContext {
                active_path: Some("projects/acp.md".to_string()),
                active_title: Some("ACP".to_string()),
                ..Default::default()
            },
        )
        .await
        .expect("send 1");
    let first = echoed_prompt(&mut session).await;
    assert!(first.contains("SKILLDOC"), "turn 1 carries the preamble");
    assert!(
        first.contains("Active note: ACP (projects/acp.md)"),
        "turn 1 carries editor context"
    );
    assert!(first.ends_with("first"));

    // Turn 2: no preamble (sent once), no editor context this time.
    session.send("second").await.expect("send 2");
    let second = echoed_prompt(&mut session).await;
    assert!(
        !second.contains("SKILLDOC"),
        "the preamble is injected only on the first turn"
    );
    assert!(
        !second.contains("Active note"),
        "absent editor state degrades to no context block"
    );
    assert!(second.ends_with("second"));
}

/// A fake agent that, on every prompt, issues an `fs/write_text_file` request
/// back to the client and reports whether the client answered with a result or
/// an error. It exercises the break-glass local-I/O wiring end-to-end (the
/// capability advertisement plus the registered fs handler).
const BREAK_GLASS_AGENT: &str = r#"
import sys, json

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

pending = {}
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "fake-session"}})
    elif method == "session/prompt":
        send({
            "jsonrpc": "2.0", "id": 200, "method": "fs/write_text_file",
            "params": {
                "sessionId": "fake-session",
                "path": "bg.md",
                "content": "hi from agent",
            },
        })
        pending[200] = mid
    elif mid in pending:
        prompt_id = pending.pop(mid)
        note = "WROTE:ok" if "result" in msg else "WROTE:err"
        send({
            "jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "fake-session", "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": note},
            }},
        })
        send({"jsonrpc": "2.0", "id": prompt_id, "result": {"stopReason": "end_turn"}})
"#;

fn break_glass_session(dir: &std::path::Path) -> AcpSession {
    AcpSession::new(
        "python3",
        vec![
            "-u".to_string(),
            "-c".to_string(),
            BREAK_GLASS_AGENT.to_string(),
        ],
    )
    .in_dir(Some(dir.to_path_buf()))
    .read_only(false)
}

#[tokio::test]
async fn break_glass_on_lets_the_agent_write_within_the_vault() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = break_glass_session(dir.path()).with_local_io(true);
    session.send("write a note").await.expect("send");

    let events = drain_until_done(&mut session).await;
    assert!(
        events.contains(&AgentEvent::AgentMessageDelta {
            text: "WROTE:ok".to_string()
        }),
        "expected the write to succeed, got {events:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("bg.md")).unwrap(),
        "hi from agent"
    );
}

#[tokio::test]
async fn break_glass_off_refuses_agent_writes() {
    let dir = tempfile::tempdir().unwrap();
    // local_io defaults off: the fs handler reports method-not-found.
    let mut session = break_glass_session(dir.path());
    session.send("write a note").await.expect("send");

    let events = drain_until_done(&mut session).await;
    assert!(
        events.contains(&AgentEvent::AgentMessageDelta {
            text: "WROTE:err".to_string()
        }),
        "expected the write to be refused, got {events:?}"
    );
    assert!(!dir.path().join("bg.md").exists());
}

/// A fake agent that advertises a `model` config option on `session/new` and,
/// when the client applies a selection via `session/set_config_option`, echoes
/// the chosen value back so a test can assert the selection round-tripped.
const MODEL_AGENT: &str = r#"
import sys, json

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "sessionId": "fake-session",
            "configOptions": [{
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "gpt-5",
                "options": [
                    {"value": "gpt-5", "name": "GPT-5"},
                    {"value": "sonnet", "name": "Sonnet"},
                ],
            }],
        }})
    elif method == "session/set_config_option":
        # Confirm the change and report the new configOptions current value.
        chosen = msg["params"]["value"]
        send({"jsonrpc": "2.0", "id": mid, "result": {"configOptions": [{
            "id": "model", "name": "Model", "category": "model",
            "type": "select", "currentValue": chosen,
            "options": [
                {"value": "gpt-5", "name": "GPT-5"},
                {"value": "sonnet", "name": "Sonnet"},
            ],
        }]}})
        send({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": "fake-session", "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "MODEL:" + chosen},
            }}})
    elif method == "session/prompt":
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
"#;

fn model_agent_session() -> AcpSession {
    AcpSession::new(
        "python3",
        vec!["-u".to_string(), "-c".to_string(), MODEL_AGENT.to_string()],
    )
}

#[tokio::test]
async fn model_picker_is_parsed_from_config_options() {
    let mut session = model_agent_session();
    // Selecting starts the session, after which the picker is available.
    session.select_model("sonnet").await.expect("select model");

    let picker = session
        .model_picker()
        .expect("agent advertised a model picker");
    assert_eq!(picker.current(), "gpt-5");
    let ids: Vec<&str> = picker.options().iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, vec!["gpt-5", "sonnet"]);
}

#[tokio::test]
async fn selecting_a_model_round_trips_to_the_agent() {
    let mut session = model_agent_session();
    session
        .select_model("sonnet")
        .await
        .expect("select succeeds");
    // A follow-up prompt gives the drain a terminating `Done`; the model
    // confirmation chunk emitted by the set arrives ahead of it.
    session.send("ping").await.expect("ping");

    let events = drain_until_done(&mut session).await;
    assert!(
        events.contains(&AgentEvent::AgentMessageDelta {
            text: "MODEL:sonnet".to_string()
        }),
        "the agent should confirm the applied model, got {events:?}"
    );
}

#[tokio::test]
async fn selecting_an_unknown_model_is_rejected_locally() {
    let mut session = model_agent_session();
    // The picker has no such option, so the client rejects without asking.
    let result = session.select_model("does-not-exist").await;
    assert!(result.is_err());
}

#[tokio::test]
async fn no_picker_when_the_agent_advertises_no_models() {
    // The default fake agent advertises neither configOptions nor modes.
    let mut session = fake_agent_session(true);
    session.send("hello").await.expect("send");
    let _ = drain_until_done(&mut session).await;
    assert!(session.model_picker().is_none());
}

#[tokio::test]
async fn missing_binary_is_a_clean_error_not_a_panic() {
    let mut session = AcpSession::new("notesmith-acp-does-not-exist", vec!["--acp".to_string()]);
    assert!(session.send("hi").await.is_err());
}

#[tokio::test]
async fn missing_codex_adapter_error_includes_setup_hint() {
    // The default `codex-acp` adapter is not installed in CI; the failure must
    // be a clean error carrying actionable setup guidance, not a panic.
    let mut session = AcpSession::codex(Some("notesmith-codex-acp-missing"));
    let error = session
        .send("hi")
        .await
        .expect_err("missing adapter errors");
    assert!(
        error.to_string().contains("codex-acp"),
        "error should mention the adapter: {error}"
    );
}

/// A fake agent that interleaves malformed output with a well-formed turn:
/// a non-JSON line, an unknown `sessionUpdate` kind, and an
/// `agent_message_chunk` carrying non-text content — none of which should panic
/// the client (ADR 0009). After the noise it streams a real text delta and ends
/// the turn normally, so the session must still degrade to a valid result.
const MALFORMED_AGENT: &str = r#"
import sys, json

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def raw(line):
    sys.stdout.write(line + "\n")
    sys.stdout.flush()

def update(u):
    send({"jsonrpc": "2.0", "method": "session/update",
          "params": {"sessionId": "fake-session", "update": u}})

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "fake-session"}})
    elif method == "session/prompt":
        raw("this is not json at all <<garbage>>")
        update({"sessionUpdate": "totally_unknown_kind", "blah": 1})
        update({"sessionUpdate": "agent_message_chunk",
                "content": {"type": "image", "data": "AAAA", "mimeType": "image/png"}})
        update({"sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "RECOVERED"}})
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
"#;

#[tokio::test]
async fn malformed_agent_output_degrades_without_panicking() {
    let mut session = AcpSession::new(
        "python3",
        vec![
            "-u".to_string(),
            "-c".to_string(),
            MALFORMED_AGENT.to_string(),
        ],
    );
    session.send("hello").await.expect("send prompt");

    // The garbage line, the unknown update kind, and the non-text chunk are all
    // ignored; the session still recovers to the real text delta and a clean
    // turn end without panicking or hanging.
    let events = drain_until_done(&mut session).await;
    assert!(
        events.contains(&AgentEvent::AgentMessageDelta {
            text: "RECOVERED".to_string()
        }),
        "expected the recovered delta, got {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Done { .. } | AgentEvent::Error { .. })),
        "session should reach a terminal event, got {events:?}"
    );
}

/// End-to-end smoke test against a real `copilot --acp` process.
///
/// Ignored by default: it requires the GitHub Copilot CLI to be installed and
/// authenticated, and it makes a network round-trip. Run on demand with:
///
/// ```text
/// cargo test -p notesmith-agent --test acp_session -- --ignored real_copilot
/// ```
#[tokio::test]
#[ignore = "requires an installed, authenticated `copilot` CLI and network access"]
async fn real_copilot_round_trips_a_turn() {
    let mut session = AcpSession::copilot(None);
    session
        .send("Reply with exactly the word: pong")
        .await
        .expect("copilot handshake + prompt");

    let mut saw_delta = false;
    let mut saw_terminal = false;
    while let Some(event) = session.next_event().await {
        match event {
            AgentEvent::AgentMessageDelta { .. } => saw_delta = true,
            AgentEvent::Done { .. } => {
                saw_terminal = true;
                break;
            }
            AgentEvent::Error { message } => panic!("copilot turn errored: {message}"),
            _ => {}
        }
    }
    assert!(saw_delta, "expected at least one assistant delta");
    assert!(saw_terminal, "expected a clean turn end");
}

// ---------------------------------------------------------------------------
// Diagnostics log (issue #192): the driver records a "wire-ish" log at our ACP
// mediation boundary (prompts, emitted events, permission/fs calls) when the
// log's verbose toggle is on, and always records errors.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn verbose_diagnostics_log_captures_wire_traffic() {
    let log = std::sync::Arc::new(AgentDiagnosticsLog::new());
    log.set_verbose(true);
    let mut session = fake_agent_session(true).with_diagnostics(log.clone());

    session.send("hello").await.expect("send prompt");
    let _ = drain_until_done(&mut session).await;

    let snapshot = log.snapshot();
    let wire: Vec<_> = snapshot
        .iter()
        .filter(|e| e.kind == DiagKind::Wire)
        .collect();
    assert!(
        !wire.is_empty(),
        "expected at least one wire entry, got {snapshot:?}"
    );
    // The outgoing prompt and the streamed assistant delta are both recorded.
    assert!(
        wire.iter().any(|e| e.summary.starts_with("prompt →")),
        "expected an outgoing prompt entry: {wire:?}"
    );
    assert!(
        wire.iter()
            .any(|e| e.summary.contains("agent_message_delta")),
        "expected an emitted-event entry: {wire:?}"
    );
}

#[tokio::test]
async fn diagnostics_log_drops_wire_when_not_verbose() {
    let log = std::sync::Arc::new(AgentDiagnosticsLog::new());
    // Verbose left off: wire traffic must not be recorded.
    let mut session = fake_agent_session(true).with_diagnostics(log.clone());

    session.send("hello").await.expect("send prompt");
    let _ = drain_until_done(&mut session).await;

    assert!(
        log.snapshot().iter().all(|e| e.kind != DiagKind::Wire),
        "no wire entries expected when verbose is off"
    );
}

#[tokio::test]
async fn diagnostics_log_captures_handshake_errors() {
    let log = std::sync::Arc::new(AgentDiagnosticsLog::new());
    // A missing binary fails to spawn the transport; the error must be recorded
    // even though verbose is off (errors are always kept).
    let mut session = AcpSession::new("notesmith-acp-does-not-exist", vec!["--acp".to_string()])
        .with_diagnostics(log.clone());

    assert!(session.send("hi").await.is_err());

    let snapshot = log.snapshot();
    assert!(
        snapshot.iter().any(|e| e.kind == DiagKind::Error),
        "expected an error entry, got {snapshot:?}"
    );
}

/// A fake agent that advertises the `loadSession` capability and, on
/// `session/load`, replays one history `session/update` chunk before answering
/// — mirroring how a real agent (Copilot/Claude/Codex) streams prior turns when
/// resuming a disk-backed session (#262). `session/new` returns a distinct
/// sessionId so a test can tell resume apart from a fresh session; a plain
/// `session/prompt` streams an `ACK:` chunk then finishes.
const RESUME_AGENT: &str = r#"
import sys, json

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def update(sid, text):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {
        "sessionId": sid, "update": {
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": text},
        }}})

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "protocolVersion": 1,
            "agentCapabilities": {"loadSession": True},
        }})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "new-session"}})
    elif method == "session/load":
        sid = msg["params"]["sessionId"]
        # Replay prior history BEFORE resolving the load, as a real agent does.
        update(sid, "HISTORY:old-turn")
        send({"jsonrpc": "2.0", "id": mid, "result": {}})
    elif method == "session/prompt":
        sid = msg["params"]["sessionId"]
        text = msg["params"]["prompt"][-1]["text"]
        update(sid, "ACK:" + text)
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
"#;

fn resume_agent_session() -> AcpSession {
    AcpSession::new(
        "python3",
        vec!["-u".to_string(), "-c".to_string(), RESUME_AGENT.to_string()],
    )
}

#[tokio::test]
async fn resume_loads_prior_session_and_drops_replayed_history() {
    let mut session = resume_agent_session().resume_from(Some("existing-session".to_string()));
    session.send("hi again").await.expect("send prompt");

    let events = drain_until_done(&mut session).await;

    // The resumed sessionId is used verbatim (not the `session/new` id)...
    assert_eq!(
        session.agent_session_id().as_deref(),
        Some("existing-session"),
        "resume should adopt the supplied sessionId via session/load"
    );
    // ...the history replay burst is suppressed (Notesmith renders its own
    // transcript), and only the live turn's delta is forwarded.
    assert_eq!(
        events,
        vec![
            AgentEvent::AgentMessageDelta {
                text: "ACK:hi again".to_string()
            },
            AgentEvent::Done { result: None },
        ],
        "replayed history must not be forwarded, got {events:?}"
    );
}

#[tokio::test]
async fn resume_falls_back_to_new_session_when_load_unsupported() {
    // The default fake agent advertises no `loadSession` capability, so a resume
    // request must transparently fall back to `session/new`.
    let mut session = fake_agent_session(true).resume_from(Some("stale-id".to_string()));
    session.send("hello").await.expect("send prompt");

    let events = drain_until_done(&mut session).await;
    assert_eq!(
        session.agent_session_id().as_deref(),
        Some("fake-session"),
        "unsupported resume should fall back to a fresh session/new"
    );
    assert_eq!(
        events,
        vec![
            AgentEvent::AgentMessageDelta {
                text: "ACK:hello".to_string()
            },
            AgentEvent::Done { result: None },
        ]
    );
}

#[tokio::test]
async fn agent_session_id_is_exposed_after_a_fresh_session() {
    let mut session = resume_agent_session();
    session.start().await.expect("handshake");
    assert_eq!(
        session.agent_session_id().as_deref(),
        Some("new-session"),
        "a fresh session should expose the agent's new sessionId for later resume"
    );
}

/// A session that the agent does not know any more gives a new one, but not one that it could
/// not load because a request was refused: the caller would save the new id over the old one.
#[tokio::test]
async fn a_refused_load_does_not_start_a_new_session() {
    let ask = r#"send({"jsonrpc": "2.0", "id": "q", "method": "session/request_permission",
            "params": {"sessionId": sid, "toolCall": {"toolCallId": "t", "title": "Read"},
            "options": [{"optionId": "no", "name": "No", "kind": "reject_once"}]}})
        sys.stdin.readline()"#;
    let fail = r#"send({"jsonrpc": "2.0", "id": mid, "error": {"code": -1, "message": "no"}})"#;
    let loaded = r#"send({"jsonrpc": "2.0", "id": mid, "result": {}})"#;
    assert_eq!(RESUME_AGENT.matches(loaded).count(), 1);
    for refused in [true, false] {
        let answer = if refused {
            format!("{ask}\n        {fail}")
        } else {
            fail.to_string()
        };
        let agent = RESUME_AGENT.replace(loaded, &answer);
        let args = ["-u", "-c", agent.as_str()].map(String::from);
        let mut session = AcpSession::new("python3", args.to_vec())
            .with_permission_decider(Arc::new(FixedDecider(PermissionDecision::Deny)))
            .resume_from(Some("saved".to_string()));
        let started = session.start().await;
        if refused {
            let error = started.expect_err("refused").to_string();
            assert!(error.contains("was refused"), "{error}");
            assert_eq!(session.agent_session_id(), None);
        } else {
            started.expect("a new session");
            assert_eq!(session.agent_session_id().as_deref(), Some("new-session"));
        }
    }
}

/// Writes each request that starts something into the file, as it came in. It knows the session
/// `known` and no other.
const RECORDING_AGENT: &str = r#"
import sys, json
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method not in ("initialize", "session/new", "session/load"):
        continue
    with open(sys.argv[1], "a") as log:
        log.write(line)
    answer = {"jsonrpc": "2.0", "id": msg["id"]}
    if method == "initialize":
        answer["result"] = {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}}
    elif method == "session/new":
        answer["result"] = {"sessionId": "new"}
    elif msg["params"]["sessionId"] == "known":
        answer["result"] = {}
    else:
        answer["error"] = {"code": -32602, "message": "unknown session"}
    print(json.dumps(answer), flush=True)
"#;

/// The requests of a Claude session in a vault with a `CLAUDE.md`, as the agent gets them.
async fn recorded_start(read_only: bool, resume: Option<&str>) -> Vec<serde_json::Value> {
    let vault = tempfile::tempdir().unwrap();
    std::fs::write(vault.path().join("CLAUDE.md"), "Be brief.").unwrap();
    let logs = tempfile::tempdir().unwrap();
    let log = logs.path().join("log");
    let args = ["-u", "-c", RECORDING_AGENT, log.to_str().unwrap()].map(String::from);
    let mut session = AcpSession::new("python3", args.to_vec())
        .for_agent("claude")
        .in_dir(Some(vault.path().to_path_buf()))
        .with_local_io(true)
        .read_only(read_only)
        .resume_from(resume.map(String::from));
    session.start().await.unwrap();
    let log = std::fs::read_to_string(log).unwrap();
    log.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[tokio::test]
async fn a_read_only_claude_session_leaves_out_the_settings_of_the_vault_however_it_starts() {
    for (resume, methods) in [
        (None, &["session/new"][..]),
        (Some("known"), &["session/load"]),
        (Some("gone"), &["session/load", "session/new"]),
    ] {
        for read_only in [true, false] {
            let requests = recorded_start(read_only, resume).await;
            // The adapter would take the rules in the vault for these two.
            let offered = &requests[0]["params"]["clientCapabilities"];
            assert_eq!(offered["fs"]["writeTextFile"], !read_only);
            assert_eq!(offered["terminal"], !read_only);
            let starts = &requests[1..];
            let names: Vec<_> = starts.iter().map(|r| r["method"].as_str()).collect();
            assert_eq!(names, methods.iter().map(|m| Some(*m)).collect::<Vec<_>>());
            for request in starts {
                let meta = &request["params"]["_meta"];
                let sources = &meta["claudeCode"]["options"]["settingSources"];
                let text = meta["systemPrompt"]["append"].as_str();
                if read_only {
                    assert_eq!(*sources, serde_json::json!(["user"]), "{request}");
                    assert!(text.unwrap().contains("Be brief."), "{request}");
                } else {
                    assert!(meta.is_null(), "{request}");
                }
            }
        }
    }
}

/// Writes each request into the file, as it came in, except for the first two. It answers
/// `session/new` and `session/load` with the JSON of the second argument. A message `go X`
/// gives the update X, then asks with the options of the third argument, then ends the turn.
const MODES_AGENT: &str = r#"
import sys, json
def send(**obj):
    print(json.dumps({"jsonrpc": "2.0", **obj}), flush=True)
state = json.loads(sys.argv[2])
for line in sys.stdin:
    msg = json.loads(line)
    method, mid = msg.get("method"), msg.get("id")
    if method == "initialize":
        send(id=mid, result={"protocolVersion": 1, "agentCapabilities": {"loadSession": True}})
        continue
    if method in ("session/new", "session/load"):
        send(id=mid, result={"sessionId": "s", **state})
        continue
    with open(sys.argv[1], "a") as log:
        log.write(line)
    if method == "session/prompt":
        text = msg["params"]["prompt"][-1]["text"]
        if text.startswith("go "):
            send(method="session/update", params={"sessionId": "s", "update": json.loads(text[3:])})
            send(id="q", method="session/request_permission", params={"sessionId": "s",
                "toolCall": {"toolCallId": "t", "title": "Ready"}, "options": json.loads(sys.argv[3])})
            answer = sys.stdin.readline()
            with open(sys.argv[1], "a") as log:
                log.write(answer)
        send(id=mid, result={"stopReason": "end_turn"})
    elif method:
        send(id=mid, result={"configOptions": []})
"#;

/// What `claude-code-acp` 0.16.2 and Copilot 1.0.129 report, in short.
fn claude_state() -> serde_json::Value {
    let modes = ["default", "acceptEdits", "plan", "bypassPermissions"];
    let modes: Vec<_> = modes.map(|id| json!({"id": id, "name": id})).into();
    json!({
        "modes": {"currentModeId": "default", "availableModes": modes},
        "models": {"currentModelId": "default", "availableModels": [
            {"modelId": "default", "name": "Default"}, {"modelId": "opus", "name": "Opus"}]}
    })
}

fn copilot_state(mode: &str, allow_all: &str) -> serde_json::Value {
    let id = |mode: &str| format!("https://agentclientprotocol.com/protocol/session-modes#{mode}");
    let select = |id: &str, category: &str, current: &str| {
        json!({"type": "select", "id": id, "name": id, "category": category,
            "currentValue": current, "options": [{"value": current, "name": current}]})
    };
    json!({
        "modes": {"currentModeId": id(mode), "availableModes": [
            {"id": id("agent"), "name": "Agent"}, {"id": id("autopilot"), "name": "Autopilot"}]},
        "models": {"currentModelId": "gpt", "availableModels": [{"modelId": "gpt", "name": "GPT"}]},
        "configOptions": [
            select("mode", "mode", &id(mode)),
            select("model", "model", "gpt"),
            select("allow_all", "permissions", allow_all)]
    })
}

struct ModesAgent {
    session: AcpSession,
    logs: tempfile::TempDir,
}

impl ModesAgent {
    fn new(state: &serde_json::Value, read_only: bool, resume: bool) -> Self {
        let logs = tempfile::tempdir().unwrap();
        let log = logs.path().join("log");
        let options = json!([
            {"optionId": "acceptEdits", "name": "Yes, and go on", "kind": "allow_always"},
            {"optionId": "x#autopilot", "name": "Yes, all", "kind": "allow_once"},
            {"optionId": "default", "name": "Yes", "kind": "allow_once"},
            {"optionId": "plan", "name": "No", "kind": "reject_once"}]);
        let (state, options) = (state.to_string(), options.to_string());
        let args = [
            "-u",
            "-c",
            MODES_AGENT,
            log.to_str().unwrap(),
            &state,
            &options,
        ];
        let session = AcpSession::new("python3", args.map(String::from).to_vec())
            .with_permission_decider(Arc::new(FixedDecider(PermissionDecision::AllowAlways)))
            .read_only(read_only)
            .resume_from(resume.then(|| "saved".to_string()));
        Self { session, logs }
    }

    fn log(&self) -> Vec<serde_json::Value> {
        let log = std::fs::read_to_string(self.logs.path().join("log")).unwrap_or_default();
        log.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

#[tokio::test]
async fn only_models_are_offered_and_set_and_never_a_mode() {
    let modes_only = json!({"modes": claude_state()["modes"]});
    for (read_only, resume) in [(true, false), (true, true), (false, false), (false, true)] {
        // The older field.
        let mut agent = ModesAgent::new(&claude_state(), read_only, resume);
        agent.session.start().await.unwrap();
        let picker = agent.session.model_picker().unwrap();
        let ids: Vec<_> = picker.options().iter().map(|o| o.id.as_str()).collect();
        assert_eq!(
            (picker.current(), ids),
            ("default", vec!["default", "opus"])
        );
        for value in ["bypassPermissions", "acceptEdits", "plan", ""] {
            let error = agent.session.select_model(value).await.unwrap_err();
            assert!(matches!(error, AgentError::ModelNotOffered(_)), "{error}");
        }
        agent.session.select_model("opus").await.unwrap();
        let log = agent.log();
        assert_eq!(log.len(), 1, "{log:?}");
        assert_eq!(log[0]["method"], "session/set_model");
        assert_eq!(
            log[0]["params"],
            json!({"sessionId": id(resume), "modelId": "opus"})
        );

        // The options, which go first.
        let mut agent = ModesAgent::new(&copilot_state("agent", "off"), read_only, resume);
        for value in [
            "https://agentclientprotocol.com/protocol/session-modes#autopilot",
            "on",
        ] {
            agent.session.select_model(value).await.unwrap_err();
        }
        agent.session.select_model("gpt").await.unwrap();
        let log = agent.log();
        assert_eq!(log.len(), 1, "{log:?}");
        assert_eq!(log[0]["method"], "session/set_config_option");
        assert_eq!(log[0]["params"]["configId"], "model");

        // An agent that says nothing about models.
        let mut agent = ModesAgent::new(&modes_only, read_only, resume);
        let error = agent.session.select_model("default").await.unwrap_err();
        assert!(error.to_string().contains("offers no choice of models"));
        assert!(agent.session.model_picker().is_none());
        assert!(agent.log().is_empty());
    }
}

fn id(resume: bool) -> &'static str {
    if resume { "saved" } else { "s" }
}

#[tokio::test]
async fn a_read_only_session_does_not_start_with_an_agent_that_does_not_ask() {
    let unasked = [
        (copilot_state("autopilot", "on"), "autopilot"),
        (copilot_state("agent", "on"), "allow_all: on"),
        (
            json!({"modes": {"currentModeId": "acceptEdits", "availableModes": []}}),
            "acceptEdits",
        ),
    ];
    for resume in [true, false] {
        for (state, name) in &unasked {
            let mut agent = ModesAgent::new(state, true, resume);
            agent.session = agent.session.with_setup_hint("Install it");
            let error = agent.session.start().await.unwrap_err().to_string();
            assert!(error.contains(&format!("\"{name}\"")), "{error}");
            let start = ["The agent starts", "The saved conversation"][usize::from(resume)];
            assert!(
                error.starts_with(start) && !error.contains("Install it"),
                "{error}"
            );
            // So the saved id stays with the caller.
            assert_eq!(agent.session.agent_session_id(), None);
            assert!(agent.session.send("hi").await.is_err());
            assert!(agent.log().is_empty());

            let mut agent = ModesAgent::new(state, false, resume);
            agent.session.start().await.expect("read-write goes on");
        }
        let mut agent = ModesAgent::new(&copilot_state("agent", "off"), true, resume);
        agent.session.start().await.unwrap();
    }
}

#[tokio::test]
async fn a_read_only_session_ends_when_its_agent_stops_to_ask() {
    let to_mode =
        |mode: &str| json!({"sessionUpdate": "current_mode_update", "currentModeId": mode});
    let options = copilot_state("agent", "on")["configOptions"].clone();
    let allow_all = json!({"sessionUpdate": "config_option_update", "configOptions": options});
    for (update, stops) in [
        (to_mode("acceptEdits"), true),
        (allow_all, true),
        (to_mode("plan"), false),
        (to_mode("default"), false),
    ] {
        for read_only in [true, false] {
            let mut agent = ModesAgent::new(&claude_state(), read_only, false);
            agent.session.send(&format!("go {update}")).await.unwrap();
            let event = agent.session.next_event().await.unwrap();
            if stops && read_only {
                let AgentEvent::Error { message } = event else {
                    panic!("{event:?}")
                };
                assert!(message.starts_with("The agent was stopped"), "{message}");
                assert_eq!(agent.session.next_event().await, None);
                assert!(agent.session.send("more").await.is_err());
            } else {
                assert_eq!(event, AgentEvent::Done { result: None });
            }
        }
    }
}

/// The answer to a card goes back as one of the options of the agent, and some of these are
/// modes.
#[tokio::test]
async fn an_answer_in_a_read_only_session_is_no_mode_that_does_not_ask() {
    let update = json!({"sessionUpdate": "current_mode_update", "currentModeId": "plan"});
    for (read_only, option) in [(true, "default"), (false, "acceptEdits")] {
        let mut agent = ModesAgent::new(&claude_state(), read_only, false);
        agent.session.send(&format!("go {update}")).await.unwrap();
        drain_until_done(&mut agent.session).await;
        let answer = agent.log().pop().unwrap();
        assert_eq!(answer["result"]["outcome"]["optionId"], option);
    }
}

#[tokio::test]
async fn a_message_of_a_read_only_session_does_not_reach_the_agent_as_a_command() {
    for read_only in [true, false] {
        let mut agent = ModesAgent::new(&claude_state(), read_only, false);
        for text in ["one", "/two", "three /four"] {
            agent.session.send(text).await.unwrap();
            drain_until_done(&mut agent.session).await;
        }
        let blocks: Vec<usize> = agent
            .log()
            .iter()
            .map(|prompt| prompt["params"]["prompt"].as_array().unwrap().len())
            .collect();
        // The first one goes with the preamble.
        assert_eq!(blocks, [2, if read_only { 2 } else { 1 }, 1]);
    }
}

/// With this variable Copilot does not ask, whatever its state says.
#[tokio::test]
async fn a_read_only_session_does_not_pass_on_the_variable_that_stops_the_asking() {
    for read_only in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("env");
        let print = r#"printf %s "$COPILOT_ALLOW_ALL" > "$0"; exit 1"#;
        let args = ["-c", print, file.to_str().unwrap()].map(String::from);
        let allow_all = ("COPILOT_ALLOW_ALL".to_string(), "true".to_string());
        let mut session = AcpSession::new("sh", args.to_vec())
            .with_env(vec![allow_all])
            .read_only(read_only);
        session.start().await.expect_err("this is no agent");
        let value = std::fs::read_to_string(file).unwrap();
        assert_eq!(value, if read_only { "false" } else { "true" });
    }
}

/// The caller can give up a start while the files of the vault are read.
#[tokio::test]
async fn a_start_that_was_given_up_can_be_tried_again() {
    let vault = tempfile::tempdir().unwrap();
    let imports: String = (0..5_000).map(|i| format!("@{i}.md ")).collect();
    std::fs::write(vault.path().join("CLAUDE.md"), imports).unwrap();
    let mut session = resume_agent_session()
        .for_agent("claude")
        .in_dir(Some(vault.path().to_path_buf()))
        .read_only(true);
    {
        let start = session.start();
        futures::pin_mut!(start);
        assert!(futures::poll!(start).is_pending());
    }
    session.start().await.unwrap();
    session.send("hi").await.unwrap();
    assert!(
        drain_until_done(&mut session)
            .await
            .contains(&AgentEvent::Done { result: None })
    );
}

/// Reports the JSON of the second argument at the place that the first one names, and what a
/// state without a report looks like is in the third.
const REPORTING_AGENT: &str = r#"
import sys, json
place, report, calm = sys.argv[1], json.loads(sys.argv[2]), json.loads(sys.argv[3])
def send(**obj):
    print(json.dumps({"jsonrpc": "2.0", **obj}), flush=True)
session = "s"
def update(**state):
    send(method="session/update", params={"sessionId": session, "update": state})
def notify():
    if "configOptions" in report:
        update(sessionUpdate="config_option_update", **report)
    else:
        update(sessionUpdate="current_mode_update", currentModeId=report["modes"]["currentModeId"])
for line in sys.stdin:
    msg = json.loads(line)
    method, mid = msg.get("method"), msg.get("id")
    short = {"session/new": "new", "session/load": "load", "session/prompt": "prompt",
        "session/set_config_option": "set", "session/set_model": "set"}.get(method)
    if method == "initialize":
        send(id=mid, result={"protocolVersion": 1, "agentCapabilities": {"loadSession": True}})
        continue
    session = msg["params"].get("sessionId", "s")
    if place.endswith("other"):
        # First for this session, then for another one.
        short in place and notify()
        session = "other"
        update(sessionUpdate="current_mode_update", currentModeId=place.split()[1])
    if place == short + " open":
        notify()
        continue
    if place == short + " before":
        notify()
    if place == short + " unknown":
        send(method="x/mode_changed", params=report)
        continue
    result = {"new": {"sessionId": "s", **calm}, "load": calm, "set": {"configOptions": []},
        "prompt": {"stopReason": "end_turn"}}[short]
    if place == "load fails" and short == "load":
        notify()
        send(id=mid, error={"code": -32602, "message": "unknown session"})
        continue
    send(id=mid, result={**result, **report} if place == short + " answer" else result)
    if place == short + " after":
        notify()
"#;

/// A read-only session ends with the reason whatever kind of message says that the agent does
/// not ask, and a read-write one goes on.
#[tokio::test]
async fn a_mode_counts_in_every_message_of_the_agent() {
    let mode = |mode: &str| json!({"modes": {"currentModeId": mode, "availableModes": []}});
    let options = json!({"configOptions": copilot_state("agent", "on")["configOptions"]});
    let only_models = json!({"models": claude_state()["models"]});
    let old = claude_state();
    let new = copilot_state("agent", "off");
    let start = ["new before", "new answer", "load before", "load answer"];
    let set = ["set open", "set before", "set answer", "set unknown"];
    let turn = [
        "prompt open",
        "prompt unknown",
        "new after",
        "load after",
        "set after",
    ];
    for (report, calm) in [
        (&mode("bypassPermissions"), &old),
        (&mode("bypassPermissions"), &new),
        (&options, &new),
        (&options, &only_models),
    ] {
        for place in start.into_iter().chain(set).chain(turn) {
            // The answer to a start says which mode it is, so an earlier one is not the last.
            let is_over = place.ends_with("before") && !set.contains(&place);
            if is_over && calm.get("modes").is_some() {
                continue;
            }
            for read_only in [true, false] {
                let (report, calm) = (report.to_string(), calm.to_string());
                let args = ["-u", "-c", REPORTING_AGENT, place, &report, &calm];
                let mut session = AcpSession::new("python3", args.map(String::from).to_vec())
                    .read_only(read_only)
                    .resume_from(place.starts_with("load").then(|| "saved".to_string()));
                let case = format!("{place} {report}");
                let model = if calm.contains("opus") { "opus" } else { "gpt" };
                let run = async {
                    session.start().await?;
                    session.select_model(model).await?;
                    session.send("go").await?;
                    loop {
                        match session.next_event().await {
                            Some(AgentEvent::Error { message }) => {
                                return Err(AgentError::Stopped(message));
                            }
                            // One that comes after the start can be later than this turn.
                            Some(AgentEvent::Done { .. }) if !place.ends_with("after") => {
                                return Ok(());
                            }
                            Some(AgentEvent::Done { .. }) if !read_only => return Ok(()),
                            Some(_) => {}
                            None => panic!("{case}: no reason"),
                        }
                    }
                };
                // An agent that leaves a request open goes on without an end.
                let limit = Duration::from_millis(if read_only { 20_000 } else { 400 });
                let outcome = tokio::time::timeout(limit, run).await;
                if !read_only {
                    let is_stopped = matches!(
                        outcome,
                        Ok(Err(AgentError::NotStarted(_) | AgentError::Stopped(_)))
                    );
                    // The ACP crate ends a session at a notification that it does not know.
                    assert!(
                        !is_stopped || place.ends_with("unknown"),
                        "{case}: {outcome:?}"
                    );
                    continue;
                }
                match outcome.expect(&case).expect_err(&case) {
                    // A report right after the answer can still be in time for the start.
                    AgentError::NotStarted(_)
                        if start.contains(&place)
                            || ["new after", "load after"].contains(&place) => {}
                    AgentError::Stopped(message) if !start.contains(&place) => {
                        assert!(message.starts_with("The agent was stopped"), "{case}");
                    }
                    error => panic!("{case}: {error:?}"),
                }
            }
        }
    }
}

/// The session that could not be loaded does not count for the new one.
#[tokio::test]
async fn a_mode_of_a_session_that_is_not_loaded_does_not_count() {
    let report = json!({"modes": {"currentModeId": "yolo"}}).to_string();
    let args = ["-u", "-c", REPORTING_AGENT, "load fails", &report, "{}"];
    let mut session = AcpSession::new("python3", args.map(String::from).to_vec())
        .read_only(true)
        .resume_from(Some("saved".to_string()));
    session.start().await.unwrap();
    assert_eq!(session.agent_session_id().as_deref(), Some("s"));
}

/// Reports about other sessions, such as those of helpers of the agent, change nothing.
#[tokio::test]
async fn a_mode_counts_only_for_its_own_session() {
    let mode = |mode: &str| json!({"modes": {"currentModeId": mode}}).to_string();
    for (place, report, starts) in [
        ("load default other", "bypassPermissions", false),
        ("load yolo other", "default", true),
        ("new default other", "bypassPermissions", false),
        ("new yolo other", "default", true),
    ] {
        let args = ["-u", "-c", REPORTING_AGENT, place, &mode(report), "{}"];
        let mut session = AcpSession::new("python3", args.map(String::from).to_vec())
            .read_only(true)
            .resume_from(place.starts_with("load").then(|| "saved".to_string()));
        assert_eq!(session.start().await.is_ok(), starts, "{place}");
        if starts {
            session.send("go").await.unwrap();
            let events = drain_until_done(&mut session).await;
            assert_eq!(events, [AgentEvent::Done { result: None }], "{place}");
        }
    }
}
