//! `[task_statuses]` of `vault.toml`, from the file to the answers. The file can be from anybody.

use std::{fs, sync::Arc, time::Duration};

use notesmith_config::GlobalConfig;
use notesmith_http::{
    SharedAppState, StorageDirs, VaultWatcher, build_app_state, create_vault_state,
    serve_shared_with_listener, watch_vault,
};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::RwLock;

const NOTE: &str =
    "- [ ] a\n- [/] b\n- [x] c\n- [X] d\n- [-] e\n- [!] f\n- [?] g\n- ['] h\n- [B] i\n";

const STATUSES: &str = r#"
name = "vault"

[task_statuses]
"!" = { label = "Needs Review", group = "done", icon = "alert" }
"?" = { label = "<img src=x onerror=alert(1)>'; DROP TABLE tasks; --", group = "done" }
"'" = { label = "Quote", group = "done" }
"-" = { group = "open" }
"ab" = { label = "Two", group = "open" }
"#;

struct Server {
    dir: TempDir,
    url: String,
    state: SharedAppState,
    task: tokio::task::JoinHandle<()>,
    _watcher: VaultWatcher,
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
        fs::create_dir_all(root.join(".notesmith")).unwrap();
        fs::write(root.join(".notesmith/vault.toml"), config).unwrap();
        fs::write(root.join("n.md"), NOTE).unwrap();
        let dirs = StorageDirs::under(&dir.path().join("storage"));
        let mut state = build_app_state(&GlobalConfig::default(), &dirs).unwrap();
        let vault = create_vault_state("vault", &root, &dirs).unwrap();
        state.vaults.insert("vault".to_string(), vault);
        state.global_config_path = dir.path().join("config.toml");
        let state = Arc::new(RwLock::new(state));
        let watcher = watch_vault(state.clone(), "vault".to_string())
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/v/vault", listener.local_addr().unwrap());
        let served = state.clone();
        let task = tokio::spawn(async move {
            serve_shared_with_listener(listener, served, false)
                .await
                .unwrap();
        });
        Self {
            dir,
            url,
            state,
            task,
            _watcher: watcher,
        }
    }

    async fn get(&self, path: &str) -> Value {
        let response = reqwest::get(format!("{}/{path}", self.url)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        response.json().await.unwrap()
    }

    /// The character, name and group of each task.
    async fn listed(&self) -> Vec<String> {
        statuses(&self.get("tasks").await, |task| {
            task["status"].as_str().unwrap().to_string()
        })
    }

    async fn write_config(&self, config: &str) {
        fs::write(self.dir.path().join("vault/.notesmith/vault.toml"), config).unwrap();
    }

    /// Waits until the lists say this.
    async fn has(&self, expected: &[&str]) {
        for _ in 0..100 {
            if self.listed().await == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(self.listed().await, expected);
    }
}

fn statuses(tasks: &Value, name: impl Fn(&Value) -> String) -> Vec<String> {
    let tasks = tasks.as_array().unwrap().iter();
    tasks
        .map(|it| {
            let field = |field: &str| it[field].as_str().unwrap().to_string();
            format!(
                "{} {} {}",
                field("status_char"),
                name(it),
                field("status_group")
            )
        })
        .collect()
}

const WITHOUT: [&str; 9] = [
    "  todo open",
    "/ in_progress open",
    "x done done",
    "X done done",
    "- cancelled done",
    "! ! open",
    "? ? open",
    "' ' open",
    "B B open",
];

const WITH: [&str; 9] = [
    "  todo open",
    "/ in_progress open",
    "x done done",
    "X done done",
    "- cancelled open",
    "! needs_review done",
    "? img_src_x_onerror_alert_1_drop_table_tasks done",
    "' quote done",
    "B B open",
];

#[tokio::test(flavor = "multi_thread")]
async fn lists_notes_and_clicks_go_by_the_statuses_of_the_vault() {
    let server = Server::start(STATUSES).await;
    assert_eq!(server.listed().await, WITH);

    // The app gets the same groups with the note.
    let note = server.get("notes/n.md").await;
    let groups = statuses(&note["tasks"], |_| String::new());
    let expected = WITH.map(|it| {
        let (mark, rest) = it.split_at(it.chars().next().unwrap().len_utf8());
        format!("{mark}  {}", rest.rsplit(' ').next().unwrap())
    });
    assert_eq!(groups, expected);

    // A click asks for the other group, as before.
    let response = reqwest::get(format!("{}/html/n.md", server.url))
        .await
        .unwrap();
    let page = response.text().await.unwrap();
    for (line, status) in [
        ("- [ ] a", "done"),
        ("- [!] f", "todo"),
        ("- [-] e", "done"),
    ] {
        let mark = format!("{} {status}\"", notesmith_tasks::task_content_hash(line));
        assert!(page.contains(&mark), "{line}: {page}");
    }
    // Nothing of the file is on the page.
    for text in ["Needs", "needs_review", "alert", "onerror", "Quote"] {
        assert!(!page.contains(text), "{page}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_status_can_be_asked_for_and_set_by_its_name() {
    let server = Server::start(STATUSES).await;
    for (name, text) in [
        ("needs_review", "f"),
        ("!", "f"),
        ("img_src_x_onerror_alert_1_drop_table_tasks", "g"),
        ("quote", "h"),
        ("'", "h"),
        ("cancelled", "e"),
    ] {
        let name: String = reqwest::Url::parse_with_params("http://a", [("status", name)])
            .unwrap()
            .query()
            .unwrap()
            .to_string();
        let tasks = server.get(&format!("tasks?{name}")).await;
        let texts: Vec<_> = tasks
            .as_array()
            .unwrap()
            .iter()
            .map(|it| &it["text"])
            .collect();
        assert_eq!(texts, [text], "{name}");
    }

    let client = reqwest::Client::new();
    let set = async |status: &str| {
        let request = client
            .post(format!("{}/tasks/toggle", server.url))
            .json(&json!({
                "note_path": "n.md",
                "task_hash": notesmith_tasks::task_content_hash("- [ ] a"),
                "status": status,
            }));
        let response = request.send().await.unwrap();
        (response.status(), response.text().await.unwrap())
    };
    let (status, error) = set("Needs Review").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(error.contains("needs_review, "), "{error}");
    let (status, _) = set("needs_review").await;
    assert_eq!(status, StatusCode::OK);
    let text = fs::read_to_string(server.dir.path().join("vault/n.md")).unwrap();
    assert!(text.starts_with("- [!] a\n- [/] b\n"), "{text}");
}

/// Also the notes that did not change themselves, and those that do afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_the_file_changes_the_index() {
    let server = Server::start("name = \"vault\"\n").await;
    assert_eq!(server.listed().await, WITHOUT);

    server.write_config(STATUSES).await;
    server.has(&WITH).await;
    let old = fs::metadata(server.dir.path().join("vault/n.md")).unwrap();
    assert_eq!(old.len(), NOTE.len() as u64);

    fs::write(
        server.dir.path().join("vault/n.md"),
        format!("{NOTE}- [!] new\n"),
    )
    .unwrap();
    let mut more = WITH.to_vec();
    more.push("! needs_review done");
    server.has(&more).await;

    // A file that cannot be read changes nothing.
    server.write_config("name = ").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(server.listed().await, more);

    // Without the section all is as it was at first.
    server.write_config("name = \"vault\"\n").await;
    let mut more = WITHOUT.to_vec();
    more.push("! ! open");
    server.has(&more).await;
    let state = server.state.read().await;
    let config = state.vaults["vault"].vault_config.load();
    assert!(config.task_statuses.problems().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_gone_says_nothing_more() {
    let server = Server::start(STATUSES).await;
    let folder = server.dir.path().join("vault/.notesmith");
    let other = server.dir.path().join("vault/.other");
    server.has(&WITH).await;

    fs::remove_file(folder.join("vault.toml")).unwrap();
    server.has(&WITHOUT).await;

    server.write_config(STATUSES).await;
    server.has(&WITH).await;
    fs::rename(folder.join("vault.toml"), folder.join("old.toml")).unwrap();
    server.has(&WITHOUT).await;

    fs::rename(folder.join("old.toml"), folder.join("vault.toml")).unwrap();
    server.has(&WITH).await;
    fs::rename(&folder, &other).unwrap();
    server.has(&WITHOUT).await;
    fs::rename(&other, &folder).unwrap();
    server.has(&WITH).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_waits_for_another_process_that_writes() {
    let server = Server::start("name = \"vault\"\n").await;
    let path = {
        let state = server.state.read().await;
        state.dirs.cache_path_for_vault("vault").unwrap()
    };
    let other = rusqlite::Connection::open(path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE;").unwrap();
    server.write_config(STATUSES).await;
    // Longer than the index waits for it.
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(server.get("tasks").await[5]["status_group"], "open");
    other.execute_batch("ROLLBACK;").unwrap();
    server.has(&WITH).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_settings_name_what_is_wrong_and_keep_it() {
    let server = Server::start(STATUSES).await;
    let current = server.get("config").await;
    let warnings = current["warnings"].as_object().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let warning = warnings["task_statuses.\"ab\""].as_str().unwrap();
    assert!(warning.contains("single character"), "{warning}");

    let mut config = current["config"].clone();
    config["homepage"] = json!("Home.md");
    let response = reqwest::Client::new()
        .put(format!("{}/config", server.url))
        .header("if-match", current["hash"].as_str().unwrap())
        .json(&config)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let saved = server.get("config").await;
    assert_eq!(saved["config"]["homepage"], "Home.md");
    assert_eq!(
        saved["config"]["task_statuses"],
        current["config"]["task_statuses"]
    );
    assert_eq!(server.listed().await, WITH);
}
