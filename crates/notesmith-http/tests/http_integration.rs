use std::{
    collections::BTreeMap,
    fs,
    net::SocketAddr,
    path::Path,
    path::PathBuf,
    sync::{Arc, atomic::AtomicUsize},
};

use chrono::Utc;
use notesmith_config::{GlobalConfig, VaultConfig, VaultRegistration, migration};
use notesmith_core::VaultEngine;
use notesmith_http::watcher::WatcherState;
use notesmith_http::{AppState, VaultState, serve_with_listener};
use notesmith_index::{SearchIndex, VaultCache};
use notesmith_vault::NativeVaultEngine;
use tempfile::TempDir;

fn golden_vault() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden-vault")
}

fn build_vault_state(vault_name: &str, root: &Path) -> VaultState {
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

    VaultState {
        cache: std::sync::Arc::new(cache),
        search_index: std::sync::Arc::new(search_index),
        engine,
        root: root.to_path_buf(),
        vault_config: arc_swap::ArcSwap::from_pointee(vault_config),
        watcher_state: WatcherState::new(),
        files: Default::default(),
        rebuilding: std::sync::atomic::AtomicBool::new(false),
        template_engine: std::sync::Arc::new(template_engine),
        preview_signing_key: notesmith_ops::LocalOps::new_preview_signing_key(),
        parse_warnings: Default::default(),
    }
}

fn build_test_state(root: &Path) -> AppState {
    build_test_state_with_vaults(
        &[("test-vault".to_string(), root.to_path_buf())],
        root.join(".notesmith-http-test-config.toml"),
    )
}

fn build_test_state_with_vaults(
    vaults: &[(String, PathBuf)],
    global_config_path: PathBuf,
) -> AppState {
    let vaults = vaults
        .iter()
        .map(|(name, root)| (name.clone(), build_vault_state(name, root)))
        .collect();

    let (event_tx, _) = notesmith_http::create_event_channel();
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    AppState {
        vaults,
        event_tx,
        event_buffer: Arc::new(notesmith_http::EventBuffer::new(
            notesmith_http::events::EVENT_BUFFER_CAPACITY,
        )),
        dirs: notesmith_http::StorageDirs::under(global_config_path.parent().unwrap()),
        global_config_path,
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

fn write_global_config(
    config_path: &Path,
    vaults: &[(String, PathBuf)],
    default_vault: Option<&str>,
) {
    let config = GlobalConfig {
        daemon: Default::default(),
        default_vault: default_vault.map(str::to_string),
        vaults: vaults
            .iter()
            .map(|(name, path)| (name.clone(), VaultRegistration { path: path.clone() }))
            .collect::<BTreeMap<_, _>>(),
        agents: Default::default(),
        mcp: Default::default(),
    };
    config.save_to(config_path).unwrap();
}

fn write_note(root: &Path, relative_path: &str, content: &str) {
    let absolute_path = root.join(relative_path);
    if let Some(parent) = absolute_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(absolute_path, content).unwrap();
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).unwrap();
    }
}

/// Only so that a test without its event ends at some time. None says anything about how fast it has to be.
const LONGEST_EVENT: std::time::Duration = std::time::Duration::from_secs(60);

struct TestServer {
    _temp_dir: TempDir,
    root: PathBuf,
    address: SocketAddr,
    server: tokio::task::JoinHandle<()>,
}

impl TestServer {
    async fn empty() -> Self {
        Self::with_files(&[]).await
    }

    async fn with_files(files: &[(&str, &str)]) -> Self {
        Self::with_config_and_files(
            "name = \"test-vault\"\n\n[capture]\nfolder = \"Inbox\"\n\n[daily]\nfolder = \"Daily\"\ntemplate = \"daily\"\n",
            files,
        )
        .await
    }

    async fn with_config_and_files(config: &str, files: &[(&str, &str)]) -> Self {
        let temp_dir = TempDir::new().unwrap();
        let root = temp_dir.path().join("vault");
        fs::create_dir_all(root.join(".notesmith")).unwrap();
        fs::write(root.join(".notesmith/vault.toml"), config).unwrap();
        for (path, content) in files {
            write_note(&root, path, content);
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = build_test_state(&root);
        let server = tokio::spawn(async move {
            serve_with_listener(listener, state).await.unwrap();
        });

        Self {
            _temp_dir: temp_dir,
            root,
            address,
            server,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.address, path)
    }
}

#[tokio::test]
async fn get_ping_returns_ok_status() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, AppState::default())
            .await
            .unwrap();
    });

    let response = reqwest::get(format!("http://{address}/ping"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<serde_json::Value>().await.unwrap(),
        serde_json::json!({ "status": "ok" })
    );

    server.abort();
}

#[tokio::test]
async fn list_vaults_returns_all_registered_vaults() {
    let temp_dir = TempDir::new().unwrap();
    let first_root = temp_dir.path().join("alpha");
    let second_root = temp_dir.path().join("beta");
    fs::create_dir_all(&first_root).unwrap();
    fs::create_dir_all(&second_root).unwrap();

    let vaults = vec![
        ("alpha".to_string(), first_root.clone()),
        ("beta".to_string(), second_root.clone()),
    ];
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &vaults, Some("beta"));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state_with_vaults(&vaults, config_path);

    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let response = reqwest::get(format!("http://{address}/api/app/vaults"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<serde_json::Value>().await.unwrap(),
        serde_json::json!([
            {
                "name": "alpha",
                "path": first_root.to_string_lossy(),
                "is_default": false,
                "problem": null
            },
            {
                "name": "beta",
                "path": second_root.to_string_lossy(),
                "is_default": true,
                "problem": null
            }
        ])
    );

    server.abort();
}

