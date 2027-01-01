//! The page of a note in parts and clicks on its tasks, over real files. Vaults can come from anybody.

#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use notesmith_config::GlobalConfig;
use notesmith_http::{
    EventType, SharedAppState, StorageDirs, VaultWatcher, build_app_state, create_vault_state,
    serve_shared_with_listener, watch_vault,
};
use reqwest::{Response, StatusCode, header};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::RwLock;

const SECRET: &str = "SECRET";

struct Server {
    dir: TempDir,
    root: PathBuf,
    address: String,
    state: SharedAppState,
    client: reqwest::Client,
    task: tokio::task::JoinHandle<()>,
    _watcher: VaultWatcher,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn put(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

impl Server {
    async fn start(files: &[(&str, &str)]) -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        put(&root.join(".notesmith/vault.toml"), "name = \"vault\"\n");
        for (path, content) in files {
            put(&root.join(path), content);
        }
        put(
            &dir.path().join("outside/far.md"),
            format!("- [ ] {SECRET}\n"),
        );
        Self::serve(dir, root).await
    }

    async fn serve(dir: TempDir, root: PathBuf) -> Self {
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
        let address = format!("http://{}", listener.local_addr().unwrap());
        let served = state.clone();
        let task = tokio::spawn(async move {
            serve_shared_with_listener(listener, served, false)
                .await
                .unwrap();
        });
        Self {
            dir,
            root,
            address,
            state,
            client: reqwest::Client::new(),
            task,
            _watcher: watcher,
        }
    }

    fn put(&self, path: &str, content: impl AsRef<[u8]>) {
        put(&self.root.join(path), content);
    }

    fn text(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
    }

    fn outside(&self) -> PathBuf {
        self.dir.path().join("outside")
    }

    async fn ask(&self, path: &str) -> Response {
        let path: String = path.bytes().map(|byte| format!("%{byte:02X}")).collect();
        let address = format!("{}/api/v/vault/page/{path}", self.address);
        self.client.get(address).send().await.unwrap()
    }

    async fn page(&self, path: &str) -> Value {
        let response = self.ask(path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        response.json().await.unwrap()
    }

    async fn copy(&self, path: &str) -> (u16, String) {
        let address = format!(
            "{}/api/v/vault/html/{path}?inline_styles=true",
            self.address
        );
        let answer = self.client.get(address).send().await.unwrap();
        (answer.status().as_u16(), answer.text().await.unwrap())
    }

    /// For the app: the HTML and the Markdown in one answer.
    async fn whole_copy(&self, path: &str) -> Value {
        let address = format!("{}/api/v/vault/copy/{path}", self.address);
        let answer = self.client.get(address).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK, "{path}");
        assert_eq!(answer.headers()["cache-control"], "no-store");
        answer.json().await.unwrap()
    }

    async fn error(&self, path: &str) -> (u16, String) {
        error(self.ask(path).await).await
    }

    async fn post(&self, request: &Value) -> Response {
        let address = format!("{}/api/v/vault/tasks/toggle", self.address);
        let request = self.client.post(address).json(request);
        request.send().await.unwrap()
    }

    /// Clicks on this task of a page.
    async fn click(&self, path: &str, page: &Value, task: usize, status: &str) -> Response {
        self.post(&click(path, page, task, status)).await
    }
}

/// The status and what is in `error`.
async fn error(response: Response) -> (u16, String) {
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap();
    (status, body["error"].as_str().unwrap().to_string())
}

fn click(path: &str, page: &Value, task: usize, status: &str) -> Value {
    let task = &page["tasks"][task];
    let place = json!({
        "mark": task["mark"],
        "hash": task["hash"],
        "alike": task["alike"],
        "note_hash": page["hash"],
    });
    json!({ "note_path": path, "task": place, "status": status })
}

fn hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

fn files(page: &Value) -> Vec<&str> {
    let parts = page["parts"].as_array().unwrap().iter();
    parts.map(|part| part["file"].as_str().unwrap()).collect()
}

fn html(page: &Value, part: usize) -> &str {
    page["parts"][part]["html"].as_str().unwrap()
}

const NOTE: &str = "---\nupdated: long ago\n---\n- [ ] a\n* [/] b ![[sub/other]]\n\n1. [x] c - [ ] d\n\n> [!note]\n> + [!] e\n\n![[p q.png]]\n";

#[tokio::test(flavor = "multi_thread")]
async fn a_page_has_its_parts_and_the_places_of_its_tasks() {
    let server = Server::start(&[
        ("n.md", NOTE),
        ("sub/other.md", "- [ ] inner [[n]]\n"),
        ("p q.png", ""),
    ])
    .await;
    let response = server.ask("n.md").await;
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let page: Value = response.json().await.unwrap();

    let mut names: Vec<_> = page.as_object().unwrap().keys().collect();
    names.sort_unstable();
    assert_eq!(names, ["hash", "headings", "key", "parts", "tasks"]);
    let key = page["key"].as_str().unwrap();
    let is_digit = |it: char| matches!(it, '0'..='9' | 'a'..='f');
    assert!(key.len() == 16 && key.chars().all(is_digit), "{key}");
    assert_eq!(page["hash"], hash(NOTE));
    assert_eq!(files(&page), ["n.md", "sub/other.md"]);
    assert_eq!(page["parts"][0]["frame"], "");
    let first = html(&page, 0);
    assert!(first.contains(&format!("data-ns-part=\"{key} 1\"")));
    assert!(
        first.contains("src=\"/api/v/vault/file/p%20q.png?k="),
        "{first}"
    );
    // Only the tasks of the note itself have marks.
    assert!(html(&page, 1).contains("inner") && !html(&page, 1).contains("data-ns-mark"));

    let expected = [(" ", "open"), ("/", "open"), ("x", "done"), ("!", "open")];
    let tasks = page["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), expected.len());
    for (task, (status, group)) in tasks.iter().zip(expected) {
        assert_eq!(
            (&task["status_char"], &task["group"]),
            (&json!(status), &json!(group))
        );
        let mark = task["mark"].as_u64().unwrap();
        assert!(NOTE[mark as usize..].starts_with(status));
        assert_eq!(
            first
                .matches(&format!("data-ns-mark=\"{key} {mark}\""))
                .count(),
            1
        );
        assert_eq!(task["alike"], 1);
    }
    assert_ne!(server.page("n.md").await["key"], page["key"]);
}

/// The addresses in all `src` of this HTML.
fn addresses(html: &str) -> Vec<&str> {
    let parts = html.split(" src=\"").skip(1);
    parts.filter_map(|it| it.split('"').next()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_has_the_addresses_of_the_files_that_it_shows_and_no_others() {
    let shown = "![[a/p q's.png]]\n\n![x](e\u{301}.png)\n\n<img src=\"html.png\">\n\n![[in]]\n";
    let own = "<img src=\"/api/v/vault/file/secret.png\">\n<img src=\"note.md\">\n<img srcset=\"secret.png 2x\">\n\n![x](/api/v/vault/file/secret.png?k=0)\n";
    let server = Server::start(&[
        ("shown.md", shown),
        ("own.md", own),
        (
            "in.md",
            "<video controls><source src=\"f.mp4\"></video> ![[s.mp3]]",
        ),
        ("note.md", ""),
        ("a/p q's.png", "PNG"),
        ("e\u{301}.png", "PNG"),
        ("html.png", "PNG"),
        ("f.mp4", "PNG"),
        ("s.mp3", "PNG"),
        ("secret.png", SECRET),
    ])
    .await;
    let load = async |address: &str| {
        let address = format!("{}{address}", server.address);
        let answer = server.client.get(address).send().await.unwrap();
        (answer.status().as_u16(), answer.text().await.unwrap())
    };
    let page = server.page("shown.md").await;
    let mut count = 0;
    for part in 0..2 {
        for address in addresses(html(&page, part)) {
            if address.starts_with('/') {
                assert_eq!(load(address).await, (200, "PNG".into()), "{address}");
                count += 1;
            }
        }
    }
    assert_eq!(count, 5, "{page}");

    let page = server.page("own.md").await;
    for address in addresses(html(&page, 0)) {
        assert!(!load(address).await.1.contains(SECRET), "{address}");
    }
    assert!(!html(&page, 0).contains("?k=") || html(&page, 0).contains("?k=0\""));
    assert!(!html(&page, 0).contains("note.md?k="));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_has_the_place_that_is_asked_for() {
    let note = "---\n---\n# One\r\n\r## A & B\n\ntext ^id\n";
    let server = Server::start(&[("n.md", note)]).await;
    for (query, start) in [
        ("?at=A%20%26%20B", Some(("<h2", 3))),
        ("?at=One%23A%20%26%20B", Some(("<h2", 3))),
        ("?at=One", Some(("<h1", 5))),
        ("?at=%5Eid", Some(("<p", 1))),
        ("?at=Two", None),
        ("?at=", None),
        ("?other=One", None),
        ("", None),
    ] {
        let address = format!("{}/api/v/vault/page/n.md{query}", server.address);
        let answer = server.client.get(address).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK, "{query}");
        let page: Value = answer.json().await.unwrap();
        let html = page["parts"][0]["html"].as_str().unwrap();
        let mark = format!(" data-ns-at=\"{}\"", page["key"].as_str().unwrap());
        let found = html
            .find(&mark)
            .map(|at| &html[html[..at].rfind('<').unwrap()..at]);
        assert_eq!(found, start.map(|(tag, _)| tag), "{query}: {html}");
        let below = page.get("lines_below").map(|it| it.as_u64().unwrap());
        assert_eq!(below, start.map(|(_, below)| below), "{query}");
    }
}

/// The search says where its text is, and the page finds that again, also if the file has changed since then.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_has_the_place_that_a_search_has_found() {
    let note = "---\ntitle: Moon\n---\n# One\n\ntext\r\n\n> [!note]- T\n> \u{e4}\u{1f600} big Rocket launch **x**\n";
    let server = Server::start(&[("n.md", note), ("Rocket.md", "nothing\n")]).await;
    let get = async |path: String| -> Value {
        let address = format!("{}/api/v/vault/{path}", server.address);
        let answer = server.client.get(address).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK, "{path}");
        answer.json().await.unwrap()
    };
    let found = get("search?q=rocket+launch".into()).await;
    let of = |path: &str| {
        let mut all = found.as_array().unwrap().iter();
        all.find(|it| it["path"] == path).unwrap().clone()
    };
    let rest = "Rocket launch **x**\n".len();
    assert_eq!(
        of("n.md")["hit"],
        json!({ "rest": rest, "text": "Rocket launch" })
    );
    // Only its title has it.
    assert_eq!(of("Rocket.md").get("hit"), None);

    let ask = async |rest: usize, text: &str| {
        get(format!("page/n.md?hit_rest={rest}&hit_text={text}")).await
    };
    let page = ask(rest, "Rocket%20launch").await;
    assert_eq!(page["hit"], json!({ "column": 10, "before": 8 }));
    assert_eq!(page["lines_below"], 1);
    let mark = format!(" data-ns-at=\"{}\"", page["key"].as_str().unwrap());
    assert!(html(&page, 0).contains(&format!("<p{mark}")));

    server.put("n.md", format!("{note}\nmore\n"));
    let page = ask(rest, "Rocket%20launch").await;
    assert_eq!(page["hit"], json!({ "column": 10, "before": 8 }));
    assert_eq!(page["lines_below"], 3);
    // Of several it can be another one, but not if it is where it was.
    let several = format!("{note}\na Rocket launch\n");
    server.put("n.md", several.clone());
    let page = ask(rest, "Rocket%20launch").await;
    assert_eq!(page["hit"], json!({ "column": null, "before": null }));
    assert_eq!(page["lines_below"], 1);
    let page = ask("Rocket launch\n".len(), "Rocket%20launch").await;
    assert_eq!(page["hit"], json!({ "column": 2, "before": 2 }));
    // They can overlap. It was the second pair, but nobody knows that.
    server.put("n.md", "head\nred red red\nend changed\n");
    let page = ask("red red\nend\n".len(), "red%20red").await;
    assert_eq!(page["hit"], json!({ "column": null, "before": null }));
    assert_eq!(page["lines_below"], 2);
    server.put("n.md", several);
    // In the properties, gone, and nothing.
    let page = ask(9_999, "Moon").await;
    assert_eq!(page["hit"], json!({ "column": 7, "before": 7 }));
    assert!(!html(&page, 0).contains("data-ns-at"));
    for (rest, text) in [(rest, "Nowhere"), (9_999, ""), (usize::MAX, "\u{e4}x")] {
        let page = ask(rest, text).await;
        assert_eq!(page.get("hit"), None, "{text}");
        assert_eq!(page.get("lines_below"), None, "{text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_lists_its_headings() {
    let note = "---\na: b\n---\n# One *two*\n\n> ## Same\n\n## Same\n\n![[e]]\n";
    let server = Server::start(&[("n.md", note), ("e.md", "# Inner\n")]).await;
    let page = server.page("n.md").await;
    assert_eq!(
        page["headings"],
        json!([
            { "mark": 13, "level": 1, "text": "One two" },
            { "mark": 28, "level": 2, "text": "Same" },
            { "mark": 37, "level": 2, "text": "Same" },
        ])
    );
    let key = page["key"].as_str().unwrap();
    for mark in [13, 28, 37] {
        assert!(html(&page, 0).contains(&format!(" data-ns-heading=\"{key} {mark}\"")));
    }
    assert!(html(&page, 1).contains("Inner") && !html(&page, 1).contains("data-ns-heading"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_goes_by_the_settings_of_the_vault() {
    let config = "name = \"vault\"\n[editor]\nstrict_line_breaks = true\n[task_statuses]\n\"!\" = { label = \"Sure\", group = \"done\" }\n";
    let server = Server::start(&[
        (".notesmith/vault.toml", config),
        ("n.md", "one\ntwo\n\n- [!] a\n"),
    ])
    .await;
    let page = server.page("n.md").await;
    assert!(!html(&page, 0).contains("<br>"));
    assert_eq!(page["tasks"][0]["group"], "done");
}

/// Files that are new are there on the next page, and paths are those on the disk.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_knows_the_files_that_are_there_now() {
    let server = Server::start(&[("n.md", "![[\u{e9}]] ![[\u{fc}.png]]\n")]).await;
    assert_eq!(files(&server.page("n.md").await), ["n.md"]);
    server.put("sub/e\u{301}.md", "found");
    server.put("sub/u\u{308}.png", "");
    for _ in 0..100 {
        let page = server.page("n.md").await;
        if files(&page).len() == 2 && html(&page, 0).contains("<img") {
            assert_eq!(files(&page), ["n.md", "sub/e\u{301}.md"]);
            assert!(html(&page, 1).contains("found"));
            assert!(html(&page, 0).contains("/file/sub/u%CC%88.png"));
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the new files were not found");
}

/// Nobody has asked for what a note embeds, so it has to lie in the vault itself.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_from_outside_of_the_vault_is_embedded() {
    let names = [
        "far",
        "hidden",
        "dot",
        "settings",
        "odd",
        "text",
        "folder/far",
        "pipe",
        "closed",
        "bytes",
        "round",
        "nothing",
    ];
    let note: String = names.map(|it| format!("![[{it}]]\n\n")).concat();
    let server = Server::start(&[
        ("n.md", &note),
        ("ok.md", "![[near]]"),
        ("real/inside.md", "INSIDE"),
        (".hidden/n.md", SECRET),
        (".dot.md", SECRET),
        (".obsidian/n.md", SECRET),
        // Some systems take it for `.git`.
        ("\u{200c}.git/n.md", SECRET),
        ("text.txt", SECRET),
        ("closed.md", "CLOSED"),
    ])
    .await;
    let root = &server.root;
    for (target, name) in [
        ("../outside/far.md", "far.md"),
        (".hidden/n.md", "hidden.md"),
        (".dot.md", "dot.md"),
        (".obsidian/n.md", "settings.md"),
        ("\u{200c}.git/n.md", "odd.md"),
        ("text.txt", "text.md"),
        ("../outside", "folder"),
        ("round.md", "round.md"),
        ("gone.md", "nothing.md"),
        ("real/inside.md", "near.md"),
    ] {
        symlink(target, root.join(name)).unwrap();
    }
    let pipe = std::process::Command::new("mkfifo")
        .arg(root.join("pipe.md"))
        .status();
    assert!(pipe.unwrap().success());
    server.put("bytes.md", b"\xff\xfe SECRET");
    fs::set_permissions(root.join("closed.md"), PermissionsExt::from_mode(0o000)).unwrap();
    // Tests can run as root.
    let is_readable = fs::read(root.join("closed.md")).is_ok();
    // The watcher may not have seen them yet, and then they are only missing.
    server.state.read().await.vaults["vault"].files.mark_old();

    let page = server.page("n.md").await;
    let text = page.to_string();
    assert!(!text.contains(SECRET), "{text}");
    // A copy goes to others.
    let copy = server.copy("n.md").await.1;
    assert!(
        copy.contains(">far</span>") && !copy.contains(SECRET),
        "{copy}"
    );
    assert_eq!(text.contains("CLOSED"), is_readable);
    let files = files(&page);
    for name in [
        "far.md",
        "hidden.md",
        "dot.md",
        "settings.md",
        "odd.md",
        "text.md",
        "bytes.md",
    ] {
        let part = files.iter().position(|it| *it == name);
        // It is there, as a card without a text.
        let part = part.unwrap_or_else(|| panic!("{name}: {files:?}"));
        assert_eq!(html(&page, part), "", "{name}");
    }
    let page = server.page("ok.md").await;
    assert!(html(&page, 1).contains("INSIDE"));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_no_note_has_an_error_as_elsewhere() {
    let server = Server::start(&[("n.md", "a"), (".git/n.md", SECRET), ("closed.md", "")]).await;
    let pipe = std::process::Command::new("mkfifo")
        .arg(server.root.join("pipe.md"))
        .status();
    assert!(pipe.unwrap().success());
    fs::create_dir(server.root.join("folder.md")).unwrap();
    let closed = server.root.join("closed.md");
    fs::set_permissions(&closed, PermissionsExt::from_mode(0o000)).unwrap();
    for path in ["gone.md", "gone/n.md", "folder.md", "pipe.md", "n.md/x.md"] {
        assert_eq!(server.error(path).await.0, 404, "{path}");
    }
    for path in ["../outside/far.md", ".git/n.md", "a\\b.md", "a/../n.md"] {
        assert_eq!(server.error(path).await.0, 400, "{path}");
    }
    if fs::read(&closed).is_err() {
        let expected = (403, "note_not_readable".to_string());
        assert_eq!(server.error("closed.md").await, expected);
    }
    let address = format!("{}/api/v/other/page/n.md", server.address);
    let response = server.client.get(address).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    server.state.write().await.vaults.remove("vault");
    assert_eq!(server.error("n.md").await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_over_the_limits_is_refused_with_a_reason() {
    let server = Server::start(&[]).await;
    server.put("long.md", "a ".repeat((16 << 20) / 2 + 1));
    server.put("much.md", "```\na\n```\n".repeat(50_000));
    server.put("tasks.md", "- [ ] a\n".repeat(100_001));
    for (path, reason) in [
        ("long.md", "the note is too long"),
        ("much.md", "the page of the note would be too long"),
        ("tasks.md", "the note has too many tasks"),
    ] {
        assert_eq!(server.page(path).await, json!({ "refused": reason }));
    }
}

/// It leaves the computer, so it says nothing of that.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_has_the_embedded_notes_and_no_address_of_the_daemon() {
    let config = "name = \"vault\"\n[editor]\nstrict_line_breaks = true\n";
    let server = Server::start(&[
        (".notesmith/vault.toml", config),
        (
            "n.md",
            "---\nk: v\n---\none\ntwo\n\n![[in#Part]]\n\n![[a.png]] ![[s.mp3]] <img src=\"sub/a.png\">",
        ),
        ("sub/in.md", "before\n\n# Part\n\n- [x] done [[n]]"),
        ("sub/a.png", "PNG"),
        ("sub/real.png", "GIF89a"),
        ("sub/s.mp3", "MP3"),
    ])
    .await;
    let (status, copy) = server.copy("n.md").await;
    assert_eq!(status, 200);
    assert!(copy.starts_with("<!DOCTYPE html>"), "{copy}");
    for there in [
        "one\ntwo</p>",
        ">Part</h1>",
        "\u{2611} done n</li>",
        ">a.png</span>",
        ">s.mp3</span>",
    ] {
        assert!(copy.contains(there), "{there} in {copy}");
    }
    let folder = server.root.to_str().unwrap();
    for not in [
        "before",
        "k: v",
        "/api/",
        "?k=",
        "sub/",
        "127.0.0.1",
        "class=",
        "data-",
        "<img",
        folder,
    ] {
        assert!(!copy.contains(not), "{not} in {copy}");
    }
    let both = server.whole_copy("n.md").await;
    assert_eq!(both["html"], copy);
    let markdown = both["markdown"].as_str().unwrap();
    assert!(
        markdown.starts_with("one\ntwo\n\n![[in#Part]]"),
        "{markdown}"
    );
    assert_eq!(server.copy("none.md").await.0, 404);
    server.put("long.md", "a ".repeat((16 << 20) / 2 + 1));
    let (status, reason) = server.copy("long.md").await;
    assert_eq!(status, 422);
    assert!(reason.contains("because the note is too long"), "{reason}");
}

/// Also where Obsidian finds them, and a simpler reader does not.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_has_no_properties() {
    for note in [
        "---\npassword: SECRET\n---\nVisible",
        "\u{feff}---\npassword: SECRET\n---\nVisible",
        "\u{feff}\u{feff}---\r\npassword: SECRET\r\n---\r\n\r\nVisible",
        "---\rpassword: SECRET\r---\rVisible",
        "---\npassword: SECRET\n--- \t\nVisible",
    ] {
        let server = Server::start(&[("n.md", note)]).await;
        let copy = server.whole_copy("n.md").await;
        assert_eq!(copy["markdown"], "Visible", "{note:?}");
        let html = copy["html"].as_str().unwrap();
        assert!(
            html.contains("Visible") && !html.contains("SECRET"),
            "{html}"
        );
    }
    // Text, and no properties.
    let server = Server::start(&[("n.md", "--- \na: b\n---\nVisible")]).await;
    let copy = server.whole_copy("n.md").await;
    assert_eq!(copy["markdown"], "--- \na: b\n---\nVisible");
}

/// The note that is asked for can be a link that somebody put into the vault. What it embeds can not.
#[tokio::test(flavor = "multi_thread")]
async fn a_note_that_is_a_link_is_the_same_for_the_page_and_the_copy() {
    let server = Server::start(&[
        ("deep/real.md", "WORDS"),
        (".notesmith/kept.md", "WORDS"),
        (".hidden/n.md", "WORDS"),
        (
            "all.md",
            "![[near]] ![[far]] ![[kept]] ![[hidden]] ![[gone]]",
        ),
    ])
    .await;
    put(&server.outside().join("far.md"), "WORDS ![[near]]");
    let links = [
        ("deep/real.md", "near.md"),
        ("../outside/far.md", "far.md"),
        ("../outside", "folder"),
        (".notesmith/kept.md", "kept.md"),
        (".hidden/n.md", "hidden.md"),
        ("nowhere.md", "gone.md"),
    ];
    for (target, name) in links {
        symlink(target, server.root.join(name)).unwrap();
    }
    server.state.read().await.vaults["vault"].files.mark_old();

    for path in ["near.md", "far.md", "folder/far.md", "kept.md", "hidden.md"] {
        let page = server.page(path).await["parts"].to_string();
        let copy = server.whole_copy(path).await;
        assert!(page.contains("WORDS"), "{path}: {page}");
        for kind in ["html", "markdown"] {
            let copy = copy[kind].as_str().unwrap();
            assert!(copy.contains("WORDS"), "{path}: {copy}");
        }
        assert!(server.copy(path).await.1.contains("WORDS"), "{path}");
    }
    for path in ["gone.md", ".notesmith/kept.md", "../outside/far.md"] {
        let path: String = path.bytes().map(|byte| format!("%{byte:02X}")).collect();
        let ask = async |route: &str| {
            let address = format!("{}/api/v/vault/{route}/{path}", server.address);
            let answer = server.client.get(address).send().await.unwrap();
            answer.status().as_u16()
        };
        let status = ask("page").await;
        assert!(matches!(status, 400 | 404), "{path}: {status}");
        assert_eq!(ask("copy").await, status, "{path}");
    }

    let words = |text: &str| text.matches("WORDS").count();
    let page = server.page("all.md").await["parts"].to_string();
    let copy = server.whole_copy("all.md").await;
    let copy = copy["html"].as_str().unwrap();
    assert_eq!((words(&page), words(copy)), (1, 1), "{page} {copy}");
}

/// With the rules for the page, but nothing from outside of the vault.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_takes_along_only_pictures_of_the_vault_itself() {
    let names = [
        "real",
        "near",
        "far",
        "folder/far",
        "hidden",
        "dot",
        "settings",
        "text",
        "pipe",
        "huge",
        "gone",
    ];
    let note: String = names.map(|it| format!("![[{it}.png]]\n\n")).concat();
    // The smallest one that is whole.
    const GIF: &str = "GIF89a\x01\0\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\0;";
    let secret = GIF;
    let server = Server::start(&[
        ("n.md", &note),
        ("deep/real.png", GIF),
        (".hidden/n.png", secret),
        (".dot.png", secret),
        (".obsidian/n.png", secret),
        ("text.txt", secret),
    ])
    .await;
    let root = &server.root;
    put(&server.outside().join("far.png"), secret);
    for (target, name) in [
        ("deep/real.png", "near.png"),
        ("../outside/far.png", "far.png"),
        ("../outside", "folder"),
        (".hidden/n.png", "hidden.png"),
        (".dot.png", "dot.png"),
        (".obsidian/n.png", "settings.png"),
        ("text.txt", "text.png"),
        ("nowhere.png", "gone.png"),
    ] {
        symlink(target, root.join(name)).unwrap();
    }
    let pipe = std::process::Command::new("mkfifo")
        .arg(root.join("pipe.png"))
        .status();
    assert!(pipe.unwrap().success());
    // It has no bytes on the disk, and nobody is to read them.
    fs::write(root.join("huge.png"), GIF).unwrap();
    let huge = fs::File::options().write(true).open(root.join("huge.png"));
    huge.unwrap().set_len(1 << 40).unwrap();
    server.state.read().await.vaults["vault"].files.mark_old();

    let copy = server.copy("n.md").await.1;
    let picture = |name: &str| {
        format!(
            "<img src=\"data:image/gif;base64,R0lGODlhAQABAAAAACwAAAAAAQABAAACADs=\" alt=\"{name}.png\" style=\"max-width:100%\">"
        )
    };
    for name in ["real", "near"] {
        assert!(copy.contains(&picture(name)), "{name} in {copy}");
    }
    assert_eq!(copy.matches("<img").count(), 2, "{copy}");
    for name in &names[2..] {
        let name = name.rsplit('/').next().unwrap();
        assert!(
            copy.contains(&format!(">{name}.png</span>")),
            "{name} in {copy}"
        );
    }
}

/// The slowest ones that are known, more than are made at once.
#[tokio::test(flavor = "multi_thread")]
async fn slow_pages_hold_up_nothing_else() {
    let server = Arc::new(
        Server::start(&[
            ("n.md", "- [ ] a\n"),
            ("slow.md", &"![[big]]\n".repeat(20_000)),
            ("big.md", &"[[n]] *a* ".repeat(30_000)),
        ])
        .await,
    );
    let pages: Vec<_> = (0..8)
        .map(|_| {
            let server = server.clone();
            tokio::spawn(async move { server.ask("slow.md").await.status() })
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let start = Instant::now();
    let mut count = 0;
    while !pages.iter().any(|page| page.is_finished()) {
        for path in ["ping", "api/v/vault/notes/n.md", "api/capabilities"] {
            let address = format!("{}/{path}", server.address);
            let answer = server.client.get(address).send();
            let answer = tokio::time::timeout(Duration::from_secs(5), answer).await;
            assert_eq!(answer.expect(path).unwrap().status(), StatusCode::OK);
        }
        // A change of the vaults waits for the lock of the state.
        let lock = tokio::time::timeout(Duration::from_secs(5), server.state.write()).await;
        drop(lock.expect("a page holds the lock"));
        count += 1;
    }
    assert!(count > 1, "the pages took only {:?}", start.elapsed());
    for page in pages {
        let status = page.await.unwrap();
        let is_busy = status == StatusCode::SERVICE_UNAVAILABLE;
        assert!(status == StatusCode::OK || is_busy, "{status}");
    }
}

/// The same for clicks, on a note that takes long to read, more than are done at once.
#[tokio::test(flavor = "multi_thread")]
async fn slow_clicks_hold_up_nothing_else() {
    let text = format!("- [ ] a\n\n{}", "[x] [ *a* ".repeat(40_000));
    let server = Arc::new(Server::start(&[("n.md", "- [ ] a\n"), ("slow.md", &text)]).await);
    let click = json!({
        "note_path": "slow.md",
        "task": {
            "mark": 3,
            "hash": notesmith_tasks::task_content_hash("- [ ] a"),
            // The note is read as a whole before it is found out that there is only one.
            "alike": 2,
            "note_hash": hash(&text),
        },
        "status": "done",
    });
    let clicks: Vec<_> = (0..8)
        .map(|_| {
            let (server, click) = (server.clone(), click.clone());
            tokio::spawn(async move { server.post(&click).await.status() })
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut count = 0;
    while !clicks.iter().any(|click| click.is_finished()) {
        let address = format!("{}/api/v/vault/notes/n.md", server.address);
        let answer = server.client.get(address).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        // A change of the vaults waits for the lock of the state.
        let lock = tokio::time::timeout(Duration::from_secs(5), server.state.write()).await;
        drop(lock.expect("a click holds the lock"));
        count += 1;
    }
    assert!(count > 1, "a click held the lock until it was done");
    for click in clicks {
        let status = click.await.unwrap();
        let is_busy = status == StatusCode::SERVICE_UNAVAILABLE;
        assert!(status == StatusCode::CONFLICT || is_busy, "{status}");
    }
    assert_eq!(server.text("slow.md"), text);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_changes_the_task_and_saves_the_note_as_before() {
    let server = Server::start(&[("n.md", NOTE), ("sub/other.md", ""), ("p q.png", "")]).await;
    let mut events = server.state.read().await.event_tx.subscribe();
    for (task, status, line) in [
        (0, "done", "- [x] a\n"),
        (1, "todo", "* [ ] b ![[sub/other]]\n"),
        (2, "todo", "1. [ ] c - [ ] d\n"),
        (3, "x", "> + [x] e\n"),
        (3, "todo", "> + [ ] e\n"),
        (0, "in_progress", "- [/] a\n"),
    ] {
        let page = server.page("n.md").await;
        let response = server.click("n.md", &page, task, status).await;
        assert_eq!(response.status(), StatusCode::OK, "{line}");
        let answer: Value = response.json().await.unwrap();
        let text = server.text("n.md");
        assert_eq!(answer, json!({ "path": "n.md", "hash": hash(&text) }));
        assert!(text.contains(line), "{text}");
        // By the same rules for saving as every other change.
        assert!(
            !text.contains("long ago") && text.contains("created: "),
            "{text}"
        );
        assert_eq!(server.page("n.md").await["hash"], answer["hash"]);
        // The place and the hash of before are of another text now.
        let again = server.click("n.md", &page, task, status).await;
        assert_eq!(error(again).await, (409, "note_changed".to_string()));
        assert_eq!(server.text("n.md"), text);
    }
    let mut count = 0;
    while let Ok(event) = events.try_recv() {
        let is_click = event.event_type == EventType::TaskUpdated;
        count += usize::from(is_click && event.path == "n.md");
    }
    assert_eq!(count, 6);
}

/// Also with Windows line endings, which saving makes the same as it always did.
#[tokio::test(flavor = "multi_thread")]
async fn a_click_saves_what_a_toggle_by_hash_saves() {
    let note = "---\r\ntitle: a\r\n---\r\n- [ ] a  \r\n\r\n\r\ntext";
    let server = Server::start(&[("a.md", note), ("b.md", note)]).await;
    let page = server.page("a.md").await;
    // As older apps do.
    let by_hash =
        json!({ "note_path": "b.md", "task_hash": hash("- [ ] a  "), "new_status": "done" });
    for _ in 0..3 {
        server.put("a.md", note);
        server.put("b.md", note);
        let clicked = server.click("a.md", &page, 0, "done").await;
        assert_eq!(clicked.status(), StatusCode::OK);
        assert_eq!(server.post(&by_hash).await.status(), StatusCode::OK);
        // They have the time in minutes.
        if server.text("a.md") == server.text("b.md") {
            assert!(server.text("a.md").contains("- [x] a"));
            return;
        }
    }
    assert_eq!(server.text("a.md"), server.text("b.md"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_note_that_changed_after_its_page_was_made_is_left_alone() {
    let note = "# A\n\n- [ ] pay\n\n# B\n\n- [ ] pay\n";
    let server = Server::start(&[("n.md", note)]).await;
    let page = server.page("n.md").await;
    assert_eq!(page["tasks"][0]["alike"], 2);
    for other in [
        // Two equal tasks have changed places.
        "# B\n\n- [ ] pay\n\n# A\n\n- [ ] pay\n",
        "new\n# A\n\n- [ ] pay\n\n# B\n\n- [ ] pay\n",
        "# A\n\n- [ ] pay\n\n# B\n\n- [ ] pay\n- [ ] pay\n",
        "# A\n\n# B\n\n- [ ] pay\n",
        "",
    ] {
        server.put("n.md", other);
        let refused = server.click("n.md", &page, 0, "done").await;
        assert_eq!(error(refused).await, (409, "note_changed".to_string()));
        assert_eq!(server.text("n.md"), other);
    }
    fs::remove_file(server.root.join("n.md")).unwrap();
    let refused = server.click("n.md", &page, 0, "done").await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    assert!(!server.root.join("n.md").exists());

    // And only the one that was clicked, if nothing has changed.
    server.put("n.md", note);
    let clicked = server.click("n.md", &page, 1, "done").await;
    assert_eq!(clicked.status(), StatusCode::OK);
    assert_eq!(
        server.text("n.md"),
        "# A\n\n- [ ] pay\n\n# B\n\n- [x] pay\n"
    );

    let page = server.page("n.md").await;
    server.state.write().await.vaults.remove("vault");
    let text = server.text("n.md");
    let refused = server.click("n.md", &page, 0, "done").await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    assert_eq!(server.text("n.md"), text);
}

#[tokio::test(flavor = "multi_thread")]
async fn of_many_clicks_on_one_page_one_counts() {
    let note: String = (0..20).map(|it| format!("- [ ] {it}\n")).collect();
    let server = Server::start(&[("n.md", &note)]).await;
    let page = server.page("n.md").await;
    let clicks = (0..20).map(|task| server.click("n.md", &page, task, "done"));
    let answers = futures::future::join_all(clicks).await;
    let count = |status| answers.iter().filter(|it| it.status() == status).count();
    assert_eq!(
        (count(StatusCode::OK), count(StatusCode::CONFLICT)),
        (1, 19)
    );
    assert_eq!(server.text("n.md").matches("[x]").count(), 1);
}

/// The list of files and the index have such a note only once, by its real folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_note_in_a_folder_that_is_a_link_is_like_the_real_one() {
    let note = "![[./other]]\n![[../top]]\n![[near]]\n![[#H]]\n\n# H\n\n- [ ] a\n";
    let server = Server::start(&[
        ("in/source/n.md", note),
        ("in/source/other.md", "RIGHT"),
        ("in/source/deep/near.md", "NEAR"),
        ("x/near.md", "WRONG"),
        ("in/top.md", "TOP"),
        ("top.md", "WRONG"),
    ])
    .await;
    symlink("in/source", server.root.join("alias")).unwrap();
    let real = server.page("in/source/n.md").await;
    let page = server.page("alias/n.md").await;
    let files = |page: &Value| -> Vec<String> {
        let parts = page["parts"].as_array().unwrap().iter();
        parts
            .map(|it| it["file"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(files(&page), files(&real));
    assert_eq!(files(&page)[0], "in/source/n.md");
    let text = page["parts"].to_string();
    for word in ["RIGHT", "NEAR", "TOP"] {
        assert!(text.contains(word), "{text}");
    }
    assert!(!text.contains("WRONG"), "{text}");
    let clicked = server.click("alias/n.md", &page, 0, "done").await;
    assert_eq!(clicked.status(), StatusCode::OK);
    assert!(server.text("in/source/n.md").contains("- [x] a"));
    assert!(server.root.join("alias").is_symlink());

    // One that is a link itself is in the list by its own name.
    symlink("../top.md", server.root.join("in/source/link.md")).unwrap();
    assert_eq!(
        files(&server.page("alias/link.md").await),
        ["in/source/link.md"]
    );

    // No request may name the real folder of this one, so it keeps the name that was asked for.
    server.put(".git/n.md", "a");
    symlink(".git", server.root.join("git")).unwrap();
    let page = server.page("git/n.md").await;
    assert_eq!(files(&page), ["git/n.md"]);
    assert_eq!(
        server.ask(".git/n.md").await.status(),
        StatusCode::BAD_REQUEST
    );
}

/// The limit is one of bytes, and the cut can be in the middle of a character.
#[tokio::test(flavor = "multi_thread")]
async fn a_note_that_is_too_long_by_a_part_of_a_character_is_refused() {
    let text = "a".repeat(16 << 20);
    let server = Server::start(&[("n.md", &format!("{text}\u{e9}"))]).await;
    let refused = json!({ "refused": "the note is too long" });
    assert_eq!(server.page("n.md").await, refused);
    server.put("n.md", &text[1..]);
    assert!(server.page("n.md").await != refused);
    // What is no text is still an error.
    server.put("n.md", b"a\xff");
    assert_eq!(
        server.ask("n.md").await.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_click_writes_over_a_link() {
    let task = "- [ ] a\n";
    let server = Server::start(&[
        ("real.md", task),
        ("sub/real.md", task),
        (".git/real.md", task),
        ("closed.md", task),
    ])
    .await;
    let root = &server.root;
    for (target, name) in [
        ("../outside/far.md", "far.md"),
        ("real.md", "near.md"),
        ("sub/real.md", "other.md"),
        ("../outside", "folder"),
        (".git", "git"),
        ("sub", "inner"),
    ] {
        symlink(target, root.join(name)).unwrap();
    }
    for (path, code) in [
        ("far.md", "note_is_link"),
        ("near.md", "note_is_link"),
        ("other.md", "note_is_link"),
        ("folder/far.md", "note_outside_vault"),
        ("git/real.md", "note_outside_vault"),
    ] {
        // It is shown like everywhere else, but no box can be clicked.
        let page = server.page(path).await;
        assert_eq!(page["tasks"], json!([]), "{path}");
        assert!(html(&page, 0).contains("data-ns-mark"), "{path}");
        let text = server.text(path);
        let place = json!({ "mark": 3, "hash": hash(text.trim_end()), "alike": 1, "note_hash": hash(&text) });
        let click = json!({ "note_path": path, "task": place, "status": "done" });
        let refused = server.post(&click).await;
        assert_eq!(error(refused).await, (403, code.to_string()), "{path}");
        assert_eq!(server.text(path), text);
    }
    assert!(root.join("far.md").is_symlink() && root.join("near.md").is_symlink());
    assert_eq!(fs::read_dir(server.outside()).unwrap().count(), 1);

    // It would never end, so nobody may read it.
    let pipe = std::process::Command::new("mkfifo")
        .arg(root.join("pipe.md"))
        .status();
    assert!(pipe.unwrap().success());
    let place = json!({ "mark": 3, "hash": "", "alike": 1, "note_hash": "" });
    let click = json!({ "note_path": "pipe.md", "task": place, "status": "done" });
    let refused = tokio::time::timeout(Duration::from_secs(10), server.post(&click)).await;
    assert_eq!(refused.unwrap().status(), StatusCode::NOT_FOUND);

    // This one stays in the vault.
    let page = server.page("inner/real.md").await;
    let clicked = server.click("inner/real.md", &page, 0, "done").await;
    assert_eq!(clicked.status(), StatusCode::OK);
    assert_eq!(server.text("sub/real.md"), "- [x] a\n");

    let page = server.page("closed.md").await;
    fs::set_permissions(root.join("closed.md"), PermissionsExt::from_mode(0o444)).unwrap();
    let refused = server.click("closed.md", &page, 0, "done").await;
    assert_eq!(error(refused).await, (403, "note_read_only".to_string()));
    assert_eq!(server.text("closed.md"), task);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_that_makes_no_sense_changes_nothing() {
    let server = Server::start(&[("n.md", "- [ ] a\n"), ("n.txt", "- [ ] a\n")]).await;
    let page = server.page("n.md").await;
    let good = click("n.md", &page, 0, "done");
    let with = |name: &str, value: Value| {
        let mut request = good.clone();
        request[name] = value;
        request
    };
    let place = |name: &str, value: Value| {
        let mut request = good.clone();
        request["task"][name] = value;
        request
    };
    for (request, status) in [
        (with("task_hash", json!(hash("- [ ] a"))), 422),
        (with("task", Value::Null), 422),
        (with("task", json!({ "mark": 3 })), 422),
        (with("status", json!("nonsense")), 422),
        (with("status", json!("\n")), 422),
        (with("status", json!("😀")), 422),
        (with("note_path", json!("../outside/far.md")), 400),
        (with("note_path", json!("n.txt")), 400),
        (with("note_path", json!("gone.md")), 404),
        (place("mark", json!(-1)), 422),
        (place("mark", json!(2)), 409),
        (place("mark", json!(u64::MAX)), 409),
        (place("alike", json!(2)), 409),
        (place("hash", json!("")), 409),
        (place("note_hash", json!("")), 409),
    ] {
        let answer = server.post(&request).await;
        assert_eq!(answer.status().as_u16(), status, "{request}");
        assert_eq!(server.text("n.md"), "- [ ] a\n", "{request}");
    }
    assert_eq!(server.post(&good).await.status(), StatusCode::OK);
}

/// As for the other routes, see ADR 0028.
#[tokio::test(flavor = "multi_thread")]
async fn pages_of_other_sites_get_nothing_and_change_nothing() {
    let server = Server::start(&[("n.md", "- [ ] a\n")]).await;
    let page = server.page("n.md").await;
    for (name, value) in [
        ("origin", "https://other.example"),
        ("origin", "null"),
        ("sec-fetch-site", "cross-site"),
        ("host", "other.example"),
    ] {
        let page_of = format!("{}/api/v/vault/page/n.md", server.address);
        let request = server.client.get(page_of).header(name, value);
        let answer = request.send().await.unwrap();
        assert!(answer.status().is_client_error(), "{name}: {value}");
        assert!(!answer.text().await.unwrap().contains("parts"));

        let toggle = format!("{}/api/v/vault/tasks/toggle", server.address);
        let click = click("n.md", &page, 0, "done");
        let request = server.client.post(toggle).header(name, value).json(&click);
        let answer = request.send().await.unwrap();
        assert!(answer.status().is_client_error(), "{name}: {value}");
        assert_eq!(server.text("n.md"), "- [ ] a\n");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_daemon_tells_that_it_has_pages_in_parts() {
    let server = Server::start(&[]).await;
    let address = format!("{}/api/capabilities", server.address);
    let answer = server.client.get(address).send().await.unwrap();
    let answer: Value = answer.json().await.unwrap();
    assert_eq!(answer["note_page"], 1);
}
