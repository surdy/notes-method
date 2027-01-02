//! Queries that do not end hold up nothing but other queries. A test of its own, because the
//! number of queries that run at once counts for the whole process.

use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{Arc, atomic::AtomicUsize},
    time::{Duration, Instant},
};

use notesmith_config::{GlobalConfig, VaultRegistration, migration};
use notesmith_core::VaultEngine;
use notesmith_http::{AppState, StorageDirs, VaultState, serve_with_listener};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_vault::NativeVaultEngine;
use serde_json::{Value, json};
use tempfile::TempDir;

const ENDLESS: &str =
    "WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c) SELECT COUNT(*) FROM c";

struct Server {
    dir: TempDir,
    address: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn load(dir: &TempDir, name: &str, root: PathBuf) -> VaultState {
    let vault_config = migration::load_and_migrate(&root).unwrap();
    let cache_path = dir.path().join(format!("{name}.db"));
    let cache = VaultCache::open(&cache_path).unwrap();
    cache
        .reindex(name, &NativeVaultEngine.scan(&root).unwrap())
        .unwrap();
    VaultState {
        cache: Arc::new(cache),
        search_index: Arc::new(SearchIndex::open_in_memory().unwrap()),
        engine: NativeVaultEngine,
        vault_config: arc_swap::ArcSwap::from_pointee(vault_config),
        watcher_state: notesmith_http::watcher::WatcherState::new(),
        files: Default::default(),
        rebuilding: Default::default(),
        template_engine: Arc::new(notesmith_templates::TemplateEngine::new(
            root.clone(),
            Some(cache_path),
        )),
        root,
        preview_signing_key: notesmith_ops::LocalOps::new_preview_signing_key(),
        parse_warnings: Default::default(),
    }
}

impl Server {
    async fn start() -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        let fields = format!(
            "version = 1\n[fields.customer]\ntype = \"string\"\nsuggest_from = \"{ENDLESS}\"\n"
        );
        let template = format!(
            "---\nname: slow\ncontext_queries:\n  rows: \"{ENDLESS}\"\noutput_path: slow.md\n---\n{{{{ rows | length }}}}\n"
        );
        for (path, content) in [
            (".notesmith/vault.toml", "name = \"vault\"\n"),
            (".notesmith/fields.toml", &fields),
            (".notesmith/templates/slow.md", &template),
            ("a.md", "a"),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        // Without this, the vault would go as soon as the list of vaults is changed.
        let mut config = GlobalConfig::default();
        let registration = VaultRegistration { path: root.clone() };
        config.vaults.insert("vault".to_string(), registration);
        let config_path = dir.path().join("config.toml");
        config.save_to(&config_path).unwrap();

        let vault = load(&dir, "vault", root);
        let (event_tx, _) = notesmith_http::create_event_channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let state = AppState {
            vaults: [("vault".to_string(), vault)].into_iter().collect(),
            event_tx,
            event_buffer: Arc::new(notesmith_http::EventBuffer::new(
                notesmith_http::events::EVENT_BUFFER_CAPACITY,
            )),
            dirs: StorageDirs::under(&dir.path().join("storage")),
            global_config_path: config_path,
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
        Self { dir, address, task }
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        reqwest::Client::new().request(method, format!("http://{}{path}", self.address))
    }

    fn sql(&self, sql: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::POST, "/api/v/vault/query/sql")
            .json(&json!({ "sql": sql }))
    }
}

/// The status and the text of the error, when it comes.
fn answer(request: reqwest::RequestBuilder) -> tokio::task::JoinHandle<(u16, String)> {
    tokio::spawn(async move {
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let body: Value = response.json().await.unwrap();
        let error = body.get("error").and_then(Value::as_str);
        (status, error.unwrap_or_default().to_string())
    })
}

/// Reads, saves and changes the list of vaults, for so long and at least once. Returns how long the slowest round took.
async fn use_the_vault(server: &Server, name: &str, time: Duration) -> Duration {
    let started = Instant::now();
    let mut round = 0;
    let mut slowest = Duration::ZERO;
    while round == 0 || started.elapsed() < time {
        let asked = Instant::now();
        for path in ["/ping", "/api/v/vault/notes", "/api/v/vault/tasks"] {
            let response = server.request(reqwest::Method::GET, path).send().await;
            assert!(response.unwrap().status().is_success(), "{path}");
        }
        let saved = server
            .request(reqwest::Method::PUT, "/api/v/vault/notes/a.md")
            .json(&json!({ "content": format!("{round}") }))
            .send()
            .await
            .unwrap();
        assert!(saved.status().is_success());
        // This waits until no one reads the list of vaults.
        let added = server
            .request(reqwest::Method::POST, "/api/app/vaults")
            .json(&json!({
                "name": format!("{name}-{round}"),
                "path": server.dir.path().join(format!("{name}-{round}")),
                "create": true,
            }))
            .send()
            .await
            .unwrap();
        assert!(
            added.status().is_success(),
            "{}",
            added.text().await.unwrap()
        );
        slowest = slowest.max(asked.elapsed());
        round += 1;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    slowest
}

/// Uses the vault of `server` while `queries` of it run, of which `refused` have an answer before the others end. Returns how much longer all may take on this
/// computer as it is now, than it does on one with nothing else to do.
async fn use_beside<T>(
    server: &Server,
    idle: &Server,
    name: &str,
    queries: &[tokio::task::JoinHandle<T>],
    refused: usize,
) -> Duration {
    // **However slow the computer is**, nothing waits for the end of a query. First they have a moment to begin.
    tokio::time::sleep(Duration::from_millis(500)).await;
    use_the_vault(server, name, Duration::ZERO).await;
    let now = queries.iter().filter(|it| it.is_finished()).count();
    assert!(now <= refused, "the vault could be used only after a query");
    // And nothing waits much longer than in another daemon at the same time. Other programs can slow down both.
    let time = Duration::from_secs(4);
    let again = format!("{name}-again");
    let (slowest, of_idle) = tokio::join!(
        use_the_vault(server, &again, time),
        use_the_vault(idle, &again, time)
    );
    let longest = Duration::from_secs(3).max(of_idle * 5);
    assert!(slowest < longest, "{slowest:?} and not {longest:?}");
    longest
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn endless_queries_hold_up_nothing_and_are_stopped() {
    // If a query did not end, the test would wait for its thread, even after it has failed.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(300));
        let _ = writeln!(std::io::stderr(), "the test does not end");
        std::process::exit(1);
    });
    let server = Server::start().await;
    let idle = Server::start().await;
    let limit = Duration::from_secs(10);

    // More than there are threads for requests, and more than may run at once.
    let started = Instant::now();
    let queries: Vec<_> = (0..6).map(|_| answer(server.sql(ENDLESS))).collect();
    let more = use_beside(&server, &idle, "more", &queries, 2).await;
    let mut answers = Vec::new();
    for query in queries {
        answers.push(query.await.unwrap());
    }
    let took = started.elapsed();
    assert!(took < limit + Duration::from_secs(1) + more, "{took:?}");
    answers.sort();
    let stopped = "The query took longer than 10 seconds and was stopped";
    let busy = "Too many queries are running; try again when they have ended";
    let expected = [
        vec![(422, stopped.to_string()); 4],
        vec![(503, busy.to_string()); 2],
    ]
    .concat();
    assert_eq!(answers, expected);

    // The same for the queries of fields and templates, whose errors are only in the log.
    let started = Instant::now();
    let others = [
        answer_status(server.request(reqwest::Method::GET, "/api/v/vault/fields/customer/suggest")),
        answer_status(
            server
                .request(
                    reqwest::Method::POST,
                    "/api/v/vault/templates/slow/instantiate",
                )
                .json(&json!({})),
        ),
    ];
    let more = use_beside(&server, &idle, "other", &others, 0).await;
    for other in others {
        assert!((200..300).contains(&other.await.unwrap()));
    }
    let took = started.elapsed();
    let least = limit - Duration::from_secs(1);
    let most = limit + Duration::from_secs(1) + more;
    assert!(took > least && took < most, "{took:?}");

    let next = server.sql("SELECT path FROM v_notes").send().await.unwrap();
    assert_eq!(next.status(), 200);
}

fn answer_status(request: reqwest::RequestBuilder) -> tokio::task::JoinHandle<u16> {
    tokio::spawn(async move { request.send().await.unwrap().status().as_u16() })
}
