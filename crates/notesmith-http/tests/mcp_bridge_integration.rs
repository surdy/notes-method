//! End-to-end tests for the stdio↔HTTP MCP bridge (Phase 3, #150).
//!
//! These drive a real rmcp client over an in-memory transport into
//! [`notesmith_mcp::run_bridge`], which forwards every request over HTTP to a
//! live daemon's per-vault MCP endpoint. This exercises the full proxy path:
//! client → bridge server → HTTP client transport → daemon → ops.

use std::{
    collections::BTreeSet,
    net::SocketAddr,
    path::Path,
    sync::{Arc, atomic::AtomicUsize},
};

use chrono::Utc;
use notesmith_config::{VaultConfig, migration};
use notesmith_core::VaultEngine;
use notesmith_http::watcher::WatcherState;
use notesmith_http::{AppState, VaultState, serve_with_listener};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_vault::NativeVaultEngine;
use rmcp::{ServiceExt, model::CallToolRequestParams};
use serde_json::{Value, json};
use tempfile::TempDir;

struct BridgeFixture {
    _temp_dir: TempDir,
    address: SocketAddr,
    server: tokio::task::JoinHandle<()>,
}

impl BridgeFixture {
    async fn start() -> Self {
        Self::start_with(&[]).await
    }

    /// With more files in the vault, or others.
    async fn start_with(files: &[(&str, &str)]) -> Self {
        let temp_dir = TempDir::new().unwrap();
        let root = temp_dir.path().join("vault");
        std::fs::create_dir_all(root.join(".notesmith")).unwrap();
        std::fs::write(
            root.join(".notesmith/vault.toml"),
            "name = \"test-vault\"\n\n[capture]\nfolder = \"Inbox\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Welcome.md"),
            "---\ntype: note\n---\nWelcome to the searchable vault.\n",
        )
        .unwrap();

        for (path, content) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = build_state("test-vault", &root);
        let server = tokio::spawn(async move {
            serve_with_listener(listener, state).await.unwrap();
        });

        Self {
            _temp_dir: temp_dir,
            address,
            server,
        }
    }

    fn endpoint(&self, suffix: &str) -> String {
        format!("http://{}{}", self.address, suffix)
    }
}

fn build_state(vault_name: &str, root: &Path) -> AppState {
    let engine = NativeVaultEngine;
    let notes = engine.scan(root).unwrap();
    let vault_config = migration::load_and_migrate(root).unwrap_or_else(|_| VaultConfig {
        name: vault_name.to_string(),
        ..Default::default()
    });
    let cache = VaultCache::open_in_memory().unwrap();
    cache
        .reindex_with_periodic(vault_name, &notes, &vault_config.periodic)
        .unwrap();
    let search_index = SearchIndex::open_in_memory().unwrap();
    search_index.reindex(vault_name, &notes).unwrap();
    let template_engine = notesmith_templates::TemplateEngine::new(root.to_path_buf(), None);

    let vault_state = VaultState {
        cache: Arc::new(cache),
        search_index: Arc::new(search_index),
        engine,
        root: root.to_path_buf(),
        vault_config: arc_swap::ArcSwap::from_pointee(vault_config),
        watcher_state: WatcherState::new(),
        files: Default::default(),
        rebuilding: std::sync::atomic::AtomicBool::new(false),
        template_engine: Arc::new(template_engine),
        preview_signing_key: notesmith_ops::LocalOps::new_preview_signing_key(),
        parse_warnings: Default::default(),
    };

    let (event_tx, _) = notesmith_http::create_event_channel();
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    AppState {
        vaults: [(vault_name.to_string(), vault_state)]
            .into_iter()
            .collect(),
        event_tx,
        event_buffer: Arc::new(notesmith_http::EventBuffer::new(
            notesmith_http::events::EVENT_BUFFER_CAPACITY,
        )),
        dirs: notesmith_http::StorageDirs::under(&root.join(".notesmith-bridge-test-storage")),
        global_config_path: root.join(".notesmith-bridge-test-config.toml"),
        started_at: Utc::now(),
        sse_connection_count: Arc::new(AtomicUsize::new(0)),
        shutdown_tx,
        shutdown_rx,
        mcp_services: Default::default(),
        transcripts: Default::default(),
        permissions: Default::default(),
        vault_watchers: Default::default(),
        vault_problems: Default::default(),
        access: Default::default(),
    }
}

