use notesmith_config::{GlobalConfig, VaultConfig, VaultRegistration};
use std::{
    collections::BTreeMap,
    fs,
    process::{Child, Stdio},
};
use tempfile::TempDir;

mod common;

fn create_vault(root: &std::path::Path, name: &str) {
    let config = VaultConfig {
        name: name.to_string(),
        capture: notesmith_config::CaptureConfig {
            folder: "Inbox".to_string(),
            template: "generic-note".to_string(),
        },
        ..Default::default()
    };

    let config_dir = root.join(".notesmith");
    fs::create_dir_all(&config_dir).unwrap();
    config.save_to(&config_dir.join("vault.toml")).unwrap();
}

fn write_global_config(
    config_root: &std::path::Path,
    vault_name: &str,
    vault_root: &std::path::Path,
    bind: String,
) {
    let config = GlobalConfig {
        daemon: notesmith_config::DaemonConfig {
            bind,
            auto_start: true,
            ..Default::default()
        },
        default_vault: Some(vault_name.to_string()),
        vaults: BTreeMap::from([(
            vault_name.to_string(),
            VaultRegistration {
                path: vault_root.to_path_buf(),
            },
        )]),
        agents: Default::default(),
        mcp: Default::default(),
    };

    config
        .save_to(&config_root.join("notesmith").join("config.toml"))
        .unwrap();
}

struct DaemonProcess {
    child: Child,
}

impl DaemonProcess {
    /// Spawn a daemon on a free port and wait until it is serving. Retries on a
    /// different port if the daemon loses the bind race (see `common`).
    /// Returns the process handle and the bind address it is serving on.
    async fn start(config_home: &std::path::Path) -> (Self, String) {
        let home = config_home.parent().unwrap().to_path_buf();

        let (child, bind) = common::spawn_daemon_retrying(|bind| {
            // Rewritten per attempt so the CLI calls that follow reach the port
            // the daemon actually got.
            rewrite_daemon_bind(config_home, bind);
            common::notesmith(&home)
                .arg("daemon")
                .arg("start")
                .arg("--bind")
                .arg(bind)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .await;

        (Self { child }, bind)
    }
}

/// Point the global config at `bind`, preserving everything else.
fn rewrite_daemon_bind(config_home: &std::path::Path, bind: &str) {
    let path = config_home.join("notesmith").join("config.toml");
    let mut config = GlobalConfig::load_from(&path).unwrap();
    config.daemon.bind = bind.to_string();
    config.save_to(&path).unwrap();
}

impl Drop for DaemonProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tokio::test]
async fn capture_creates_note_via_daemon() {
    let temp_dir = TempDir::new().unwrap();
    let vault_root = temp_dir.path().join("work");
    create_vault(&vault_root, "work");

    let config_home = temp_dir.path().join("config-home");
    write_global_config(&config_home, "work", &vault_root, "127.0.0.1:0".to_string());

    let (_daemon, _bind) = DaemonProcess::start(&config_home).await;

    let output = common::notesmith(temp_dir.path())
        .current_dir(&vault_root)
        .args(["--format", "json", "capture", "Quick thought from CLI"])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let path = json["path"].as_str().unwrap();
    assert!(
        path.starts_with("Inbox/"),
        "path should start with Inbox/: {path}"
    );
    assert!(path.ends_with(".md"), "path should end with .md: {path}");

    // Verify file exists on disk
    let file_path = vault_root.join(path);
    assert!(
        file_path.exists(),
        "file should exist at {}",
        file_path.display()
    );
    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("Quick thought from CLI"));
}

