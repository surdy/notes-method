use std::{
    path::Path,
    process::{Command, Stdio},
    sync::OnceLock,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use notesmith_config::{CLIENT_HEADER, DaemonLockfile, GlobalConfig};
use reqwest::{
    Url,
    header::{HeaderMap, HeaderName, HeaderValue},
};

const DAEMON_HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
const DAEMON_STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
/// A very large vault takes minutes when the daemon starts.
const VAULT_LOAD_TIMEOUT: Duration = Duration::from_secs(600);
const VAULT_WAIT_NOTICE: Duration = Duration::from_secs(3);
/// The daemon puts this header on every answer.
const DAEMON_HEADER: &str = "X-Notesmith-Server-Version";
const DAEMON_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Base URL of a remote daemon, resolved from `--url` / `NOTESMITH_URL`.
///
/// When set, daemon-backed commands target this URL verbatim instead of the
/// local bind, and the local daemon is never auto-started (a remote daemon is
/// expected to be managed externally, with TLS terminated by a reverse proxy).
static REMOTE_OVERRIDE: OnceLock<Url> = OnceLock::new();

/// Resolve the remote daemon override from the `--url` flag (highest priority)
/// and the `NOTESMITH_URL` environment variable. Returns `None` for the default
/// local-daemon behavior.
pub fn resolve_override(url_flag: Option<&str>) -> Result<Option<Url>> {
    let raw = url_flag
        .map(str::to_string)
        .or_else(|| std::env::var("NOTESMITH_URL").ok())
        .filter(|value| !value.trim().is_empty());

    match raw {
        Some(raw) => Ok(Some(normalize_base(raw.trim())?)),
        None => Ok(None),
    }
}

/// Record the resolved remote daemon base URL for the lifetime of the process.
/// Must be called at most once, before dispatching a command.
pub fn set_remote_override(base: Url) {
    let _ = REMOTE_OVERRIDE.set(base);
}

fn remote_override() -> Option<Url> {
    REMOTE_OVERRIDE.get().cloned()
}

/// Whether a remote daemon override (`--url` / `NOTESMITH_URL`) is in effect
/// for this process.
pub fn has_remote_override() -> bool {
    REMOTE_OVERRIDE.get().is_some()
}

fn normalize_base(raw: &str) -> Result<Url> {
    let mut base = Url::parse(raw).with_context(|| format!("invalid daemon URL: {raw}"))?;
    if base.cannot_be_a_base() || base.host_str().is_none() {
        bail!("daemon URL must be absolute with a host, got: {raw}");
    }
    // A trailing slash is required so `Url::join` and path-segment pushes keep
    // any reverse-proxy subpath (e.g. `https://host/notesmith/`).
    if !base.path().ends_with('/') {
        let path = format!("{}/", base.path());
        base.set_path(&path);
    }
    Ok(base)
}

pub fn daemon_url(config: &GlobalConfig) -> Result<Url> {
    if let Some(base) = remote_override() {
        return Ok(base);
    }
    Url::parse(&format!("http://{}/", config.daemon.bind))
        .with_context(|| format!("invalid daemon bind address: {}", config.daemon.bind))
}

/// For every request to the daemon. One on another computer wants to see the header.
pub fn http_client() -> reqwest::Client {
    let version = HeaderValue::from_static(env!("CARGO_PKG_VERSION"));
    let headers = HeaderMap::from_iter([(HeaderName::from_static(CLIENT_HEADER), version)]);
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .expect("a client with one header can be built")
}

/// What answers at the address of the daemon.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Nothing,
    Daemon { ready: bool },
    SomethingElse,
}

async fn ask(base: &Url) -> Answer {
    let Ok(status_url) = base.join("api/status") else {
        return Answer::Nothing;
    };
    let response = http_client()
        .get(status_url)
        .timeout(DAEMON_HEALTH_TIMEOUT)
        .send()
        .await;
    match response {
        Err(_) => Answer::Nothing,
        Ok(response) if response.headers().contains_key(DAEMON_HEADER) => Answer::Daemon {
            ready: response.status().is_success(),
        },
        Ok(_) => Answer::SomethingElse,
    }
}

fn not_the_daemon(base: &Url) -> anyhow::Error {
    anyhow::anyhow!("what answers at {base} is not a Notesmith daemon; check the address")
}

pub async fn is_daemon_running(config: &GlobalConfig) -> bool {
    match daemon_url(config) {
        Ok(base) => ask(&base).await == Answer::Daemon { ready: true },
        Err(_) => false,
    }
}

