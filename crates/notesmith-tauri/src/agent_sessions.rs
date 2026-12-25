//! The live chat sessions, and the requests for permission that wait for the user.
//!
//! A session belongs to the window that started it, from the moment it starts. The maps are
//! private here, so that a command can reach a session only with the label of its window.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use notesmith_agent::PermissionDecision;
use tokio::sync::{oneshot, watch};

/// The sessions of all windows, with what the bridge keeps for each.
pub struct Sessions<T> {
    running: HashMap<String, Session<T>>,
    /// For each window, the ids of the last [`ENDED`] sessions that its page has ended. The
    /// command that starts one, or builds it anew, can come after the one that ends it.
    ended: HashMap<String, VecDeque<String>>,
}

/// Far more than a page can have on their way.
const ENDED: usize = 256;

struct Session<T> {
    /// The label of the window that it belongs to.
    window: String,
    /// Dropped with the session, which ends its start and refuses its requests.
    alive: watch::Sender<()>,
    data: T,
}

/// How the agent of a session learns what became of it.
pub type SessionState = watch::Receiver<()>;

/// Wait until the session is over.
pub async fn ended(mut session: SessionState) {
    while session.changed().await.is_ok() {}
}

fn is_over(session: &SessionState) -> bool {
    session.has_changed().is_err()
}

impl<T> Default for Sessions<T> {
    fn default() -> Self {
        Self {
            running: HashMap::new(),
            ended: HashMap::new(),
        }
    }
}

impl<T> Sessions<T> {
    /// Add a session before its agent starts. One of the window with the same id ends. The
    /// page can choose the id, but not that of a session of another window. Refused also if
    /// the page has ended the session already.
    pub fn begin(&mut self, window: &str, id: &str, data: T) -> Result<SessionState, String> {
        if self
            .running
            .get(id)
            .is_some_and(|other| other.window != window)
        {
            return Err(format!("the session '{id}' cannot be started"));
        }
        let ended = self.ended.get(window);
        if ended.is_some_and(|ended| ended.iter().any(|ended| ended == id)) {
            return Err("the session was ended before the agent started".to_string());
        }
        let (alive, state) = watch::channel(());
        let window = window.to_string();
        let session = Session {
            window,
            alive,
            data,
        };
        self.running.insert(id.to_string(), session);
        Ok(state)
    }

    /// The session, if it belongs to the window. Another window learns nothing about it.
    pub fn of(&mut self, window: &str, id: &str) -> Result<&mut T, String> {
        self.session(window, id).map(|session| &mut session.data)
    }

    /// The session that `begin` returned this state for, unless it is over.
    pub fn started(&mut self, id: &str, state: &SessionState) -> Option<&mut T> {
        let session = self.running.get_mut(id)?;
        (!is_over(state) && session.alive.subscribe().same_channel(state))
            .then_some(&mut session.data)
    }

    /// End the session, if it belongs to the window.
    pub fn end(&mut self, window: &str, id: &str) {
        if self.session(window, id).is_ok() {
            self.running.remove(id);
        }
        let ended = self.ended.entry(window.to_string()).or_default();
        ended.push_back(id.to_string());
        if ended.len() > ENDED {
            ended.pop_front();
        }
    }

    /// The window is closed or loads another page.
    pub fn leave_page(&mut self, window: &str) {
        self.running.retain(|_, session| session.window != window);
        self.ended.remove(window);
    }

    fn session(&mut self, window: &str, id: &str) -> Result<&mut Session<T>, String> {
        self.running
            .get_mut(id)
            .filter(|session| session.window == window)
            .ok_or_else(|| format!("no such session '{id}'"))
    }
}

/// The requests for permission that wait for an answer, by their id.
#[derive(Default)]
pub struct PendingPermissions {
    open: Mutex<HashMap<String, Pending>>,
    next_id: AtomicU64,
}

struct Pending {
    window: String,
    session: SessionState,
    answer: oneshot::Sender<PermissionDecision>,
}