#[tokio::test]
async fn bridge_forwards_list_tools_and_call_tool_to_daemon() {
    let fixture = BridgeFixture::start().await;
    let endpoint = fixture.endpoint("/mcp/test-vault");

    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let bridge = tokio::spawn(async move {
        notesmith_mcp::run_bridge(endpoint, server_io)
            .await
            .unwrap();
    });

    let client = ().serve(client_io).await.unwrap();

    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    assert!(
        names.contains(&"search_notes"),
        "bridge should surface the daemon's tools, got: {names:?}"
    );
    assert!(names.contains(&"create_note"));

    let result = client
        .call_tool(CallToolRequestParams {
            name: "search_notes".into(),
            arguments: Some(
                serde_json::json!({ "query": "searchable" })
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
            meta: None,
            task: None,
        })
        .await
        .unwrap();
    assert_ne!(
        result.is_error,
        Some(true),
        "search_notes should succeed through the bridge"
    );

    client.cancel().await.unwrap();
    bridge.await.unwrap();
    fixture.server.abort();
}

#[tokio::test]
async fn read_only_bridge_rejects_write_tools() {
    let fixture = BridgeFixture::start().await;
    let endpoint = fixture.endpoint("/mcp-ro/test-vault");

    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let bridge = tokio::spawn(async move {
        notesmith_mcp::run_bridge(endpoint, server_io)
            .await
            .unwrap();
    });

    let client = ().serve(client_io).await.unwrap();

    let result = client
        .call_tool(CallToolRequestParams {
            name: "create_note".into(),
            arguments: Some(
                serde_json::json!({ "title": "Should Fail" })
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
            meta: None,
            task: None,
        })
        .await
        .unwrap();

    assert_eq!(
        result.is_error,
        Some(true),
        "read-only bridge must reject write tools"
    );

    client.cancel().await.unwrap();
    bridge.await.unwrap();
    fixture.server.abort();
}

#[tokio::test]
async fn bridge_round_trips_write_then_read_tools() {
    let fixture = BridgeFixture::start().await;
    let endpoint = fixture.endpoint("/mcp/test-vault");

    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let bridge = tokio::spawn(async move {
        notesmith_mcp::run_bridge(endpoint, server_io)
            .await
            .unwrap();
    });

    let client = ().serve(client_io).await.unwrap();

    // Write a note through the read-write bridge.
    let created = client
        .call_tool(CallToolRequestParams {
            name: "create_note".into(),
            arguments: Some(
                serde_json::json!({ "title": "Bridge Roundtrip", "content": "hello from bridge" })
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
            meta: None,
            task: None,
        })
        .await
        .unwrap();
    assert_ne!(
        created.is_error,
        Some(true),
        "create_note should succeed through the read-write bridge"
    );
    let path = created
        .structured_content
        .as_ref()
        .and_then(|value| value.get("path"))
        .and_then(|value| value.as_str())
        .expect("create_note must return the new note path")
        .to_string();

    // Read it back through the same bridge.
    let fetched = client
        .call_tool(CallToolRequestParams {
            name: "get_note".into(),
            arguments: Some(
                serde_json::json!({ "path": path })
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
            meta: None,
            task: None,
        })
        .await
        .unwrap();
    assert_ne!(fetched.is_error, Some(true), "get_note should succeed");
    let body = serde_json::to_string(&fetched.structured_content).unwrap();
    assert!(
        body.contains("hello from bridge"),
        "round-tripped note content should be readable, got: {body}"
    );

    client.cancel().await.unwrap();
    bridge.await.unwrap();
    fixture.server.abort();
}

#[tokio::test]
async fn bridge_errors_promptly_when_daemon_unreachable() {
    // Port 1 is reserved and refuses connections, so the bridge's initial MCP
    // handshake fails fast instead of hanging or panicking.
    let (_client_io, server_io) = tokio::io::duplex(64 * 1024);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        notesmith_mcp::run_bridge("http://127.0.0.1:1/mcp/test-vault".to_string(), server_io),
    )
    .await;

    let bridge_result = result.expect("bridge must not hang when the daemon is unreachable");
    assert!(
        bridge_result.is_err(),
        "bridge should surface an error when the daemon endpoint is unreachable"
    );
}

type Client = rmcp::service::RunningService<rmcp::RoleClient, ()>;

/// One connection through the bridge, which has an MCP session of its own.
async fn connect(fixture: &BridgeFixture) -> (Client, tokio::task::JoinHandle<()>) {
    let endpoint = fixture.endpoint("/mcp/test-vault");
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let bridge = tokio::spawn(async move {
        notesmith_mcp::run_bridge(endpoint, server_io)
            .await
            .unwrap();
    });
    (().serve(client_io).await.unwrap(), bridge)
}

/// Call a tool over a connection of its own.
async fn call(fixture: &BridgeFixture, tool: &'static str, arguments: Value) -> (bool, Value) {
    let (client, bridge) = connect(fixture).await;
    let result = client
        .call_tool(CallToolRequestParams {
            name: tool.into(),
            arguments: arguments.as_object().cloned(),
            meta: None,
            task: None,
        })
        .await
        .unwrap();
    client.cancel().await.unwrap();
    bridge.await.unwrap();
    let is_fine = result.is_error != Some(true);
    let answer = result.structured_content.unwrap_or_else(|| {
        let text = result.content[0].as_text().unwrap();
        Value::String(text.text.clone())
    });
    (is_fine, answer)
}

#[tokio::test]
async fn a_note_is_replaced_only_by_who_has_read_it_also_after_a_reconnect() {
    let fixture = BridgeFixture::start().await;
    let note = fixture._temp_dir.path().join("vault/Welcome.md");
    let update = async |text: &str, hash: &Value| {
        let mut arguments = json!({ "path": "Welcome.md", "content": text });
        if !hash.is_null() {
            arguments["expected_hash"] = hash.clone();
        }
        call(&fixture, "update_note", arguments).await
    };
    let read = async || {
        let (is_fine, read) = call(&fixture, "get_note", json!({ "path": "Welcome.md" })).await;
        assert!(is_fine, "{read}");
        read
    };

    let first = read().await;
    let text = std::fs::read_to_string(&note).unwrap();
    assert_eq!(first["content"], text);

    // As from a client that does not know the parameter.
    let (is_fine, error) = update("mine", &Value::Null).await;
    assert!(!is_fine, "{error}");
    let error = error.as_str().unwrap();
    for told in ["get_note", "`hash`", "expected_hash"] {
        assert!(error.contains(told), "{told}: {error}");
    }
    assert_eq!(std::fs::read_to_string(&note).unwrap(), text);

    let (is_fine, second) = update("second", &first["hash"]).await;
    assert!(is_fine, "{second}");
    let (is_fine, third) = update("third", &second["hash"]).await;
    assert!(is_fine, "{third}");

    std::fs::write(&note, "theirs\n").unwrap();
    let (is_fine, error) = update("mine", &third["hash"]).await;
    assert!(!is_fine, "{error}");
    assert!(error.as_str().unwrap().contains("get_note"), "{error}");
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "theirs\n");

    let (is_fine, last) = update("theirs and mine", &read().await["hash"]).await;
    assert!(is_fine, "{last}");
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "theirs and mine\n");
    fixture.server.abort();
}

/// Whether the hash of a note is somewhere in an answer, also within a longer text.
fn tells(answer: &Value, hash: &str) -> bool {
    answer.to_string().to_lowercase().contains(hash)
}

fn has_text(answer: &Value, text: &str) -> bool {
    match answer {
        Value::String(value) => value.contains(text),
        Value::Array(values) => values.iter().any(|value| has_text(value, text)),
        Value::Object(values) => values.values().any(|value| has_text(value, text)),
        _ => false,
    }
}

/// The path, text and hash of each note.
fn notes_in(root: &Path) -> Vec<(String, String, String)> {
    let notes = NativeVaultEngine.scan(root).unwrap();
    let read = |note: notesmith_core::Note| {
        let text = NativeVaultEngine.read(root, &note.path).unwrap();
        let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
        (note.path.to_string(), text, hash)
    };
    notes.into_iter().map(read).collect()
}

/// A hash lets its owner replace the note. So no tool may tell the one of a text that the agent
/// has not seen, whatever it is called there. A new tool needs a line in here.
#[tokio::test]
async fn no_answer_tells_the_hash_of_a_text_that_is_not_in_it() {
    const CONFIG: &str = "name = \"test-vault\"\n[capture]\nfolder = \"Inbox\"\n\
                          [periodic.daily]\nfolder = \"Daily\"\nfilename = \"{{ date }}\"\n";
    const TEMPLATE: &str = "---\nname: person\nprompts:\n  - { name: name, required: true }\n\
                            output_path: \"People/{{ name }}.md\"\n---\nA person\n";
    const DAILY: &str = "---\nname: daily-note\noutput_path: \"Daily/{{ date }}.md\"\n---\nA day\n";
    const ROUTING: &str = "version: 1\nrules:\n  - id: old\n    when:\n      field.type: old\n\
                           \x20   then:\n      move_to: \"Old/{{ filename }}\"\n";
    let fixture = BridgeFixture::start_with(&[
        (".notesmith/vault.toml", CONFIG),
        (".notesmith/templates/person.md", TEMPLATE),
        (".notesmith/templates/daily-note.md", DAILY),
        (".notesmith/routing.yaml", ROUTING),
        ("a.pdf", "not one"),
    ])
    .await;
    let root = fixture._temp_dir.path().join("vault");
    // Somebody else changes every note.
    let edit = async |round: usize| {
        let fact = |title: &str, claim: &str| {
            format!(
                "---\n# hidden {round}\ntype: fact\ntitle: {title}\nscope: user\n\
                 certainty: explicit\nstatus: active\ntags: [fact, {round}]\n---\n{claim}\n"
            )
        };
        for (path, text) in [
            (
                "Welcome.md",
                format!("Welcome word\n\n- [ ] first [n:: {round}]\n"),
            ),
            ("task.md", format!("- [ ] only [n:: {round}]")),
            ("old.md", format!("---\ntype: old\n---\nword {round}\n")),
            ("facts/Tea.md", fact("Tea", "I drink tea.")),
            ("facts/Milk.md", fact("Milk", "I drink milk.")),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let reindex = fixture.endpoint("/api/app/vaults/test-vault/reindex");
        let answer = reqwest::Client::new().post(reindex).send().await.unwrap();
        assert!(answer.status().is_success(), "{answer:?}");
    };

    // `@hash path` is what `get_note` gives, and `@token` is from the answer before.
    let tea = json!({ "path": "facts/Tea.md", "expected_hash": "@hash facts/Tea.md" });
    let with = |base: &Value, more: Value| {
        let mut all = base.clone();
        let more = more.as_object().unwrap().clone();
        all.as_object_mut().unwrap().extend(more);
        all
    };
    let save = json!({
        "title": "Cocoa", "claim": "I drink cocoa.", "scope": "user", "certainty": "explicit"
    });
    let update = with(&tea, json!({ "claim": "I drink green tea." }));
    let supersede = with(
        &tea,
        json!({
            "new_title": "Coffee", "new_claim": "I drink coffee.",
            "scope": "user", "certainty": "explicit"
        }),
    );
    let apply = json!({ "confirm_apply": true, "preview_token": "@token" });
    let forged = json!({ "confirm_apply": true, "preview_token": "0:0" });
    let stale = json!({ "expected_hash": "0" });
    let whole = json!({ "path": "Welcome.md", "content": "mine" });
    let section = json!({ "path": "Welcome.md", "section_id": "s", "content": "mine" });
    let task = json!({ "note_path": "task.md", "task_hash": "0", "status": "done" });
    let calls = [
        (
            "create_note",
            json!({ "title": "New", "content": "mine" }),
            true,
        ),
        (
            "create_note",
            json!({ "title": "Welcome", "folder": "" }),
            false,
        ),
        ("get_note", json!({ "path": "Welcome.md" }), true),
        ("update_note", whole.clone(), false),
        ("update_note", with(&whole, stale.clone()), false),
        (
            "update_note",
            with(&whole, json!({ "expected_hash": "@hash Welcome.md" })),
            true,
        ),
        ("update_managed_section", section.clone(), true),
        (
            "update_managed_section",
            with(&section, stale.clone()),
            false,
        ),
        ("append_to_note", whole.clone(), true),
        ("archive_note", json!({ "path": "old.md" }), true),
        ("archive_note", json!({ "path": "Welcome.md" }), false),
        ("search_notes", json!({ "query": "word" }), true),
        ("vault_search", json!({ "query": "word" }), true),
        ("memory_recall", json!({ "query": "drink" }), true),
        ("memory_list", json!({}), true),
        ("memory_save", save.clone(), true),
        ("memory_save", with(&save, apply.clone()), true),
        ("memory_save", with(&save, forged.clone()), false),
        ("memory_update", update.clone(), true),
        ("memory_update", with(&update, apply.clone()), true),
        ("memory_update", with(&update, forged.clone()), false),
        ("memory_update", with(&update, stale.clone()), false),
        ("memory_supersede", supersede.clone(), true),
        ("memory_supersede", with(&supersede, apply), true),
        ("memory_supersede", with(&supersede, forged), false),
        ("memory_supersede", with(&supersede, stale.clone()), false),
        (
            "memory_delete",
            with(&with(&tea, stale), json!({ "confirm_delete": true })),
            false,
        ),
        (
            "memory_delete",
            with(&tea, json!({ "confirm_delete": true })),
            true,
        ),
        // Only this one can be made to tell it: see docs/mcp.md.
        ("query_sql", json!({ "sql": "SELECT * FROM v_notes" }), true),
        ("time_query", json!({ "when": "today" }), true),
        ("list_notes", json!({}), true),
        ("list_tasks", json!({}), true),
        ("vault_stats", json!({}), true),
        ("update_task_status", task.clone(), false),
        (
            "update_task_status",
            with(&task, json!({ "task_hash": "@task" })),
            true,
        ),
        ("inbox_add", json!({ "content": "mine" }), true),
        ("create_daily_note", json!({}), true),
        ("create_daily_note", json!({}), true),
        (
            "create_from_template",
            json!({ "template_name": "person", "prompts": { "name": "Ann" } }),
            true,
        ),
        // The answer to a real one has no hash, and this test has no network.
        ("youtube_transcript", json!({ "url": "none" }), false),
        ("read_document", json!({ "path": "a.pdf" }), false),
    ];

    let mut last = Value::Null;
    let mut told = Vec::new();
    let mut called = BTreeSet::new();
    for (round, (tool, mut arguments, is_good)) in calls.into_iter().enumerate() {
        // An edit would make the token of the answer before invalid.
        if arguments["preview_token"] != "@token" {
            edit(round).await;
        }
        for value in arguments.as_object_mut().unwrap().values_mut() {
            if let Some(path) = value.as_str().and_then(|text| text.strip_prefix("@hash ")) {
                *value = call(&fixture, "get_note", json!({ "path": path })).await.1["hash"].take();
            } else if value == "@task" {
                let (_, mut tasks) = call(&fixture, "list_tasks", json!({})).await;
                let tasks = tasks["results"].as_array_mut().unwrap();
                let task = tasks.iter_mut().find(|task| task["note_path"] == "task.md");
                *value = task.unwrap()["task_hash"].take();
            } else if value == "@token" {
                *value = last["preview_token"].take();
            }
        }
        let before = notes_in(&root);
        let (is_fine, answer) = call(&fixture, tool, arguments).await;
        assert_eq!(is_fine, is_good, "{tool}: {answer}");
        for (path, text, hash) in before.into_iter().chain(notes_in(&root)) {
            if tells(&answer, &hash) {
                // The agent wrote the text of this one, or has seen all of it in the preview.
                let is_own = match tool {
                    "create_note" | "update_note" | "inbox_add" => answer["path"] == path,
                    "memory_supersede" => answer["new_path"] == path,
                    _ => false,
                };
                let is_known = is_own || has_text(&answer, &text);
                assert!(is_known, "{tool} tells the hash of {path}: {answer}");
                told.push(tool);
            }
        }
        last = answer;
        called.insert(tool.to_string());
    }
    // Otherwise this would not find any.
    for tool in ["get_note", "update_note", "memory_save", "memory_update"] {
        assert!(told.contains(&tool), "{tool}: {told:?}");
    }

    edit(1000).await;
    let (client, bridge) = connect(&fixture).await;
    for uri in ["note:///Welcome.md", "note:///vault/structure"] {
        let read = rmcp::model::ReadResourceRequestParams {
            meta: None,
            uri: uri.to_string(),
        };
        let read = client.read_resource(read).await.unwrap();
        let read = serde_json::to_value(read).unwrap();
        for (path, text, hash) in notes_in(&root) {
            assert!(
                !tells(&read, &hash) || has_text(&read, &text),
                "{uri}: {path}"
            );
        }
    }
    let tools = client.list_all_tools().await.unwrap();
    let tools: BTreeSet<_> = tools.iter().map(|tool| tool.name.to_string()).collect();
    client.cancel().await.unwrap();
    bridge.await.unwrap();
    assert_eq!(tools, called);
    fixture.server.abort();
}
