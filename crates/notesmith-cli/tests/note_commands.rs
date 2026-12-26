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
async fn note_create_and_get_use_http_daemon() {
    let temp_dir = TempDir::new().unwrap();
    let vault_root = temp_dir.path().join("work");
    create_vault(&vault_root, "work");

    let config_home = temp_dir.path().join("config-home");
    write_global_config(&config_home, "work", &vault_root, "127.0.0.1:0".to_string());

    let (_daemon, _bind) = DaemonProcess::start(&config_home).await;

    let create_output = common::notesmith(temp_dir.path())
        .current_dir(&vault_root)
        .args([
            "--format",
            "json",
            "note",
            "create",
            "Example",
            "--content",
            "Hello from CLI",
        ])
        .output()
        .unwrap();

    assert!(
        create_output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&create_output.stdout),
        String::from_utf8_lossy(&create_output.stderr)
    );

    let create_json: serde_json::Value = serde_json::from_slice(&create_output.stdout).unwrap();
    assert_eq!(create_json["path"], serde_json::json!("Inbox/Example.md"));

    let get_output = common::notesmith(temp_dir.path())
        .current_dir(&vault_root)
        .args(["note", "get", "Inbox/Example.md"])
        .output()
        .unwrap();

    assert!(
        get_output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&get_output.stdout),
        String::from_utf8_lossy(&get_output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&get_output.stdout),
        "Hello from CLI\n"
    );
}

#[tokio::test]
async fn note_put_from_stdin_and_append_use_http_daemon() {
    let temp_dir = TempDir::new().unwrap();
    let vault_root = temp_dir.path().join("work");
    create_vault(&vault_root, "work");
    fs::create_dir_all(vault_root.join("Inbox")).unwrap();
    fs::write(vault_root.join("Inbox/Example.md"), "# Old body\n").unwrap();

    let config_home = temp_dir.path().join("config-home");
    write_global_config(&config_home, "work", &vault_root, "127.0.0.1:0".to_string());

    let (_daemon, _bind) = DaemonProcess::start(&config_home).await;

    let mut put_command = common::notesmith(temp_dir.path())
        .current_dir(&vault_root)
        .args(["note", "put", "Inbox/Example.md", "--from-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let stdin = put_command.stdin.as_mut().unwrap();
        stdin.write_all(b"Replaced from stdin").unwrap();
    }
    let put_output = put_command.wait_with_output().unwrap();

    assert!(
        put_output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&put_output.stdout),
        String::from_utf8_lossy(&put_output.stderr)
    );

    let append_output = common::notesmith(temp_dir.path())
        .current_dir(&vault_root)
        .args(["note", "append", "Inbox/Example.md", "Second line"])
        .output()
        .unwrap();

    assert!(
        append_output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&append_output.stdout),
        String::from_utf8_lossy(&append_output.stderr)
    );

    let get_output = common::notesmith(temp_dir.path())
        .current_dir(&vault_root)
        .args(["note", "get", "Inbox/Example.md"])
        .output()
        .unwrap();

    assert!(
        get_output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&get_output.stdout),
        String::from_utf8_lossy(&get_output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&get_output.stdout),
        "Replaced from stdin\nSecond line\n"
    );

    // With the hash of the text that is there now, and of one that is not.
    let note = vault_root.join("Inbox/Example.md");
    let get_output = common::notesmith(temp_dir.path())
        .current_dir(&vault_root)
        .args(["--format", "json", "note", "get", "Inbox/Example.md"])
        .output()
        .unwrap();
    let shown: serde_json::Value = serde_json::from_slice(&get_output.stdout).unwrap();
    let hash = shown["hash"].as_str().unwrap();
    for is_fine in [true, false] {
        let put = common::notesmith(temp_dir.path())
            .current_dir(&vault_root)
            .args(["note", "put", "Inbox/Example.md", "--content"])
            .args([if is_fine { "known" } else { "late" }, "--expected-hash"])
            .arg(hash)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&put.stderr);
        assert_eq!(put.status.success(), is_fine, "{error}");
        assert_eq!(error.contains("write conflict"), !is_fine, "{error}");
        assert_eq!(fs::read_to_string(&note).unwrap(), "known\n");
    }
}

#[tokio::test]
async fn note_move_and_delete_use_http_daemon() {
    let temp_dir = TempDir::new().unwrap();
    let vault_root = temp_dir.path().join("work");
    create_vault(&vault_root, "work");
    fs::create_dir_all(vault_root.join("Inbox")).unwrap();
    fs::write(vault_root.join("Inbox/Example.md"), "# Move me\n").unwrap();

    let config_home = temp_dir.path().join("config-home");
    write_global_config(&config_home, "work", &vault_root, "127.0.0.1:0".to_string());

    let (_daemon, _bind) = DaemonProcess::start(&config_home).await;

    let move_output = common::notesmith(temp_dir.path())
        .current_dir(&vault_root)
        .args([
            "--format",
            "json",
            "note",
            "move",
            "Inbox/Example.md",
            "Archive/Example.md",
        ])
        .output()
        .unwrap();

    assert!(
        move_output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&move_output.stdout),
        String::from_utf8_lossy(&move_output.stderr)
    );

    let move_json: serde_json::Value = serde_json::from_slice(&move_output.stdout).unwrap();
    assert_eq!(move_json["from"], serde_json::json!("Inbox/Example.md"));
    assert_eq!(move_json["to"], serde_json::json!("Archive/Example.md"));
    assert!(vault_root.join("Archive/Example.md").exists());

    let delete_output = common::notesmith(temp_dir.path())
        .current_dir(&vault_root)
        .args(["note", "delete", "Archive/Example.md"])
        .output()
        .unwrap();

    assert!(
        delete_output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&delete_output.stdout),
        String::from_utf8_lossy(&delete_output.stderr)
    );
    assert!(!vault_root.join("Archive/Example.md").exists());
}

#[tokio::test]
async fn note_commands_refuse_paths_outside_the_vault() {
    let temp_dir = TempDir::new().unwrap();
    let vault_root = temp_dir.path().join("work");
    create_vault(&vault_root, "work");
    fs::write(vault_root.join("note.md"), "Text\n").unwrap();
    let config_home = temp_dir.path().join("config-home");
    write_global_config(&config_home, "work", &vault_root, "127.0.0.1:0".to_string());
    let (_daemon, _bind) = DaemonProcess::start(&config_home).await;

    for arguments in [
        ["note", "move", "note.md", "../moved.md"].as_slice(),
        ["note", "create", "new", "--folder", ".."].as_slice(),
    ] {
        let output = common::notesmith(temp_dir.path())
            .current_dir(&vault_root)
            .args(arguments)
            .output()
            .unwrap();
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{arguments:?}");
        assert!(message.contains("400"), "{arguments:?}: {message}");
        assert!(
            message.contains("inside the vault"),
            "{arguments:?}: {message}"
        );
    }
    assert!(vault_root.join("note.md").exists());
    assert!(!temp_dir.path().join("moved.md").exists());
    assert!(!temp_dir.path().join("new.md").exists());
}
