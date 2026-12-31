//! No request may replace a note that it does not name as the one to change, however many
//! arrive at once.

use std::{
    fs,
    path::PathBuf,
    sync::{Arc, atomic::AtomicUsize},
};

use notesmith_config::migration;
use notesmith_core::VaultEngine;
use notesmith_http::{AppState, StorageDirs, VaultState, serve_with_listener};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_vault::NativeVaultEngine;
use reqwest::StatusCode;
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

const TEMPLATE: &str = "---
name: person
prompts:
  - { name: name, required: true }
  - { name: text, required: true }
output_path: \"People/{{ name }}.md\"
---
{{ text }}
";

const DAILY: &str = "---
name: daily-note
output_path: \"Daily/{{ date }}.md\"
---
A day
";

const REQUESTS: usize = 12;
const ROUNDS: usize = 5;

struct Server {
    _dir: TempDir,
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
    async fn start() -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        for (path, content) in [
            (".notesmith/vault.toml", CONFIG),
            (".notesmith/templates/person.md", TEMPLATE),
            (".notesmith/templates/daily-note.md", DAILY),
        ] {
            let path = root.join(path);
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
            _dir: dir,
            root,
            address,
            task,
        }
    }

    async fn post(&self, route: &str, body: Value) -> (StatusCode, Value) {
        let url = format!("http://{}/api/v/vault/{route}", self.address);
        let response = reqwest::Client::new()
            .post(url)
            .json(&body)
            .send()
            .await
            .unwrap();
        (response.status(), response.json().await.unwrap())
    }

    /// Send all requests at the same instant, and return the answers in the same order.
    async fn post_at_once(
        self: &Arc<Self>,
        requests: Vec<(String, Value)>,
    ) -> Vec<(StatusCode, Value)> {
        let start = Arc::new(tokio::sync::Barrier::new(requests.len()));
        let tasks: Vec<_> = requests
            .into_iter()
            .map(|(route, body)| {
                let (server, start) = (self.clone(), start.clone());
                tokio::spawn(async move {
                    start.wait().await;
                    server.post(&route, body).await
                })
            })
            .collect();
        let mut answers = Vec::new();
        for task in tasks {
            answers.push(task.await.unwrap());
        }
        answers
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
    }

    /// The names in a folder.
    fn names(&self, folder: &str) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.root.join(folder))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn many(request: impl Fn(usize) -> (String, Value)) -> Vec<(String, Value)> {
    (0..REQUESTS).map(request).collect()
}