pub async fn ensure_daemon(config: &GlobalConfig) -> Result<Url> {
    if let Some(base) = remote_override() {
        // A remote daemon is managed externally; never auto-start it locally.
        return match ask(&base).await {
            Answer::SomethingElse => Err(not_the_daemon(&base)),
            // If nothing answers, the request of the command says why.
            Answer::Daemon { .. } | Answer::Nothing => Ok(base),
        };
    }

    let url = daemon_url(config)?;
    match ask(&url).await {
        Answer::Daemon { ready: true } => return Ok(url),
        Answer::SomethingElse => return Err(not_the_daemon(&url)),
        Answer::Daemon { ready: false } | Answer::Nothing => {}
    }

    if DaemonLockfile::read_active()?.is_some() {
        return wait_for_daemon(config).await;
    }

    if !config.daemon.auto_start {
        bail!(
            "could not reach the Notesmith daemon at {}. Start it with `notesmith daemon start`",
            config.daemon.bind
        );
    }

    eprintln!("Starting Notesmith daemon...");
    start_daemon_background(config)?;
    wait_for_daemon(config).await
}

/// [`ensure_daemon`], and wait until the vault of the command can be used.
pub async fn ensure_daemon_and_vault(
    config: &GlobalConfig,
    explicit_vault: Option<&str>,
    cwd: &Path,
) -> Result<Url> {
    let base = ensure_daemon(config).await?;
    // Without a vault, the command itself says what is wrong.
    if let Ok(vault) = notesmith_config::detect_vault(cwd, explicit_vault, config) {
        wait_for_vault(&base, &vault.name).await?;
    }
    Ok(base)
}

/// Wait while the daemon still loads this vault. Every other problem is left to the request of
/// the command.
pub async fn wait_for_vault(base: &Url, vault: &str) -> Result<()> {
    wait_for_vault_within(base, vault, VAULT_LOAD_TIMEOUT).await
}

async fn wait_for_vault_within(base: &Url, vault: &str, limit: Duration) -> Result<()> {
    let mut url = base.clone();
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("daemon URL cannot be a base"))?
        .pop_if_empty()
        .extend(["api", "v", vault, "config"]);
    let started = tokio::time::Instant::now();
    let mut is_told = false;
    while is_loading(&url).await {
        if started.elapsed() >= limit {
            bail!(
                "the vault '{vault}' is still being loaded after {}s. Nothing was done; try again later",
                limit.as_secs()
            );
        }
        if !is_told && started.elapsed() >= VAULT_WAIT_NOTICE {
            is_told = true;
            eprintln!("Waiting for the vault '{vault}', which is still being loaded...");
        }
        tokio::time::sleep(DAEMON_POLL_INTERVAL).await;
    }
    Ok(())
}

/// What to tell the user of an answer that is an error: the sentence in it if there is one, or else all of it.
pub(crate) fn reason_in(body: &str) -> String {
    let json: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let sentence = json["message"].as_str().or(json["error"].as_str());
    match sentence.filter(|text| text.contains(' ')) {
        Some(sentence) => sentence.to_string(),
        None => body.to_string(),
    }
}

async fn is_loading(url: &Url) -> bool {
    let request = http_client().get(url.clone());
    let Ok(response) = request.timeout(DAEMON_HEALTH_TIMEOUT).send().await else {
        return false;
    };
    if response.status() != reqwest::StatusCode::SERVICE_UNAVAILABLE {
        return false;
    }
    let body: serde_json::Value = response.json().await.unwrap_or_default();
    body["error"] == "vault_loading"
}

fn daemon_start_command(config: &GlobalConfig) -> Result<Command> {
    let program = std::env::current_exe().context("could not determine current executable path")?;
    Ok(daemon_start_command_for(&program, config))
}

fn daemon_start_command_for(program: &Path, config: &GlobalConfig) -> Command {
    let mut command = Command::new(program);
    command
        .arg("daemon")
        .arg("start")
        .arg("--bind")
        .arg(&config.daemon.bind)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        // SAFETY: `setsid` only mutates the child process state between fork and exec.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    command
}

fn start_daemon_background(config: &GlobalConfig) -> Result<()> {
    daemon_start_command(config)?
        .spawn()
        .context("failed to spawn daemon process")?;
    Ok(())
}

