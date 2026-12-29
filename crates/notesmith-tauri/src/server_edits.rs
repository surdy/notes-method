//! Changes of the list of servers, with the questions they need.
//!
//! Every address in the list is one that the user allowed. Therefore the app may open windows on
//! it and make it the default without asking again. A page can call the commands too, so nothing
//! here relies on what the settings show. While a question is open, other calls go on: what was
//! asked is compared again before it is saved.

use std::future::Future;

use notesmith_config::{CompanionMemoryConfig, McpConfig};
use notesmith_tauri::daemon::client_headers;
use notesmith_tauri::servers::{self, ServerInput, ServerView};

use crate::{ServersState, approval, open_windows_guard_message};

const CHANGED: &str = "Not saved: the list of servers changed meanwhile. Try again.";

/// Fields to change; see [`servers::ServersFile::update`].
#[derive(Default)]
pub struct Patch {
    pub name: Option<String>,
    pub url: Option<String>,
    pub token: Option<String>,
}

pub async fn add<F>(
    state: &ServersState,
    companion: &CompanionMemoryConfig,
    input: ServerInput,
    ask: impl FnOnce(Vec<String>) -> F,
) -> Result<ServerView, String>
where
    F: Future<Output = Result<(), String>>,
{
    let mut preview = state.snapshot();
    let new_id = preview
        .add(input.clone())
        .map_err(|error| error.to_string())?;
    let new = preview.get(&new_id).expect("entry was just added").view();
    let mut changes = vec![approval::new_server(&new.name, &new.url)];
    // The id comes from the name, and the companion vault may name a server that is not there.
    changes.extend(companion_address(companion, &new_id, &new.url));
    ask(changes).await?;
    state.mutate(|file| {
        // On a copy, because `mutate` saves what it gets, also after an error.
        let mut next = file.clone();
        let id = next.add(input).map_err(|error| error.to_string())?;
        if id != new_id {
            return Err(CHANGED.to_string());
        }
        *file = next;
        Ok(new)
    })
}

pub async fn update<F>(
    state: &ServersState,
    companion: &CompanionMemoryConfig,
    id: &str,
    patch: Patch,
    open_windows: impl Fn() -> usize,
    ask: impl FnOnce(Vec<String>) -> F,
) -> Result<ServerView, String>
where
    F: Future<Output = Result<(), String>>,
{
    let mut preview = state.snapshot();
    let old = preview
        .get(id)
        .ok_or(servers::ServerStoreError::NotFound.to_string())?
        .view();
    let moves = servers::update_changes_url(&old.url, &patch.url);
    let no_windows = || match open_windows() {
        0 => Ok(()),
        count => Err(open_windows_guard_message(
            &old.name,
            count,
            "changing its URL",
        )),
    };
    if moves {
        no_windows()?;
        preview
            .update(id, None, patch.url.clone(), None)
            .map_err(|error| error.to_string())?;
        let new_url = &preview.get(id).expect("entry exists").url;
        let mut changes = vec![approval::moved_server(&old.name, &old.url, new_url)];
        changes.extend(companion_address(companion, id, new_url));
        ask(changes).await?;
        no_windows()?;
    }
    state.mutate(|file| {
        if file.get(id).is_none_or(|entry| entry.url != old.url) {
            return Err(CHANGED.to_string());
        }
        file.update(id, patch.name, patch.url, patch.token)
            .map_err(|error| error.to_string())?;
        Ok(file.get(id).expect("entry exists after update").view())
    })
}

/// Agents use the companion vault of a saved server, so its address is that of an MCP server.
fn companion_address(companion: &CompanionMemoryConfig, id: &str, url: &str) -> Option<String> {
    (companion.enabled && companion.server_id.as_deref() == Some(id))
        .then(|| approval::companion_server(url, companion.vault.as_deref()))
}

/// Ask for what agents could not use with `old`.
pub async fn allow_mcp<F>(
    state: &ServersState,
    old: &McpConfig,
    new: &McpConfig,
    ask: impl FnOnce(Vec<String>) -> F,
) -> Result<(), String>
where
    F: Future<Output = Result<(), String>>,
{
    let mut changes = approval::new_mcp_servers(old, new);
    let companion = &new.companion_memory;
    let address = || {
        let servers = state.snapshot();
        let id = companion.server_id.as_deref()?;
        servers.get(id).map(|server| server.url.clone())
    };
    let asked = address();
    if companion.enabled && *companion != old.companion_memory {
        // A server that is not there is asked when it is added.
        if let Some(url) = &asked {
            let vault = companion.vault.as_deref();
            changes.push(approval::companion_server(url, vault));
        }
    }
    ask(changes).await?;
    if companion.enabled && address() != asked {
        return Err(CHANGED.to_string());
    }
    Ok(())
}

