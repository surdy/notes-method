//! Which agent jobs a request can set up. No agent runs here: nothing starts the schedulers,
//! and the only job that is triggered is refused.

use std::{fs, path::Path};

use notesmith_config::GlobalConfig;
use notesmith_http::{StorageDirs, build_app_state, create_vault_state, serve_with_listener};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tempfile::TempDir;

const CONFIG: &str = r#"
name = "vault"

[[jobs]]
name = "writer"
at = "07:30"
agent = { prompt = "daily-note", allow_writes = true }

[[jobs]]
name = "reader"
every = "1h"
agent = { prompt = "weekly" }

[[jobs]]
name = "off"
enabled = false
at = "08:00"
agent = { prompt = "daily-note", allow_writes = true }

[[jobs]]
name = "odd"
every = "1h"
agent = { prompt = "../../note", allow_writes = true }

[[jobs]]
name = "script"
every = "1h"
command = ".notesmith/connectors/sync.py"
"#;

struct Server {
    dir: TempDir,
    url: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn start(write_vault: impl FnOnce(&Path)) -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join(".notesmith/prompts")).unwrap();
        write_vault(&root);
        let dirs = StorageDirs::under(&dir.path().join("storage"));
        let mut state = build_app_state(&GlobalConfig::default(), &dirs).unwrap();
        let vault = create_vault_state("vault", &root, &dirs).unwrap();
        state.vaults.insert("vault".to_string(), vault);
        state.global_config_path = dir.path().join("config.toml");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/v/vault", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            serve_with_listener(listener, state).await.unwrap();
        });
        Self { dir, url, task }
    }

    async fn with_config() -> Self {
        Self::start(|root| fs::write(root.join(".notesmith/vault.toml"), CONFIG).unwrap()).await
    }

    fn file(&self) -> String {
        fs::read_to_string(self.dir.path().join("vault/.notesmith/vault.toml")).unwrap()
    }

    /// Change the jobs in the settings and save them, as an app does.
    async fn save(&self, change: impl FnOnce(&mut Vec<Value>)) -> (StatusCode, Value) {
        let client = reqwest::Client::new();
        let url = format!("{}/config", self.url);
        let current: Value = client.get(&url).send().await.unwrap().json().await.unwrap();
        let mut config = current["config"].clone();
        change(config["jobs"].as_array_mut().unwrap());
        let response = client
            .put(&url)
            .header("if-match", current["hash"].as_str().unwrap())
            .json(&config)
            .send()
            .await
            .unwrap();
        (response.status(), response.json().await.unwrap())
    }

    async fn refuses(&self, key: &str, message: &str, change: impl FnOnce(&mut Vec<Value>)) {
        let before = self.file();
        let (status, body) = self.save(change).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{key}: {body}");
        let errors = body["errors"].as_object().unwrap();
        assert_eq!(errors.len(), 1, "{body}");
        let error = errors[key].as_str().unwrap();
        assert!(error.contains(message), "{error}");
        assert_eq!(self.file(), before);
    }

    async fn run(&self, job: &str) -> (StatusCode, String) {
        let url = format!("{}/jobs/{job}/run", self.url);
        let response = reqwest::Client::new().post(url).send().await.unwrap();
        (response.status(), response.text().await.unwrap())
    }
}

const FILE: &str = ".notesmith/vault.toml";

#[tokio::test]
async fn a_request_neither_adds_nor_changes_agent_jobs() {
    let server = Server::with_config().await;
    for agent in [
        json!({ "prompt": "daily-note", "allow_writes": true }),
        json!({ "prompt": "daily-note" }),
        // Both read as the same settings as the first.
        json!(["daily-note", true]),
        json!({ "prompt": "daily-note", "allow_writes": true, "more": 1 }),
        json!("daily-note"),
    ] {
        for enabled in [true, false] {
            let job = json!({ "name": "new", "every": "1h", "enabled": enabled, "agent": agent });
            server
                .refuses("jobs[5].agent", FILE, |jobs| jobs.push(job))
                .await;
        }
    }
    let prompt = json!({ "name": "new", "every": "1h", "agent": { "prompt": "../../note" } });
    server
        .refuses("jobs[5].agent", "prompt name", |jobs| jobs.push(prompt))
        .await;

    // The permission, the prompt and the name of the jobs that are there.
    server
        .refuses("jobs[0].agent", FILE, |jobs| {
            jobs[0]["agent"]["prompt"] = json!("weekly");
        })
        .await;
    server
        .refuses("jobs[0].agent", FILE, |jobs| {
            jobs[0]["name"] = json!("other")
        })
        .await;
    server
        .refuses("jobs[1].agent", FILE, |jobs| {
            jobs[1]["agent"]["allow_writes"] = json!(true);
        })
        .await;
    server
        .refuses("jobs[1].agent", FILE, |jobs| {
            jobs[1]["agent"]["prompt"] = json!("daily-note");
        })
        .await;
    server
        .refuses("jobs[0].agent", FILE, |jobs| {
            jobs[0]["command"] = json!(".notesmith/connectors/sync.py");
        })
        .await;
    server
        .refuses("jobs[4].agent", FILE, |jobs| {
            jobs[4]["agent"] = jobs[0]["agent"].clone();
        })
        .await;
    server
        .refuses("jobs[5].agent", FILE, |jobs| jobs.push(jobs[0].clone()))
        .await;
    server
        .refuses("jobs[2].enabled", FILE, |jobs| {
            jobs[2]["enabled"] = json!(true)
        })
        .await;
}