/// The one request that was successful; all others were told that the name is taken.
fn winner(answers: &[(StatusCode, Value)]) -> usize {
    let mut winners = Vec::new();
    for (index, (status, body)) in answers.iter().enumerate() {
        if status.is_success() {
            winners.push(index);
        } else {
            assert_eq!(*status, StatusCode::CONFLICT, "{body}");
            assert!(body["error"].as_str().unwrap().contains("exists"), "{body}");
        }
    }
    assert_eq!(winners.len(), 1, "{answers:?}");
    winners[0]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_note_from_a_template_is_kept() {
    let server = Arc::new(Server::start().await);
    server.write("People/Sam.md", "The first Sam\n");
    let answers = server
        .post_at_once(many(|number| {
            (
                "templates/person/instantiate".to_string(),
                json!({ "prompts": { "name": "Sam", "text": format!("text {number}") } }),
            )
        }))
        .await;

    assert_eq!(server.read("People/Sam.md"), "The first Sam\n");
    for (number, (status, body)) in answers.iter().enumerate() {
        assert_eq!(*status, StatusCode::CREATED, "{body}");
        let path = body["path"].as_str().unwrap();
        assert!(
            server.read(path).contains(&format!("text {number}\n")),
            "{path}"
        );
    }
    assert_eq!(server.names("People").len(), REQUESTS + 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_note_is_created_once() {
    let server = Arc::new(Server::start().await);
    for round in 0..ROUNDS {
        let answers = server
            .post_at_once(many(|number| {
                (
                    "notes".to_string(),
                    json!({ "title": format!("N{round}"), "content": format!("text {number}") }),
                )
            }))
            .await;
        let number = winner(&answers);
        let content = server.read(&format!("Inbox/N{round}.md"));
        assert!(content.ends_with(&format!("\ntext {number}")), "{content}");

        let date = format!("2026-01-0{}", round + 1);
        let answers = server
            .post_at_once(many(|number| {
                (
                    "daily/agent-create".to_string(),
                    json!({ "date": date, "content": format!("text {number}") }),
                )
            }))
            .await;
        let number = winner(&answers);
        assert_eq!(
            server.read(&format!("Daily/{date}.md")),
            format!("text {number}")
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_daily_note_is_created_once_and_then_opened() {
    let server = Arc::new(Server::start().await);
    server.write("Daily/2026-01-01.md", "Mine\n");
    let (status, body) = server.post("daily/2026-01-01", json!({})).await;
    assert_eq!((status, &body["created"]), (StatusCode::OK, &json!(false)));
    assert_eq!(server.read("Daily/2026-01-01.md"), "Mine\n");

    for day in 1..=28 {
        let date = format!("2026-02-{day:02}");
        let answers = server
            .post_at_once(many(|_| (format!("daily/{date}"), json!({}))))
            .await;
        let created = answers
            .iter()
            .filter(|(status, body)| {
                assert!(status.is_success(), "{body}");
                assert_eq!(body["path"], format!("Daily/{date}.md"));
                body["created"] == true
            })
            .count();
        assert_eq!(created, 1, "{date}");
    }
    assert_eq!(server.names("Daily").len(), 29);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn moving_and_renaming_replaces_nothing() {
    let server = Arc::new(Server::start().await);
    for round in 0..ROUNDS {
        for (route, key, to) in [
            ("notes-move", "destination", "In/target.md"),
            ("notes-rename", "name", "target"),
            ("folders-rename", "name", "target"),
        ] {
            let folder = format!("{route} {round}");
            let is_folder = route == "folders-rename";
            for number in 0..REQUESTS {
                let end = if is_folder { "/n.md" } else { ".md" };
                server.write(&format!("{folder}/{number}{end}"), &format!("{number}"));
            }
            let to = to.replace("In/", &format!("{folder}/"));
            let answers = server
                .post_at_once(many(|number| {
                    let end = if is_folder { "" } else { ".md" };
                    (
                        format!("{route}/{folder}/{number}{end}"),
                        json!({ key: to }),
                    )
                }))
                .await;
            let number = winner(&answers);
            let target = if is_folder {
                "target/n.md"
            } else {
                "target.md"
            };
            assert_eq!(
                server.read(&format!("{folder}/{target}")),
                number.to_string()
            );
            assert_eq!(
                server.names(&folder).len(),
                REQUESTS,
                "{folder}: a note is gone"
            );
        }
    }
}

#[tokio::test]
async fn a_taken_name_is_a_conflict() {
    let server = Server::start().await;
    server.write("a.md", "a");
    server.write("b.md", "b");
    server.write("One/One.md", "one");
    server.write("One/Two.md", "two");

    let (status, body) = server
        .post("notes-move/a.md", json!({ "destination": "b.md" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        body,
        json!({ "error": "note already exists: b.md", "path": "b.md" })
    );

    // The note of the folder would get a name that is taken, so the folder stays too.
    let (status, body) = server
        .post("folders-rename/One", json!({ "name": "Two" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["path"], "One/Two.md");

    for (path, content) in [
        ("a.md", "a"),
        ("b.md", "b"),
        ("One/One.md", "one"),
        ("One/Two.md", "two"),
    ] {
        assert_eq!(server.read(path), content);
    }
}

#[tokio::test]
async fn a_note_moved_onto_itself_stays() {
    let server = Server::start().await;
    server.write("In/a.md", "a");
    for (route, body) in [
        ("notes-move/In/a.md", json!({ "destination": "In/a.md" })),
        ("notes-rename/In/a.md", json!({ "name": "a" })),
        ("folders-rename/In", json!({ "name": "In" })),
    ] {
        let (status, body) = server.post(route, body).await;
        assert_eq!(status, StatusCode::OK, "{route}: {body}");
        assert_eq!(server.read("In/a.md"), "a", "{route}");
    }
}