/// For requests to a server, which may carry its token.
///
/// For every request to a daemon.
///
/// reqwest removes the token when a redirect leads to another host or port, but not when it only
/// goes from https to http.
pub fn client_builder() -> reqwest::ClientBuilder {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        let from = attempt.previous().last();
        if from.is_some_and(|from| loses_encryption(from, attempt.url())) {
            attempt.stop()
        } else {
            reqwest::redirect::Policy::default().redirect(attempt)
        }
    });
    reqwest::Client::builder()
        .redirect(policy)
        .default_headers(client_headers())
}

fn loses_encryption(from: &reqwest::Url, to: &reqwest::Url) -> bool {
    from.scheme() == "https" && to.scheme() != "https"
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    const OLD: &str = "https://home.example";
    const NEW: &str = "https://site.example";

    fn companion(id: &str) -> CompanionMemoryConfig {
        CompanionMemoryConfig {
            enabled: true,
            server_id: Some(id.to_string()),
            vault: Some("memory".to_string()),
            read_only: true,
        }
    }

    fn input(name: &str, url: &str) -> ServerInput {
        ServerInput {
            name: name.to_string(),
            url: url.to_string(),
            token: Some("secret".to_string()),
        }
    }

    fn home() -> ServersState {
        let state = ServersState::default();
        state.mutate(|file| file.add(input("Home", OLD)).unwrap());
        state
    }

    fn move_to(url: &str) -> Patch {
        Patch {
            url: Some(url.to_string()),
            ..Patch::default()
        }
    }

    /// What was asked, and the answer.
    struct User {
        asked: RefCell<Vec<Vec<String>>>,
        answer: Result<(), String>,
    }

    impl User {
        fn new(allows: bool) -> Self {
            Self {
                asked: RefCell::default(),
                answer: if allows { Ok(()) } else { Err("no".into()) },
            }
        }

        async fn ask(&self, changes: Vec<String>) -> Result<(), String> {
            if changes.is_empty() {
                return Ok(());
            }
            self.asked.borrow_mut().push(changes);
            self.answer.clone()
        }

        fn asked(&self) -> String {
            self.asked.take().concat().join("\n")
        }
    }

    #[tokio::test]
    async fn a_new_server_is_asked() {
        let state = home();
        let none = CompanionMemoryConfig::default();
        let user = User::new(false);
        let site = || input("Site", " https://site.example/ ");
        add(&state, &none, site(), |c| user.ask(c))
            .await
            .unwrap_err();
        assert_eq!(
            user.asked(),
            "New server \"Site\" at the address\n\"https://site.example\""
        );
        assert_eq!(state.snapshot(), home().snapshot());

        let user = User::new(true);
        let view = add(&state, &none, site(), |c| user.ask(c)).await.unwrap();
        assert_eq!((view.id.as_str(), view.url.as_str()), ("site", NEW));
        assert_eq!(state.snapshot().get("site").unwrap().view(), view);
        // It can be made the default now, and only a server of the list can.
        assert!(state.mutate(|file| file.set_active(Some("site"))).is_ok());
        assert!(state.mutate(|file| file.set_active(Some("x"))).is_err());
    }

    /// Removing the server of the companion vault and adding another with its name.
    #[tokio::test]
    async fn a_new_server_that_agents_would_use_is_asked_as_such() {
        let state = home();
        state.mutate(|file| file.remove("home").unwrap());
        let user = User::new(false);
        let memory = companion("home");
        let result = add(&state, &memory, input("Home", NEW), |c| user.ask(c));
        result.await.unwrap_err();
        let asked = user.asked();
        assert!(
            asked.contains(&approval::companion_server(NEW, Some("memory"))),
            "{asked}"
        );
        assert!(state.snapshot().servers.is_empty());
    }

    #[tokio::test]
    async fn an_added_server_gets_no_other_id_than_the_one_asked() {
        let state = home();
        let none = CompanionMemoryConfig::default();
        // "Home" would be "home-2". Meanwhile the first one goes away.
        let result = add(&state, &none, input("Home", NEW), |_| async {
            state.mutate(|file| file.remove("home").unwrap());
            Ok(())
        });
        assert_eq!(result.await.unwrap_err(), CHANGED);
        assert!(state.snapshot().servers.is_empty());
    }

    #[tokio::test]
    async fn another_address_is_asked_with_the_old_one() {
        let state = home();
        let user = User::new(false);
        let memory = companion("home");
        let result = update(&state, &memory, "home", move_to(NEW), || 0, |c| user.ask(c));
        result.await.unwrap_err();
        let asked = user.asked();
        assert!(
            asked.starts_with(
                "Server \"Home\" moves from the address\n\"https://home.example\"\nto\n\"https://site.example\""
            ),
            "{asked}"
        );
        assert!(asked.contains("Agents use the vault"), "{asked}");
        assert_eq!(state.snapshot(), home().snapshot());

        let user = User::new(true);
        let none = CompanionMemoryConfig::default();
        let result = update(&state, &none, "home", move_to(NEW), || 0, |c| user.ask(c));
        let view = result.await.unwrap();
        assert_eq!((view.url.as_str(), view.has_token), (NEW, false));
        assert!(!user.asked().contains("Agents"));
    }

    #[tokio::test]
    async fn a_name_or_a_token_is_not_asked() {
        let state = home();
        let user = User::new(false);
        let patch = Patch {
            name: Some("House".to_string()),
            url: Some(format!("{OLD}/")),
            token: Some("new".to_string()),
        };
        let memory = companion("home");
        let result = update(&state, &memory, "home", patch, || 1, |c| user.ask(c));
        assert_eq!(result.await.unwrap().name, "House");
        assert_eq!(user.asked(), "");
    }

    #[tokio::test]
    async fn an_address_does_not_move_under_an_open_window() {
        let none = CompanionMemoryConfig::default();
        let user = User::new(true);
        let state = home();
        let result = update(&state, &none, "home", move_to(NEW), || 1, |c| user.ask(c));
        assert!(result.await.unwrap_err().starts_with("Close the 1 open"));
        assert_eq!(user.asked(), "");

        // Also not if the window opened during the question.
        let windows = std::cell::Cell::new(0);
        let ask = |_| async {
            windows.set(1);
            Ok(())
        };
        let result = update(&state, &none, "home", move_to(NEW), || windows.get(), ask);
        assert!(result.await.unwrap_err().starts_with("Close the 1 open"));
        assert_eq!(state.snapshot(), home().snapshot());
    }

    #[tokio::test]
    async fn an_address_that_changed_during_the_question_is_not_saved() {
        let state = home();
        let change = || {
            let url = Some("https://third.example".to_string());
            state.mutate(|file| file.update("home", None, url, None).unwrap());
        };
        let none = CompanionMemoryConfig::default();
        let ask = |_| async {
            change();
            Ok(())
        };
        let result = update(&state, &none, "home", move_to(NEW), || 0, ask);
        assert_eq!(result.await.unwrap_err(), CHANGED);

        let state = home();
        let config = |companion_memory| McpConfig {
            companion_memory,
            ..McpConfig::default()
        };
        let old = config(CompanionMemoryConfig::default());
        let new = config(companion("home"));
        let user = User::new(true);
        let result = allow_mcp(&state, &old, &new, |c| user.ask(c));
        result.await.unwrap();
        assert_eq!(
            user.asked(),
            approval::companion_server(OLD, Some("memory"))
        );
        let ask = |_| async {
            let url = Some(NEW.to_string());
            state.mutate(|file| file.update("home", None, url, None).unwrap());
            Ok(())
        };
        let result = allow_mcp(&state, &old, &new, ask);
        assert_eq!(result.await.unwrap_err(), CHANGED);
    }

    /// Answers one request with `answer`, and returns the request.
    fn serve(listener: TcpListener, answer: String) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let length = stream.read(&mut request).unwrap();
            stream.write_all(answer.as_bytes()).unwrap();
            String::from_utf8_lossy(&request[..length]).to_lowercase()
        })
    }

    #[tokio::test]
    async fn a_redirect_takes_the_token_to_no_other_server() {
        let bind = || TcpListener::bind("127.0.0.1:0").unwrap();
        let (first, second) = (bind(), bind());
        let url = |listener: &TcpListener| format!("http://{}/", listener.local_addr().unwrap());
        let (first_url, second_url) = (url(&first), url(&second));
        let end = "Content-Length: 0\r\nConnection: close\r\n\r\n";
        let first = serve(
            first,
            format!("HTTP/1.1 307 Moved\r\nLocation: {second_url}\r\n{end}"),
        );
        let second = serve(second, format!("HTTP/1.1 200 OK\r\n{end}"));
        let client = client_builder().build().unwrap();
        client
            .get(first_url)
            .bearer_auth("secret")
            .send()
            .await
            .unwrap();
        assert!(
            first
                .join()
                .unwrap()
                .contains("authorization: bearer secret")
        );
        let request = second.join().unwrap();
        assert!(request.starts_with("get / "), "{request}");
        assert!(!request.contains("authorization"), "{request}");
        assert!(
            request.contains("x-notesmith-client-version: "),
            "{request}"
        );

        let url = |url| reqwest::Url::parse(url).unwrap();
        for (from, to, loses) in [
            ("https://a.example:1", "http://a.example:1", true),
            ("https://a.example", "https://b.example", false),
            ("http://a.example", "https://a.example", false),
        ] {
            assert_eq!(loses_encryption(&url(from), &url(to)), loses, "{from}");
        }
    }
}