async fn wait_for_daemon(config: &GlobalConfig) -> Result<Url> {
    let url = daemon_url(config)?;
    let deadline = tokio::time::Instant::now() + DAEMON_STARTUP_TIMEOUT;

    loop {
        if is_daemon_running(config).await {
            return Ok(url);
        }

        if tokio::time::Instant::now() >= deadline {
            bail!(
                "Notesmith daemon did not start within {}s. Check logs with `notesmith daemon start` for errors.",
                DAEMON_STARTUP_TIMEOUT.as_secs()
            );
        }

        tokio::time::sleep(DAEMON_POLL_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        ffi::OsStr,
        io::{Read, Write},
    };

    type Asked = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

    /// Gives these answers, one for each connection, and notes what was asked for.
    fn answers(answers: Vec<(u16, &'static str)>) -> (Url, Asked) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/below/", listener.local_addr().unwrap()));
        let asked = Asked::default();
        let requests = asked.clone();
        std::thread::spawn(move || {
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0; 4096];
                let read = stream.read(&mut buffer).unwrap();
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let line = request.lines().next().unwrap_or_default().to_string();
                requests.lock().unwrap().push(line);
                let length = body.len();
                let head = "Content-Type: application/json\r\nConnection: close";
                let answer = format!(
                    "HTTP/1.1 {status} A\r\n{head}\r\nContent-Length: {length}\r\n\r\n{body}"
                );
                stream.write_all(answer.as_bytes()).unwrap();
            }
        });
        (base.unwrap(), asked)
    }

    #[test]
    fn an_answer_is_told_in_its_words() {
        for (body, said) in [
            (r#"{"error":"a_code","message":"It is so."}"#, "It is so."),
            (r#"{"error":"no matching rule"}"#, "no matching rule"),
            (r#"{"error":"a_code"}"#, r#"{"error":"a_code"}"#),
            ("no json", "no json"),
        ] {
            assert_eq!(super::reason_in(body), said);
        }
    }

    const LOADING: (u16, &str) = (503, r#"{"error":"vault_loading","message":"a"}"#);

    #[tokio::test]
    async fn a_command_waits_until_its_vault_is_loaded() {
        let (base, asked) = answers(vec![LOADING, LOADING, (200, "{}")]);
        wait_for_vault(&base, "my notes").await.unwrap();
        let expected = "GET /below/api/v/my%20notes/config HTTP/1.1";
        assert_eq!(*asked.lock().unwrap(), [expected; 3]);
    }

    #[tokio::test]
    async fn a_command_does_not_wait_for_a_vault_that_does_not_open() {
        for answer in [
            (503, r#"{"error":"vault_unavailable","message":"no drive"}"#),
            (404, r#"{"error":"vault_not_found"}"#),
            (503, "busy"),
        ] {
            // The second one would be for a command that waits.
            let (base, asked) = answers(vec![answer, (200, "{}")]);
            wait_for_vault(&base, "work").await.unwrap();
            assert_eq!(asked.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn a_command_says_that_it_gave_up_on_a_vault() {
        let (base, asked) = answers(vec![LOADING]);
        let error = wait_for_vault_within(&base, "work", Duration::ZERO).await;
        let error = error.unwrap_err().to_string();
        assert!(error.contains("'work' is still being loaded"), "{error}");
        assert_eq!(asked.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn requests_have_the_client_header() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            [(); 2].map(|()| {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 1024];
                while !request.ends_with(b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap();
                    assert_ne!(read, 0, "the request has no end");
                    request.extend_from_slice(&buffer[..read]);
                }
                let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                stream.write_all(answer).unwrap();
                String::from_utf8(request).unwrap().to_lowercase()
            })
        });
        http_client().get(url.clone()).send().await.unwrap();
        assert!(!is_loading(&url).await);
        for request in server.join().unwrap() {
            assert!(
                request.contains("\r\nx-notesmith-client-version: "),
                "{request}"
            );
        }
    }

    /// A client made elsewhere would not send the header.
    #[test]
    fn commands_use_no_other_client() {
        let commands = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/commands");
        let mut files = 0;
        for entry in std::fs::read_dir(commands).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            for other in [
                "reqwest::get(",
                "reqwest::Client",
                "Client::new(",
                "Client::builder(",
            ] {
                assert!(!text.contains(other), "{path:?} has {other}");
            }
            files += 1;
        }
        assert!(files > 10);
    }

    #[test]
    fn daemon_url_uses_configured_bind_address() {
        let mut config = GlobalConfig::default();
        config.daemon.bind = "127.0.0.1:39000".to_string();

        let url = daemon_url(&config).unwrap();

        assert_eq!(url.as_str(), "http://127.0.0.1:39000/");
    }

    #[test]
    fn normalize_base_appends_trailing_slash() {
        let url = normalize_base("https://notes.example.com:8443").unwrap();
        assert_eq!(url.as_str(), "https://notes.example.com:8443/");
    }

    #[test]
    fn normalize_base_preserves_reverse_proxy_subpath() {
        let url = normalize_base("https://example.com/notesmith").unwrap();
        assert_eq!(url.as_str(), "https://example.com/notesmith/");
        // Joining keeps the subpath because of the trailing slash.
        assert_eq!(
            url.join("api/status").unwrap().as_str(),
            "https://example.com/notesmith/api/status"
        );
    }

    #[test]
    fn normalize_base_rejects_non_absolute_url() {
        assert!(normalize_base("not-a-url").is_err());
    }

    #[test]
    fn resolve_override_uses_flag_value() {
        let resolved = resolve_override(Some("https://host:9000")).unwrap();
        assert_eq!(
            resolved.map(|url| url.as_str().to_string()),
            Some("https://host:9000/".to_string())
        );
    }

    #[test]
    fn daemon_start_command_uses_bind_override() {
        let mut config = GlobalConfig::default();
        config.daemon.bind = "127.0.0.1:39000".to_string();

        let command = daemon_start_command_for(Path::new("/usr/local/bin/notesmith"), &config);
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        assert_eq!(
            command.get_program(),
            OsStr::new("/usr/local/bin/notesmith")
        );
        assert_eq!(args, vec!["daemon", "start", "--bind", "127.0.0.1:39000"]);
    }
}