impl PendingPermissions {
    fn open(&self) -> MutexGuard<'_, HashMap<String, Pending>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `show` a request in `window` and wait for the answer, however long the user takes.
    /// Refused if it cannot be shown, and as soon as the session ends. The agent can ask
    /// while it still starts: the page knows the id of the session before.
    ///
    /// Whoever takes the request out of the map decides about it: this function, or
    /// [`Self::answer`].
    pub async fn ask(
        &self,
        window: &str,
        session: SessionState,
        show: impl FnOnce(String) -> bool,
    ) -> PermissionDecision {
        /// Takes the request back also if nobody waits for the answer any more.
        struct Open<'a>(&'a PendingPermissions, String);
        impl Drop for Open<'_> {
            fn drop(&mut self) {
                self.0.open().remove(&self.1);
            }
        }

        let (answer, mut answered) = oneshot::channel();
        let id = format!("perm-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let pending = Pending {
            window: window.to_string(),
            session: session.clone(),
            answer,
        };
        self.open().insert(id.clone(), pending);
        let open = Open(self, id);
        if show(open.1.clone()) {
            tokio::select! {
                _ = ended(session) => {}
                decision = &mut answered => return decision.unwrap_or(PermissionDecision::Deny),
            }
        }
        // An answer that came before this one counts, as it was reported so.
        drop(open);
        answered.try_recv().unwrap_or(PermissionDecision::Deny)
    }

    /// Whether the request was open, and so gets this answer. Only the window that has the
    /// session can answer, and only while there is a session.
    pub fn answer(&self, window: &str, request_id: &str, decision: PermissionDecision) -> bool {
        let mut open = self.open();
        let is_open = |pending: &Pending| pending.window == window && !is_over(&pending.session);
        if !open.get(request_id).is_some_and(is_open) {
            return false;
        }
        let pending = open.remove(request_id);
        pending.is_some_and(|pending| pending.answer.send(decision).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    const ONCE: PermissionDecision = PermissionDecision::AllowOnce;
    const DENY: PermissionDecision = PermissionDecision::Deny;

    async fn soon<T>(what: impl Future<Output = T>) -> T {
        let limit = std::time::Duration::from_secs(10);
        let result = tokio::time::timeout(limit, what).await;
        result.expect("it waits for ever")
    }

    fn poll<T>(what: std::pin::Pin<&mut impl Future<Output = T>>) -> Poll<T> {
        what.poll(&mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn a_window_reaches_only_its_own_sessions() {
        let mut sessions = Sessions::default();
        let state = sessions.begin("a", "s", 1).unwrap();
        assert!(sessions.of("b", "s").is_err());
        assert!(sessions.begin("b", "s", 2).is_err());
        sessions.end("b", "s");
        sessions.leave_page("b");
        assert_eq!(sessions.of("a", "s"), Ok(&mut 1));
        assert_eq!(sessions.of("b", "s"), Err("no such session 's'".into()));
        assert!(!is_over(&state));
        sessions.end("a", "s");
        assert!(sessions.of("a", "s").is_err());
        assert!(is_over(&state));
    }

    #[test]
    fn a_session_that_the_page_ended_does_not_start() {
        let mut sessions = Sessions::default();
        // Another window cannot prevent it.
        sessions.end("b", "early");
        assert!(sessions.begin("a", "early", ()).is_ok());
        for id in ["early", "unknown"] {
            sessions.end("a", id);
            assert!(sessions.begin("a", id, ()).is_err(), "{id}");
            assert!(sessions.of("a", id).is_err(), "{id}");
        }
        for n in 0..1000 {
            sessions.end("b", &n.to_string());
        }
        assert_eq!(sessions.ended["b"].len(), ENDED);
        assert!(sessions.begin("b", "999", ()).is_err());
        assert!(sessions.begin("a", "early", ()).is_err());
        sessions.leave_page("a");
        assert!(!sessions.ended.contains_key("a"));
    }

    #[test]
    fn a_start_counts_only_for_its_own_session() {
        let mut sessions = Sessions::default();
        let old = sessions.begin("a", "s", 1).unwrap();
        let new = sessions.begin("a", "s", 2).unwrap();
        assert_eq!(sessions.started("s", &old), None);
        assert_eq!(sessions.started("s", &new), Some(&mut 2));
        sessions.leave_page("a");
        assert_eq!(sessions.started("s", &new), None);
    }

    #[tokio::test]
    async fn a_request_waits_only_while_the_page_has_the_session() {
        let pending = PendingPermissions::default();
        let mut sessions = Sessions::default();
        let state = sessions.begin("a", "s", ()).unwrap();
        let allowed = pending.ask("a", state.clone(), |id| {
            // Not from another window, and only once.
            assert!(!pending.answer("b", &id, ONCE));
            assert!(pending.answer("a", &id, ONCE));
            assert!(!pending.answer("a", &id, DENY));
            true
        });
        assert_eq!(soon(allowed).await, ONCE);
        let unseen = pending.ask("a", state.clone(), |_| false);
        assert_eq!(soon(unseen).await, DENY);
        let gone = pending.ask("a", state.clone(), |_| {
            sessions.leave_page("a");
            true
        });
        assert_eq!(soon(gone).await, DENY);
        // The old agent may still ask before it is stopped.
        let late = pending.ask("a", state, |_| true);
        assert_eq!(soon(late).await, DENY);
        assert!(pending.open().is_empty());
    }

    /// What the page is told decides whether it saves a grant.
    #[tokio::test]
    async fn an_answer_is_accepted_only_if_the_agent_gets_it() {
        let always = PermissionDecision::AllowAlways;
        for ends_first in [true, false] {
            let pending = PendingPermissions::default();
            let mut sessions = Sessions::default();
            let state = sessions.begin("a", "s", ()).unwrap();
            let mut request = String::new();
            let mut asked = Box::pin(pending.ask("a", state, |id| {
                request = id;
                true
            }));
            assert_eq!(poll(pin!(&mut asked)), Poll::Pending);
            // Both happen before the waiting side runs again.
            let accepted = if ends_first {
                sessions.end("a", "s");
                pending.answer("a", "perm-0", always)
            } else {
                let accepted = pending.answer("a", "perm-0", always);
                sessions.end("a", "s");
                accepted
            };
            assert_eq!(accepted, !ends_first);
            let expected = if accepted { always } else { DENY };
            assert_eq!(soon(asked).await, expected);
            assert_eq!(request, "perm-0");
        }
    }

    #[tokio::test]
    async fn an_answer_to_nobody_is_not_accepted() {
        let pending = PendingPermissions::default();
        let mut sessions = Sessions::default();
        let state = sessions.begin("a", "s", ()).unwrap();
        let mut asked = Box::pin(pending.ask("a", state, |_| true));
        assert_eq!(poll(pin!(&mut asked)), Poll::Pending);
        drop(asked);
        assert!(!pending.answer("a", "perm-0", ONCE));
    }
}