#[tokio::test]
async fn add_vault_with_valid_path_succeeds() {
    let temp_dir = TempDir::new().unwrap();
    let existing_root = temp_dir.path().join("alpha");
    let new_root = temp_dir.path().join("beta");
    fs::create_dir_all(&existing_root).unwrap();
    fs::create_dir_all(&new_root).unwrap();

    let registered_vaults = vec![("alpha".to_string(), existing_root.clone())];
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &registered_vaults, Some("alpha"));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state_with_vaults(&registered_vaults, config_path.clone());

    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!("http://{address}/api/app/vaults"))
        .json(&serde_json::json!({
            "name": "beta-valid",
            "path": new_root,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);

    let config = GlobalConfig::load_from(&config_path).unwrap();
    assert_eq!(
        config
            .vault("beta-valid")
            .map(|registration| registration.path.clone()),
        Some(temp_dir.path().join("beta"))
    );
    assert!(temp_dir.path().join("beta/.notesmith").exists());

    server.abort();
}

#[tokio::test]
async fn only_this_computer_sets_the_folder_of_a_vault() {
    // The daemon listens on IPv6 and IPv4, so IPv4 peers have a mapped address.
    for bind in ["127.0.0.1:0", "[::]:0"] {
        let temp_dir = TempDir::new().unwrap();
        let root = temp_dir.path().join("alpha");
        let other = temp_dir.path().join("other");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&other).unwrap();
        let vaults = vec![("alpha".to_string(), root.clone())];
        let config_path = temp_dir.path().join("config/notesmith/config.toml");
        write_global_config(&config_path, &vaults, Some("alpha"));
        let listener = tokio::net::TcpListener::bind(bind).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = build_test_state_with_vaults(&vaults, config_path.clone());
        let server = tokio::spawn(async move {
            serve_with_listener(listener, state).await.unwrap();
        });
        let client = reqwest::Client::new();
        let url = format!("http://127.0.0.1:{port}/api");
        let add = |headers: &[(&'static str, &'static str)], body: serde_json::Value| {
            let request = client.post(format!("{url}/app/vaults")).json(&body);
            let request = headers.iter().fold(request, |request, (name, value)| {
                request.header(*name, *value)
            });
            async move { request.send().await.unwrap() }
        };
        let vault = serde_json::json!({ "name": "other", "path": other });

        for header in [
            ("host", "192.168.1.5:27183"),
            ("x-forwarded-for", "127.0.0.1"),
            ("forwarded", "for=127.0.0.1"),
            ("tailscale-user-login", "someone"),
        ] {
            // Refused before the body is looked at, so the answer says nothing about folders.
            for body in [vault.clone(), serde_json::json!({ "path": "/missing" })] {
                let response = add(&[header], body).await;
                assert_eq!(
                    response.status(),
                    reqwest::StatusCode::FORBIDDEN,
                    "{header:?}"
                );
                let body = response.json::<serde_json::Value>().await.unwrap();
                assert_eq!(body["error"], "only_from_this_computer");
                assert!(body["message"].as_str().unwrap().contains("config.toml"));

                let response = client
                    .get(format!("{url}/capabilities"))
                    .header(header.0, header.1)
                    .send()
                    .await
                    .unwrap();
                let capabilities = response.json::<serde_json::Value>().await.unwrap();
                assert_eq!(capabilities["add_vault_refusal"], body["message"]);
            }
        }
        // Renaming works from everywhere, but sets no folder.
        let response = client
            .put(format!("{url}/app/vaults/alpha"))
            .header("x-forwarded-for", "192.168.1.5")
            .json(&serde_json::json!({ "name": "renamed", "path": other }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let config = GlobalConfig::load_from(&config_path).unwrap();
        assert_eq!(config.vaults.len(), 1);
        assert_eq!(config.vault("renamed").unwrap().path, root);
        assert!(!other.join(".notesmith").exists());

        let response = reqwest::get(format!("{url}/capabilities")).await.unwrap();
        let capabilities = response.json::<serde_json::Value>().await.unwrap();
        assert!(capabilities["add_vault_refusal"].is_null());
        let response = add(&[], vault).await;
        assert_eq!(response.status(), reqwest::StatusCode::CREATED, "{bind}");
        server.abort();
    }
}

#[tokio::test]
async fn only_this_computer_deletes_the_files_of_a_vault() {
    let temp_dir = TempDir::new().unwrap();
    let vaults = ["alpha", "beta"].map(|name| (name.to_string(), temp_dir.path().join(name)));
    for (_, root) in &vaults {
        fs::create_dir_all(root).unwrap();
    }
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &vaults, Some("alpha"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state_with_vaults(&vaults, config_path.clone());
    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });
    let client = reqwest::Client::new();
    let url = format!("http://{address}/api");
    let (header, value) = ("x-forwarded-for", "192.168.1.5");

    // The answer does not say which vaults there are.
    for name in ["alpha", "missing"] {
        let response = client
            .delete(format!("{url}/app/vaults/{name}?delete_files=true"))
            .header(header, value)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
        let body = response.json::<serde_json::Value>().await.unwrap();
        assert_eq!(body["error"], "only_from_this_computer");
        let response = client
            .get(format!("{url}/capabilities"))
            .header(header, value)
            .send()
            .await
            .unwrap();
        let capabilities = response.json::<serde_json::Value>().await.unwrap();
        assert_eq!(capabilities["delete_vault_files_refusal"], body["message"]);
    }
    let config = GlobalConfig::load_from(&config_path).unwrap();
    assert_eq!(config.vaults.len(), 2);

    // Without its files a vault can be removed from everywhere.
    let response = client
        .delete(format!("{url}/app/vaults/alpha"))
        .header(header, value)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
    assert!(vaults[0].1.exists());

    let response = client
        .get(format!("{url}/capabilities"))
        .send()
        .await
        .unwrap();
    let capabilities = response.json::<serde_json::Value>().await.unwrap();
    assert!(capabilities["delete_vault_files_refusal"].is_null());
    let response = client
        .delete(format!("{url}/app/vaults/beta?delete_files=true"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
    assert!(!vaults[1].1.exists());
    server.abort();
}

/// A request that reaches the daemon from another address of the network.
#[tokio::test]
async fn a_peer_of_the_network_adds_no_vault() {
    // Sends nothing; finds the address of this computer in its network, if it has one.
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let connected = probe.connect("192.0.2.1:9").is_ok();
    let ip = probe.local_addr().unwrap().ip();
    if !connected || ip.is_loopback() || ip.is_unspecified() {
        eprintln!("NOT TESTED: this computer has no address in a network");
        return;
    }
    let temp_dir = TempDir::new().unwrap();
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &[], None);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = build_test_state_with_vaults(&[], config_path.clone());
    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });
    let response = reqwest::Client::new()
        .post(format!("http://{ip}:{port}/api/app/vaults"))
        .header("host", format!("localhost:{port}"))
        .json(&serde_json::json!({ "name": "x", "path": temp_dir.path() }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
    assert!(
        GlobalConfig::load_from(&config_path)
            .unwrap()
            .vaults
            .is_empty()
    );
    server.abort();
}

#[tokio::test]
async fn add_vault_with_duplicate_name_returns_conflict() {
    let temp_dir = TempDir::new().unwrap();
    let existing_root = temp_dir.path().join("alpha");
    fs::create_dir_all(&existing_root).unwrap();

    let registered_vaults = vec![("alpha".to_string(), existing_root.clone())];
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &registered_vaults, Some("alpha"));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state_with_vaults(&registered_vaults, config_path);

    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!("http://{address}/api/app/vaults"))
        .json(&serde_json::json!({
            "name": "alpha",
            "path": existing_root,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);

    server.abort();
}

#[tokio::test]
async fn add_vault_with_create_flag_creates_missing_directory() {
    let temp_dir = TempDir::new().unwrap();
    let existing_root = temp_dir.path().join("alpha");
    let new_root = temp_dir.path().join("nested/beta");
    fs::create_dir_all(&existing_root).unwrap();

    let registered_vaults = vec![("alpha".to_string(), existing_root.clone())];
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &registered_vaults, Some("alpha"));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state_with_vaults(&registered_vaults, config_path.clone());

    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!("http://{address}/api/app/vaults"))
        .json(&serde_json::json!({
            "name": "beta-create",
            "path": new_root,
            "create": true,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);
    assert!(new_root.exists());
    assert!(new_root.join(".notesmith").exists());

    server.abort();
}

#[tokio::test]
async fn add_vault_without_create_flag_rejects_missing_directory() {
    let temp_dir = TempDir::new().unwrap();
    let existing_root = temp_dir.path().join("alpha");
    let new_root = temp_dir.path().join("does-not-exist");
    fs::create_dir_all(&existing_root).unwrap();

    let registered_vaults = vec![("alpha".to_string(), existing_root.clone())];
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &registered_vaults, Some("alpha"));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state_with_vaults(&registered_vaults, config_path);

    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!("http://{address}/api/app/vaults"))
        .json(&serde_json::json!({
            "name": "beta",
            "path": new_root,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!new_root.exists());

    server.abort();
}

#[tokio::test]
async fn add_vault_emits_vaults_changed_event() {
    use tokio::time::timeout;

    let temp_dir = TempDir::new().unwrap();
    let existing_root = temp_dir.path().join("alpha");
    let new_root = temp_dir.path().join("beta");
    fs::create_dir_all(&existing_root).unwrap();
    fs::create_dir_all(&new_root).unwrap();

    let registered_vaults = vec![("alpha".to_string(), existing_root.clone())];
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &registered_vaults, Some("alpha"));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state_with_vaults(&registered_vaults, config_path);

    // Subscribe to events before the change.
    let mut rx = state.event_tx.subscribe();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!("http://{address}/api/app/vaults"))
        .json(&serde_json::json!({
            "name": "beta-events",
            "path": new_root,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::CREATED);

    // Who has another vault open hears of the new list, too: a stream has only the events of its
    // own vault.
    for vault in ["alpha", "beta-events"] {
        let event = timeout(LONGEST_EVENT, rx.recv())
            .await
            .expect("event arrived in time")
            .expect("event channel ok");

        assert_eq!(event.event_type.as_str(), "vaults.changed");
        assert_eq!(event.vault, vault);
    }

    server.abort();
}

#[tokio::test]
async fn remove_default_vault_promotes_another_to_default() {
    let temp_dir = TempDir::new().unwrap();
    let alpha = temp_dir.path().join("alpha");
    let beta = temp_dir.path().join("beta");
    fs::create_dir_all(&alpha).unwrap();
    fs::create_dir_all(&beta).unwrap();

    let registered = vec![
        ("alpha".to_string(), alpha.clone()),
        ("beta".to_string(), beta.clone()),
    ];
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &registered, Some("alpha"));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state_with_vaults(&registered, config_path.clone());

    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .delete(format!("http://{address}/api/app/vaults/alpha"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);

    let config = GlobalConfig::load_from(&config_path).unwrap();
    assert!(config.vault("alpha").is_none());
    assert!(config.vault("beta").is_some());
    assert_eq!(config.default_vault.as_deref(), Some("beta"));

    server.abort();
}

#[tokio::test]
async fn remove_last_vault_clears_default() {
    let temp_dir = TempDir::new().unwrap();
    let solo = temp_dir.path().join("solo");
    fs::create_dir_all(&solo).unwrap();

    let registered = vec![("solo".to_string(), solo.clone())];
    let config_path = temp_dir.path().join("config/notesmith/config.toml");
    write_global_config(&config_path, &registered, Some("solo"));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state_with_vaults(&registered, config_path.clone());

    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .delete(format!("http://{address}/api/app/vaults/solo"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);

    let config = GlobalConfig::load_from(&config_path).unwrap();
    assert!(config.vaults.is_empty());
    assert_eq!(config.default_vault, None);

    server.abort();
}

#[tokio::test]
async fn list_notes_returns_cached_notes_for_vault() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let response = reqwest::get(format!("http://{address}/api/v/test-vault/notes"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<Vec<serde_json::Value>>().await.unwrap();
    assert!(body.len() >= 20);
    assert!(body.iter().any(|note| {
        note.get("path")
            == Some(&serde_json::Value::String(
                "Customers/Acme Corp/Acme Corp.md".into(),
            ))
    }));

    server.abort();
}

#[tokio::test]
async fn execute_sql_returns_query_result_json() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!("http://{address}/api/v/test-vault/query/sql"))
        .json(&serde_json::json!({
            "sql": "SELECT title FROM v_notes ORDER BY title LIMIT 3"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["columns"], serde_json::json!(["title"]));
    assert_eq!(body["row_count"], serde_json::json!(3));
    assert_eq!(body["truncated"], serde_json::json!(false));

    server.abort();
}

/// Asks for the notes of a folder, by name, and returns the answer's status and paths.
async fn folder_notes(
    server: &TestServer,
    query: &[(&str, &str)],
) -> (reqwest::StatusCode, Vec<String>) {
    let response = reqwest::Client::new()
        .get(server.url("/api/v/test-vault/folder-notes"))
        .query(&[("sort", "name"), ("sort_dir", "asc")])
        .query(query)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body = response
        .json::<serde_json::Value>()
        .await
        .unwrap_or_default();
    let paths = body["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|note| note["path"].as_str().unwrap().to_string())
        .collect();
    (status, paths)
}

#[tokio::test]
async fn folder_notes_treats_the_path_as_the_name_of_a_folder() {
    let server = TestServer::with_files(&[
        ("root.md", "root"),
        ("a_b/one.md", "one"),
        ("a_b/sub/deep.md", "deep"),
        ("axb/two.md", "two"),
        ("50% done/three.md", "three"),
        ("50 not done/four.md", "four"),
        ("Bob's/five.md", "five"),
        ("Bob's/it's/six.md", "six"),
        ("ਨੋਟ/Größe/seven.md", "seven"),
        ("back/slash/eight.md", "eight"),
    ])
    .await;

    for (path, own, below) in [
        ("a_b", vec!["a_b/one.md"], vec!["a_b/sub/deep.md"]),
        ("a_b/", vec!["a_b/one.md"], vec!["a_b/sub/deep.md"]),
        ("50% done", vec!["50% done/three.md"], vec![]),
        ("Bob's", vec!["Bob's/five.md"], vec!["Bob's/it's/six.md"]),
        ("Bob's/it's", vec!["Bob's/it's/six.md"], vec![]),
        ("ਨੋਟ", vec![], vec!["ਨੋਟ/Größe/seven.md"]),
        ("ਨੋਟ/Größe", vec!["ਨੋਟ/Größe/seven.md"], vec![]),
        // The index has every path with slashes only.
        ("back\\slash", vec!["back/slash/eight.md"], vec![]),
        ("", vec![], vec![]),
        ("%", vec![], vec![]),
        ("_", vec![], vec![]),
        ("\\", vec![], vec![]),
        ("none' OR path <> '", vec![], vec![]),
    ] {
        let answer = folder_notes(&server, &[("path", path)]).await;
        assert_eq!(answer.0, reqwest::StatusCode::OK, "{path:?}");
        assert_eq!(answer.1, own, "{path:?}");

        let all = own.iter().chain(&below).copied().collect::<Vec<_>>();
        let answer = folder_notes(&server, &[("path", path), ("recursive", "true")]).await;
        assert_eq!(answer.0, reqwest::StatusCode::OK, "{path:?}, recursive");
        assert_eq!(answer.1, all, "{path:?}, recursive");
    }

    server.server.abort();
}

#[tokio::test]
async fn folder_notes_bounds_the_number_of_notes() {
    let names = (0..1_010)
        .map(|index| format!("Many/{index:04}.md"))
        .collect::<Vec<_>>();
    let files = names
        .iter()
        .map(|name| (name.as_str(), "text"))
        .collect::<Vec<_>>();
    let server = TestServer::with_files(&files).await;

    for (limit, count) in [
        (None, 50),
        (Some("0"), 0),
        (Some("3"), 3),
        (Some("1000"), 1_000),
        (Some("1001"), 1_000),
        (Some("18446744073709551615"), 1_000),
    ] {
        let mut query = vec![("path", "Many")];
        query.extend(limit.map(|limit| ("limit", limit)));
        let (status, paths) = folder_notes(&server, &query).await;
        assert_eq!(status, reqwest::StatusCode::OK, "{limit:?}");
        assert_eq!(paths.len(), count, "{limit:?}");
        assert!(paths == names[..count], "{limit:?}: not the first notes");
    }

    server.server.abort();
}

#[tokio::test]
async fn folder_notes_shortens_text_of_any_script() {
    let text = format!("a{}", "ਨੋ".repeat(100));
    let server = TestServer::with_files(&[("Notes/long.md", &text)]).await;

    let (status, paths) = folder_notes(&server, &[("path", "Notes")]).await;

    assert_eq!(status, reqwest::StatusCode::OK);
    assert_eq!(paths, ["Notes/long.md"]);
    server.server.abort();
}

#[tokio::test]
async fn execute_sql_refuses_a_statement_that_writes() {
    let server = TestServer::with_files(&[("a.md", "a")]).await;
    let client = reqwest::Client::new();
    let mut answers = Vec::new();
    for sql in [
        "WITH gone AS (SELECT 'a.md' AS path) DELETE FROM notes WHERE path IN (SELECT path FROM gone)",
        "SELECT path FROM notes",
    ] {
        let response = client
            .post(server.url("/api/v/test-vault/query/sql"))
            .json(&serde_json::json!({ "sql": sql }))
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        answers.push((status, response.json::<serde_json::Value>().await.unwrap()));
    }

    assert_eq!(answers[0].0, 400);
    assert_eq!(answers[1].0, 200);
    assert_eq!(answers[1].1["rows"], serde_json::json!([["a.md"]]));
    server.server.abort();
}

async fn sql(server: &TestServer, sql: &str) -> (u16, serde_json::Value) {
    let response = reqwest::Client::new()
        .post(server.url("/api/v/test-vault/query/sql"))
        .json(&serde_json::json!({ "sql": sql }))
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.json().await.unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn execute_sql_says_that_a_query_needs_too_much_memory() {
    let server = TestServer::with_files(&[("a.md", "a")]).await;
    let sum = vec!["upper(t)"; 100].join(" || ");
    let (status, body) = sql(
        &server,
        &format!(
            "SELECT {} FROM (SELECT hex(zeroblob(4000000)) AS t)",
            vec![sum; 20].join(", ")
        ),
    )
    .await;
    assert_eq!(status, 422, "{body}");
    server.server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_with_very_long_lines_can_be_queried() {
    let picture = "A".repeat(3_000_000);
    let server = TestServer::with_files(&[
        (
            "a.md",
            &format!("---\nicon: {picture}\n---\n- [ ] ![x](data:image/png;base64,{picture})\n"),
        ),
        ("b.md", &format!("[[a]] and [[{picture}]]\n- [ ] Short\n")),
    ])
    .await;
    for (query, rows) in [
        ("SELECT * FROM v_tasks ORDER BY note_path", 2),
        ("SELECT text FROM v_tasks WHERE text LIKE '%short%'", 1),
        ("SELECT * FROM v_backlinks", 2),
        ("SELECT key, value FROM v_fields WHERE key = 'icon'", 1),
        ("SELECT * FROM v_field_values WHERE key = 'icon'", 1),
        ("SELECT * FROM v_notes", 2),
    ] {
        let (status, body) = sql(&server, query).await;
        assert_eq!(status, 200, "{query}: {}", body["error"]);
        assert_eq!(body["row_count"], rows, "{query}");
        assert_eq!(body["truncated"], false, "{query}");
    }
    server.server.abort();
}

#[tokio::test]
async fn execute_sql_answers_with_text_that_is_not_utf8() {
    let server = TestServer::with_files(&[("a.md", "a")]).await;

    let response = reqwest::Client::new()
        .post(server.url("/api/v/test-vault/query/sql"))
        .json(&serde_json::json!({ "sql": "SELECT CAST(x'61ff' AS TEXT)" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["rows"], serde_json::json!([["a\u{fffd}"]]));

    let notes = reqwest::get(server.url("/api/v/test-vault/notes"))
        .await
        .unwrap();
    assert_eq!(notes.status(), reqwest::StatusCode::OK);
    server.server.abort();
}

#[tokio::test]
async fn get_sidebar_config_returns_configured_views() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let response = reqwest::get(format!("http://{address}/api/v/test-vault/sidebar-config"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let etag = response
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(etag.starts_with('"') && etag.ends_with('"'));

    let body = response.json::<serde_json::Value>().await.unwrap();
    let views = body["config"]["views"].as_array().unwrap();
    assert_eq!(views.len(), 1, "expected one configured view (Triage)");
    assert_eq!(views[0]["name"], "Triage");
    assert_eq!(body["path"], ".notesmith/sidebar.yaml");
    assert!(body["warnings"].is_object());
    assert!(body["hash"].as_str().unwrap().len() > 10);

    server.abort();
}

#[tokio::test]
async fn get_sidebar_config_returns_empty_views_without_config_file() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path().to_path_buf();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let response = reqwest::get(format!("http://{address}/api/v/test-vault/sidebar-config"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<serde_json::Value>().await.unwrap();
    let views = body["config"]["views"].as_array().unwrap();
    assert!(
        views.is_empty(),
        "expected empty views when no sidebar.yaml exists"
    );
    assert_eq!(body["hash"], "");
    assert_eq!(body["path"], ".notesmith/sidebar.yaml");
    assert!(body["warnings"].is_object());

    server.abort();
}

#[tokio::test]
async fn put_sidebar_config_succeeds_with_correct_if_match() {
    let server = TestServer::empty().await;
    write_sidebar_config(
        &server.root,
        "views:\n  - id: work\n    name: Work\n    icon: \"💼\"\n",
    );

    let file = server.root.join(".notesmith/sidebar.yaml");
    let old = server.root.join("old-sidebar");
    fs::hard_link(&file, &old).unwrap();

    let get_response = reqwest::get(server.url("/api/v/test-vault/sidebar-config"))
        .await
        .unwrap();
    let get_body = get_response.json::<serde_json::Value>().await.unwrap();
    let hash = get_body["hash"].as_str().unwrap();

    let client = reqwest::Client::new();
    let new_config = serde_json::json!({
        "views": [
            {
                "id": "customers",
                "name": "Customers",
                "icon": "🏢",
                "sections": [
                    {
                        "type": "custom-folders",
                        "label": "Key Accounts",
                        "folders": ["Customers"]
                    }
                ],
                "badge_query": "SELECT COUNT(*) FROM v_notes n JOIN v_fields note_type ON note_type.vault_name = n.vault_name AND note_type.note_path = n.path AND note_type.key = 'type' WHERE note_type.value = 'customer'"
            }
        ]
    });

    let response = client
        .put(server.url("/api/v/test-vault/sidebar-config"))
        .header("if-match", format!("\"{hash}\""))
        .json(&new_config)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let etag = response
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(etag.starts_with('"') && etag.ends_with('"'));

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["config"]["views"][0]["name"], "Customers");
    assert_eq!(body["path"], ".notesmith/sidebar.yaml");
    assert!(body["warnings"].is_object());
    assert!(body["hash"].as_str().unwrap().len() > 10);

    let saved = fs::read_to_string(file).unwrap();
    assert!(saved.contains("id: customers"));
    // It is replaced and not written over, so that nobody reads half of it.
    assert!(fs::read_to_string(old).unwrap().contains("id: work"));

    server.server.abort();
}

#[tokio::test]
async fn put_sidebar_config_returns_409_on_stale_if_match() {
    let server = TestServer::empty().await;
    write_sidebar_config(
        &server.root,
        "views:\n  - id: work\n    name: Work\n    icon: \"💼\"\n",
    );

    let client = reqwest::Client::new();
    let new_config = serde_json::json!({
        "views": [
            {
                "id": "customers",
                "name": "Customers",
                "icon": "🏢",
                "sections": [],
                "badge_query": null
            }
        ]
    });

    let response = client
        .put(server.url("/api/v/test-vault/sidebar-config"))
        .header("if-match", "\"stale-hash-value\"")
        .json(&new_config)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["error"], "conflict");
    assert!(body["config"].is_object());
    assert!(body["hash"].as_str().is_some());
    assert!(body["warnings"].is_object());

    server.server.abort();
}

#[tokio::test]
async fn put_sidebar_config_returns_428_without_if_match() {
    let server = TestServer::empty().await;
    write_sidebar_config(
        &server.root,
        "views:\n  - id: work\n    name: Work\n    icon: \"💼\"\n",
    );

    let client = reqwest::Client::new();
    let new_config = serde_json::json!({
        "views": [
            {
                "id": "customers",
                "name": "Customers",
                "icon": "🏢",
                "sections": [],
                "badge_query": null
            }
        ]
    });

    let response = client
        .put(server.url("/api/v/test-vault/sidebar-config"))
        .json(&new_config)
        .send()
        .await
        .unwrap();

    assert_eq!(
        response.status(),
        reqwest::StatusCode::PRECONDITION_REQUIRED
    );

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["error"], "if_match_required");

    server.server.abort();
}

#[tokio::test]
async fn put_sidebar_config_returns_422_with_invalid_data() {
    let server = TestServer::empty().await;
    write_sidebar_config(
        &server.root,
        "views:\n  - id: work\n    name: Work\n    icon: \"💼\"\n",
    );

    let get_response = reqwest::get(server.url("/api/v/test-vault/sidebar-config"))
        .await
        .unwrap();
    let get_body = get_response.json::<serde_json::Value>().await.unwrap();
    let hash = get_body["hash"].as_str().unwrap();

    let client = reqwest::Client::new();
    let bad_config = serde_json::json!({
        "views": [
            {
                "id": "work",
                "name": "Work",
                "icon": "💼",
                "sections": [
                    {
                        "type": "recently-viewed",
                        "label": "",
                        "limit": 0,
                        "mode": "both"
                    }
                ],
                "badge_query": null
            },
            {
                "id": "work",
                "name": "Duplicate",
                "icon": "📌",
                "sections": [
                    {
                        "type": "custom-folders",
                        "label": "Folders",
                        "folders": []
                    }
                ],
                "badge_query": null
            }
        ]
    });

    let response = client
        .put(server.url("/api/v/test-vault/sidebar-config"))
        .header("if-match", format!("\"{hash}\""))
        .json(&bad_config)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["error"], "validation_failed");
    let errors = body["errors"].as_object().unwrap();
    assert!(errors.contains_key("views[0].sections[0].label"));
    assert!(errors.contains_key("views[0].sections[0].limit"));
    assert!(errors.contains_key("views[1].id"));
    assert!(errors.contains_key("views[1].sections[0].folders"));

    server.server.abort();
}

#[tokio::test]
async fn put_sidebar_config_rejects_disallowed_origin() {
    let server = TestServer::empty().await;
    write_sidebar_config(
        &server.root,
        "views:\n  - id: work\n    name: Work\n    icon: \"💼\"\n",
    );

    let client = reqwest::Client::new();
    let config = serde_json::json!({
        "views": [
            {
                "id": "customers",
                "name": "Customers",
                "icon": "🏢",
                "sections": [],
                "badge_query": null
            }
        ]
    });

    let response = client
        .put(server.url("/api/v/test-vault/sidebar-config"))
        .header("origin", "https://evil.example.com")
        .header("if-match", "\"somehash\"")
        .json(&config)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["error"], "origin_not_allowed");

    server.server.abort();
}

#[tokio::test]
async fn get_folders_returns_sorted_relative_paths_without_hidden_directories() {
    let server = TestServer::empty().await;
    fs::create_dir_all(server.root.join("Customers/Acme")).unwrap();
    fs::create_dir_all(server.root.join("Projects/Active")).unwrap();
    fs::create_dir_all(server.root.join(".notesmith/private")).unwrap();
    fs::create_dir_all(server.root.join("Customers/.secret")).unwrap();

    let response = reqwest::get(server.url("/api/v/test-vault/folders"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<Vec<String>>().await.unwrap();
    assert_eq!(
        body,
        vec![
            "Customers".to_string(),
            "Customers/Acme".to_string(),
            "Projects".to_string(),
            "Projects/Active".to_string(),
        ]
    );

    server.server.abort();
}

#[tokio::test]
async fn get_note_returns_full_note_metadata() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let response = reqwest::get(format!(
        "http://{address}/api/v/test-vault/notes/Streams/Migration%20to%20v2.md"
    ))
    .await
    .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(
        body["path"],
        serde_json::json!("Streams/Migration to v2.md")
    );
    assert!(
        body["body"]
            .as_str()
            .unwrap()
            .contains("API endpoint migration")
    );
    assert!(body["hash"].as_str().is_some_and(|hash| hash.len() > 10));
    assert!(body["tasks"].as_array().unwrap().len() >= 5);
    assert!(body["links"].as_array().unwrap().len() >= 3);
    assert!(body["inline_fields"].as_array().unwrap().len() >= 2);

    server.abort();
}

#[tokio::test]
async fn get_note_html_renders_markdown_without_frontmatter() {
    let server = TestServer::with_files(&[(
        "Inbox/Rendered.md",
        "---\nstatus: draft\n---\n# Heading\n\nLine one\nLine two\n\n[[Target]]\n\n> [!info] Title\n> body\n",
    )])
    .await;

    let response = reqwest::get(server.url("/api/v/test-vault/html/Inbox/Rendered.md"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.text().await.unwrap();
    assert!(body.contains("<h1>Heading</h1>"), "body was: {body}");
    assert!(!body.contains("status: draft"), "body was: {body}");
    assert!(body.contains("<br"), "body was: {body}");
    assert!(
        body.contains(r#"<a class="wikilink" data-target="Target">Target</a>"#),
        "body was: {body}"
    );
    assert!(
        body.contains(r#"<div class="callout callout-info" data-callout="info">"#),
        "body was: {body}"
    );

    server.server.abort();
}

/// Otherwise a click could change the hidden line, once the other one has changed.
#[tokio::test]
async fn get_note_html_marks_no_task_that_is_there_twice() {
    for (note, marks) in [
        ("- [ ] Same\n\n<!--\n- [ ] Same\n-->\n", 0),
        ("---\nk: |\n- [ ] Same\n---\n\n- [ ] Same\n- [ ] Other\n", 1),
        ("- [ ] Same\n- [ ] Same\n- [x] Same\n", 1),
        ("- [ ] Same\n\n```\n- [ ] Same\n```\n", 0),
        ("- [ ] Same\n", 1),
    ] {
        let server = TestServer::with_files(&[("Tasks.md", note)]).await;
        let response = reqwest::get(server.url("/api/v/test-vault/html/Tasks.md"))
            .await
            .unwrap();
        let body = response.text().await.unwrap();
        assert_eq!(body.matches("data-toggle-task").count(), marks, "{note}");
        server.server.abort();
    }
}

/// A click on such a box sends the hash and the status back.
#[tokio::test]
async fn get_note_html_says_which_task_a_checkbox_is() {
    let server = TestServer::with_files(&[(
        "Tasks.md",
        "---\nk: v\n---\n\n- [ ] a\n- [/] b\n- [x] c\n- [X] d\n- [-] e\n- [ ] `f`\n* [ ] g\n\n<!--\n- [ ] g\n-->\n",
    )])
    .await;

    let response = reqwest::get(server.url("/api/v/test-vault/html/Tasks.md"))
        .await
        .unwrap();
    let key = response.headers()["X-Notesmith-Task-Key"]
        .to_str()
        .unwrap()
        .to_string();
    let body = response.text().await.unwrap();

    let marks: Vec<_> = body
        .split("<input")
        .skip(1)
        .map(|input| {
            let mark = input.strip_prefix(" data-toggle-task=\"")?;
            mark.split_once('"').map(|(mark, _)| mark.to_string())
        })
        .collect();
    let task = |line: &str, status: &str| {
        Some(format!(
            "{key} {} {status}",
            notesmith_tasks::task_content_hash(line)
        ))
    };
    assert_eq!(
        marks,
        [
            task("- [ ] a", "done"),
            task("- [/] b", "done"),
            task("- [x] c", "todo"),
            task("- [X] d", "todo"),
            task("- [-] e", "todo"),
            task("- [ ] `f`", "done"),
            // This page only marks those with `-`. The page in parts marks all.
            None,
        ],
        "body was: {body}"
    );

    server.server.abort();
}

#[tokio::test]
async fn get_note_html_respects_strict_line_breaks_config() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path().join("vault");
    fs::create_dir_all(root.join(".notesmith")).unwrap();
    fs::write(
        root.join(".notesmith/vault.toml"),
        "name = \"test-vault\"\n\n[editor]\nstrict_line_breaks = true\n",
    )
    .unwrap();
    write_note(&root, "Inbox/Rendered.md", "Line one\nLine two\n");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state(&root);
    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let response = reqwest::get(format!(
        "http://{address}/api/v/test-vault/html/Inbox/Rendered.md"
    ))
    .await
    .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.text().await.unwrap();
    assert!(!body.contains("<br"), "body was: {body}");

    server.abort();
}

#[tokio::test]
async fn get_note_html_with_inline_styles_returns_portable_document() {
    let server = TestServer::with_files(&[(
        "Inbox/Rendered.md",
        "---\nstatus: draft\n---\n# Heading\n\n[[Target|Alias]]\n",
    )])
    .await;

    let response =
        reqwest::get(server.url("/api/v/test-vault/html/Inbox/Rendered.md?inline_styles=true"))
            .await
            .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.text().await.unwrap();
    assert!(body.starts_with("<!DOCTYPE html>"), "body was: {body}");
    assert!(!body.contains("status: draft"), "body was: {body}");
    let note = "<h1 dir=\"auto\">Heading</h1>\n<p dir=\"auto\">Alias</p></article>";
    assert!(body.contains(note), "body was: {body}");

    server.server.abort();
}

#[tokio::test]
async fn search_supports_filter_tokens_in_query() {
    let server = TestServer::with_files(&[
        (
            "Meetings/acme.md",
            "---\nkind: meeting\ncustomers:\n  - \"[[Acme]]\"\n---\n# Acme sync\n\nRenewal risks discussed.",
        ),
        (
            "Meetings/globex.md",
            "---\nkind: meeting\ncustomers:\n  - \"[[Globex]]\"\n---\n# Globex sync\n\nRenewal timeline discussed.",
        ),
    ])
    .await;

    let client = reqwest::Client::new();
    let response = client
        .get(server.url("/api/v/test-vault/search"))
        .query(&[("q", "renewal customer:Acme")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let results = response.json::<serde_json::Value>().await.unwrap();
    let paths: Vec<&str> = results
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, vec!["Meetings/acme.md"]);

    // Unsatisfiable filters return empty, not an error.
    let response = client
        .get(server.url("/api/v/test-vault/search"))
        .query(&[("q", "renewal customer:Nobody")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<serde_json::Value>().await.unwrap(),
        serde_json::json!([])
    );
}

#[tokio::test]
async fn search_returns_matching_notes() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let response = reqwest::get(format!("http://{address}/api/v/test-vault/search?q=Acme"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<Vec<serde_json::Value>>().await.unwrap();
    assert!(body.iter().any(|note| {
        note.get("path")
            == Some(&serde_json::Value::String(
                "Customers/Acme Corp/Acme Corp.md".into(),
            ))
    }));

    server.abort();
}

#[tokio::test]
async fn create_note_returns_path_and_hash() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes"))
        .json(&serde_json::json!({
            "title": "Example",
            "content": "Hello world",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["path"], serde_json::json!("Inbox/Example.md"));
    assert!(body["hash"].as_str().unwrap().len() > 10);
    assert!(server.root.join("Inbox/Example.md").exists());

    server.server.abort();
}

#[tokio::test]
async fn hook_fires_on_note_create() {
    let temp_dir = TempDir::new().unwrap();
    let root = temp_dir.path().join("vault");
    fs::create_dir_all(&root).unwrap();

    let hook_script = root.join("hook.sh");
    write_executable(&hook_script, "#!/bin/sh\ncat > hook-fired.json\n");
    fs::create_dir_all(root.join(".notesmith")).unwrap();
    fs::write(
        root.join(".notesmith").join("vault.toml"),
        "name = \"test-vault\"\n\n[capture]\nfolder = \"Inbox\"\n\n[hooks]\non_note_create = \"hook.sh\"\n",
    )
    .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = build_test_state(&root);
    let hook_rx = state.event_tx.subscribe();
    let vault = state.vaults.get("test-vault").unwrap();
    let hook_listener = notesmith_http::start_hook_listener(
        hook_rx,
        vec![notesmith_http::hooks::HookVaultContext {
            vault_name: "test-vault".to_string(),
            vault_root: vault.root.clone(),
            hooks_config: vault.vault_config.load().hooks.clone(),
            cache: vault.cache.clone(),
        }],
        notesmith_hooks::HookRunner::default(),
    );

    let server = tokio::spawn(async move {
        serve_with_listener(listener, state).await.unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!("http://{address}/api/v/test-vault/notes"))
        .json(&serde_json::json!({
            "title": "Hook Test",
            "content": "Hook me"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);

    // The hook is `cat > hook-fired.json`: the shell creates the file the moment
    // it opens the redirect, so `exists()` goes true while it is still empty.
    // Wait for content that actually parses, not merely for the path to appear.
    let marker = root.join("hook-fired.json");
    let mut payload = None;
    for _ in 0..600 {
        if let Ok(contents) = fs::read_to_string(&marker) {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&contents) {
                payload = Some(parsed);
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let payload = payload.unwrap_or_else(|| {
        panic!(
            "hook never wrote a complete payload to {} (exists: {})",
            marker.display(),
            marker.exists()
        )
    });
    assert_eq!(payload["event"], serde_json::json!("on_note_create"));
    assert_eq!(payload["vault"], serde_json::json!("test-vault"));
    assert_eq!(payload["path"], serde_json::json!("Inbox/Hook Test.md"));

    hook_listener.abort();
    server.abort();
}

#[tokio::test]
async fn create_note_conflict_when_exists() {
    let server = TestServer::with_files(&[("Inbox/Example.md", "# Existing\n")]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes"))
        .json(&serde_json::json!({
            "title": "Example",
            "content": "Hello world",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["path"], serde_json::json!("Inbox/Example.md"));

    server.server.abort();
}

#[tokio::test]
async fn put_note_replaces_content() {
    let server = TestServer::with_files(&[("Inbox/Example.md", "# Old body\n")]).await;
    let client = reqwest::Client::new();

    let response = client
        .put(server.url("/api/v/test-vault/notes/Inbox/Example.md"))
        .json(&serde_json::json!({
            "content": "---\ntitle: Example\n---\nNew body",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let get_response = client
        .get(server.url("/api/v/test-vault/notes/Inbox/Example.md"))
        .send()
        .await
        .unwrap();
    let body = get_response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["body"], serde_json::json!("New body"));

    server.server.abort();
}

#[tokio::test]
async fn put_note_conflict_detection() {
    let original_content = "# Old body\n";
    let server = TestServer::with_files(&[("Inbox/Example.md", original_content)]).await;
    let client = reqwest::Client::new();

    let response = client
        .put(server.url("/api/v/test-vault/notes/Inbox/Example.md"))
        .json(&serde_json::json!({
            "content": "# Replaced\n",
            "expected_hash": "wrong-hash",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["expected"], serde_json::json!("wrong-hash"));
    assert_eq!(
        body["actual"],
        serde_json::json!(
            blake3::hash(original_content.as_bytes())
                .to_hex()
                .to_string()
        )
    );

    server.server.abort();
}

#[tokio::test]
async fn patch_note_merges_frontmatter() {
    let server =
        TestServer::with_files(&[("Inbox/Example.md", "---\nstatus: draft\n---\nPatch me\n")])
            .await;
    let client = reqwest::Client::new();

    let response = client
        .patch(server.url("/api/v/test-vault/notes/Inbox/Example.md"))
        .json(&serde_json::json!({
            "frontmatter": {
                "owner": "me"
            }
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let get_response = client
        .get(server.url("/api/v/test-vault/notes/Inbox/Example.md"))
        .send()
        .await
        .unwrap();
    let body = get_response.json::<serde_json::Value>().await.unwrap();
    let raw_frontmatter = body["raw_frontmatter"].as_str().unwrap();
    assert!(raw_frontmatter.contains("status: draft"));
    assert!(raw_frontmatter.contains("owner: me"));

    server.server.abort();
}

#[tokio::test]
async fn patch_note_conflicts_on_a_stale_hash() {
    const READ: &str = "---\nstatus: draft\n---\n# Example\n";
    const EDITED: &str = "---\nstatus: draft\n---\n# Example, edited\n";
    let server = TestServer::with_files(&[("Example.md", EDITED)]).await;
    let client = reqwest::Client::new();
    let hash = |text: &str| blake3::hash(text.as_bytes()).to_hex().to_string();
    let patch = |hash: String| {
        client
            .patch(server.url("/api/v/test-vault/notes/Example.md"))
            .json(&serde_json::json!({ "frontmatter": { "owner": "me" }, "expected_hash": hash }))
            .send()
    };

    let response = patch(hash(READ)).await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["expected"], hash(READ));
    assert_eq!(body["actual"], hash(EDITED));
    assert_eq!(stored_note(&server, "Example.md"), EDITED);

    let response = patch(hash(EDITED)).await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert!(stored_note(&server, "Example.md").contains("owner: me"));

    server.server.abort();
}

/// A folder that nobody may write to. Root may, so the test says nothing then.
#[cfg(unix)]
#[tokio::test]
async fn a_closed_folder_is_the_reason_and_no_io_error() {
    use std::os::unix::fs::PermissionsExt;

    let server = TestServer::with_files(&[("In/n.md", "old")]).await;
    let folder = server.root.join("In");
    let allow = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o555);
    let is_root = fs::write(folder.join("probe"), "").is_ok();
    let client = reqwest::Client::new();
    use reqwest::Method;
    let mut answers = Vec::new();
    for (method, path, body) in [
        (
            Method::PUT,
            "notes/In/n.md",
            serde_json::json!({ "content": "new" }),
        ),
        (
            Method::POST,
            "notes-append/In/n.md",
            serde_json::json!({ "content": "new" }),
        ),
        (
            Method::POST,
            "notes",
            serde_json::json!({ "title": "New", "content": "new", "folder": "In" }),
        ),
        (Method::DELETE, "notes/In/n.md", serde_json::json!({})),
    ] {
        let response = client
            .request(method, server.url(&format!("/api/v/test-vault/{path}")))
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        answers.push((path, status, response.text().await.unwrap()));
    }
    allow(0o755);
    if !is_root {
        for (path, status, body) in answers {
            assert_eq!(status, reqwest::StatusCode::FORBIDDEN, "{path}: {body}");
            let body: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(body["error"], "folder_read_only", "{path}");
            let reason = body["message"].as_str().unwrap();
            assert!(
                reason.contains("its folder may not be written to"),
                "{reason}"
            );
        }
        assert_eq!(stored_note(&server, "In/n.md"), "old");
    }

    server.server.abort();
}

/// A note with mode 0000. Some requests read it first, and others do not.
#[cfg(unix)]
#[tokio::test]
async fn a_note_that_nobody_may_open_is_no_io_error() {
    use reqwest::Method;
    use std::os::unix::fs::PermissionsExt;

    const NOTE: &str = "---\ntype: note\n---\ntext\n";
    let server = TestServer::with_files(&[("n.md", NOTE)]).await;
    write_routing_config(&server.root);
    let note = server.root.join("n.md");
    fs::set_permissions(&note, fs::Permissions::from_mode(0)).unwrap();
    let is_root = fs::read(&note).is_ok();
    let client = reqwest::Client::new();
    let hash = blake3::hash(NOTE.as_bytes()).to_hex().to_string();
    let mut answers = Vec::new();
    for (method, path, body, code) in [
        (
            Method::PUT,
            "notes/n.md",
            serde_json::json!({ "content": "new" }),
            "note_read_only",
        ),
        (
            Method::PUT,
            "notes/n.md",
            serde_json::json!({ "content": "new", "expected_hash": hash }),
            "note_read_only",
        ),
        (
            Method::POST,
            "notes-append/n.md",
            serde_json::json!({ "content": "new" }),
            "note_not_readable",
        ),
        (
            Method::POST,
            "route/apply",
            serde_json::json!({ "paths": ["n.md"] }),
            "note_not_readable",
        ),
        (
            Method::GET,
            "notes/n.md",
            serde_json::json!({}),
            "note_not_readable",
        ),
    ] {
        let response = client
            .request(method, server.url(&format!("/api/v/test-vault/{path}")))
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        answers.push((path, code, status, response.text().await.unwrap()));
    }
    if !is_root {
        for (path, code, status, body) in answers {
            assert_eq!(status, reqwest::StatusCode::FORBIDDEN, "{path}: {body}");
            assert!(body.contains(code), "{path}: {body}");
        }
        fs::set_permissions(&note, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(stored_note(&server, "n.md"), NOTE);
    }

    server.server.abort();
}

/// Every request that would change the text of a read-only note is told why it may not.
#[cfg(unix)]
#[tokio::test]
async fn a_read_only_note_is_not_changed() {
    use std::os::unix::fs::PermissionsExt;

    const NOTE: &str = "---\ntype: note\n---\n- [ ] task\n<!-- notesmith:section:begin a/b -->\n<!-- notesmith:section:end a/b -->\n";
    let server = TestServer::with_files(&[("n.md", NOTE)]).await;
    write_routing_config(&server.root);
    let note = server.root.join("n.md");
    fs::set_permissions(&note, fs::Permissions::from_mode(0o444)).unwrap();
    let client = reqwest::Client::new();
    let detail = client
        .get(server.url("/api/v/test-vault/notes/n.md"))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    let task = &detail["tasks"][0]["content_hash"];
    let json = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    use reqwest::Method;
    for (method, path, body) in [
        (Method::PUT, "notes/n.md", json(r#"{ "content": "new" }"#)),
        (
            Method::PATCH,
            "notes/n.md",
            json(r#"{ "frontmatter": { "a": 1 } }"#),
        ),
        (
            Method::POST,
            "notes-append/n.md",
            json(r#"{ "content": "new" }"#),
        ),
        (
            Method::POST,
            "notes-section/n.md",
            json(r#"{ "section_id": "a/b", "content": "new" }"#),
        ),
        (
            Method::POST,
            "tasks/toggle",
            serde_json::json!({ "note_path": "n.md", "task_hash": task, "status": "done" }),
        ),
        (
            Method::POST,
            "route/apply",
            json(r#"{ "paths": ["n.md"] }"#),
        ),
    ] {
        let response = client
            .request(method, server.url(&format!("/api/v/test-vault/{path}")))
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body = response.text().await.unwrap();
        assert_eq!(status, reqwest::StatusCode::FORBIDDEN, "{path}: {body}");
        let body = json(&body);
        assert_eq!(body["error"], "note_read_only", "{path}");
        assert_eq!(body["message"], "nothing was saved: n.md is read-only");
        assert_eq!(stored_note(&server, "n.md"), NOTE, "{path}");
    }

    server.server.abort();
}

#[tokio::test]
async fn delete_note_removes_file() {
    let server = TestServer::with_files(&[("Inbox/Example.md", "# Delete me\n")]).await;
    let client = reqwest::Client::new();

    let delete_response = client
        .delete(server.url("/api/v/test-vault/notes/Inbox/Example.md"))
        .send()
        .await
        .unwrap();

    assert_eq!(delete_response.status(), reqwest::StatusCode::NO_CONTENT);
    assert!(!server.root.join("Inbox/Example.md").exists());

    let get_response = client
        .get(server.url("/api/v/test-vault/notes/Inbox/Example.md"))
        .send()
        .await
        .unwrap();
    assert_eq!(get_response.status(), reqwest::StatusCode::NOT_FOUND);

    server.server.abort();
}

#[tokio::test]
async fn append_note_adds_content() {
    let server =
        TestServer::with_files(&[("Inbox/Example.md", "---\nkind: note\n---\nFirst line\n")]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes-append/Inbox/Example.md"))
        .json(&serde_json::json!({
            "content": "Second line"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let get_response = client
        .get(server.url("/api/v/test-vault/notes/Inbox/Example.md"))
        .send()
        .await
        .unwrap();
    let body = get_response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["body"], serde_json::json!("First line\nSecond line"));

    server.server.abort();
}

// --- managed sections -------------------------------------------------------
//
// These reproduce the scenarios from the real-machine verification report that
// prompt-only enforcement failed (see
// `plans/work-integrations-post-fix-rerun-handoff.md`, Finding 1). The fixture
// note is deliberately hostile to a whole-note rewrite: trailing spaces, a tab,
// an unterminated HTML comment, a CRLF marker line, and an `updated:` stamp.

const MANAGED_SECTION_NOTE: &str = concat!(
    "---\ntitle: Daily\nupdated: 2026-09-01 08:00\n---\n\n",
    "## Focus\nHuman focus text with trailing spaces.   \n",
    "\tIndented human note with a trailing tab.\t\n",
    "<!-- an incomplete comment\n\n",
    "<!-- notesmith:section:begin briefing/meetings -->\n",
    "- stale meeting\n",
    "<!-- notesmith:section:end briefing/meetings -->\r\n\n",
    "<!-- notesmith:section:begin briefing/tasks -->\n",
    "- stale task\n",
    "<!-- notesmith:section:end briefing/tasks -->\n",
);

/// The three byte ranges outside the two managed-section interiors: the prefix
/// (frontmatter plus human prose), the gap between the sections, and the tail.
/// Each must survive a section update unchanged.
fn outside_managed_sections(note: &str) -> (&str, &str, &str) {
    let find = |needle: &str| {
        note.find(needle)
            .unwrap_or_else(|| panic!("missing {needle} in note"))
    };
    let begin_meetings = find("<!-- notesmith:section:begin briefing/meetings -->");
    let end_meetings = find("<!-- notesmith:section:end briefing/meetings -->");
    let begin_tasks = find("<!-- notesmith:section:begin briefing/tasks -->");
    let end_tasks = find("<!-- notesmith:section:end briefing/tasks -->");
    (
        &note[..begin_meetings],
        &note[end_meetings..begin_tasks],
        &note[end_tasks..],
    )
}

async fn managed_section_server() -> TestServer {
    let server = TestServer::empty().await;
    write_note(&server.root, "Daily/Today.md", MANAGED_SECTION_NOTE);
    server
}

fn stored_note(server: &TestServer, relative: &str) -> String {
    fs::read_to_string(server.root.join(relative)).unwrap()
}

#[tokio::test]
async fn update_managed_section_preserves_hostile_bytes_outside_the_markers() {
    let server = managed_section_server().await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes-section/Daily/Today.md"))
        .json(&serde_json::json!({
            "section_id": "briefing/meetings",
            "content": "- 09:30 standup",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["section_id"], serde_json::json!("briefing/meetings"));
    assert_eq!(body["appended"], serde_json::json!(false));
    assert_eq!(body["changed"], serde_json::json!(true));

    let stored = stored_note(&server, "Daily/Today.md");
    assert_eq!(
        outside_managed_sections(&stored),
        outside_managed_sections(MANAGED_SECTION_NOTE),
        "bytes outside the markers changed"
    );
    assert!(stored.contains("\n- 09:30 standup\n"));
    assert!(!stored.contains("- stale meeting"));

    server.server.abort();
}

#[tokio::test]
async fn update_managed_section_leaves_frontmatter_byte_identical() {
    let server = managed_section_server().await;
    let client = reqwest::Client::new();

    client
        .post(server.url("/api/v/test-vault/notes-section/Daily/Today.md"))
        .json(&serde_json::json!({
            "section_id": "briefing/tasks",
            "content": "- ship it",
        }))
        .send()
        .await
        .unwrap();

    // No automatic `updated:` touch: managed-section writes skip the save
    // pipeline entirely, by design (docs/managed-sections.md).
    let stored = stored_note(&server, "Daily/Today.md");
    assert!(
        stored.starts_with("---\ntitle: Daily\nupdated: 2026-09-01 08:00\n---\n"),
        "frontmatter was rewritten: {stored:?}"
    );

    server.server.abort();
}

#[tokio::test]
async fn update_managed_section_appends_one_block_when_the_pair_is_missing() {
    let server = managed_section_server().await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes-section/Daily/Today.md"))
        .json(&serde_json::json!({
            "section_id": "briefing/email",
            "content": "- one reply needed",
            "append_if_missing": true,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["appended"], serde_json::json!(true));

    assert_eq!(
        stored_note(&server, "Daily/Today.md"),
        format!(
            "{MANAGED_SECTION_NOTE}\n\
             <!-- notesmith:section:begin briefing/email -->\n\
             - one reply needed\n\
             <!-- notesmith:section:end briefing/email -->\n"
        )
    );

    server.server.abort();
}

#[tokio::test]
async fn update_managed_section_rejects_a_missing_pair_without_append() {
    let server = managed_section_server().await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes-section/Daily/Today.md"))
        .json(&serde_json::json!({
            "section_id": "briefing/email",
            "content": "- nope",
            "append_if_missing": false,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["reason"], serde_json::json!("section_not_found"));
    assert_eq!(body["section_id"], serde_json::json!("briefing/email"));
    assert_eq!(stored_note(&server, "Daily/Today.md"), MANAGED_SECTION_NOTE);

    server.server.abort();
}

#[tokio::test]
async fn update_managed_section_rejects_malformed_marker_layouts() {
    let duplicate = "<!-- notesmith:section:begin s -->\na\n<!-- notesmith:section:begin s -->\nb\n<!-- notesmith:section:end s -->\n";
    let inverted = "<!-- notesmith:section:end s -->\na\n<!-- notesmith:section:begin s -->\n";
    let unpaired_begin = "<!-- notesmith:section:begin s -->\na\n";
    let unpaired_end = "a\n<!-- notesmith:section:end s -->\n";

    let server = TestServer::empty().await;
    write_note(&server.root, "Broken/Duplicate.md", duplicate);
    write_note(&server.root, "Broken/Inverted.md", inverted);
    write_note(&server.root, "Broken/UnpairedBegin.md", unpaired_begin);
    write_note(&server.root, "Broken/UnpairedEnd.md", unpaired_end);
    let client = reqwest::Client::new();

    for (note, original, expected_reason) in [
        ("Broken/Duplicate.md", duplicate, "duplicate_begin_marker"),
        ("Broken/Inverted.md", inverted, "inverted_markers"),
        (
            "Broken/UnpairedBegin.md",
            unpaired_begin,
            "missing_end_marker",
        ),
        (
            "Broken/UnpairedEnd.md",
            unpaired_end,
            "missing_begin_marker",
        ),
    ] {
        let response = client
            .post(server.url(&format!("/api/v/test-vault/notes-section/{note}")))
            .json(&serde_json::json!({
                "section_id": "s",
                "content": "replacement",
            }))
            .send()
            .await
            .unwrap();

        assert_eq!(
            response.status(),
            reqwest::StatusCode::UNPROCESSABLE_ENTITY,
            "{note}"
        );
        let body = response.json::<serde_json::Value>().await.unwrap();
        assert_eq!(body["reason"], serde_json::json!(expected_reason), "{note}");
        // A refused update must leave the note untouched.
        assert_eq!(stored_note(&server, note), original, "{note}");
    }

    server.server.abort();
}

#[tokio::test]
async fn update_managed_section_is_idempotent() {
    let server = managed_section_server().await;
    let client = reqwest::Client::new();

    let request = serde_json::json!({
        "section_id": "briefing/tasks",
        "content": "- one\n- two\n",
    });

    client
        .post(server.url("/api/v/test-vault/notes-section/Daily/Today.md"))
        .json(&request)
        .send()
        .await
        .unwrap();
    let first = stored_note(&server, "Daily/Today.md");

    let response = client
        .post(server.url("/api/v/test-vault/notes-section/Daily/Today.md"))
        .json(&request)
        .send()
        .await
        .unwrap();
    let body = response.json::<serde_json::Value>().await.unwrap();
    let second = stored_note(&server, "Daily/Today.md");

    assert_eq!(first, second, "second identical write changed bytes");
    assert_eq!(body["changed"], serde_json::json!(false));

    server.server.abort();
}

#[tokio::test]
async fn update_managed_section_cannot_change_another_section() {
    let server = managed_section_server().await;
    let client = reqwest::Client::new();

    client
        .post(server.url("/api/v/test-vault/notes-section/Daily/Today.md"))
        .json(&serde_json::json!({
            "section_id": "briefing/meetings",
            "content": "- rewritten",
        }))
        .send()
        .await
        .unwrap();

    let stored = stored_note(&server, "Daily/Today.md");
    let tail = |note: &str| {
        let start = note
            .find("<!-- notesmith:section:begin briefing/tasks -->")
            .unwrap();
        note[start..].to_string()
    };
    assert_eq!(tail(&stored), tail(MANAGED_SECTION_NOTE));

    server.server.abort();
}

#[tokio::test]
async fn update_managed_section_conflicts_on_a_stale_hash() {
    let server = managed_section_server().await;
    let client = reqwest::Client::new();
    let stale_hash = blake3::hash(MANAGED_SECTION_NOTE.as_bytes())
        .to_hex()
        .to_string();

    // A human edits the note after the agent read it.
    let edited = MANAGED_SECTION_NOTE.replace("## Focus", "## Focus (human edit)");
    write_note(&server.root, "Daily/Today.md", &edited);

    let response = client
        .post(server.url("/api/v/test-vault/notes-section/Daily/Today.md"))
        .json(&serde_json::json!({
            "section_id": "briefing/meetings",
            "content": "- would clobber",
            "expected_hash": stale_hash,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["expected"], serde_json::json!(stale_hash));
    // The human's edit stands; nothing was silently overwritten.
    assert_eq!(stored_note(&server, "Daily/Today.md"), edited);

    server.server.abort();
}

#[tokio::test]
async fn update_managed_section_returns_404_for_a_missing_note() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes-section/Daily/Absent.md"))
        .json(&serde_json::json!({
            "section_id": "briefing/meetings",
            "content": "- x",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    server.server.abort();
}

#[tokio::test]
async fn move_note_changes_path() {
    let server = TestServer::with_files(&[("Inbox/Example.md", "# Move me\n")]).await;
    let client = reqwest::Client::new();

    let move_response = client
        .post(server.url("/api/v/test-vault/notes-move/Inbox/Example.md"))
        .json(&serde_json::json!({
            "destination": "Archive/Example.md"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(move_response.status(), reqwest::StatusCode::OK);
    let body = move_response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["from"], serde_json::json!("Inbox/Example.md"));
    assert_eq!(body["to"], serde_json::json!("Archive/Example.md"));

    let old_response = client
        .get(server.url("/api/v/test-vault/notes/Inbox/Example.md"))
        .send()
        .await
        .unwrap();
    assert_eq!(old_response.status(), reqwest::StatusCode::NOT_FOUND);

    let new_response = client
        .get(server.url("/api/v/test-vault/notes/Archive/Example.md"))
        .send()
        .await
        .unwrap();
    assert_eq!(new_response.status(), reqwest::StatusCode::OK);

    server.server.abort();
}

/// A folder that may be changed but not listed: the note gets its name, and no link does.
#[cfg(unix)]
#[tokio::test]
async fn rename_note_says_if_no_links_were_updated() {
    use std::os::unix::fs::PermissionsExt;

    let server = TestServer::with_files(&[("Old.md", "# Old\n"), ("A.md", "[[Old]]")]).await;
    let allow = |mode| fs::set_permissions(&server.root, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o300);
    let is_root = fs::read_dir(&server.root).is_ok();
    let response = reqwest::Client::new()
        .post(server.url("/api/v/test-vault/notes-rename/Old.md"))
        .json(&serde_json::json!({ "name": "New" }))
        .send()
        .await
        .unwrap();
    allow(0o755);
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert!(server.root.join("New.md").exists());
    if !is_root {
        assert_eq!(stored_note(&server, "A.md"), "[[Old]]");
        assert_eq!(body["references_rewritten"], 0);
        assert_eq!(body["links_error"], "the vault folder could not be read");
    }

    server.server.abort();
}

#[tokio::test]
async fn links_follow_a_note_that_moves_and_a_folder_with_another_name() {
    let server = TestServer::with_files(&[
        ("a/a.md", "[[n]] [[a/n]] [x](./n.md) [[../top]]"),
        ("a/n.md", "[[a]] [[a/a|a]] [[top]]"),
        (
            "top.md",
            "---\nup: '[[a/a]]'\n---\n[[a]] [[n]] [[a/n#h|n]] `[[a/n]]`",
        ),
    ])
    .await;
    let send = async |route: &str, body: serde_json::Value| {
        let url = server.url(&format!("/api/v/test-vault/{route}"));
        let response = reqwest::Client::new()
            .post(url)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        response.json::<serde_json::Value>().await.unwrap()
    };
    let body = send("folders-rename/a", serde_json::json!({ "name": "b" })).await;
    assert_eq!(
        stored_note(&server, "b/b.md"),
        "[[n]] [[b/n]] [x](./n.md) [[../top]]"
    );
    assert_eq!(stored_note(&server, "b/n.md"), "[[b]] [[b/b|a]] [[top]]");
    assert_eq!(
        stored_note(&server, "top.md"),
        "---\nup: '[[b/b]]'\n---\n[[b]] [[n]] [[b/n#h|n]] `[[a/n]]`"
    );
    assert_eq!(body["references_rewritten"], 6);
    assert_eq!(body["notes_not_updated"], serde_json::json!([]));
    assert_eq!(body["links_error"], serde_json::Value::Null);

    let body = send(
        "notes-move/b/b.md",
        serde_json::json!({ "destination": "c/d/b.md" }),
    )
    .await;
    let moved = stored_note(&server, "c/d/b.md");
    assert_eq!(moved, "[[n]] [[b/n]] [x](b/n.md) [[top]]");
    assert_eq!(stored_note(&server, "b/n.md"), "[[b]] [[c/d/b|a]] [[top]]");
    assert!(stored_note(&server, "top.md").contains("up: '[[c/d/b]]'"));
    assert_eq!(body["references_rewritten"], 4);

    server.server.abort();
}

#[tokio::test]
async fn notes_with_links_that_lead_elsewhere_now_are_named() {
    let server = TestServer::with_files(&[
        ("Bar.md", "---\ntitle: Alias\n---\n"),
        ("long/Foo.md", "---\ntitle: Alias\n---\n"),
        ("n.md", "[[Alias]] [[/Bar]]"),
    ])
    .await;
    let response = reqwest::Client::new()
        .post(server.url("/api/v/test-vault/notes-move/Bar.md"))
        .json(&serde_json::json!({ "destination": "longer/Bar.md" }))
        .send()
        .await
        .unwrap();
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["notes_not_updated"], serde_json::json!(["n.md"]));
    assert_eq!(stored_note(&server, "n.md"), "[[Alias]] [[longer/Bar]]");

    server.server.abort();
}

/// Links on the disk that lead to what moved, and notes outside of the vault, whose links only the index knows.
#[cfg(unix)]
#[tokio::test]
async fn links_on_the_disk_are_compared_before_and_after_a_rename() {
    let outside = tempfile::tempdir().unwrap();
    let private = outside.path().join("private.md");
    fs::write(&private, "[[New]]").unwrap();
    let server = TestServer::with_files(&[
        ("Foo.md", ""),
        ("sub/New.md", ""),
        ("n.md", "[[a]] [[Foo]]"),
    ])
    .await;
    std::os::unix::fs::symlink("Foo.md", server.root.join("a.md")).unwrap();
    std::os::unix::fs::symlink(&private, server.root.join("private.md")).unwrap();
    let client = reqwest::Client::new();
    let reindexed = client.post(server.url("/api/app/vaults/test-vault/reindex"));
    assert!(reindexed.send().await.unwrap().status().is_success());
    let response = client
        .post(server.url("/api/v/test-vault/notes-rename/Foo.md"))
        .json(&serde_json::json!({ "name": "New" }))
        .send()
        .await
        .unwrap();
    let body = response.json::<serde_json::Value>().await.unwrap();
    let named = serde_json::json!(["private.md", "n.md"]);
    assert_eq!(body["notes_not_updated"], named, "{body}");
    assert_eq!(stored_note(&server, "n.md"), "[[a]] [[New]]");
    assert_eq!(fs::read_to_string(&private).unwrap(), "[[New]]");

    server.server.abort();
}

/// Nothing can link to such a name, but the note itself has links.
#[tokio::test]
async fn links_in_a_note_follow_it_also_if_none_can_lead_there() {
    let note = "[t](./t.md) [[t]]";
    let server = TestServer::with_files(&[("a/x #1.md", note), ("a/t.md", "")]).await;
    let response = reqwest::Client::new()
        .post(server.url("/api/v/test-vault/notes-move/a/x%20%231.md"))
        .json(&serde_json::json!({ "destination": "b/x #1.md" }))
        .send()
        .await
        .unwrap();
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["links_error"], serde_json::Value::Null);
    assert_eq!(body["references_rewritten"], 1);
    assert_eq!(stored_note(&server, "b/x #1.md"), "[t](a/t.md) [[t]]");

    server.server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn links_lead_to_the_note_after_two_renames_at_once() {
    let mut both = 0;
    for _ in 0..30 {
        let others: Vec<_> = (0..40).map(|number| format!("{number}.md")).collect();
        let mut files = vec![("x/n.md", "[t](../0.md)")];
        files.extend(others.iter().map(|path| (path.as_str(), "[[x/n]] [[n]]")));
        let server = TestServer::with_files(&files).await;
        let rename = async |route: &str, name: &str| {
            let response = reqwest::Client::new()
                .post(server.url(&format!("/api/v/test-vault/{route}")))
                .json(&serde_json::json!({ "name": name }))
                .send();
            response.await.unwrap().status().is_success()
        };
        let (note, folder) = tokio::join!(
            rename("notes-rename/x/n.md", "m"),
            rename("folders-rename/x", "y")
        );
        assert!(folder);
        both += usize::from(note);
        let wanted = if note {
            "[[y/m]] [[m]]"
        } else {
            "[[y/n]] [[n]]"
        };
        for path in &others {
            assert_eq!(stored_note(&server, path), wanted);
        }
        server.server.abort();
    }
    println!("{both} times both");
}

/// Whoever renames a note is promised that nothing but the links changes in others.
#[tokio::test]
async fn rename_note_changes_only_the_bytes_of_links() {
    let text = |name: &str| {
        format!(
            "\u{feff}---\r\nz: \"[[{name}]]\" # why\r\n\r\na:   1.0\r\n---\r\n[[{name}|a]]  \r\n`[[Old]]` [b]({name}.md)\r\n\r\n\r\n"
        )
    };
    let server = TestServer::with_files(&[
        ("Old.md", "# Old\n"),
        ("A.md", &text("Old")),
        ("New #1.md", ""),
    ])
    .await;
    fs::write(server.root.join("B.md"), b"\xff [[Old]]").unwrap();
    let rename = async |path: &str, name: &str| {
        let url = server.url(&format!("/api/v/test-vault/notes-rename/{path}"));
        let request = reqwest::Client::new().post(url);
        let response = request
            .json(&serde_json::json!({ "name": name }))
            .send()
            .await
            .unwrap();
        response.json::<serde_json::Value>().await.unwrap()
    };
    let body = rename("Old.md", "New").await;
    assert_eq!(stored_note(&server, "A.md"), text("New"));
    assert_eq!(body["references_rewritten"], 3);
    assert_eq!(body["notes_not_updated"], serde_json::json!(["B.md"]));

    let body = rename("New.md", "New ^2").await;
    assert!(server.root.join("New ^2.md").exists());
    assert_eq!(stored_note(&server, "A.md"), text("New"));
    assert_eq!(body["references_rewritten"], 0);
    let error = body["links_error"].as_str().unwrap();
    assert!(error.contains("no link can lead to"), "{error}");

    server.server.abort();
}

#[tokio::test]
async fn rename_note_renames_file_and_rewrites_wikilinks() {
    let server = TestServer::with_files(&[
        ("Inbox/Old Name.md", "# Old\n"),
        ("Inbox/Other.md", "see [[Old Name]] and [[Old Name|alias]]"),
        ("Sub/Embed.md", "![[Old Name#section]]"),
    ])
    .await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes-rename/Inbox/Old Name.md"))
        .json(&serde_json::json!({ "name": "New Name" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["from"], "Inbox/Old Name.md");
    assert_eq!(body["to"], "Inbox/New Name.md");
    assert_eq!(body["references_rewritten"], 3);
    assert_eq!(body["notes_not_updated"], serde_json::json!([]));
    assert_eq!(body["links_error"], serde_json::Value::Null);

    let old_resp = client
        .get(server.url("/api/v/test-vault/notes/Inbox/Old Name.md"))
        .send()
        .await
        .unwrap();
    assert_eq!(old_resp.status(), reqwest::StatusCode::NOT_FOUND);

    let new_resp = client
        .get(server.url("/api/v/test-vault/notes/Inbox/New Name.md"))
        .send()
        .await
        .unwrap();
    assert_eq!(new_resp.status(), reqwest::StatusCode::OK);

    let other_body = client
        .get(server.url("/api/v/test-vault/notes/Inbox/Other.md"))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(
        other_body["body"],
        serde_json::json!("see [[New Name]] and [[New Name|alias]]")
    );

    let embed_body = client
        .get(server.url("/api/v/test-vault/notes/Sub/Embed.md"))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(
        embed_body["body"],
        serde_json::json!("![[New Name#section]]")
    );

    server.server.abort();
}

#[tokio::test]
async fn rename_note_returns_409_on_collision() {
    let server =
        TestServer::with_files(&[("Inbox/Foo.md", "# Foo\n"), ("Inbox/Bar.md", "# Bar\n")]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes-rename/Inbox/Foo.md"))
        .json(&serde_json::json!({ "name": "Bar" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);

    server.server.abort();
}

#[tokio::test]
async fn rename_note_returns_400_on_invalid_name() {
    let server = TestServer::with_files(&[("Inbox/Foo.md", "# Foo\n")]).await;
    let client = reqwest::Client::new();

    for bad in ["", "   ", "a/b", "a\\b", "name:with:colons", "?"] {
        let response = client
            .post(server.url("/api/v/test-vault/notes-rename/Inbox/Foo.md"))
            .json(&serde_json::json!({ "name": bad }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            reqwest::StatusCode::BAD_REQUEST,
            "expected 400 for name {bad:?}"
        );
    }

    server.server.abort();
}

#[tokio::test]
async fn rename_note_returns_404_when_missing() {
    let server = TestServer::with_files(&[]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes-rename/Inbox/Missing.md"))
        .json(&serde_json::json!({ "name": "New" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    server.server.abort();
}

#[tokio::test]
async fn rename_note_strips_md_suffix_from_user_input() {
    let server = TestServer::with_files(&[("Foo.md", "# Foo\n")]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/notes-rename/Foo.md"))
        .json(&serde_json::json!({ "name": "Bar.md" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["to"], "Bar.md");

    server.server.abort();
}

#[tokio::test]
async fn rename_folder_syncs_same_name_folder_note() {
    let server = TestServer::with_files(&[
        ("Customers/Acme/Acme.md", "# Acme\n"),
        ("Customers/Acme/Child.md", "# Child\n"),
    ])
    .await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/folders-rename/Customers/Acme"))
        .json(&serde_json::json!({ "name": "Globex" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["from"], serde_json::json!("Customers/Acme"));
    assert_eq!(body["to"], serde_json::json!("Customers/Globex"));
    assert_eq!(
        body["folder_note_from"],
        serde_json::json!("Customers/Acme/Acme.md")
    );
    assert_eq!(
        body["folder_note_to"],
        serde_json::json!("Customers/Globex/Globex.md")
    );
    assert!(!server.root.join("Customers/Acme").exists());
    assert!(server.root.join("Customers/Globex/Globex.md").exists());
    assert!(server.root.join("Customers/Globex/Child.md").exists());
    assert!(!server.root.join("Customers/Globex/Acme.md").exists());

    server.server.abort();
}

#[tokio::test]
async fn rename_folder_without_folder_note_moves_folder_contents() {
    let server = TestServer::with_files(&[("Projects/Alpha/Brief.md", "# Brief\n")]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/folders-rename/Projects/Alpha"))
        .json(&serde_json::json!({ "name": "Beta" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["from"], serde_json::json!("Projects/Alpha"));
    assert_eq!(body["to"], serde_json::json!("Projects/Beta"));
    assert_eq!(body["folder_note_from"], serde_json::Value::Null);
    assert_eq!(body["folder_note_to"], serde_json::Value::Null);
    assert!(!server.root.join("Projects/Alpha").exists());
    assert!(server.root.join("Projects/Beta/Brief.md").exists());

    server.server.abort();
}

#[tokio::test]
async fn rename_folder_blocks_destination_collision() {
    let server = TestServer::with_files(&[
        ("Customers/Acme/Acme.md", "# Acme\n"),
        ("Customers/Globex/Other.md", "# Existing\n"),
    ])
    .await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/folders-rename/Customers/Acme"))
        .json(&serde_json::json!({ "name": "Globex" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    assert!(server.root.join("Customers/Acme/Acme.md").exists());
    assert!(server.root.join("Customers/Globex/Other.md").exists());

    server.server.abort();
}

#[tokio::test]
async fn rename_folder_blocks_folder_note_filename_collision_inside_source() {
    let server = TestServer::with_files(&[
        ("Customers/Acme/Acme.md", "# Folder note\n"),
        ("Customers/Acme/Globex.md", "# Existing unrelated note\n"),
    ])
    .await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/folders-rename/Customers/Acme"))
        .json(&serde_json::json!({ "name": "Globex" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    assert!(server.root.join("Customers/Acme/Acme.md").exists());
    assert!(server.root.join("Customers/Acme/Globex.md").exists());
    assert!(!server.root.join("Customers/Globex").exists());

    server.server.abort();
}

#[tokio::test]
async fn rename_folder_rejects_unsafe_paths_and_names() {
    let server = TestServer::with_files(&[("Customers/Acme/Acme.md", "# Acme\n")]).await;
    let client = reqwest::Client::new();

    let unsafe_source = client
        .post(server.url("/api/v/test-vault/folders-rename/Customers%5CAcme"))
        .json(&serde_json::json!({ "name": "Globex" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unsafe_source.status(), reqwest::StatusCode::BAD_REQUEST);

    let unsafe_name = client
        .post(server.url("/api/v/test-vault/folders-rename/Customers/Acme"))
        .json(&serde_json::json!({ "name": "../Globex" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unsafe_name.status(), reqwest::StatusCode::BAD_REQUEST);
    assert!(server.root.join("Customers/Acme/Acme.md").exists());

    server.server.abort();
}

#[tokio::test]
async fn save_pipeline_stamps_created_updated() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let create_response = client
        .post(server.url("/api/v/test-vault/notes"))
        .json(&serde_json::json!({
            "title": "Stamped",
            "content": "Body",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(create_response.status(), reqwest::StatusCode::CREATED);

    let get_response = client
        .get(server.url("/api/v/test-vault/notes/Inbox/Stamped.md"))
        .send()
        .await
        .unwrap();
    let body = get_response.json::<serde_json::Value>().await.unwrap();
    let raw_frontmatter = body["raw_frontmatter"].as_str().unwrap();
    assert!(raw_frontmatter.contains("created: "));
    assert!(raw_frontmatter.contains("updated: "));

    server.server.abort();
}

// ── Task API tests ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn list_tasks_returns_tasks_from_golden_vault() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let response = reqwest::get(format!("http://{address}/api/v/test-vault/tasks"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<Vec<serde_json::Value>>().await.unwrap();
    assert!(body.len() >= 10, "expected ≥10 tasks, got {}", body.len());
    // Every task has the expected fields
    for task in &body {
        assert!(task["task_hash"].as_str().is_some());
        assert!(task["note_path"].as_str().is_some());
        assert!(task["status"].as_str().is_some());
        assert!(task["text"].as_str().is_some());
    }

    server.abort();
}

#[tokio::test]
async fn list_tasks_filters_by_status() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let response = reqwest::get(format!(
        "http://{address}/api/v/test-vault/tasks?status=done"
    ))
    .await
    .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<Vec<serde_json::Value>>().await.unwrap();
    assert!(!body.is_empty(), "expected at least one done task");
    for task in &body {
        assert_eq!(task["status"], serde_json::json!("done"));
    }

    server.abort();
}

#[tokio::test]
async fn create_task_appends_to_note() {
    let note_content = "# My Note\n\nSome content here.\n";
    let server = TestServer::with_files(&[("Inbox/My Note.md", note_content)]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/tasks"))
        .json(&serde_json::json!({
            "note_path": "Inbox/My Note.md",
            "description": "Write tests for task engine",
            "status_char": "/",
            "fields": {
                "customer": "Acme",
                "priority": "high",
            },
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["path"], serde_json::json!("Inbox/My Note.md"));

    let written = fs::read_to_string(server.root.join("Inbox/My Note.md")).unwrap();
    assert!(
        written.contains("- [/] Write tests for task engine [customer:: Acme] [priority:: high]")
    );

    server.server.abort();
}

#[tokio::test]
async fn list_tasks_filters_by_field_and_returns_generic_fields() {
    let server = TestServer::with_files(&[(
        "Inbox/Tasks.md",
        "# Tasks\n\n- [ ] Follow up [customer:: Acme] [stream:: Migration]\n- [ ] Review roadmap [customer:: Globex]\n",
    )])
    .await;

    let response = reqwest::get(server.url("/api/v/test-vault/tasks?field=customer%3DAcme"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<Vec<serde_json::Value>>().await.unwrap();
    assert_eq!(body.len(), 1);
    assert_eq!(body[0]["text"], serde_json::json!("Follow up"));
    assert_eq!(body[0]["fields"]["customer"], serde_json::json!("Acme"));
    assert_eq!(body[0]["fields"]["stream"], serde_json::json!("Migration"));

    server.server.abort();
}

#[tokio::test]
async fn toggle_task_status_rewrites_task_line() {
    let task_line = "- [ ] Fix the bug";
    let note_content = format!("# Tasks\n\n{task_line}\n");
    let server = TestServer::with_files(&[("Inbox/Tasks.md", &note_content)]).await;
    let client = reqwest::Client::new();

    // Compute hash using the same blake3 logic as the parser
    let task_hash = notesmith_tasks::task_content_hash(task_line);

    let response = client
        .post(server.url("/api/v/test-vault/tasks/toggle"))
        .json(&serde_json::json!({
            "note_path": "Inbox/Tasks.md",
            "task_hash": task_hash,
            "new_status": "in_progress",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let written = fs::read_to_string(server.root.join("Inbox/Tasks.md")).unwrap();
    assert!(
        written.contains("- [/] Fix the bug"),
        "expected [/] in:\n{written}"
    );

    server.server.abort();
}

#[tokio::test]
async fn toggle_task_accepts_status_alias() {
    let task_line = "- [ ] Fix the bug";
    let note_content = format!("# Tasks\n\n{task_line}\n");
    let server = TestServer::with_files(&[("Inbox/Tasks.md", &note_content)]).await;
    let client = reqwest::Client::new();

    let task_hash = notesmith_tasks::task_content_hash(task_line);

    let response = client
        .post(server.url("/api/v/test-vault/tasks/toggle"))
        .json(&serde_json::json!({
            "note_path": "Inbox/Tasks.md",
            "task_hash": task_hash,
            "status": "in_progress",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let written = fs::read_to_string(server.root.join("Inbox/Tasks.md")).unwrap();
    assert!(
        written.contains("- [/] Fix the bug"),
        "expected [/] in:\n{written}"
    );

    server.server.abort();
}

#[tokio::test]
async fn toggle_task_returns_not_found_for_bad_hash() {
    let server = TestServer::with_files(&[("Inbox/Tasks.md", "- [ ] Some task\n")]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/tasks/toggle"))
        .json(&serde_json::json!({
            "note_path": "Inbox/Tasks.md",
            "task_hash": "deadbeefdeadbeef",
            "new_status": "done",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    server.server.abort();
}

#[tokio::test]
async fn toggle_task_allows_rewriting_to_any_status_char() {
    let task_line = "- [/] In progress task";
    let note_content = format!("{task_line}\n");
    let server = TestServer::with_files(&[("Inbox/Tasks.md", &note_content)]).await;
    let client = reqwest::Client::new();

    let task_hash = notesmith_tasks::task_content_hash(task_line);

    let response = client
        .post(server.url("/api/v/test-vault/tasks/toggle"))
        .json(&serde_json::json!({
            "note_path": "Inbox/Tasks.md",
            "task_hash": task_hash,
            "new_status": "todo",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let written = fs::read_to_string(server.root.join("Inbox/Tasks.md")).unwrap();
    assert!(written.contains("- [ ] In progress task"));

    server.server.abort();
}

// ── Capture API tests ──────────────────────────────────────────────────────────

#[tokio::test]
async fn post_capture_creates_note_with_timestamp_filename() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/capture"))
        .json(&serde_json::json!({
            "text": "Buy milk and eggs",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);
    let body = response.json::<serde_json::Value>().await.unwrap();
    let path = body["path"].as_str().unwrap();
    assert!(
        path.starts_with("Inbox/"),
        "path should start with Inbox/: {path}"
    );
    assert!(path.ends_with(".md"), "path should end with .md: {path}");
    assert!(body["hash"].as_str().unwrap().len() > 10);

    // Verify file exists on disk with expected content
    let file_path = server.root.join(path);
    assert!(
        file_path.exists(),
        "file should exist at {}",
        file_path.display()
    );
    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("Buy milk and eggs"));

    server.server.abort();
}

/// The name has only seconds and the first 40 characters, so these all want the same one.
#[tokio::test]
async fn captures_at_the_same_instant_are_all_kept() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();
    let texts: Vec<String> = (0..12)
        .map(|number| format!("The same first forty characters of a text, then {number}"))
        .collect();

    let requests: Vec<_> = texts
        .iter()
        .map(|text| {
            let request = client
                .post(server.url("/api/v/test-vault/capture"))
                .json(&serde_json::json!({ "text": text }));
            tokio::spawn(async move { request.send().await.unwrap() })
        })
        .collect();
    let mut kept = Vec::new();
    for request in requests {
        let response = request.await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::CREATED);
        let body = response.json::<serde_json::Value>().await.unwrap();
        let path = body["path"].as_str().unwrap();
        kept.push(fs::read_to_string(server.root.join(path)).unwrap());
    }

    // Each answer names the note that holds the text of its own request.
    assert_eq!(kept, texts);
    server.server.abort();
}

#[tokio::test]
async fn post_capture_with_title_uses_title_in_filename() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/capture"))
        .json(&serde_json::json!({
            "text": "Some detailed content here",
            "title": "Grocery List",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);
    let body = response.json::<serde_json::Value>().await.unwrap();
    let path = body["path"].as_str().unwrap();
    assert!(
        path.contains("Grocery List"),
        "path should contain title slug: {path}"
    );
    assert!(path.starts_with("Inbox/"));

    let file_path = server.root.join(path);
    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("Some detailed content here"));

    server.server.abort();
}

#[tokio::test]
async fn get_inbox_returns_404() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = client
        .get(server.url("/api/v/test-vault/inbox"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    server.server.abort();
}

// ── Template API tests ─────────────────────────────────────────────────────────

#[tokio::test]
async fn get_templates_lists_all() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let response = reqwest::get(format!("http://{address}/api/v/test-vault/templates"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<Vec<serde_json::Value>>().await.unwrap();
    assert_eq!(body.len(), 9, "expected 9 templates, got {}", body.len());
    let names: Vec<&str> = body.iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"generic-note"));
    assert!(names.contains(&"daily"));
    assert!(names.contains(&"stream"));
    for template in &body {
        assert!(template["prompts"].as_array().is_some());
        assert!(template["description"].as_str().is_some());
    }

    server.abort();
}

#[tokio::test]
async fn post_render_template_returns_content() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!(
            "http://{address}/api/v/test-vault/templates/generic-note/render"
        ))
        .json(&serde_json::json!({
            "prompts": { "title": "Test Note" }
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["path"], serde_json::json!("Inbox/test-note.md"));
    assert!(body["content"].as_str().unwrap().contains("# Test Note"));

    server.abort();
}

#[tokio::test]
async fn post_render_missing_prompt_returns_422() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!(
            "http://{address}/api/v/test-vault/templates/generic-note/render"
        ))
        .json(&serde_json::json!({ "prompts": {} }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert!(
        body["missing"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("title"))
    );

    server.abort();
}

#[tokio::test]
async fn post_render_unknown_template_returns_404() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let root = golden_vault();

    let server = tokio::spawn(async move {
        serve_with_listener(listener, build_test_state(&root))
            .await
            .unwrap();
    });

    let client = reqwest::Client::new();
    let response = client
        .post(format!(
            "http://{address}/api/v/test-vault/templates/nonexistent/render"
        ))
        .json(&serde_json::json!({ "prompts": {} }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    server.abort();
}

#[tokio::test]
async fn post_instantiate_creates_note() {
    let server = TestServer::empty().await;
    let templates_src = golden_vault().join(".notesmith").join("templates");
    let templates_dst = server.root.join(".notesmith").join("templates");
    fs::create_dir_all(&templates_dst).unwrap();
    for entry in fs::read_dir(&templates_src).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), templates_dst.join(entry.file_name())).unwrap();
    }

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/templates/generic-note/instantiate"))
        .json(&serde_json::json!({
            "prompts": { "title": "Created Note" }
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["path"], serde_json::json!("Inbox/created-note.md"));
    assert!(server.root.join("Inbox/created-note.md").exists());

    let content = fs::read_to_string(server.root.join("Inbox/created-note.md")).unwrap();
    assert!(content.contains("# Created Note"));

    server.server.abort();
}

#[tokio::test]
async fn post_instantiate_missing_prompt_returns_422() {
    let server = TestServer::empty().await;
    let templates_src = golden_vault().join(".notesmith").join("templates");
    let templates_dst = server.root.join(".notesmith").join("templates");
    fs::create_dir_all(&templates_dst).unwrap();
    for entry in fs::read_dir(&templates_src).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), templates_dst.join(entry.file_name())).unwrap();
    }

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/templates/generic-note/instantiate"))
        .json(&serde_json::json!({ "prompts": {} }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);

    server.server.abort();
}

// ── Routing integration tests ─────────────────────────────────────────────────

fn write_routing_config(root: &Path) {
    let config = r#"version: 1
defaults:
  on_exists: skip
rules:
  - id: external-meeting
    when:
      all:
        - field.type: meeting
        - field.meeting-kind: external
        - field.customer: "*"
    then:
      move_to: "Customers/{{ field.customer | unwikilink }}/External Meetings/{{ filename }}"
      set_fields:
        status: filed
      remove_tags: [inbox]
  - id: note-customer
    when:
      all:
        - field.type: note
        - field.customer: "*"
    then:
      move_to: "Customers/{{ field.customer | unwikilink }}/{{ filename }}"
  - id: note-general
    when:
      field.type: note
    then:
      move_to: "General/{{ filename }}"
"#;
    write_note(root, ".notesmith/routing.yaml", config);
}

#[tokio::test]
async fn route_preview_shows_destination() {
    let server = TestServer::with_files(&[(
        "Inbox/standup.md",
        "---\ntype: meeting\nmeeting-kind: external\ncustomer: \"[[Acme Corp]]\"\ndate: 2025-03-15\n---\n# Standup\n",
    )])
    .await;
    write_routing_config(&server.root);

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/route/preview"))
        .json(&serde_json::json!({ "path": "Inbox/standup.md" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["rule_id"], "external-meeting");
    assert_eq!(
        body["destination"],
        "Customers/Acme Corp/External Meetings/standup.md"
    );

    server.server.abort();
}

#[tokio::test]
async fn route_apply_moves_note_without_archiving() {
    let server =
        TestServer::with_files(&[("Inbox/idea.md", "---\ntype: note\n---\n# My Idea\n")]).await;
    write_routing_config(&server.root);

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/route/apply"))
        .json(&serde_json::json!({ "paths": ["Inbox/idea.md"] }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["routed"], 1);

    let results = body["results"].as_array().unwrap();
    assert_eq!(results[0]["from"], "Inbox/idea.md");
    assert_eq!(results[0]["to"], "General/idea.md");
    assert_eq!(results[0]["rule_id"], "note-general");

    // Verify file was moved but NOT archived: routing is filing, and the
    // routed note stays active (archive_note stamps archive separately).
    assert!(!server.root.join("Inbox/idea.md").exists());
    let content = fs::read_to_string(server.root.join("General/idea.md")).unwrap();
    assert!(!content.contains("archived: true"));
    assert!(!content.contains("archived-at:"));
    assert!(content.contains("# My Idea"));

    server.server.abort();
}

#[tokio::test]
async fn route_preview_returns_conflict_for_archived_note() {
    let server = TestServer::with_files(&[(
        "Inbox/old.md",
        "---\ntype: note\narchived: true\n---\n# Old\n",
    )])
    .await;
    write_routing_config(&server.root);

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/route/preview"))
        .json(&serde_json::json!({ "path": "Inbox/old.md" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);

    server.server.abort();
}

// ── Daily integration tests ──────────────────────────────────────────────────

fn copy_templates(server: &TestServer) {
    let templates_src = golden_vault().join(".notesmith").join("templates");
    let templates_dst = server.root.join(".notesmith").join("templates");
    fs::create_dir_all(&templates_dst).unwrap();
    for entry in fs::read_dir(&templates_src).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), templates_dst.join(entry.file_name())).unwrap();
    }
}

#[tokio::test]
async fn post_daily_creates_note() {
    let server = TestServer::empty().await;
    copy_templates(&server);
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/daily/2025-01-15"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["path"], serde_json::json!("Daily/2025-01-15.md"));
    assert_eq!(body["created"], serde_json::json!(true));
    assert!(server.root.join("Daily/2025-01-15.md").exists());

    let content = fs::read_to_string(server.root.join("Daily/2025-01-15.md")).unwrap();
    assert!(content.contains("# 2025-01-15"));
    assert!(content.contains("date: 2025-01-15"));

    server.server.abort();
}

#[tokio::test]
async fn post_daily_idempotent() {
    let server = TestServer::empty().await;
    copy_templates(&server);
    let client = reqwest::Client::new();

    let first = client
        .post(server.url("/api/v/test-vault/daily/2025-03-20"))
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), reqwest::StatusCode::CREATED);

    let second = client
        .post(server.url("/api/v/test-vault/daily/2025-03-20"))
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), reqwest::StatusCode::OK);
    let body = second.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["created"], serde_json::json!(false));

    server.server.abort();
}

#[tokio::test]
async fn get_daily_returns_content() {
    let server = TestServer::empty().await;
    copy_templates(&server);
    let client = reqwest::Client::new();

    // Create the note first
    client
        .post(server.url("/api/v/test-vault/daily/2025-02-10"))
        .send()
        .await
        .unwrap();

    let response = client
        .get(server.url("/api/v/test-vault/daily/2025-02-10"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["path"], serde_json::json!("Daily/2025-02-10.md"));
    assert!(body["content"].as_str().unwrap().contains("# 2025-02-10"));

    server.server.abort();
}

#[tokio::test]
async fn post_daily_invalid_date_returns_400() {
    let server = TestServer::empty().await;
    copy_templates(&server);
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/daily/not-a-date"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);

    server.server.abort();
}

#[tokio::test]
async fn agent_create_daily_prompt_mode() {
    let recent_date = (chrono::Local::now().date_naive() - chrono::Days::new(1))
        .format("%Y-%m-%d")
        .to_string();
    let prompt_template = r#"---
context_queries:
  - name: open_tasks
    sql: "SELECT t.text, due.value AS due, customer.value AS customer, t.note_path FROM v_tasks t LEFT JOIN v_task_fields due ON due.vault_name = t.vault_name AND due.task_id = t.id AND due.key = 'due' LEFT JOIN v_task_fields customer ON customer.vault_name = t.vault_name AND customer.task_id = t.id AND customer.key = 'customer' WHERE t.status_group = 'open' ORDER BY due.value IS NULL, due.value ASC LIMIT 20"
  - name: recent_meetings
    sql: "SELECT n.title, customer.value AS customer, date.value AS date FROM v_notes n JOIN v_fields note_type ON note_type.vault_name = n.vault_name AND note_type.note_path = n.path AND note_type.key = 'type' LEFT JOIN v_fields customer ON customer.vault_name = n.vault_name AND customer.note_path = n.path AND customer.key = 'customer' LEFT JOIN v_fields date ON date.vault_name = n.vault_name AND date.note_path = n.path AND date.key = 'date' WHERE note_type.value = 'meeting' AND date.value >= date('now', '-7 days') ORDER BY date.value DESC LIMIT 10"
  - name: inbox_count
    sql: "SELECT COUNT(*) as count FROM notes WHERE path LIKE 'Inbox/%'"
---

# Daily Note Prompt

Today's date: {{ today }}

## Open Tasks
{{ open_tasks }}

## Recent Meetings
{{ recent_meetings }}

## Inbox Status
{{ inbox_count }}
"#;
    let meeting_note = format!(
        "---\ntype: meeting\ncustomer: Acme\nmeeting-kind: external\ndate: {recent_date}\nattendees:\n  - Jane Doe\nstream: Migration\n---\n# Recent Meeting\n\nReviewed follow-ups.\n"
    );
    let server = TestServer::with_files(&[
        (".notesmith/prompts/daily-note.md", prompt_template),
        (
            "Inbox/Tasks.md",
            "---\ntype: note\n---\n- [ ] Follow up with customer [customer:: Acme] 📅 2026-05-10\n",
        ),
        ("Customers/Acme/Recent Meeting.md", &meeting_note),
    ])
    .await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/daily/agent-create"))
        .json(&serde_json::json!({ "date": "2026-05-10" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<serde_json::Value>().await.unwrap();
    let prompt = body["prompt"].as_str().unwrap();
    assert_eq!(body["date"], serde_json::json!("2026-05-10"));
    assert!(prompt.contains("Today's date: 2026-05-10"));
    assert!(prompt.contains("| text | due | customer | note_path |"));
    assert!(prompt.contains("Follow up with customer"));
    assert!(prompt.contains("| title | customer | date |"));
    assert!(prompt.contains("Recent Meeting"));
    assert!(prompt.contains("| count |"));

    server.server.abort();
}

#[tokio::test]
async fn agent_create_daily_write_mode() {
    let server = TestServer::with_files(&[]).await;
    let client = reqwest::Client::new();
    let content = "---\ntype: daily\ndate: 2026-05-10\n---\n# 2026-05-10\n\nGenerated by agent.\n";

    let response = client
        .post(server.url("/api/v/test-vault/daily/agent-create"))
        .json(&serde_json::json!({
            "date": "2026-05-10",
            "content": content,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CREATED);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["path"], serde_json::json!("Daily/2026-05-10.md"));
    assert_eq!(body["created"], serde_json::json!(true));
    assert_eq!(
        fs::read_to_string(server.root.join("Daily/2026-05-10.md")).unwrap(),
        content
    );

    server.server.abort();
}

#[tokio::test]
async fn agent_create_daily_write_conflict() {
    let server = TestServer::with_files(&[]).await;
    let client = reqwest::Client::new();

    let first = client
        .post(server.url("/api/v/test-vault/daily/agent-create"))
        .json(&serde_json::json!({
            "date": "2026-05-10",
            "content": "---\ntype: daily\ndate: 2026-05-10\n---\n# First\n",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), reqwest::StatusCode::CREATED);

    let second = client
        .post(server.url("/api/v/test-vault/daily/agent-create"))
        .json(&serde_json::json!({
            "date": "2026-05-10",
            "content": "---\ntype: daily\ndate: 2026-05-10\n---\n# Second\n",
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(second.status(), reqwest::StatusCode::CONFLICT);

    server.server.abort();
}

#[tokio::test]
async fn get_daily_missing_returns_404() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = client
        .get(server.url("/api/v/test-vault/daily/2099-01-01"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    server.server.abort();
}

#[tokio::test]
async fn only_a_post_creates_the_current_periodic_note() {
    let server = TestServer::with_config_and_files(
        r#"name = "test-vault"

[capture]
folder = "Inbox"

[periodic.weekly]
folder = "Weekly"
template = "weekly"
filename = "Week {{ week }}"
"#,
        &[(
            "Assets/templates/weekly.md.j2",
            r#"---
notesmith:
  name: weekly
  description: Weekly note
  output_path: "ignored/{{ week }}.md"
---
# {{ period_key }}
{{ period_start }} → {{ period_end }}
"#,
        )],
    )
    .await;
    let client = reqwest::Client::new();

    let url = server.url("/api/v/test-vault/periodic/weekly/current?offset=-1");

    let response = client.get(&url).send().await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
    assert!(!server.root.join("Weekly").exists());

    let response = client.post(&url).send().await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    let target_date = chrono::Local::now().date_naive() - chrono::Duration::weeks(1);
    let week_key = target_date.format("%G-W%V").to_string();
    assert_eq!(body["created"], serde_json::json!(true));
    assert_eq!(body["period_kind"], serde_json::json!("weekly"));
    assert_eq!(body["period_key"], serde_json::json!(week_key.clone()));
    assert_eq!(
        body["path"],
        serde_json::json!(format!("Weekly/Week {week_key}.md"))
    );
    assert!(
        server
            .root
            .join(format!("Weekly/Week {week_key}.md"))
            .exists()
    );

    let response = client.get(&url).send().await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let read = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(read["created"], serde_json::json!(false));
    assert_eq!(read["path"], body["path"]);
    assert_eq!(read["content"], body["content"]);

    server.server.abort();
}

#[tokio::test]
async fn list_periodic_notes_filters_range() {
    let server = TestServer::with_config_and_files(
        r#"name = "test-vault"

[capture]
folder = "Inbox"

[periodic.weekly]
folder = "Weekly"
template = "weekly"
filename = "Week {{ week }}"
"#,
        &[
            ("Weekly/Week 2026-W21.md", "# 2026-W21\n"),
            ("Weekly/Week 2026-W22.md", "# 2026-W22\n"),
            ("Weekly/Week 2026-W30.md", "# 2026-W30\n"),
        ],
    )
    .await;
    let client = reqwest::Client::new();

    let response = client
        .get(server.url("/api/v/test-vault/periodic/weekly/list?from=2026-05-18&to=2026-05-31"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<serde_json::Value>().await.unwrap(),
        serde_json::json!([
            {
                "path": "Weekly/Week 2026-W21.md",
                "period_kind": "weekly",
                "period_key": "2026-W21",
                "period_start": "2026-05-18",
                "period_end": "2026-05-24"
            },
            {
                "path": "Weekly/Week 2026-W22.md",
                "period_kind": "weekly",
                "period_key": "2026-W22",
                "period_start": "2026-05-25",
                "period_end": "2026-05-31"
            }
        ])
    );

    server.server.abort();
}

// ── SSE event stream tests ──────────────────────────────────────────────────

#[tokio::test]
async fn sse_vault_not_found_returns_404() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = client
        .get(server.url("/api/v/nonexistent/events"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
    server.server.abort();
}

/// The next piece of the stream that is not only there to keep it open. It has to come by `end`, whatever else comes before.
async fn next_event(
    chunks: &mut tokio::sync::mpsc::Receiver<String>,
    end: tokio::time::Instant,
) -> String {
    loop {
        let chunk = tokio::time::timeout_at(end, chunks.recv()).await;
        let chunk = chunk
            .expect("no event comes")
            .expect("the stream has ended");
        if !chunk.starts_with(':') {
            return chunk;
        }
    }
}

#[tokio::test]
async fn sse_receives_note_created_event() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();
    let sse_url = server.url("/api/v/test-vault/events");

    // Collect SSE chunks in a background task
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(10);
    // With the answer, it is one of those that hear of an event.
    let response = client.get(&sse_url).send().await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let sse_task = tokio::spawn(async move {
        use futures::StreamExt;
        let mut stream = response.bytes_stream();
        while let Some(Ok(chunk)) = stream.next().await {
            let text = String::from_utf8_lossy(&chunk).to_string();
            let _ = tx.send(text).await;
        }
    });

    // Create a note via API
    let client2 = reqwest::Client::new();
    let resp = client2
        .post(server.url("/api/v/test-vault/notes"))
        .json(&serde_json::json!({
            "title": "SSE Test Note",
            "content": "Testing SSE events"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::CREATED);

    // Wait for event
    let end = tokio::time::Instant::now() + LONGEST_EVENT;
    let event_text = next_event(&mut rx, end).await;

    assert!(
        event_text.contains("note.created"),
        "Expected note.created event, got: {event_text}"
    );
    assert!(
        event_text.contains("SSE Test Note"),
        "Expected note path in event, got: {event_text}"
    );

    sse_task.abort();
    server.server.abort();
}

#[tokio::test]
async fn sse_note_updated_event_includes_hash_matching_put_response() {
    let server = TestServer::empty().await;

    // Seed an existing note via API.
    let client = reqwest::Client::new();
    let create_resp = client
        .post(server.url("/api/v/test-vault/notes"))
        .json(&serde_json::json!({
            "title": "Hash Echo Test",
            "content": "initial body"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_resp.status(), reqwest::StatusCode::CREATED);
    let created: serde_json::Value = create_resp.json().await.unwrap();
    let note_path = created["path"].as_str().unwrap().to_string();

    // Connect SSE *after* the create so we only see the upcoming update.
    let sse_url = server.url("/api/v/test-vault/events");
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(10);
    let sse_client = reqwest::Client::new();
    // With the answer, it is one of those that hear of an event.
    let response = sse_client.get(&sse_url).send().await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let sse_task = tokio::spawn(async move {
        use futures::StreamExt;
        let mut stream = response.bytes_stream();
        while let Some(Ok(chunk)) = stream.next().await {
            let text = String::from_utf8_lossy(&chunk).to_string();
            let _ = tx.send(text).await;
        }
    });

    let put_resp = client
        .put(server.url(&format!("/api/v/test-vault/notes/{note_path}")))
        .json(&serde_json::json!({
            "content": "updated body"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put_resp.status(), reqwest::StatusCode::OK);
    let put_body: serde_json::Value = put_resp.json().await.unwrap();
    let response_hash = put_body["hash"].as_str().unwrap().to_string();
    assert!(
        !response_hash.is_empty(),
        "PUT response must include a hash"
    );

    // Collect SSE chunks until we see a note.updated payload.
    let mut buffered = String::new();
    let end = tokio::time::Instant::now() + LONGEST_EVENT;
    let event_payload = loop {
        buffered.push_str(&next_event(&mut rx, end).await);
        if let Some(payload) = extract_note_updated_payload(&buffered) {
            break payload;
        }
    };

    let parsed: serde_json::Value = serde_json::from_str(&event_payload)
        .unwrap_or_else(|err| panic!("SSE payload was not valid JSON ({err}): {event_payload}"));
    assert_eq!(parsed["type"], "note.updated");
    assert_eq!(parsed["path"], note_path);
    assert_eq!(
        parsed["hash"].as_str().unwrap(),
        response_hash,
        "event hash must match the PUT response hash to enable client-side dedup"
    );

    sse_task.abort();
    server.server.abort();
}

/// Scan a buffered SSE chunk stream for the first `data: { ... }` payload whose
/// event type is `note.updated`. Returns the JSON-encoded payload, if any.
fn extract_note_updated_payload(buffer: &str) -> Option<String> {
    for line in buffer.lines() {
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim();
        if !payload.starts_with('{') {
            continue;
        }
        if payload.contains("\"type\":\"note.updated\"") {
            return Some(payload.to_string());
        }
    }
    None
}

#[tokio::test]
async fn sse_filters_events_by_vault() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();
    let sse_url = server.url("/api/v/test-vault/events");

    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(10);
    // With the answer, it is one of those that hear of an event.
    let response = client.get(&sse_url).send().await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let sse_task = tokio::spawn(async move {
        use futures::StreamExt;
        let mut stream = response.bytes_stream();
        while let Some(Ok(chunk)) = stream.next().await {
            let text = String::from_utf8_lossy(&chunk).to_string();
            let _ = tx.send(text).await;
        }
    });

    // Create a note in test-vault and confirm we get the event
    let client2 = reqwest::Client::new();
    let resp = client2
        .post(server.url("/api/v/test-vault/notes"))
        .json(&serde_json::json!({
            "title": "Vault Filter Test",
            "content": "Should arrive"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::CREATED);

    let end = tokio::time::Instant::now() + LONGEST_EVENT;
    let event_text = next_event(&mut rx, end).await;

    assert!(event_text.contains("test-vault"));

    sse_task.abort();
    server.server.abort();
}

// ── Kits API tests ────────────────────────────────────────────────────────────

#[tokio::test]
async fn get_kits_lists_installable_kits() {
    let server = TestServer::empty().await;

    let response = reqwest::get(server.url("/api/app/kits")).await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<Vec<serde_json::Value>>().await.unwrap();
    let work_notes = body
        .iter()
        .find(|kit| kit["id"] == "work-notes")
        .expect("work-notes kit should be listed");

    // The new-vault modal renders these three directly.
    assert!(work_notes["description"].as_str().unwrap().len() > 20);
    assert!(work_notes["files"].as_u64().unwrap() >= 15);
    assert!(
        work_notes["folders"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("Meetings"))
    );

    server.server.abort();
}

// ── Capabilities API tests ─────────────────────────────────────────────────────

#[tokio::test]
async fn get_capabilities_returns_expected_fields() {
    let server = TestServer::empty().await;

    let response = reqwest::get(server.url("/api/capabilities")).await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["deployment_mode"], "desktop");
    assert_eq!(body["can_edit_global_config"], true);
    assert_eq!(body["can_edit_vault_config"], true);
    assert_eq!(body["can_open_local_paths"], true);
    assert!(body["restart_required_fields"].as_array().unwrap().len() >= 1);

    server.server.abort();
}

// ── Vault config API tests ─────────────────────────────────────────────────────

fn write_vault_config(root: &Path, toml_content: &str) {
    let config_dir = root.join(".notesmith");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(config_dir.join("vault.toml"), toml_content).unwrap();
}

fn write_sidebar_config(root: &Path, yaml_content: &str) {
    let config_dir = root.join(".notesmith");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(config_dir.join("sidebar.yaml"), yaml_content).unwrap();
}

#[tokio::test]
async fn get_vault_config_returns_config_with_etag() {
    let server = TestServer::empty().await;
    let toml_content = "name = \"test-vault\"\n";
    write_vault_config(&server.root, toml_content);

    let response = reqwest::get(server.url("/api/v/test-vault/config"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let etag = response
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(etag.starts_with('"') && etag.ends_with('"'));

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["config"]["name"], "test-vault");
    assert_eq!(body["config"]["editor"]["strict_line_breaks"], false);
    assert_eq!(body["config"]["editor"]["show_line_numbers"], true);
    assert_eq!(body["config"]["editor"]["hide_duplicate_h1"], true);
    assert_eq!(body["config"]["editor"]["paste_url_image_whitelist"], "");
    assert!(body["hash"].as_str().unwrap().len() > 10);
    assert_eq!(body["path"], ".notesmith/vault.toml");
    assert!(body["warnings"].is_object());

    server.server.abort();
}

#[tokio::test]
async fn get_vault_config_returns_404_for_unknown_vault() {
    let server = TestServer::empty().await;

    let response = reqwest::get(server.url("/api/v/nonexistent/config"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    server.server.abort();
}

#[tokio::test]
async fn put_vault_config_succeeds_with_correct_if_match() {
    let server = TestServer::empty().await;
    let toml_content = "name = \"test-vault\"\n\n[[jobs]]\nname = \"wrong\"\nenabled = nan\n";
    write_vault_config(&server.root, toml_content);

    // First GET to obtain the hash
    let get_response = reqwest::get(server.url("/api/v/test-vault/config"))
        .await
        .unwrap();
    let get_body = get_response.json::<serde_json::Value>().await.unwrap();
    let hash = get_body["hash"].as_str().unwrap();

    // PUT with correct If-Match
    let client = reqwest::Client::new();
    let new_config = serde_json::json!({
        "name": "test-vault",
        "capture": { "folder": "MyInbox", "template": "generic-note" },
        "daily": { "folder": "Inbox/Daily", "template": "daily-note", "catch_up": false },
        "editor": { "live_preview": true, "default_mode": "source", "strict_line_breaks": false, "show_line_numbers": true, "hide_duplicate_h1": true, "paste_url_image_whitelist": "" },
        "appearance": { "theme": "split", "followSystem": true, "darkTheme": "split", "lightTheme": "light", "visualMode": "high-contrast" },
        "git": { "enabled": false },
        "hooks": {}
    });

    let response = client
        .put(server.url("/api/v/test-vault/config"))
        .header("if-match", format!("\"{hash}\""))
        .json(&new_config)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let etag = response
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(etag.starts_with('"') && etag.ends_with('"'));

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["config"]["capture"]["folder"], "MyInbox");
    assert_eq!(body["config"]["appearance"]["theme"], "split");
    assert_eq!(body["config"]["appearance"]["followSystem"], true);
    assert_eq!(body["config"]["appearance"]["darkTheme"], "split");
    assert_eq!(body["config"]["appearance"]["lightTheme"], "light");
    assert_eq!(body["config"]["appearance"]["visualMode"], "high-contrast");
    assert!(body["hash"].as_str().unwrap().len() > 10);

    // Nobody was told of this one, so it was not left out on purpose.
    let saved = fs::read_to_string(server.root.join(".notesmith/vault.toml")).unwrap();
    assert!(saved.contains("enabled = nan"), "{saved}");

    server.server.abort();
}

#[tokio::test]
async fn put_vault_config_returns_409_on_stale_if_match() {
    let server = TestServer::empty().await;
    let toml_content = "name = \"test-vault\"\n";
    write_vault_config(&server.root, toml_content);

    let client = reqwest::Client::new();
    let new_config = serde_json::json!({
        "name": "test-vault",
        "capture": { "folder": "Inbox", "template": "generic-note" },
        "daily": { "folder": "Inbox/Daily", "template": "daily-note", "catch_up": false },
        "editor": { "live_preview": true, "default_mode": "source", "strict_line_breaks": false, "show_line_numbers": true, "hide_duplicate_h1": true, "paste_url_image_whitelist": "" },
        "git": { "enabled": false },
        "hooks": {}
    });

    let response = client
        .put(server.url("/api/v/test-vault/config"))
        .header("if-match", "\"stale-hash-value\"")
        .json(&new_config)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["error"], "conflict");
    assert!(body["config"].is_object());
    assert!(body["hash"].as_str().is_some());

    server.server.abort();
}

#[tokio::test]
async fn put_vault_config_returns_428_without_if_match() {
    let server = TestServer::empty().await;
    write_vault_config(&server.root, "name = \"test-vault\"\n");

    let client = reqwest::Client::new();
    let new_config = serde_json::json!({
        "name": "test-vault",
        "capture": { "folder": "Inbox", "template": "generic-note" },
        "daily": { "folder": "Inbox/Daily", "template": "daily-note", "catch_up": false },
        "editor": { "live_preview": true, "default_mode": "source", "strict_line_breaks": false, "show_line_numbers": true, "hide_duplicate_h1": true, "paste_url_image_whitelist": "" },
        "git": { "enabled": false },
        "hooks": {}
    });

    let response = client
        .put(server.url("/api/v/test-vault/config"))
        .json(&new_config)
        .send()
        .await
        .unwrap();

    assert_eq!(
        response.status(),
        reqwest::StatusCode::PRECONDITION_REQUIRED
    );

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["error"], "if_match_required");

    server.server.abort();
}

#[tokio::test]
async fn put_vault_config_returns_422_with_invalid_data() {
    let server = TestServer::empty().await;
    let toml_content = "name = \"test-vault\"\n";
    write_vault_config(&server.root, toml_content);

    let get_response = reqwest::get(server.url("/api/v/test-vault/config"))
        .await
        .unwrap();
    let get_body = get_response.json::<serde_json::Value>().await.unwrap();
    let hash = get_body["hash"].as_str().unwrap();

    let client = reqwest::Client::new();
    let bad_config = serde_json::json!({
        "name": "test-vault",
        "capture": { "folder": "Inbox", "template": "generic-note" },
        "daily": {
            "folder": "Inbox/Daily",
            "template": "daily-note",
            "generate_at": "25:99",
            "timezone": "Mars/Olympus",
            "catch_up": false
        },
        "editor": { "live_preview": true, "default_mode": "source", "strict_line_breaks": false, "show_line_numbers": true, "hide_duplicate_h1": true, "paste_url_image_whitelist": "" },
        "git": { "enabled": false, "auto_commit_every": "banana" },
        "hooks": {}
    });

    let response = client
        .put(server.url("/api/v/test-vault/config"))
        .header("if-match", format!("\"{hash}\""))
        .json(&bad_config)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["error"], "validation_failed");
    let errors = body["errors"].as_object().unwrap();
    assert!(errors.contains_key("daily.generate_at"));
    assert!(errors.contains_key("daily.timezone"));
    assert!(errors.contains_key("git.auto_commit_every"));

    server.server.abort();
}

#[tokio::test]
async fn put_vault_config_rejects_disallowed_origin() {
    let server = TestServer::empty().await;
    write_vault_config(&server.root, "name = \"test-vault\"\n");

    let client = reqwest::Client::new();
    let config = serde_json::json!({
        "name": "test-vault",
        "capture": { "folder": "Inbox", "template": "generic-note" },
        "daily": { "folder": "Inbox/Daily", "template": "daily-note", "catch_up": false },
        "editor": { "live_preview": true, "default_mode": "source", "strict_line_breaks": false, "show_line_numbers": true, "hide_duplicate_h1": true, "paste_url_image_whitelist": "" },
        "git": { "enabled": false },
        "hooks": {}
    });

    let response = client
        .put(server.url("/api/v/test-vault/config"))
        .header("origin", "https://evil.example.com")
        .header("if-match", "\"somehash\"")
        .json(&config)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);

    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["error"], "origin_not_allowed");

    server.server.abort();
}

#[tokio::test]
async fn get_after_put_reflects_changes() {
    let server = TestServer::empty().await;
    write_vault_config(&server.root, "name = \"test-vault\"\n");

    // GET to obtain hash
    let get_response = reqwest::get(server.url("/api/v/test-vault/config"))
        .await
        .unwrap();
    let get_body = get_response.json::<serde_json::Value>().await.unwrap();
    let hash = get_body["hash"].as_str().unwrap();

    // PUT with new capture folder
    let client = reqwest::Client::new();
    let new_config = serde_json::json!({
        "name": "test-vault",
        "capture": { "folder": "CustomInbox", "template": "generic-note" },
        "daily": { "folder": "Inbox/Daily", "template": "daily-note", "catch_up": false },
        "editor": { "live_preview": true, "default_mode": "source", "strict_line_breaks": false, "show_line_numbers": true, "hide_duplicate_h1": true, "paste_url_image_whitelist": "" },
        "git": { "enabled": false },
        "hooks": {}
    });

    let put_response = client
        .put(server.url("/api/v/test-vault/config"))
        .header("if-match", format!("\"{hash}\""))
        .json(&new_config)
        .send()
        .await
        .unwrap();
    assert_eq!(put_response.status(), reqwest::StatusCode::OK);

    // GET again — should reflect changes
    let get_response2 = reqwest::get(server.url("/api/v/test-vault/config"))
        .await
        .unwrap();
    assert_eq!(get_response2.status(), reqwest::StatusCode::OK);

    let body2 = get_response2.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body2["config"]["capture"]["folder"], "CustomInbox");

    server.server.abort();
}

#[tokio::test]
async fn get_fields_returns_registry_json() {
    let server = TestServer::with_files(&[
        (
            ".notesmith/fields.toml",
            r#"
version = 1

[fields.status]
type = "enum"
description = "Customer status"
values = ["active", "paused", "closed"]

[fields.customer]
type = "string"
suggest_from = "SELECT DISTINCT value FROM v_fields WHERE key = 'customer' ORDER BY value"
"#,
        ),
        (
            "Customers/Acme.md",
            "---\ntype: customer\ncustomer: Acme\nstatus: active\n---\nAcme\n",
        ),
        (
            "Customers/Globex.md",
            "---\ntype: customer\ncustomer: Globex\nstatus: paused\n---\nGlobex\n",
        ),
    ])
    .await;

    let response = reqwest::get(server.url("/api/v/test-vault/fields"))
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["version"], 1);
    assert_eq!(body["fields"]["status"]["type"], "enum");
    assert_eq!(body["fields"]["status"]["description"], "Customer status");
    assert_eq!(
        body["fields"]["status"]["values"],
        serde_json::json!(["active", "paused", "closed"])
    );
    assert_eq!(
        body["fields"]["customer"]["suggest_from"],
        "SELECT DISTINCT value FROM v_fields WHERE key = 'customer' ORDER BY value"
    );

    server.server.abort();
}

#[tokio::test]
async fn suggest_field_values_uses_registry_values_and_cache_queries() {
    let server = TestServer::with_files(&[
        (
            ".notesmith/fields.toml",
            r#"
version = 1

[fields.status]
type = "enum"
values = ["active", "paused", "closed"]

[fields.customer]
type = "string"
suggest_from = "SELECT DISTINCT value FROM v_fields WHERE key = 'customer' ORDER BY value"
"#,
        ),
        (
            "Customers/Acme.md",
            "---\ntype: customer\ncustomer: Acme\nstatus: active\n---\nAcme\n",
        ),
        (
            "Customers/Globex.md",
            "---\ntype: customer\ncustomer: Globex\nstatus: paused\n---\nGlobex\n",
        ),
    ])
    .await;

    let status_values = reqwest::get(server.url("/api/v/test-vault/fields/status/suggest?q=pa"))
        .await
        .unwrap();
    assert_eq!(status_values.status(), reqwest::StatusCode::OK);
    assert_eq!(
        status_values.json::<serde_json::Value>().await.unwrap(),
        serde_json::json!(["paused"])
    );

    let customer_values = reqwest::get(server.url("/api/v/test-vault/fields/customer/suggest?q=A"))
        .await
        .unwrap();
    assert_eq!(customer_values.status(), reqwest::StatusCode::OK);
    assert_eq!(
        customer_values.json::<serde_json::Value>().await.unwrap(),
        serde_json::json!(["Acme"])
    );

    server.server.abort();
}

fn mcp_initialize_body() -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "notesmith-test", "version": "0" }
        }
    })
}

async fn mcp_initialize(client: &reqwest::Client, url: String) -> reqwest::Response {
    client
        .post(url)
        .header(
            reqwest::header::ACCEPT,
            "application/json, text/event-stream",
        )
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .json(&mcp_initialize_body())
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn daemon_mounts_read_write_mcp_endpoint_per_vault() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = mcp_initialize(&client, server.url("/mcp/test-vault")).await;

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert!(
        response.headers().contains_key("mcp-session-id"),
        "read-write MCP endpoint should establish an MCP session"
    );

    server.server.abort();
}

#[tokio::test]
async fn daemon_mounts_read_only_mcp_endpoint_per_vault() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = mcp_initialize(&client, server.url("/mcp-ro/test-vault")).await;

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert!(
        response.headers().contains_key("mcp-session-id"),
        "read-only MCP endpoint should establish an MCP session"
    );

    server.server.abort();
}

#[tokio::test]
async fn daemon_does_not_mount_mcp_for_unknown_vault() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = mcp_initialize(&client, server.url("/mcp/does-not-exist")).await;

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    server.server.abort();
}

// ---------------------------------------------------------------------------
// Git commit (checkpoint) endpoint
// ---------------------------------------------------------------------------

fn init_git_repo(root: &Path) {
    let repo = git2::Repository::init(root).unwrap();
    let mut config = repo.config().unwrap();
    config.set_str("user.name", "test").unwrap();
    config.set_str("user.email", "test@test.com").unwrap();
}

const GIT_ENABLED_CONFIG: &str =
    "name = \"test-vault\"\n\n[capture]\nfolder = \"Inbox\"\n\n[git]\nenabled = true\n";

#[tokio::test]
async fn git_commit_stages_and_commits_with_generated_message() {
    let server = TestServer::with_config_and_files(GIT_ENABLED_CONFIG, &[]).await;
    init_git_repo(&server.root);
    write_note(&server.root, "note.md", "# Hello");

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/git/commit"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["committed"], serde_json::json!(true));
    assert!(body["sha"].as_str().is_some(), "expected a sha");
    let files = body["files"].as_array().unwrap();
    assert!(
        files.iter().any(|f| f == "note.md"),
        "expected note.md in committed files, got {files:?}"
    );

    server.server.abort();
}

#[tokio::test]
async fn git_commit_honours_explicit_message() {
    let server = TestServer::with_config_and_files(GIT_ENABLED_CONFIG, &[]).await;
    init_git_repo(&server.root);
    write_note(&server.root, "note.md", "# Hello");

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/git/commit"))
        .json(&serde_json::json!({ "message": "checkpoint: manual" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let entries = notesmith_git::ops::log(&server.root, 1).unwrap();
    assert_eq!(entries[0].message, "checkpoint: manual");

    server.server.abort();
}

#[tokio::test]
async fn git_commit_returns_committed_false_when_clean() {
    let server = TestServer::with_config_and_files(GIT_ENABLED_CONFIG, &[]).await;
    init_git_repo(&server.root);
    // First commit captures the existing vault files, leaving a clean tree.
    notesmith_git::ops::commit_all(&server.root, Some("seed"))
        .unwrap()
        .expect("seed commit");

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/git/commit"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["committed"], serde_json::json!(false));

    server.server.abort();
}

#[tokio::test]
async fn git_commit_rejected_when_git_disabled() {
    // Default config has git disabled.
    let server = TestServer::with_files(&[]).await;
    init_git_repo(&server.root);

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/git/commit"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);

    server.server.abort();
}

#[tokio::test]
async fn git_commit_rejected_when_not_a_repo() {
    let server = TestServer::with_config_and_files(GIT_ENABLED_CONFIG, &[]).await;
    // No git init — enabled but not a repo.

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/git/commit"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);

    server.server.abort();
}

#[tokio::test]
async fn git_log_returns_history_with_stats() {
    let server = TestServer::with_config_and_files(GIT_ENABLED_CONFIG, &[]).await;
    init_git_repo(&server.root);
    write_note(&server.root, "note.md", "# Hello\nworld\n");
    notesmith_git::ops::commit_all(&server.root, Some("add note"))
        .unwrap()
        .expect("commit");

    let client = reqwest::Client::new();
    let response = client
        .get(server.url("/api/v/test-vault/git/log?limit=10"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = response.json().await.unwrap();
    let entries = body.as_array().expect("array of entries");
    assert!(!entries.is_empty());
    let newest = &entries[0];
    assert_eq!(newest["subject"], serde_json::json!("add note"));
    assert!(newest["shortSha"].as_str().unwrap().len() == 7);
    assert!(newest["filesChanged"].as_u64().unwrap() >= 1);
    assert!(newest["timestampSecs"].as_i64().unwrap() > 0);

    server.server.abort();
}

#[tokio::test]
async fn git_diff_returns_commit_file_changes() {
    let server = TestServer::with_config_and_files(GIT_ENABLED_CONFIG, &[]).await;
    init_git_repo(&server.root);
    write_note(&server.root, "note.md", "# Hello\nworld\n");
    let outcome = notesmith_git::ops::commit_all(&server.root, Some("add note"))
        .unwrap()
        .expect("commit");

    let client = reqwest::Client::new();
    let response = client
        .get(server.url(&format!("/api/v/test-vault/git/diff/{}", outcome.sha)))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["sha"], serde_json::json!(outcome.sha));
    let files = body["files"].as_array().expect("files array");
    let note = files
        .iter()
        .find(|f| f["path"] == serde_json::json!("note.md"))
        .expect("note.md in diff");
    assert_eq!(note["status"], serde_json::json!("added"));
    let lines = note["lines"].as_array().unwrap();
    assert!(lines.iter().any(|l| l["kind"] == serde_json::json!("hunk")));
    assert!(
        lines
            .iter()
            .any(|l| l["kind"] == serde_json::json!("added"))
    );

    server.server.abort();
}

#[tokio::test]
async fn git_diff_unknown_commit_returns_404() {
    let server = TestServer::with_config_and_files(GIT_ENABLED_CONFIG, &[]).await;
    init_git_repo(&server.root);
    notesmith_git::ops::commit_all(&server.root, Some("seed"))
        .unwrap()
        .expect("seed");

    let client = reqwest::Client::new();
    let response = client
        .get(server.url("/api/v/test-vault/git/diff/deadbeefdeadbeef"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);

    server.server.abort();
}

#[tokio::test]
async fn git_log_rejected_when_not_a_repo() {
    let server = TestServer::with_config_and_files(GIT_ENABLED_CONFIG, &[]).await;
    let client = reqwest::Client::new();
    let response = client
        .get(server.url("/api/v/test-vault/git/log"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);

    server.server.abort();
}

#[tokio::test]
async fn git_init_creates_repo_and_is_idempotent() {
    let server = TestServer::with_config_and_files(GIT_ENABLED_CONFIG, &[]).await;
    write_note(&server.root, "note.md", "# Hello");
    assert!(!notesmith_git::ops::is_git_repo(&server.root));

    let client = reqwest::Client::new();
    let response = client
        .post(server.url("/api/v/test-vault/git/init"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["initialized"], serde_json::json!(true));
    assert_eq!(body["alreadyRepo"], serde_json::json!(false));
    assert!(body["sha"].as_str().is_some());
    assert!(notesmith_git::ops::is_git_repo(&server.root));

    // Second call is a no-op.
    let again: serde_json::Value = client
        .post(server.url("/api/v/test-vault/git/init"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(again["initialized"], serde_json::json!(false));
    assert_eq!(again["alreadyRepo"], serde_json::json!(true));

    server.server.abort();
}

#[tokio::test]
async fn enabling_git_via_config_auto_initializes_repo() {
    // Vault starts without git enabled and without a repo.
    let server = TestServer::with_files(&[]).await;
    write_note(&server.root, "note.md", "# Hello");
    assert!(!notesmith_git::ops::is_git_repo(&server.root));

    let get_body: serde_json::Value = reqwest::get(server.url("/api/v/test-vault/config"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let hash = get_body["hash"].as_str().unwrap();

    let client = reqwest::Client::new();
    let new_config = serde_json::json!({
        "name": "test-vault",
        "capture": { "folder": "Inbox", "template": "generic-note" },
        "daily": { "folder": "Inbox/Daily", "template": "daily-note", "catch_up": false },
        "editor": { "live_preview": true, "default_mode": "source", "strict_line_breaks": false, "show_line_numbers": true, "hide_duplicate_h1": true, "paste_url_image_whitelist": "" },
        "git": { "enabled": true },
        "hooks": {}
    });

    let response = client
        .put(server.url("/api/v/test-vault/config"))
        .header("if-match", format!("\"{hash}\""))
        .json(&new_config)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["gitInit"]["initialized"], serde_json::json!(true));
    assert!(
        notesmith_git::ops::is_git_repo(&server.root),
        "enabling git should have initialized a repository"
    );

    server.server.abort();
}

#[tokio::test]
async fn clip_blocked_url_is_rejected() {
    let server = TestServer::empty().await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/clip"))
        .json(&serde_json::json!({ "url": "http://127.0.0.1:80/secret" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert!(
        body["error"].as_str().unwrap().contains("blocked"),
        "expected SSRF block error, got {body}"
    );

    server.server.abort();
}

#[tokio::test]
async fn clip_disabled_vault_returns_forbidden() {
    let server = TestServer::with_config_and_files(
        "name = \"test-vault\"\n\n[capture]\nfolder = \"Inbox\"\n\n[clip]\nenabled = false\n",
        &[],
    )
    .await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/clip"))
        .json(&serde_json::json!({ "url": "https://example.com/post" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);

    server.server.abort();
}

#[tokio::test]
async fn clip_duplicate_url_returns_existing_note() {
    // A note already carrying the canonical source_url is indexed at startup;
    // clipping the same URL must short-circuit to that note without fetching.
    let existing = "---\nsource_url: https://example.com/post\ntags: [inbox]\n---\n\nBody.\n";
    let server = TestServer::with_files(&[("Inbox/existing-clip.md", existing)]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/clip"))
        // Tracking params + fragment must canonicalize to the stored URL.
        .json(&serde_json::json!({ "url": "https://example.com/post?utm_source=x#top" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["duplicate"], serde_json::json!(true));
    assert_eq!(body["path"], serde_json::json!("Inbox/existing-clip.md"));

    server.server.abort();
}

#[tokio::test]
async fn clip_youtube_duplicate_returns_existing_note() {
    // A note already carrying the canonical YouTube source_url is indexed at
    // startup; clipping the same video (with tracking/time/playlist params)
    // must canonicalize + dedup to that note without any network fetch.
    let existing = "---\nsource_url: https://www.youtube.com/watch?v=dQw4w9WgXcQ\nsource_type: youtube\ntags: [inbox]\n---\n\nTranscript.\n";
    let server = TestServer::with_files(&[("Inbox/existing-video.md", existing)]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/clip"))
        // &t= and &list= must be stripped by canonicalize_youtube_url.
        .json(&serde_json::json!({
            "url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42s&list=PL123"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["duplicate"], serde_json::json!(true));
    assert_eq!(body["path"], serde_json::json!("Inbox/existing-video.md"));

    server.server.abort();
}

#[tokio::test]
async fn clip_youtube_shorturl_dedup_matches_watch_url() {
    // A youtu.be short link canonicalizes to the same watch URL identity.
    let existing = "---\nsource_url: https://www.youtube.com/watch?v=dQw4w9WgXcQ\nsource_type: youtube\ntags: [inbox]\n---\n\nTranscript.\n";
    let server = TestServer::with_files(&[("Inbox/existing-video.md", existing)]).await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/clip"))
        .json(&serde_json::json!({ "url": "https://youtu.be/dQw4w9WgXcQ?t=10" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(body["duplicate"], serde_json::json!(true));
    assert_eq!(body["path"], serde_json::json!("Inbox/existing-video.md"));

    server.server.abort();
}

#[tokio::test]
async fn clip_youtube_disabled_vault_returns_forbidden() {
    // The YouTube branch honors the same clip.enabled gate as articles.
    let server = TestServer::with_config_and_files(
        "name = \"test-vault\"\n\n[capture]\nfolder = \"Inbox\"\n\n[clip]\nenabled = false\n",
        &[],
    )
    .await;
    let client = reqwest::Client::new();

    let response = client
        .post(server.url("/api/v/test-vault/clip"))
        .json(&serde_json::json!({ "url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ" }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);

    server.server.abort();
}

/// Somebody saves a note with the hash of the text they read, while requests change it that do
/// not name such a hash.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changes_without_a_hash_lose_nothing_that_is_saved_meanwhile() {
    use notesmith_core::WriteResult;
    use std::sync::atomic::{AtomicBool, Ordering};

    let task = |mark: &str| notesmith_tasks::task_content_hash(&format!("- [{mark}] task"));
    let toggle = |from: &str, to: &str| serde_json::json!({ "note_path": "n.md", "task_hash": task(from), "status": to });
    let requests = [
        (
            "POST",
            "notes-append/n.md",
            vec![serde_json::json!({ "content": "mine\n" })],
        ),
        (
            "PATCH",
            "notes/n.md",
            vec![serde_json::json!({ "frontmatter": { "mine": 1 } })],
        ),
        (
            "POST",
            "tasks",
            vec![serde_json::json!({ "note_path": "n.md", "description": "mine" })],
        ),
        (
            "POST",
            "tasks/toggle",
            vec![toggle(" ", "done"), toggle("x", "todo")],
        ),
    ];
    for (method, route, bodies) in requests {
        let server = TestServer::with_files(&[("n.md", "- [ ] task\n")]).await;
        let client = reqwest::Client::new();
        let done = Arc::new(AtomicBool::new(false));
        let saver = std::thread::spawn({
            let (root, done) = (server.root.clone(), done.clone());
            move || {
                let mut lines = 0;
                // Not without end, as each line makes the next save slower.
                while !done.load(Ordering::Relaxed) && lines < 1000 {
                    let text = NativeVaultEngine.read(&root, &"n.md".into()).unwrap();
                    let hash = blake3::hash(text.as_bytes()).to_hex();
                    let text = format!("{text}theirs {lines}\n");
                    let saved = NativeVaultEngine
                        .write(&root, &"n.md".into(), Some(hash.as_str()), &text)
                        .unwrap();
                    lines += usize::from(matches!(saved, WriteResult::Written { .. }));
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                lines
            }
        });
        let mut changed = 0;
        for round in 0..200 {
            let response = client
                .request(
                    method.parse().unwrap(),
                    server.url(&format!("/api/v/test-vault/{route}")),
                )
                .json(&bodies[round % bodies.len()])
                .send()
                .await
                .unwrap();
            changed += usize::from(response.status().is_success());
        }
        done.store(true, Ordering::Relaxed);
        let lines = saver.join().unwrap();
        let text = fs::read_to_string(server.root.join("n.md")).unwrap();
        let kept: std::collections::HashSet<_> = text.lines().collect();
        let lost = (0..lines).filter(|line| !kept.contains(format!("theirs {line}").as_str()));
        assert_eq!(lost.count(), 0, "of {lines} lines during {method} {route}");
        assert!(changed > 0 && lines > 0, "{changed} and {lines}");
        server.server.abort();
    }
}