#[tokio::test]
async fn a_request_can_save_turn_off_and_remove_agent_jobs() {
    let server = Server::with_config().await;
    let (status, body) = server.save(|_| ()).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = server
        .save(|jobs| {
            jobs.swap(0, 3);
            jobs[3]["at"] = json!("09:00");
            jobs[3]["timeout"] = json!("60s");
            jobs[1]["enabled"] = json!(false);
        })
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["config"]["jobs"][3]["name"], "writer");
    assert_eq!(body["config"]["jobs"][3]["agent"]["allow_writes"], true);

    // Turning it on again takes the file.
    server
        .refuses("jobs[1].enabled", FILE, |jobs| {
            jobs[1]["enabled"] = json!(true)
        })
        .await;

    let (status, body) = server
        .save(|jobs| jobs.retain(|job| job["name"] == "script"))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_agent_job_that_is_turned_off_does_not_run() {
    let server = Server::with_config().await;
    let (status, text) = server.run("off").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert!(text.contains(FILE), "{text}");
    let (status, text) = server.run("odd").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert!(text.contains(".notesmith/prompts/"), "{text}");
}

#[tokio::test]
async fn the_agent_job_of_a_kit_waits_for_its_user() {
    let server = Server::start(|root| {
        let kit = notesmith_kit::Kit::builtin("work-notes").unwrap();
        let options = notesmith_kit::ApplyOptions::for_vault("vault");
        kit.apply(root, &options).unwrap();
    })
    .await;
    let (status, text) = server.run("daily-briefing").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    let on = |jobs: &mut Vec<Value>| {
        let job = jobs.iter_mut().find(|job| job["name"] == "daily-briefing");
        job.unwrap()["enabled"] = json!(true);
    };
    let (status, body) = server.save(on).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

/// The prompt decides what an agent job does as much as the job itself.
#[tokio::test]
async fn no_request_writes_the_prompt_of_a_job() {
    let server = Server::with_config().await;
    let prompt = server
        .dir
        .path()
        .join("vault/.notesmith/prompts/daily-note.md");
    fs::write(&prompt, "Mine").unwrap();
    fs::write(server.dir.path().join("vault/note.md"), "Other").unwrap();
    let client = reqwest::Client::new();
    let target = "%2Enotesmith/prompts/daily-note.md";
    let file = ".notesmith/prompts/daily-note.md";
    let folder = json!({ "destination": ".notesmith/prompts", "name": ".notesmith" });
    for (method, route, body) in [
        (
            Method::PUT,
            format!("notes/{target}"),
            json!({ "content": "Other" }),
        ),
        (
            Method::PATCH,
            format!("notes/{target}"),
            json!({ "frontmatter": { "a": 1 } }),
        ),
        (Method::DELETE, format!("notes/{target}"), json!({})),
        (
            Method::POST,
            format!("notes-append/{target}"),
            json!({ "content": "Other" }),
        ),
        (
            Method::POST,
            format!("notes-move/{target}"),
            json!({ "destination": "a.md" }),
        ),
        (
            Method::POST,
            "notes-move/note.md".into(),
            json!({ "destination": file }),
        ),
        (
            Method::POST,
            "folders-rename/%2Enotesmith/prompts".into(),
            folder,
        ),
    ] {
        let url = format!("{}/{route}", server.url);
        let request = client.request(method.clone(), url).json(&body);
        let status = request.send().await.unwrap().status();
        assert!(status.is_client_error(), "{method} {route}: {status}");
        assert_eq!(fs::read_to_string(&prompt).unwrap(), "Mine", "{route}");
    }
}
