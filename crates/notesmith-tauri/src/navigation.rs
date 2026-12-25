//! Where a window may go, and which pages may use the commands of the app.
//!
//! A window shows the app and nothing else. Whatever a page in it asks for, other addresses
//! open in the browser of the user or not at all, and a page from any other address could not
//! call a command.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use notesmith_tauri::app_url::{APP_PROTOCOL, api_base};
use notesmith_tauri::daemon::{self, DynError};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{AppHandle, Manager, Runtime, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// The parts of the app that a window can show.
struct OwnAddresses {
    /// Origin of the local daemon, which serves the app itself.
    daemon: String,
    /// The server that the embedded app was opened for in this window, from `?apiBase=`. The
    /// page may connect to it, so nothing in the page may choose another one.
    server: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Destination {
    /// A page of the app.
    App,
    /// A page of another site that may be in a frame, where the webview tells the two apart
    /// only once it loads. See [`leave_foreign_page`].
    Frame,
    /// The program that the system has for the scheme.
    Outside,
    Nowhere,
}

/// Whether the webview asks about frames too: WebView2 has a separate question for them.
const ASKS_FOR_FRAMES: bool = cfg!(not(windows));

/// Schemes of links that go to the system. `safe-html.ts` has the same list for notes. Each names
/// a program that has to expect links from anywhere; others may do as they are told.
const OUTSIDE: [&str; 8] = [
    "http",
    "https",
    "mailto",
    "tel",
    "sms",
    "obsidian",
    "notesmith",
    "zotero",
];

/// What the app loads as a page, without the harnesses of its tests. A link in a note to
/// `Other.md` would be below `/app/` too.
const PAGES: [&str; 4] = ["/app", "/app/", "/app/settings", "/app/settings/"];

fn destination(url: &Url, own: &OwnAddresses) -> Destination {
    if own.has(url) {
        return Destination::App;
    }
    match url.scheme() {
        "https" if ASKS_FOR_FRAMES => Destination::Frame,
        _ if own.serves(url) => Destination::Nowhere,
        scheme if OUTSIDE.contains(&scheme) => Destination::Outside,
        _ => Destination::Nowhere,
    }
}

impl OwnAddresses {
    fn of<R: Runtime>(app: &AppHandle<R>, label: &str) -> Self {
        let local = crate::settings_for_server(app, notesmith_tauri::servers::LOCAL_ID);
        let servers = app.state::<WindowServers>();
        let servers = servers.0.lock().expect("window servers poisoned");
        Self {
            daemon: origin(&daemon::resolve_daemon_url(&local)),
            server: servers.get(label).cloned().flatten(),
        }
    }

    fn has(&self, url: &Url) -> bool {
        if url.as_str() == "about:blank" || is_custom(url, crate::INTERNAL_PROTOCOL) {
            return true;
        }
        let in_app = PAGES.contains(&url.path());
        if is_custom(url, APP_PROTOCOL) {
            return in_app && api_base(url).is_none_or(|base| Some(base) == self.server);
        }
        in_app && self.serves(url)
    }

    /// Whether `url` is at the local daemon or in the app, though not always a page of it.
    fn serves(&self, url: &Url) -> bool {
        is_custom(url, APP_PROTOCOL)
            || is_custom(url, crate::INTERNAL_PROTOCOL)
            || url.scheme() == "http" && url.origin().ascii_serialization() == self.daemon
    }
}

/// Some webviews show a custom protocol as a host below `localhost`.
fn is_custom(url: &Url, protocol: &str) -> bool {
    if cfg!(windows) {
        url.scheme() == "http" && url.host_str() == Some(&format!("{protocol}.localhost"))
    } else {
        url.scheme() == protocol && url.host_str() == Some("localhost")
    }
}

fn origin(url: &str) -> String {
    Url::parse(url)
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_default()
}

/// The server of each window, by label. See [`OwnAddresses::server`].
#[derive(Default)]
pub struct WindowServers(Mutex<HashMap<String, Option<String>>>);

impl WindowServers {
    fn set(&self, label: &str, url: &Url) {
        let mut servers = self.0.lock().expect("window servers poisoned");
        servers.insert(label.to_string(), api_base(url));
    }
}

/// Show another page of the app in a window. The app itself has to use this.
pub fn go_to<R: Runtime>(window: &WebviewWindow<R>, url: Url) -> Result<(), DynError> {
    window.state::<WindowServers>().set(window.label(), &url);
    Ok(window.navigate(url)?)
}

/// Build the window `label` for `url`. It stays in the app. Every window has to come from here.
pub fn build_window<R: Runtime>(
    app: &AppHandle<R>,
    label: &str,
    url: &WebviewUrl,
    builder: WebviewWindowBuilder<'_, R, AppHandle<R>>,
) -> Result<WebviewWindow<R>, DynError> {
    if let WebviewUrl::CustomProtocol(url) | WebviewUrl::External(url) = url {
        app.state::<WindowServers>().set(label, url);
    }
    let own = {
        let (app, label) = (app.clone(), label.to_string());
        move || OwnAddresses::of(&app, &label)
    };
    let opening = own.clone();
    let window = builder
        .on_navigation(move |url| {
            match destination(url, &own()) {
                Destination::App | Destination::Frame => return true,
                Destination::Outside => open_outside(url),
                Destination::Nowhere => {}
            }
            false
        })
        .on_new_window(move |url, _| {
            let own = opening();
            if !own.serves(&url) && !own.has(&url) && OUTSIDE.contains(&url.scheme()) {
                open_outside(&url);
            }
            NewWindowResponse::Deny
        })
        .on_page_load(|window, payload| {
            if payload.event() == PageLoadEvent::Started {
                // The page that could answer the agents of this window is gone.
                if let Some(agents) = window.try_state::<crate::agent_bridge::AgentBridge>() {
                    agents.leave_page(window.label());
                }
                leave_foreign_page(&window, payload.url());
            }
        })
        .build()?;
    Ok(window)
}

static LAST_RETURN: Mutex<Option<Instant>> = Mutex::new(None);
const RETURN_PAUSE: Duration = Duration::from_secs(10);

/// Loads of the window itself, as opposed to its frames, are known only once they start.
fn leave_foreign_page<R: Runtime>(window: &WebviewWindow<R>, url: &Url) {
    let app = window.app_handle();
    if OwnAddresses::of(app, window.label()).has(url) {
        return;
    }
    tracing::warn!("a window tried to leave the app");
    let home = crate::home_url(app, window.label()).and_then(|home| go_to(window, home));
    if let Err(error) = home {
        tracing::error!("failed to bring the app back: {error}");
        let _ = window.destroy();
        return;
    }
    // A page that leaves whenever it is shown must not fill the browser.
    let mut last = LAST_RETURN.lock().expect("last return poisoned");
    let again = last
        .replace(Instant::now())
        .is_some_and(|last| last.elapsed() < RETURN_PAUSE);
    if !again && matches!(url.scheme(), "http" | "https") {
        open_outside(url);
    }
}

fn open_outside(url: &Url) {
    if let Err(error) = crate::open_with_system_app(url.as_str()) {
        tracing::error!("failed to open a link: {error}");
    }
}

/// Origins of the local daemon that have the commands.
#[derive(Default)]
pub struct TrustedDaemons(Mutex<HashSet<String>>);

const CAPABILITIES: [&str; 2] = [
    include_str!("../capabilities/default.json"),
    include_str!("../capabilities/vault-windows.json"),
];

/// Let the app use its commands when the daemon at `url` serves it. The port can change, so
/// the files in `capabilities/` cannot name the address.
pub fn trust_daemon<R: Runtime>(app: &AppHandle<R>, url: &Url) -> Result<(), DynError> {
    if url.scheme() != "http" {
        return Ok(()); // the embedded app, which is local
    }
    let origin = url.origin().ascii_serialization();
    let trusted = app.state::<TrustedDaemons>();
    let mut trusted = trusted.0.lock().expect("trusted daemons poisoned");
    if trusted.contains(&origin) {
        return Ok(());
    }
    for capability in CAPABILITIES {
        app.add_capability(daemon_capability(capability, &origin))?;
    }
    trusted.insert(origin);
    Ok(())
}

fn daemon_capability(capability: &str, origin: &str) -> String {
    let mut value: serde_json::Value =
        serde_json::from_str(capability).expect("the build checked the capabilities");
    let name = value["identifier"].as_str().unwrap_or_default().to_string();
    value["identifier"] = format!("{name} at {origin}").into();
    value["local"] = false.into();
    value["remote"] = serde_json::json!({ "urls": [origin] });
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goes_to(url: &str) -> Destination {
        let own = OwnAddresses {
            daemon: "http://127.0.0.1:27183".to_string(),
            server: Some("https://notes.example/base".to_string()),
        };
        destination(&Url::parse(url).unwrap(), &own)
    }

    #[test]
    fn a_window_shows_the_app_only() {
        for url in [
            "http://127.0.0.1:27183/app/",
            "http://127.0.0.1:27183/app/settings?vault=x#y",
            "http://127.0.0.1:27183/app/?vault=x#part",
            "about:blank",
        ] {
            assert_eq!(goes_to(url), Destination::App, "{url}");
        }
        for url in [
            "http://127.0.0.1:27184/app/",
            "http://localhost:27183/app/",
            "http://127.0.0.1:27183@site.example/app/",
            "http://site.example/app/",
            "mailto:me@site.example",
            "tel:123",
            "notesmith://app/open/x/A",
            "obsidian://open?vault=x",
        ] {
            assert_eq!(goes_to(url), Destination::Outside, "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "data:text/html,x",
            "javascript:x",
            "http://127.0.0.1:27183/",
            "http://127.0.0.1:27183/api/v/x/html/A.md",
            "http://127.0.0.1:27183/app/../api/v/x/html/A.md",
            "http://127.0.0.1:27183/application",
            "http://127.0.0.1:27183/app/Other.md",
            "http://127.0.0.1:27183/app/agent-harness",
            "tauri://localhost/index.html",
            "ms-settings:privacy",
            "x1:y",
            "about:srcdoc",
        ] {
            assert_eq!(goes_to(url), Destination::Nowhere, "{url}");
        }
    }

    #[test]
    fn notes_and_windows_send_the_same_links_to_the_system() {
        let filter = include_str!("../../../ui/app/src/lib/safe-html.ts");
        let list = format!("const OUTSIDE = ['{}'];", OUTSIDE.join("', '"));
        assert!(filter.contains(&list), "{list}");
    }

    #[test]
    #[cfg(not(windows))]
    fn the_embedded_app_keeps_its_server() {
        for url in [
            "notesmith-app://localhost/app/?apiBase=https%3A%2F%2Fnotes.example%2Fbase&vault=x",
            "notesmith-app://localhost/app/settings",
            "notesmith-internal://localhost/splash",
        ] {
            assert_eq!(goes_to(url), Destination::App, "{url}");
        }
        for url in [
            "notesmith-app://localhost/app/?apiBase=https%3A%2F%2Fsite.example",
            "notesmith-app://localhost/app/?apiBase=https%3A%2F%2Fnotes.example",
            "notesmith-app://localhost/app/?apiBase=https%3A%2F%2Fsite.example&apiBase=https%3A%2F%2Fnotes.example%2Fbase",
            "notesmith-app://site.example/app/",
            "notesmith-app://localhost/x",
        ] {
            assert_eq!(goes_to(url), Destination::Nowhere, "{url}");
        }
        assert_eq!(goes_to("https://site.example/"), Destination::Frame);
    }

    /// Other builders would make windows that can go anywhere.
    #[test]
    fn every_window_is_built_here() {
        let main = include_str!("main.rs");
        for line in main.lines().filter(|line| line.contains(".build()")) {
            let line = line.trim();
            assert!(!line.contains("WebviewWindowBuilder"), "{line}");
        }
        assert!(!main.contains(".navigate("), "use navigation::go_to");
        let builders = main.matches("WebviewWindowBuilder::").count();
        assert_eq!(builders, main.matches("navigation::build_window(").count());
    }

    /// Each entry is something that a page can do. Think about what a hostile page would make
    /// of a new one, and whether the user has to be asked natively, before adding it here.
    #[test]
    fn pages_can_use_these_commands_only() {
        let start = ["main", "startup-splash", "startup-fallback"];
        let vault = ["main:*"];
        for (capability, windows, extra) in [
            (CAPABILITIES[0], &start[..], START_COMMANDS),
            (CAPABILITIES[1], &vault[..], &[]),
        ] {
            let value: serde_json::Value = serde_json::from_str(capability).unwrap();
            let keys: Vec<_> = value.as_object().unwrap().keys().collect();
            // No address: only pages inside the app and those of `trust_daemon`.
            let allowed = [
                "$schema",
                "description",
                "identifier",
                "permissions",
                "windows",
            ];
            assert!(
                keys.iter().all(|key| allowed.contains(&key.as_str())),
                "{keys:?}"
            );
            assert_eq!(value["windows"], serde_json::json!(windows));
            let mut permissions: Vec<&str> = value["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|permission| permission.as_str().expect("a permission without a scope"))
                .collect();
            permissions.sort_unstable();
            let mut expected = [COMMANDS, extra].concat();
            expected.sort_unstable();
            assert_eq!(permissions, expected);
        }
    }

    const START_COMMANDS: &[&str] = &[
        "allow-retry-daemon-connect",
        "allow-open-diagnostics",
        "allow-quit-app",
        "allow-restart-app",
        "allow-view-crash-report",
        "allow-restart-daemon-anyway",
    ];

    const COMMANDS: &[&str] = &[
        "core:event:allow-listen",
        "core:event:allow-unlisten",
        "allow-open-vault-window",
        "allow-open-vault-on-server",
        "allow-set-window-title",
        "allow-confirm-window-close",
        "allow-open-folder-as-vault",
        "allow-list-open-vaults",
        "allow-close-vault-window",
        "allow-pick-vault-folder",
        "allow-agent-list",
        "allow-agent-start",
        "allow-agent-prompt",
        "allow-agent-select-model",
        "allow-agent-set-read-only",
        "allow-agent-answer-permission",
        "allow-agent-stop",
        "allow-agent-config-get",
        "allow-agent-config-set",
        "allow-agent-diagnostics",
        "allow-agent-diagnostics-log",
        "allow-agent-diagnostics-set-verbose",
        "allow-agent-diagnostics-clear",
        "allow-mcp-servers-get",
        "allow-mcp-servers-set",
        "allow-connection-list",
        "allow-connection-cached-vaults",
        "allow-connection-add",
        "allow-connection-update",
        "allow-connection-remove",
        "allow-connection-set-active",
        "allow-connection-test",
        "allow-refresh-remote-vaults",
        "allow-window-connection-info",
    ];

    #[test]
    fn the_daemon_gets_the_same_commands_at_one_address() {
        for capability in CAPABILITIES {
            let original: serde_json::Value = serde_json::from_str(capability).unwrap();
            let text = daemon_capability(capability, "http://127.0.0.1:27183");
            let value: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(value["permissions"], original["permissions"]);
            assert_eq!(value["windows"], original["windows"]);
            assert_eq!(value["local"], false);
            assert_eq!(
                value["remote"]["urls"],
                serde_json::json!(["http://127.0.0.1:27183"])
            );
        }
    }
}
