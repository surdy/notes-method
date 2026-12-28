//! Only the pictures, sounds and films of a vault are sent, whatever lies in it, and only to those who
//! may use the daemon.

#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicUsize},
    time::Duration,
};

use notesmith_http::{
    AppState, SharedAppState, StorageDirs, VaultState, file_address, serve_shared_with_listener,
    watch_vault,
};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_vault::NativeVaultEngine;
use reqwest::{Method, RequestBuilder, Response, StatusCode, header};
use tempfile::TempDir;
use tokio::sync::RwLock;

const SECRET: &str = "SECRET";

struct Server {
    root: PathBuf,
    address: String,
    state: SharedAppState,
    client: reqwest::Client,
    task: tokio::task::JoinHandle<()>,
    dir: TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

impl Server {
    /// The vault is the folder `vault`, below a folder of the test.
    async fn start(vault: &str) -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join(vault);
        fs::create_dir_all(&root).unwrap();
        Self::serve(dir, root).await
    }

    async fn serve(dir: TempDir, root: PathBuf) -> Self {
        let vault = VaultState {
            cache: Arc::new(VaultCache::open_in_memory().unwrap()),
            search_index: Arc::new(SearchIndex::open_in_memory().unwrap()),
            engine: NativeVaultEngine,
            root: root.clone(),
            vault_config: Default::default(),
            watcher_state: Default::default(),
            files: Default::default(),
            rebuilding: Default::default(),
            template_engine: Arc::new(notesmith_templates::TemplateEngine::new(root.clone(), None)),
            preview_signing_key: notesmith_ops::LocalOps::new_preview_signing_key(),
            parse_warnings: Default::default(),
        };
        let (event_tx, _) = notesmith_http::create_event_channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let state = Arc::new(RwLock::new(AppState {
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
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let shared = state.clone();
        let task = tokio::spawn(async move {
            serve_shared_with_listener(listener, shared, false)
                .await
                .unwrap()
        });
        let client = reqwest::Client::new();
        Self {
            root,
            address,
            state,
            client,
            task,
            dir,
        }
    }

    fn put(&self, path: &str, content: impl AsRef<[u8]>) {
        write(&self.root.join(path), content);
    }

    fn outside(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn link(&self, target: impl AsRef<Path>, path: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(target, path).unwrap();
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.request_in("vault", method, path)
    }

    fn request_in(&self, vault: &str, method: Method, path: &str) -> RequestBuilder {
        let (address, proof) = (&self.address, proof(vault, path));
        let path = encode(path);
        let url = format!("http://{address}/api/v/{vault}/file/{path}?k={proof}");
        self.client.request(method, url)
    }

    async fn get(&self, path: &str) -> Response {
        self.request(Method::GET, path).send().await.unwrap()
    }

    async fn status(&self, path: &str) -> StatusCode {
        self.get(path).await.status()
    }

    async fn is_sent(&self, path: &str, content: &str) {
        let response = self.get(path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.text().await.unwrap(), content, "{path}");
    }

    /// Every refusal is the same, so that nobody learns what is there.
    async fn is_refused(&self, path: &str) {
        let response = self.get(path).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        let text = response.text().await.unwrap();
        assert_eq!(
            text,
            r#"{"error":"file_not_found","message":"There is no picture, sound or film with this path in the vault."}"#,
            "{path}"
        );
    }

    /// As the watcher does it. Without a watcher the list stays as it was.
    async fn mark_old(&self) {
        self.state.read().await.vaults["vault"].files.mark_old();
    }
}

fn proof(vault: &str, path: &str) -> String {
    let address = file_address(vault, path);
    address.split_once("?k=").unwrap().1.to_string()
}

/// Percent-encode everything, so that no client or router normalizes the path.
fn encode(path: &str) -> String {
    path.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

#[tokio::test]
async fn each_kind_of_file_has_its_fixed_type() {
    let server = Server::start("vault").await;
    // What is in the file does not matter.
    let page = "<!doctype html><script>alert(1)</script>";
    let types = [
        ("avif", "image/avif"),
        ("bmp", "image/bmp"),
        ("gif", "image/gif"),
        ("jpeg", "image/jpeg"),
        ("jpg", "image/jpeg"),
        ("png", "image/png"),
        ("svg", "image/svg+xml"),
        ("webp", "image/webp"),
        ("3gp", "audio/3gpp"),
        ("flac", "audio/flac"),
        ("m4a", "audio/mp4"),
        ("mp3", "audio/mpeg"),
        ("oga", "audio/ogg"),
        ("ogg", "audio/ogg"),
        ("opus", "audio/ogg"),
        ("wav", "audio/wav"),
        ("mkv", "video/x-matroska"),
        ("mov", "video/quicktime"),
        ("mp4", "video/mp4"),
        ("ogv", "video/ogg"),
        ("webm", "video/webm"),
    ];
    for (ending, _) in types {
        server.put(&format!("a.{ending}"), page);
        server.put(&format!("B.{}", ending.to_uppercase()), page);
    }
    for (ending, content_type) in types {
        for path in [
            format!("a.{ending}"),
            format!("B.{}", ending.to_uppercase()),
        ] {
            let response = server.get(&path).await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let headers = response.headers();
            assert_eq!(headers[header::CONTENT_TYPE], content_type, "{path}");
            assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
            assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
            // Opened as a page, also an SVG runs nothing.
            let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
            assert!(
                policy.starts_with("sandbox; default-src 'none';"),
                "{policy}"
            );
            assert!(!policy.contains("script"), "{policy}");
            assert!(!policy.contains("allow-"), "{policy}");
            assert_eq!(response.text().await.unwrap(), page);
        }
    }
}

#[tokio::test]
async fn everything_else_in_the_vault_is_refused() {
    let server = Server::start("vault").await;
    let hidden = [
        "note.md",
        "page.html",
        "data.json",
        "doc.pdf",
        "script.js",
        "vault.toml",
        "db.sqlite",
        "noending",
        "a.png.txt",
        ".png",
        ".hidden.png",
        ".hidden/a.png",
        "sub/.hidden/b/a.png",
        "sub/.hidden.png",
    ];
    for path in hidden {
        server.put(path, SECRET);
    }
    fs::create_dir(server.root.join("folder.png")).unwrap();
    server.put("Bild.png", "picture");
    server.put("sub/a.png", "picture");
    for path in hidden {
        server.is_refused(path).await;
    }
    for path in [
        "folder.png",
        "nothing.png",
        // Only the name that is on the disk, also where the disk would take others for the same.
        "bild.png",
        "BILD.PNG",
        "./Bild.png",
        "sub//a.png",
        "sub/./a.png",
        "Bild.png ",
        "Bild.png.",
        "Bild.png:stream",
        "Bild.png::$DATA",
        "BILD~1.PNG",
        "CON.png",
        "Bild.png/a.png",
        "%42ild.png",
        "Bild.png?x",
        "Bild.png#x",
        "*.png",
    ] {
        server.is_refused(path).await;
    }
}

#[tokio::test]
async fn paths_that_leave_the_vault_or_lead_to_settings_are_refused() {
    let server = Server::start("vault").await;
    write(&server.outside("far.png"), SECRET);
    for path in [".git/a.png", ".obsidian/a.png", ".notesmith/a.png", "a.png"] {
        server.put(path, SECRET);
    }
    let absolute = server.outside("far.png");
    for path in [
        "../far.png",
        "sub/../../far.png",
        "sub/../a.png",
        absolute.to_str().unwrap(),
        "//far.png",
        "..\\far.png",
        "a\\b.png",
        "a.png\0",
        "a\0.png",
        "a.png/",
        "a.png/.",
        ".git/a.png",
        ".GIT/a.png",
        ".git./a.png",
        ".g\u{200C}it/a.png",
        "sub/.obsidian/a.png",
        ".notesmith/a.png",
    ] {
        let response = server.get(path).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path:?}");
        assert!(!response.text().await.unwrap().contains(SECRET), "{path:?}");
    }
    // Not even text, so nobody can have a proof.
    let url = format!("http://{}/api/v/vault/file/%FF.png", server.address);
    let response = server.client.get(url).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    // The client itself makes this shorter, and no other route gives the file.
    let url = format!("http://{}/api/v/vault/file/../../a.png", server.address);
    let response = server.client.get(url).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let request = server.request_in("other", Method::GET, "a.png");
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    for method in [Method::POST, Method::PUT, Method::DELETE, Method::PATCH] {
        let response = server.request(method, "a.png").send().await.unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    }
}

#[tokio::test]
async fn names_are_taken_letter_by_letter() {
    let server = Server::start("vault").await;
    let (composed, decomposed) = ("\u{E9}.png", "e\u{301}.png");
    server.put(composed, "one");
    server.put("日本/größe 100%/a b+c&d=e#f?.png", "two");
    server.is_sent(composed, "one").await;
    server
        .is_sent("日本/größe 100%/a b+c&d=e#f?.png", "two")
        .await;
    server.is_refused(decomposed).await;
    server.put(decomposed, "three");
    server.mark_old().await;
    server.is_sent(composed, "one").await;
    server.is_sent(decomposed, "three").await;
}

#[tokio::test]
async fn an_address_that_was_given_out_leads_to_its_file() {
    let server = Server::start("vault").await;
    for path in ["a.png", "日本/größe 100%/a b+c&k=e#f?;.png", "%41.png"] {
        server.put(path, path);
        server.mark_old().await;
        let address = file_address("vault", path);
        assert!(address.starts_with("/api/v/vault/file/"), "{address}");
        let url = format!("http://{}{address}", server.address);
        // For films, the page adds where to begin.
        for end in ["", "#t=0.001"] {
            let response = server.client.get(format!("{url}{end}")).send().await;
            let response = response.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{address}");
            assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
            assert_eq!(response.text().await.unwrap(), path);
        }
        assert_eq!(file_address("vault", path), address, "so that it is kept");
    }
    let address = file_address("a/b ü?", "c.png");
    assert!(address.starts_with("/api/v/a%2Fb%20%C3%BC%3F/file/c.png?k="));
}

#[tokio::test]
async fn without_a_proof_nothing_is_looked_up() {
    let server = Server::start("vault").await;
    for path in ["a.png", "b.png", ".git/a.png", "n.md"] {
        server.put(path, SECRET);
    }
    let right = proof("vault", "a.png");
    let mut wrong = right.clone();
    let last = if wrong.pop() == Some('0') { '1' } else { '0' };
    wrong.push(last);
    let long = format!("{right}0");
    let queries = [
        None,
        Some(String::new()),
        Some("k=".to_string()),
        Some("k".to_string()),
        Some(format!("k={wrong}")),
        Some(format!("k={long}")),
        Some(format!("k={}", &right[..62])),
        Some(format!("k={}", "0".repeat(64))),
        Some(format!("K={right}")),
        // The first one counts.
        Some(format!("k={wrong}&k={right}")),
        // Of another file, another vault, and with the border at another place.
        Some(format!("k={}", proof("vault", "b.png"))),
        Some(format!("k={}", proof("other", "a.png"))),
        Some(format!("k={}", proof("vaulta", ".png"))),
    ];

    // The server is there.
    server.is_sent("a.png", SECRET).await;
    // Whoever looks up anything has to get the vault first, and here waits for this until the end.
    let nobody_looks = server.state.write().await;
    let mut answers = Vec::new();
    for method in [Method::GET, Method::HEAD] {
        for (vault, path) in [
            ("vault", "a.png"),
            ("vault", "gone.png"),
            ("vault", ".git/a.png"),
            ("vault", "../a.png"),
            ("vault", "n.md"),
            ("none", "a.png"),
        ] {
            for query in &queries {
                let mut url = format!(
                    "http://{}/api/v/{vault}/file/{}",
                    server.address,
                    encode(path)
                );
                if let Some(query) = query {
                    url = format!("{url}?{query}");
                }
                let request = server.client.request(method.clone(), &url);
                let request = request.timeout(Duration::from_secs(20)).send();
                let response = request.await.expect("an answer without the vault");
                assert_eq!(response.status(), StatusCode::FORBIDDEN, "{url}");
                let mut headers = response.headers().clone();
                headers.remove(header::DATE);
                assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
                assert_eq!(headers[header::CACHE_CONTROL], "no-store");
                let text = response.text().await.unwrap();
                answers.push((method.clone(), headers, text));
            }
        }
    }
    answers.dedup();
    assert_eq!(answers.len(), 2, "one for each method: {answers:?}");

    // With a proof it does wait.
    let asked = server.request(Method::GET, "a.png");
    let asked = asked.timeout(Duration::from_millis(500)).send().await;
    assert!(asked.unwrap_err().is_timeout());
    drop(nobody_looks);
    server.is_sent("a.png", SECRET).await;
}

/// What all links of the vault lead to, for a vault in the folder `vault`.
async fn links_are_followed_to_what_may_be_seen(server: &Server) {
    write(&server.outside("far.png"), "far");
    write(&server.outside(".config/pictures/far.png"), "far, hidden");
    for path in [
        "far.txt",
        ".far.png",
        ".git/a.png",
        "x/.obsidian/b/a.png",
        ".notesmith/a.png",
        "folder/inner.png",
    ] {
        write(&server.outside(path), SECRET);
    }
    server.put("sub/near.png", "near");
    for path in [".secret.png", ".hidden/a.png", ".git/a.png", "n.md"] {
        server.put(path, SECRET);
    }

    let sent = [
        ("near.png", PathBuf::from("sub/near.png"), "near"),
        ("sub/up.png", "../sub/near.png".into(), "near"),
        ("far.png", server.outside("far.png"), "far"),
        ("chain.png", "far.png".into(), "far"),
        // The type is that of the name that was asked for.
        ("other.gif", server.outside("far.png"), "far"),
        (
            "config.png",
            server.outside(".config/pictures/far.png"),
            "far, hidden",
        ),
    ];
    let refused = [
        ("a.png", PathBuf::from("n.md")),
        ("text.png", server.outside("far.txt")),
        ("secret.png", ".secret.png".into()),
        ("hidden.png", ".hidden/a.png".into()),
        ("git.png", ".git/a.png".into()),
        ("over.png", "secret.png".into()),
        ("far-hidden.png", server.outside(".far.png")),
        ("far-git.png", server.outside(".git/a.png")),
        ("far-obsidian.png", server.outside("x/.obsidian/b/a.png")),
        ("far-notesmith.png", server.outside(".notesmith/a.png")),
        ("folder.png", server.outside("folder")),
        ("self.png", "self.png".into()),
        ("round-a.png", "round-b.png".into()),
        ("round-b.png", "round-a.png".into()),
        ("nothing.png", "gone".into()),
        ("endless.png", "/dev/zero".into()),
        ("empty.png", "/dev/null".into()),
        ("process.png", "/proc/self/environ".into()),
    ];
    for (path, target, _) in &sent {
        server.link(target, path);
    }
    for (path, target) in &refused {
        server.link(target, path);
    }
    server.link(server.outside("folder"), "linked");
    server.link("sub", "inner");
    server.link(server.outside("far.png"), ".link.png");
    server.mark_old().await;

    for (path, _, content) in &sent {
        server.is_sent(path, content).await;
    }
    for (path, _) in &refused {
        server.is_refused(path).await;
    }
    for path in ["linked/inner.png", "inner/near.png", ".link.png"] {
        server.is_refused(path).await;
    }
}

#[tokio::test]
async fn links_lead_only_to_what_may_be_seen() {
    let server = Server::start("vault").await;
    links_are_followed_to_what_may_be_seen(&server).await;
}

#[tokio::test]
async fn a_vault_in_a_hidden_folder_is_one_like_any_other() {
    let server = Server::start(".local/.share/vault").await;
    links_are_followed_to_what_may_be_seen(&server).await;
}

#[tokio::test]
async fn a_vault_that_is_reached_over_a_link_is_one_like_any_other() {
    let dir = TempDir::new().unwrap();
    fs::create_dir_all(dir.path().join(".real/vault")).unwrap();
    symlink(".real", dir.path().join("way")).unwrap();
    symlink("way/vault", dir.path().join("vault")).unwrap();
    let root = dir.path().join("vault");
    let server = Server::serve(dir, root).await;
    links_are_followed_to_what_may_be_seen(&server).await;
}

#[tokio::test]
async fn what_is_swapped_after_the_list_was_read_is_looked_at_again() {
    let server = Server::start("vault").await;
    let names = [
        "link", "hidden", "pipe", "folder", "gone", "device", "socket",
    ];
    for name in names {
        server.put(&format!("{name}.png"), "picture");
    }
    for path in ["swapped/a.png", "moved/a.png", "fine/a.png"] {
        server.put(path, "picture");
    }
    server.put(".secret/a.png", SECRET);
    server.put(".secret/b.png", SECRET);
    write(&server.outside("folder/a.png"), SECRET);
    server.is_sent("link.png", "picture").await;
    // The list stays as it is from here on: there is no watcher.

    for name in names {
        fs::remove_file(server.root.join(format!("{name}.png"))).unwrap();
    }
    server.link(".secret/b.png", "link.png");
    fs::rename(
        server.root.join(".secret/b.png"),
        server.root.join("hidden.png"),
    )
    .unwrap();
    server.link("../hidden.png", ".secret/b.png");
    let pipe = std::process::Command::new("mkfifo")
        .arg(server.root.join("pipe.png"))
        .status();
    assert!(pipe.unwrap().success());
    fs::create_dir(server.root.join("folder.png")).unwrap();
    server.link("/dev/zero", "device.png");
    let _socket = std::os::unix::net::UnixListener::bind(server.root.join("socket.png")).unwrap();
    for folder in ["swapped", "moved"] {
        fs::remove_dir_all(server.root.join(folder)).unwrap();
    }
    server.link(server.outside("folder"), "swapped");
    server.link(".secret", "moved");

    for path in [
        "pipe.png",
        "folder.png",
        "gone.png",
        "device.png",
        "socket.png",
        "swapped/a.png",
        "moved/a.png",
    ] {
        let refused = tokio::time::timeout(Duration::from_secs(5), server.is_refused(path));
        refused.await.unwrap_or_else(|_| panic!("{path} hangs"));
    }
    // This one lies in the vault by its own name now, and the link leads to it.
    server.is_sent("link.png", SECRET).await;
    server.is_sent("fine/a.png", "picture").await;
}

/// While somebody swaps a picture and a link to a secret all the time, only the picture is sent.
#[tokio::test(flavor = "multi_thread")]
async fn no_moment_is_the_right_one_to_swap_a_file() {
    let server = Server::start("vault").await;
    server.put("a.png", "picture");
    server.put("dir/b.png", "picture");
    server.put(".secret/b.png", SECRET);
    server.is_sent("a.png", "picture").await;

    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (stopped, root) = (stop.clone(), server.root.clone());
    let swapping = std::thread::spawn(move || {
        while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
            for (path, is_link) in [("a.png", true), ("a.png", false)] {
                let new = root.join(".new");
                if is_link {
                    symlink(".secret/b.png", &new).unwrap();
                } else {
                    fs::write(&new, "picture").unwrap();
                }
                fs::rename(&new, root.join(path)).unwrap();
            }
            fs::rename(root.join("dir"), root.join(".dir")).unwrap();
            symlink(".secret", root.join("dir")).unwrap();
            fs::remove_file(root.join("dir")).unwrap();
            fs::rename(root.join(".dir"), root.join("dir")).unwrap();
        }
    });
    let (mut sent, mut refused) = (0, 0);
    for round in 0..3000 {
        let path = ["a.png", "dir/b.png"][round % 2];
        let response = server.get(path).await;
        match response.status() {
            StatusCode::OK => {
                sent += 1;
                assert_eq!(response.text().await.unwrap(), "picture", "{path}");
            }
            status => {
                refused += 1;
                assert_eq!(status, StatusCode::NOT_FOUND);
            }
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    swapping.join().unwrap();
    assert!(sent > 0 && refused > 0, "{sent} sent, {refused} refused");
}

#[tokio::test]
async fn a_part_of_a_file_can_be_asked_for() {
    let server = Server::start("vault").await;
    let film: Vec<u8> = (0..300_000u32).map(|it| (it % 251) as u8).collect();
    server.put("film.mp4", &film);
    server.put("empty.mp4", "");

    let whole = server.get("film.mp4").await;
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(whole.headers()[header::ACCEPT_RANGES], "bytes");
    assert_eq!(whole.headers()[header::CONTENT_LENGTH], "300000");
    let tag = whole.headers()[header::ETAG].clone();
    assert!(whole.bytes().await.unwrap() == film);

    let ask = async |path: &str, headers: &[(&str, &str)]| {
        let mut request = server.request(Method::GET, path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request.send().await.unwrap();
        let header = |name: &str| {
            let value = response.headers().get(name);
            value.map_or(String::new(), |value| value.to_str().unwrap().to_string())
        };
        let (range, length) = (header("content-range"), header("content-length"));
        let status = response.status().as_u16();
        let body = response.bytes().await.unwrap();
        assert_eq!(length, body.len().to_string());
        (status, range, body)
    };
    for (range, start, end) in [
        ("bytes=0-", 0, 299_999),
        ("bytes=0-1", 0, 1),
        ("bytes=100000-299999", 100_000, 299_999),
        ("bytes=131071-131073", 131_071, 131_073),
        ("bytes=-5", 299_995, 299_999),
        ("bytes=299999-99999999999999999999999", 299_999, 299_999),
    ] {
        let (status, content_range, body) = ask("film.mp4", &[("range", range)]).await;
        assert_eq!(status, 206, "{range}");
        assert_eq!(content_range, format!("bytes {start}-{end}/300000"));
        assert!(body == film[start..=end], "{range}");
    }
    for range in ["bytes=300000-", "bytes=-0"] {
        let (status, content_range, body) = ask("film.mp4", &[("range", range)]).await;
        assert_eq!((status, body.len()), (416, 0), "{range}");
        assert_eq!(content_range, "bytes */300000");
    }
    for range in ["bytes=5-4", "bytes=0-1,5-6", "lines=0-1", "bytes=x-"] {
        let (status, _, body) = ask("film.mp4", &[("range", range)]).await;
        assert_eq!((status, body.len()), (200, 300_000), "{range}");
    }
    let (status, _, _) = ask("empty.mp4", &[("range", "bytes=0-")]).await;
    assert_eq!(status, 416);
    assert_eq!(ask("empty.mp4", &[]).await.0, 200);

    // The rest of the same version, or all of another one.
    let tag = tag.to_str().unwrap();
    let rest = ("range", "bytes=10-");
    assert_eq!(ask("film.mp4", &[rest, ("if-range", tag)]).await.0, 206);
    for other in [
        "\"x\"",
        &format!("W/{tag}"),
        "Sat, 26 Dec 2026 00:00:00 GMT",
    ] {
        assert_eq!(ask("film.mp4", &[rest, ("if-range", other)]).await.0, 200);
    }

    let head = server.request(Method::HEAD, "film.mp4");
    let head = head.header("range", "bytes=0-1").send().await.unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()[header::CONTENT_LENGTH], "300000");
    assert_eq!(head.headers()[header::CONTENT_TYPE], "video/mp4");
}

#[tokio::test]
async fn a_picture_is_sent_again_only_if_it_changed() {
    let server = Server::start("vault").await;
    server.put("a.png", "one");
    let first = server.get("a.png").await;
    let tag = first.headers()[header::ETAG].to_str().unwrap().to_string();
    let ask = async |kept: &str| {
        let request = server.request(Method::GET, "a.png");
        request.header("if-none-match", kept).send().await.unwrap()
    };
    for kept in [
        tag.clone(),
        format!("W/{tag}"),
        format!("\"x\" , {tag}"),
        "*".to_string(),
    ] {
        let response = ask(&kept).await;
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED, "{kept}");
        assert_eq!(response.headers()[header::ETAG], tag.as_str());
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
        assert_eq!(response.text().await.unwrap(), "");
    }
    assert_eq!(ask("\"x\"").await.status(), StatusCode::OK);

    // Of the same length, and at another time, also one before 1970.
    let file = fs::File::options()
        .write(true)
        .open(server.root.join("a.png"))
        .unwrap();
    fs::write(server.root.join("a.png"), "two").unwrap();
    for time in [
        std::time::UNIX_EPOCH - Duration::from_secs(5),
        std::time::UNIX_EPOCH + Duration::from_secs(5),
    ] {
        file.set_modified(time).unwrap();
        let response = ask(&tag).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_ne!(response.headers()[header::ETAG], tag.as_str());
        assert_eq!(response.text().await.unwrap(), "two");
    }

    // Who has a version does not learn whether something forbidden is there.
    server.put(".b.png", SECRET);
    server.mark_old().await;
    for path in [".b.png", "gone.png"] {
        let request = server
            .request(Method::GET, path)
            .header("if-none-match", "*");
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn only_the_app_may_show_the_files() {
    let server = Server::start("vault").await;
    server.put("a.png", "picture");
    let own = format!("http://{}", server.address);
    let ask = async |headers: &[(&str, &str)]| {
        let mut request = server.request(Method::GET, "a.png");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request.send().await.unwrap();
        let allowed = response.headers().get("access-control-allow-origin");
        let allowed = allowed.map(|origin| origin.to_str().unwrap().to_string());
        let status = response.status();
        let is_sent = response.text().await.unwrap() == "picture";
        assert_eq!(is_sent, status == StatusCode::OK);
        (is_sent, allowed)
    };
    for headers in [
        // A program, and the app of this daemon with and without `crossorigin`.
        &[][..],
        &[("sec-fetch-site", "same-origin")],
        &[("sec-fetch-site", "none")],
        &[("origin", own.as_str()), ("sec-fetch-site", "same-origin")],
        &[("origin", own.as_str())],
    ] {
        assert_eq!(ask(headers).await, (true, None), "{headers:?}");
    }
    // The app in the desktop shell, which asks with `crossorigin`.
    for app in [
        "notesmith-app://localhost",
        "http://notesmith-app.localhost",
    ] {
        let headers = [("origin", app), ("sec-fetch-site", "cross-site")];
        assert_eq!(ask(&headers).await, (true, Some(app.to_string())));
    }
    for headers in [
        &[
            ("sec-fetch-site", "cross-site"),
            ("sec-fetch-dest", "image"),
        ][..],
        &[("sec-fetch-site", "same-site")],
        &[
            ("sec-fetch-site", "cross-site"),
            ("sec-fetch-mode", "navigate"),
            ("sec-fetch-dest", "document"),
        ],
        &[("origin", "https://example.com")],
        &[("origin", "null")],
        &[("origin", "http://localhost:1")],
        &[("host", "example.com")],
        &[("host", "example.com"), ("sec-fetch-site", "same-origin")],
    ] {
        assert_eq!(ask(headers).await, (false, None), "{headers:?}");
    }
}

#[tokio::test]
async fn new_renamed_and_deleted_files_are_followed() {
    let server = Server::start("vault").await;
    server.put("a.png", "a");
    let watcher = watch_vault(server.state.clone(), "vault".to_string()).await;
    let _watcher = watcher.unwrap();
    let becomes = async |path: &str, status: StatusCode| {
        for _ in 0..100 {
            if server.status(path).await == status {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{path} never became {status}");
    };
    let (there, gone) = (StatusCode::OK, StatusCode::NOT_FOUND);
    becomes("a.png", there).await;
    becomes("new.png", gone).await;

    server.put("new.png", "new");
    becomes("new.png", there).await;
    fs::rename(server.root.join("new.png"), server.root.join("b.png")).unwrap();
    becomes("b.png", there).await;
    becomes("new.png", gone).await;
    fs::remove_file(server.root.join("b.png")).unwrap();
    becomes("b.png", gone).await;

    // Folders with all that is in them, also what is put there before anybody can watch them.
    server.put("one/two/three/c.png", "c");
    becomes("one/two/three/c.png", there).await;
    fs::rename(server.root.join("one"), server.root.join("uno")).unwrap();
    becomes("uno/two/three/c.png", there).await;
    becomes("one/two/three/c.png", gone).await;
    fs::rename(server.root.join("uno"), server.root.join(".uno")).unwrap();
    becomes("uno/two/three/c.png", gone).await;
    fs::rename(server.root.join(".uno"), server.outside("uno")).unwrap();
    fs::rename(server.outside("uno"), server.root.join("back")).unwrap();
    becomes("back/two/three/c.png", there).await;
    server.link("a.png", "link.png");
    becomes("link.png", there).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn many_requests_at_once_are_all_answered() {
    let server = Arc::new(Server::start("vault").await);
    let picture = "x".repeat(200_000);
    for number in 0..20 {
        server.put(&format!("{number}.png"), &picture);
    }
    let asking: Vec<_> = (0..600)
        .map(|number| {
            let server = server.clone();
            tokio::spawn(async move {
                server.mark_old().await;
                let response = server.get(&format!("{}.png", number % 20)).await;
                assert_eq!(response.status(), StatusCode::OK);
                response.bytes().await.unwrap().len()
            })
        })
        .collect();
    for asked in asking {
        assert_eq!(asked.await.unwrap(), picture.len());
    }
}

/// Of a file with 8 TiB, or of one that nobody reads to its end, only a piece is in memory.
#[tokio::test]
async fn a_very_large_file_is_read_in_pieces() {
    let server = Server::start("vault").await;
    let file = fs::File::create(server.root.join("large.mkv")).unwrap();
    let length = 8u64 << 40;
    // Some drives cannot have such a file.
    let length = [length, 1 << 36, 1 << 31]
        .into_iter()
        .find(|length| file.set_len(*length).is_ok())
        .unwrap();
    let mut response = server.get("large.mkv").await;
    assert_eq!(
        response.headers()[header::CONTENT_LENGTH],
        length.to_string()
    );
    assert!(!response.chunk().await.unwrap().unwrap().is_empty());
    let last = server
        .request(Method::GET, "large.mkv")
        .header("range", "bytes=-3");
    let last = last.send().await.unwrap();
    assert_eq!(
        last.headers()[header::CONTENT_RANGE],
        format!("bytes {}-{}/{length}", length - 3, length - 1)
    );
    assert_eq!(last.bytes().await.unwrap(), [0u8; 3][..]);
}
