//! No request may reach a file outside the vault, or one that Notesmith, Obsidian or git run
//! or read as settings, whatever route it takes.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicUsize},
};

use notesmith_config::migration;
use notesmith_core::VaultEngine;
use notesmith_http::{AppState, StorageDirs, VaultState, serve_with_listener};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_vault::NativeVaultEngine;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tempfile::TempDir;

const CONFIG: &str = r#"
name = "vault"
[capture]
folder = "Inbox"
[periodic.daily]
folder = "Daily"
filename = "{{ date }}"
"#;

const ROUTING: &str = "
version: 1
rules:
  - id: by-field
    when: { type: filed }
    then: { move_to: '{{ field.dest }}' }
";

const TEMPLATE: &str = "---
name: anywhere
prompts:
  - { name: target, required: true }
output_path: \"{{ target }}\"
---
Body
";

struct Server {
    dir: TempDir,
    root: PathBuf,
    address: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn start(config: &str) -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        for (path, content) in [
            ("vault/.notesmith/vault.toml", config),
            ("vault/.notesmith/routing.yaml", ROUTING),
            ("vault/.notesmith/templates/anywhere.md", TEMPLATE),
            ("vault/.git/config", "[core]\n"),
            ("vault/scripts/hook.sh", "exit 0\n"),
            ("vault/note.md", "# Note\n"),
            ("outside.md", "---\ntype: filed\n---\nSECRET\n"),
            ("other/keep.md", "SECRET\n"),
        ] {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        let vault_config = migration::load_and_migrate(&root).unwrap();
        let cache = VaultCache::open_in_memory().unwrap();
        let notes = NativeVaultEngine.scan(&root).unwrap();
        cache.reindex("vault", &notes).unwrap();
        let vault = VaultState {
            cache: Arc::new(cache),
            search_index: Arc::new(SearchIndex::open_in_memory().unwrap()),
            engine: NativeVaultEngine,
            root: root.clone(),
            vault_config: arc_swap::ArcSwap::from_pointee(vault_config),
            watcher_state: notesmith_http::watcher::WatcherState::new(),
            files: Default::default(),
            rebuilding: Default::default(),
            template_engine: Arc::new(notesmith_templates::TemplateEngine::new(root.clone(), None)),
            preview_signing_key: notesmith_ops::LocalOps::new_preview_signing_key(),
            parse_warnings: Default::default(),
        };
        let (event_tx, _) = notesmith_http::create_event_channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let state = AppState {
            vaults: [("vault".to_string(), vault)].into_iter().collect(),
            event_tx,
            event_buffer: Arc::new(notesmith_http::EventBuffer::new(
                notesmith_http::events::EVENT_BUFFER_CAPACITY,
            )),
            dirs: StorageDirs::under(&dir.path().join("storage")),
            global_config_path: dir.path().join("config.toml"),
            started_at: chrono::Utc::now(),
            sse_connection_count: Arc::new(AtomicUsize::new(0)),
            shutdown_tx,
            shutdown_rx,
            mcp_services: Default::default(),
            transcripts: Default::default(),
            permissions: Default::default(),
            vault_watchers: Default::default(),
            vault_problems: Default::default(),
            access: Default::default(),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let task = tokio::spawn(async move { serve_with_listener(listener, state).await.unwrap() });
        Self {
            dir,
            root,
            address,
            task,
        }
    }

    async fn send(
        &self,
        method: Method,
        route: &str,
        body: Option<&Value>,
    ) -> (StatusCode, String) {
        let url = format!("http://{}/api/v/vault/{route}", self.address);
        let mut request = reqwest::Client::new().request(method, url);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.unwrap();
        (response.status(), response.text().await.unwrap())
    }

    async fn put(&self, path: &str, content: &str) -> (StatusCode, String) {
        let route = format!("notes/{}", encode(path));
        self.send(Method::PUT, &route, Some(&json!({ "content": content })))
            .await
    }

    /// Every file below the folder that holds the vault, with its content.
    fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(folder: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, files);
                } else {
                    let content = fs::read(&path).unwrap_or_default();
                    files.push((path, content));
                }
            }
        }
        let mut files = Vec::new();
        walk(self.dir.path(), &mut files);
        files.sort();
        files
    }
}