/// Unlike in the desktop app: whoever runs `url-open` has asked for the note.
#[tokio::test]
async fn url_open_saves_a_capture_link_as_it_is_and_changes_no_task() {
    let temp_dir = TempDir::new().unwrap();
    let vault_root = temp_dir.path().join("work");
    create_vault(&vault_root, "work");
    let config_home = temp_dir.path().join("config-home");
    write_global_config(&config_home, "work", &vault_root, "127.0.0.1:0".to_string());
    let (_daemon, _bind) = DaemonProcess::start(&config_home).await;

    // In the same second these two want the same name.
    let paths = ["1", "2"].map(|end| {
        let link = format!(
            "notesmith://app/capture/work?text=---%0Akind:+made-up%0A---%0A\
             The+same+beginning+of+two+notes+{end}"
        );
        let output = common::notesmith(temp_dir.path())
            .args(["url-open", &link])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    });
    for (path, end) in paths.iter().zip(["1", "2"]) {
        assert_eq!(
            fs::read_to_string(vault_root.join(path)).unwrap(),
            format!("---\nkind: made-up\n---\nThe same beginning of two notes {end}")
        );
    }

    // Links cannot change tasks, whoever opens them.
    fs::write(vault_root.join("Tasks.md"), "- [ ] A task\n").unwrap();
    let output = common::notesmith(temp_dir.path())
        .args([
            "url-open",
            "notesmith://app/task/work/Tasks.md?line_hash=a&status=done",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert_eq!(
        fs::read_to_string(vault_root.join("Tasks.md")).unwrap(),
        "- [ ] A task\n"
    );
}

#[tokio::test]
async fn a_parameter_of_a_link_cannot_change_the_request_of_an_action() {
    let temp_dir = TempDir::new().unwrap();
    let vault_root = temp_dir.path().join("work");
    create_vault(&vault_root, "work");
    fs::write(
        vault_root.join(".notesmith/url-actions.yaml"),
        "actions:
  - name: show
    steps:
      - type: api
        method: GET
        path: /api/v/work/notes/Inbox/{name}
  - name: save
    steps:
      - type: api
        method: POST
        path: /api/v/work/notes
        body: { title: \"{name}\", folder: Inbox, content: x }
",
    )
    .unwrap();
    fs::create_dir(vault_root.join("Inbox")).unwrap();
    fs::write(vault_root.join("Inbox/A b?.md"), "the right note\n").unwrap();
    fs::write(vault_root.join("Other.md"), "another note\n").unwrap();
    let config_home = temp_dir.path().join("config-home");
    write_global_config(&config_home, "work", &vault_root, "127.0.0.1:0".to_string());
    let (_daemon, _bind) = DaemonProcess::start(&config_home).await;
    let run = |link: &str| {
        common::notesmith(temp_dir.path())
            .args(["--vault", "work", "--format", "json", "url-open", link])
            .output()
            .unwrap()
    };

    let output = run("notesmith://user/show?name=A+b%3F.md");
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(text.contains("the right note"), "{output:?}");

    for name in ["..%2FOther.md", "x%2F..%2F..%2FOther.md", "..", ""] {
        let output = run(&format!("notesmith://user/show?name={name}"));
        assert!(!output.status.success(), "{name}: {output:?}");
        let text = String::from_utf8_lossy(&output.stderr).to_string();
        assert!(text.contains("the parameters do not fit"), "{name}: {text}");
    }

    // In a body it is text, whatever it looks like.
    let output = run("notesmith://user/save?name=made-up%22%2C%22folder%22%3A%22Other");
    assert!(!vault_root.join("Other").exists(), "{output:?}");
}

/// A web server that answers everything with JSON is not a daemon.
#[test]
fn an_answer_of_another_program_is_no_success() {
    use std::io::{Read, Write};

    let temp_dir = TempDir::new().unwrap();
    let vault_root = temp_dir.path().join("work");
    create_vault(&vault_root, "work");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let config_home = temp_dir.path().join("config-home");
    write_global_config(&config_home, "work", &vault_root, address.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                  Content-Length: 15\r\nConnection: close\r\n\r\n{\"path\":\"a.md\"}",
            );
        }
    });

    let remote = format!("http://{address}");
    for before in [vec![], vec!["--url", &remote]] {
        for command in [
            vec!["clip", "https://example.com/page"],
            vec!["capture", "Text"],
            vec!["note", "get", "a.md"],
        ] {
            let output = common::notesmith(temp_dir.path())
                .current_dir(&vault_root)
                .args(before.iter().chain(&command))
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "{command:?}");
            assert!(stderr.contains("not a Notesmith daemon"), "{stderr}");
            assert!(output.stdout.is_empty(), "{output:?}");
        }
    }
}