/// Percent-encode everything, so that no client or router normalizes the path.
fn encode(path: &str) -> String {
    path.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

/// Every route that takes a note path, with `path` in each place where one can stand.
fn requests(path: &str) -> Vec<(Method, String, Option<Value>)> {
    let (get, put, post) = (Method::GET, Method::PUT, Method::POST);
    let url = encode(path);
    let bare = path.strip_suffix(".md").unwrap_or(path);
    let (folder, title) = bare.rsplit_once('/').unwrap_or(("", bare));
    vec![
        (get.clone(), format!("notes/{url}"), None),
        (get, format!("html/{url}"), None),
        (put, format!("notes/{url}"), Some(json!({ "content": "X" }))),
        (
            Method::PATCH,
            format!("notes/{url}"),
            Some(json!({ "frontmatter": { "a": 1 } })),
        ),
        (Method::DELETE, format!("notes/{url}"), None),
        (
            post.clone(),
            format!("notes-append/{url}"),
            Some(json!({ "content": "X" })),
        ),
        (
            post.clone(),
            format!("notes-section/{url}"),
            Some(json!({ "section_id": "a/b", "content": "X" })),
        ),
        (
            post.clone(),
            format!("notes-move/{url}"),
            Some(json!({ "destination": "moved.md" })),
        ),
        (
            post.clone(),
            "notes-move/note.md".to_string(),
            Some(json!({ "destination": path })),
        ),
        (
            post.clone(),
            format!("notes-rename/{url}"),
            Some(json!({ "name": "renamed" })),
        ),
        (
            post.clone(),
            "notes".to_string(),
            Some(json!({ "title": title, "folder": folder })),
        ),
        (
            post.clone(),
            "tasks".to_string(),
            Some(json!({ "note_path": path, "description": "X" })),
        ),
        (
            post.clone(),
            "tasks/toggle".to_string(),
            Some(json!({ "note_path": path, "task_hash": "0", "status": "done" })),
        ),
        (
            post.clone(),
            "route/preview".to_string(),
            Some(json!({ "path": path })),
        ),
        (
            post.clone(),
            "route/apply".to_string(),
            Some(json!({ "paths": [path] })),
        ),
        (
            post,
            "templates/anywhere/instantiate".to_string(),
            Some(json!({ "prompts": { "target": path } })),
        ),
    ]
}

#[tokio::test]
async fn no_note_route_leaves_the_vault() {
    let server = Server::start(CONFIG).await;
    let before = server.files();
    let absolute = server.dir.path().join("outside.md");

    for path in [
        "../outside.md",
        "../other/keep.md",
        "sub/../../outside.md",
        "sub/../note.md",
        "..\\outside.md",
        absolute.to_str().unwrap(),
    ] {
        for (method, route, body) in requests(path) {
            // The rename route takes a leading slash off, so there the path names a note.
            if path.starts_with('/') && route.starts_with("notes-rename/") {
                continue;
            }
            let (status, text) = server.send(method.clone(), &route, body.as_ref()).await;
            assert_eq!(
                status,
                StatusCode::BAD_REQUEST,
                "{path} {method} {route}: {text}"
            );
            assert!(
                text.contains("Invalid path"),
                "{path} {method} {route}: {text}"
            );
            assert!(!text.contains("SECRET"), "{path} {method} {route}: {text}");
        }
    }
    assert!(before == server.files(), "a refused request changed a file");
}

#[tokio::test]
async fn a_refusal_does_not_tell_whether_the_file_exists() {
    let server = Server::start(CONFIG).await;
    let there = requests("../outside.md");
    let missing = requests("../missing.md");

    for ((method, route, body), (_, other_route, other_body)) in there.into_iter().zip(missing) {
        let (status, text) = server.send(method.clone(), &route, body.as_ref()).await;
        let (other_status, other_text) =
            server.send(method, &other_route, other_body.as_ref()).await;
        assert_eq!(status, other_status, "{route}");
        assert_eq!(text, other_text.replace("missing", "outside"), "{route}");
    }
}

#[tokio::test]
async fn note_routes_keep_out_of_settings_and_scripts() {
    let server = Server::start(CONFIG).await;
    let before = server.files();

    for path in [
        ".notesmith/vault.toml",
        ".notesmith/templates/anywhere.md",
        ".obsidian/n.md",
        ".git/config",
        ".git/hooks/n.md",
        "sub/.git/n.md",
        ".GIT/n.md",
    ] {
        for (method, route, body) in requests(path) {
            let (status, text) = server.send(method.clone(), &route, body.as_ref()).await;
            assert_eq!(
                status,
                StatusCode::BAD_REQUEST,
                "{path} {method} {route}: {text}"
            );
        }
    }

    for path in ["scripts/hook.sh", "scripts/new.py", "scripts/new"] {
        let (status, text) = server.put(path, "exit 1\n").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {text}");
        let body = json!({ "destination": path });
        let (status, text) = server
            .send(Method::POST, "notes-move/note.md", Some(&body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {text}");
    }

    for (folder, name) in [
        (".git", "seen"),
        (".notesmith", "seen"),
        ("scripts", ".git"),
        ("scripts", ".Obsidian"),
    ] {
        let route = format!("folders-rename/{folder}");
        let body = json!({ "name": name });
        let (status, text) = server.send(Method::POST, &route, Some(&body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{folder} {name}: {text}");
    }
    assert!(before == server.files(), "a refused request changed a file");
}

#[tokio::test]
async fn a_note_that_must_not_be_moved_stays_as_it_is() {
    let server = Server::start(CONFIG).await;
    for destination in [
        "../moved.md",
        "/moved.md",
        ".git/moved.md",
        "scripts/hook.sh",
    ] {
        let note = format!("---\ntype: filed\ndest: {destination}\n---\nText\n");
        fs::write(server.root.join("filed.md"), &note).unwrap();
        let before = server.files();

        let body = json!({ "paths": ["filed.md"] });
        let (status, text) = server.send(Method::POST, "route/apply", Some(&body)).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{destination}: {text}");
        assert!(before == server.files(), "{destination}");
    }
}

const RENDER: &str = "templates/runs/render";

fn template(hook: &str) -> String {
    format!("---\nname: runs\noutput_path: \"r.md\"\npre_render_hook: {hook}\n---\nx\n")
}

#[cfg(unix)]
#[tokio::test]
async fn a_template_runs_only_scripts_of_its_folder() {
    use std::os::unix::fs::symlink;
    let server = Server::start(CONFIG).await;
    let marker = server.dir.path().join("ran");
    let script = format!("touch '{}'\n", marker.display());
    for path in [
        "outside.sh",
        "vault/note.md",
        "vault/data.txt",
        "vault/scripts/hook.sh",
        "vault/attachments/clips/0000.png",
        "vault/.notesmith/stored.toml",
        "vault/.notesmith/a.sh",
        "vault/.notesmith/scripts/a.sh",
        "vault/.notesmith/scripts/a.md",
        "vault/.notesmith/scripts/a.png",
    ] {
        let path = server.dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, &script).unwrap();
    }
    let scripts = server.root.join(".notesmith/scripts");
    symlink("../../note.md", scripts.join("note.sh")).unwrap();
    symlink("../../attachments/clips", scripts.join("clips")).unwrap();
    symlink("../../../outside.sh", scripts.join("mine.sh")).unwrap();
    let body = json!({ "prompts": {} });

    for hook in [
        "note.md",
        "data.txt",
        "scripts/hook.sh",
        "attachments/clips/0000.png",
        "../outside.sh",
        ".notesmith/stored.toml",
        ".notesmith/a.sh",
        ".notesmith/scripts/../a.sh",
        ".notesmith/scripts/a.md",
        ".notesmith/scripts/a.png",
        ".notesmith/scripts/note.sh",
        ".notesmith/scripts/clips/0000.png",
    ] {
        let (status, _) = server
            .put("Assets/templates/runs.md", &template(hook))
            .await;
        assert_eq!(status, StatusCode::OK);
        let (status, text) = server.send(Method::POST, RENDER, Some(&body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{hook}: {text}");
        assert!(!marker.exists(), "{hook} ran");
    }
    server
        .put("Assets/templates/runs.md", &template("scripts/hook.sh"))
        .await;
    let (_, text) = server.send(Method::POST, RENDER, Some(&body)).await;
    assert!(text.contains(".notesmith/scripts/"), "{text}");

    // Scripts of the user run, also through a link that the user made.
    for hook in [".notesmith/scripts/a.sh", ".notesmith/scripts/mine.sh"] {
        let _ = fs::remove_file(&marker);
        server
            .put("Assets/templates/runs.md", &template(hook))
            .await;
        let (status, text) = server.send(Method::POST, RENDER, Some(&body)).await;
        assert_eq!(status, StatusCode::OK, "{hook}: {text}");
        assert!(marker.exists(), "{hook} did not run");
    }
}

/// Settings that send captures and periodic notes to the folder of the scripts.
#[tokio::test]
async fn no_request_stores_a_file_in_the_folder_of_the_scripts() {
    let folder = "\".notesmith/scripts\"";
    let config = CONFIG
        .replace("\"Inbox\"", folder)
        .replace("\"Daily\"", folder)
        + &format!("[clip]\nfolder = {folder}\nattachments_folder = {folder}\n");
    let server = Server::start(&config).await;
    let before = server.files();

    for (route, body) in [
        ("capture", json!({ "text": "X" })),
        ("notes", json!({ "title": "new" })),
        ("daily/2026-01-02", json!({})),
        ("periodic/daily/current", json!({})),
    ] {
        let (status, text) = server.send(Method::POST, route, Some(&body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{route}: {text}");
    }
    for path in [".notesmith/scripts/a.md", ".notesmith/scripts/a.sh"] {
        for (method, route, body) in requests(path) {
            let (status, text) = server.send(method.clone(), &route, body.as_ref()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {route}: {text}");
        }
    }
    assert!(before == server.files(), "a refused request changed a file");
}

#[tokio::test]
async fn a_periodic_note_names_the_folder_of_the_scripts_too() {
    let config = CONFIG.replace("[periodic.daily]", "[periodic.daily]\ntemplate = \"runs\"");
    let server = Server::start(&config).await;
    server
        .put("Assets/templates/runs.md", &template("scripts/hook.sh"))
        .await;
    let (status, text) = server
        .send(Method::POST, "periodic/daily/current", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert!(text.contains(".notesmith/scripts/"), "{text}");
}

#[tokio::test]
async fn files_that_are_no_notes_are_neither_moved_nor_deleted() {
    let server = Server::start(CONFIG).await;
    let before = server.files();
    let moved = json!({ "destination": "a.md" });
    let renamed = json!({ "name": "a" });
    for path in ["scripts/hook.sh", "note.md/."] {
        let path = encode(path);
        for (method, route, body) in [
            (Method::DELETE, format!("notes/{path}"), None),
            (Method::POST, format!("notes-move/{path}"), Some(&moved)),
            (Method::POST, format!("notes-rename/{path}"), Some(&renamed)),
        ] {
            let (status, text) = server.send(method.clone(), &route, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {route}: {text}");
        }
    }
    let route = format!("notes/{}", encode("note.md/."));
    let (status, _) = server.send(Method::GET, &route, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(before == server.files(), "a refused request changed a file");

    let body = json!({ "paths": ["missing.md"] });
    let (status, text) = server.send(Method::POST, "route/apply", Some(&body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
}

#[tokio::test]
async fn folders_of_the_settings_must_be_in_the_vault() {
    let outside = CONFIG
        .replace("\"Inbox\"", "\"../other\"")
        .replace("\"Daily\"", "\"../other\"");
    let server = Server::start(&outside).await;
    let before = server.files();
    let today = json!({ "content": "X" });

    for (method, route, body) in [
        (Method::POST, "capture", Some(json!({ "text": "X" }))),
        (Method::POST, "notes", Some(json!({ "title": "new" }))),
        (Method::GET, "periodic/daily/current", None),
        (Method::POST, "periodic/daily/current", None),
        (Method::GET, "daily/2026-01-02", None),
        (Method::POST, "daily/2026-01-02", None),
        (Method::POST, "daily/agent-create", Some(today)),
    ] {
        let (status, text) = server.send(method.clone(), route, body.as_ref()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {route}: {text}");
    }
    assert!(before == server.files(), "a refused request changed a file");
}

#[tokio::test]
async fn a_request_sets_only_folders_of_notes_and_scripts_in_their_place() {
    // The user wrote these into the file, so they may stay.
    let own = format!(
        "{CONFIG}[hooks]\non_note_update = \"/opt/own.sh\"\non_note_route = \"scripts/hook.sh\"\n\
         [[jobs]]\nname = \"own\"\nevery = \"1h\"\ncommand = \"/opt/job\"\n"
    );
    let server = Server::start(&own).await;
    let url = format!("http://{}/api/v/vault/config", server.address);
    let client = reqwest::Client::new();
    let current: Value = client.get(&url).send().await.unwrap().json().await.unwrap();
    let put = async |changes: &[(&str, Value)]| {
        let mut config = current["config"].clone();
        for (pointer, value) in changes {
            *config.pointer_mut(pointer).unwrap() = value.clone();
        }
        let response = client
            .put(&url)
            .header("if-match", current["hash"].as_str().unwrap())
            .json(&config)
            .send()
            .await
            .unwrap();
        (response.status(), response.text().await.unwrap())
    };

    for (pointer, key) in [
        ("/capture/folder", "capture.folder"),
        ("/clip/folder", "clip.folder"),
        ("/clip/attachments_folder", "clip.attachments_folder"),
        ("/ingest/raw_dir", "ingest.raw_dir"),
        ("/ingest/notes_dir", "ingest.notes_dir"),
        ("/transcribe/notes_dir", "transcribe.notes_dir"),
        ("/periodic/daily/folder", "periodic.daily.folder"),
    ] {
        for path in ["../other", "/tmp", ".git/hooks", ".notesmith/scripts"] {
            let (status, text) = put(&[(pointer, json!(path))]).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{key}: {text}");
            assert!(text.contains(key), "{key}: {text}");
        }
    }

    let job =
        |name: &str, command: &str| json!([{ "name": name, "every": "1h", "command": command }]);
    for script in [
        "/bin/sh",
        "../other/a.sh",
        "note.md",
        "attachments/clips/0.png",
        ".notesmith/vault.toml",
        ".notesmith/scripts/a.png",
        "scripts/new.sh",
        // Paths that belong to another setting.
        "/opt/own.sh",
        "/opt/job",
    ] {
        let (status, text) = put(&[("/hooks/on_note_create", json!(script))]).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{script}: {text}");
        assert!(text.contains("hooks.on_note_create"), "{script}: {text}");
        let (status, text) = put(&[("/jobs", job("new", script))]).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{script}: {text}");
        assert!(text.contains("jobs[0].command"), "{script}: {text}");
    }

    let (status, text) = put(&[
        ("/capture/folder", json!("Elsewhere")),
        ("/hooks/on_note_create", json!(".notesmith/scripts/new.sh")),
        ("/jobs", job("new", ".notesmith/connectors/new.py")),
    ])
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
}

#[tokio::test]
async fn settings_of_the_user_can_be_saved_again() {
    let own = format!(
        "{CONFIG}[hooks]\non_note_update = \"/opt/own.sh\"\n[transcribe]\nnotes_dir = \"../t\"\n\
         [[jobs]]\nname = \"own\"\nevery = \"1h\"\ncommand = \"/opt/job\"\n"
    );
    let server = Server::start(&own).await;
    let url = format!("http://{}/api/v/vault/config", server.address);
    let client = reqwest::Client::new();
    let current: Value = client.get(&url).send().await.unwrap().json().await.unwrap();
    assert!(current["warnings"]["transcribe.notes_dir"].is_string());
    let response = client
        .put(&url)
        .header("if-match", current["hash"].as_str().unwrap())
        .json(&current["config"])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn ordinary_names_still_work() {
    let server = Server::start(CONFIG).await;
    let long = format!("{}.md", "l".repeat(252));
    for path in [
        "Übung/größe 日本.md",
        "e\u{301}.md",
        ".hidden/.dot.md",
        "with space /a .md",
        "a..b.md",
        "..a.md",
        "x...md",
        "trail./n.md",
        "UP.MD",
        "q?#%2F.md",
        ".github/n.md",
        long.as_str(),
    ] {
        let (status, text) = server.put(path, "Text\n").await;
        assert_eq!(status, StatusCode::OK, "{path}: {text}");
        let written = fs::read_to_string(server.root.join(path)).unwrap();
        assert!(written.contains("Text"), "{path}");
        let route = format!("notes/{}", encode(path));
        assert_eq!(
            server.send(Method::GET, &route, None).await.0,
            200,
            "{path}"
        );
        assert_eq!(server.send(Method::DELETE, &route, None).await.0, 204);
    }

    let (status, text) = server.put(&format!("{}.md", "l".repeat(300)), "x").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    let body = json!({ "name": "l".repeat(300) });
    for route in ["notes-rename/note.md", "folders-rename/scripts"] {
        let (status, text) = server.send(Method::POST, route, Some(&body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{route}: {text}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn links_that_the_user_made_go_on_working() {
    use std::os::unix::fs::symlink;
    let server = Server::start(CONFIG).await;
    symlink(server.dir.path().join("other"), server.root.join("Linked")).unwrap();
    symlink(".notesmith/templates", server.root.join("Templates")).unwrap();

    let (status, text) = server.send(Method::GET, "notes/Linked/keep.md", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("SECRET"));
    assert_eq!(server.put("Linked/new.md", "new\n").await.0, StatusCode::OK);
    assert!(server.dir.path().join("other/new.md").exists());
    assert_eq!(
        server.put("Templates/more.md", "new\n").await.0,
        StatusCode::OK
    );
    assert!(server.root.join(".notesmith/templates/more.md").exists());
}
