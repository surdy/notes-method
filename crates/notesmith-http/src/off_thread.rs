//! Work that takes long or waits for the disk, away from the threads that answer requests.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU8, Ordering},
    },
    thread,
    time::Duration,
};

use axum::{
    Json,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;
use tokio::{
    sync::{AcquireError, Semaphore, oneshot},
    time::timeout,
};

use crate::routes::helpers::internal_error;

/// How much of one kind of work is done at once, for all requests.
pub(crate) struct Workers {
    pub name: &'static str,
    pub most: Semaphore,
    /// How much of that for one vault. With less than `most`, a vault whose notes are slow or whose drive hangs leaves turns
    /// for the others.
    pub most_of_one: usize,
    /// The turns of each vault, by its name. They are few, so none is taken out.
    pub of_one: Mutex<BTreeMap<String, Arc<Semaphore>>>,
    /// How long a request waits until it is its turn.
    pub longest_wait: Duration,
    /// How long it waits for the result then, unless the work has begun to change something, see [`Waiting`]. The work goes on
    /// after that, and so does its turn.
    pub longest_work: Duration,
}

/// Makes the answer and what the work does agree: either the work begins to change something, or the answer is that it took too
/// long, whichever comes first. If whoever asked has only gone, such as somebody who clicks and closes the page at once, the work
/// goes on: nobody was told that it failed.
#[derive(Clone, Default)]
pub(crate) struct Waiting(Arc<AtomicU8>);

impl Waiting {
    const OPEN: u8 = 0;
    const CHANGES: u8 = 1;
    const GIVEN_UP: u8 = 2;

    /// Ask this right before the first change. With `true` the request waits for the result, however long that takes. With `false`
    /// the answer was that it took too long, so nothing may change.
    pub fn may_change(&self) -> bool {
        self.decide(Self::CHANGES)
    }

    fn give_up(&self) -> bool {
        self.decide(Self::GIVEN_UP)
    }

    /// Whether it is this one. Only the first call decides.
    fn decide(&self, what: u8) -> bool {
        let order = Ordering::SeqCst;
        let before = self.0.compare_exchange(Self::OPEN, what, order, order);
        before.map_or_else(|decided| decided == what, |_| true)
    }
}

impl Workers {
    fn turns_of(&self, vault: &str) -> Arc<Semaphore> {
        let mut all = self.of_one.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(turns) = all.get(vault) {
            return turns.clone();
        }
        let turns = Arc::new(Semaphore::new(self.most_of_one));
        all.insert(vault.to_string(), turns.clone());
        turns
    }

    pub async fn run<T: Send + 'static>(
        &'static self,
        vault: &str,
        work: impl FnOnce(&Waiting) -> T + Send + 'static,
    ) -> Result<T, Response> {
        let of_vault = self.turns_of(vault).acquire_owned();
        // That of the vault first, so that whoever waits for it takes no turn from the others.
        let permits =
            async { Ok::<_, AcquireError>((of_vault.await?, self.most.acquire().await?)) };
        let Ok(Ok(permits)) = timeout(self.longest_wait, permits).await else {
            return Err(busy());
        };
        let (sender, mut result) = oneshot::channel();
        let waiting = Waiting::default();
        let of_work = waiting.clone();
        // Not a thread of the runtime, which waits for all of those at its end: a drive can hang.
        let started = thread::Builder::new()
            .name(self.name.to_string())
            .spawn(move || {
                // Also given back if the work panics.
                let _permits = permits;
                let _ = sender.send(work(&of_work));
            });
        started.map_err(|error| internal_error(error).into_response())?;
        let result = match timeout(self.longest_work, &mut result).await {
            Ok(result) => result,
            Err(_) if waiting.give_up() => return Err(busy()),
            Err(_) => result.await,
        };
        result.map_err(|_| internal_error("the work has stopped").into_response())
    }
}

fn busy() -> Response {
    let body = json!({ "error": "too_many_pages", "message": "Too many notes are being read, or this one takes too long. Try again later." });
    let headers = [(header::RETRY_AFTER, "5")];
    (StatusCode::SERVICE_UNAVAILABLE, headers, Json(body)).into_response()
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Instant};

    use super::*;

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(20);

    const fn workers(most: usize, longest_wait: Duration, longest_work: Duration) -> Workers {
        Workers {
            name: "test",
            most: Semaphore::const_new(most),
            most_of_one: 1,
            of_one: Mutex::new(BTreeMap::new()),
            longest_wait,
            longest_work,
        }
    }

    fn status(answer: Result<(), Response>) -> Option<StatusCode> {
        answer.err().map(|it| it.status())
    }

    const BUSY: Option<StatusCode> = Some(StatusCode::SERVICE_UNAVAILABLE);

    #[tokio::test]
    async fn only_so_much_is_done_at_once_and_the_turn_is_kept_until_the_work_ends() {
        static WORKERS: Workers = workers(1, SHORT, SHORT);
        let (sender, hangs) = mpsc::channel::<()>();
        // It is the turn of the first one, and nobody waits for it any more.
        let first = WORKERS.run("a", move |_| hangs.recv().unwrap_or(())).await;
        assert_eq!(status(first), BUSY);
        assert_eq!(status(WORKERS.run("b", |_| ()).await), BUSY);
        drop(sender);
        let turn = timeout(LONG, WORKERS.most.acquire()).await;
        drop(turn.expect("the turn was not given back").unwrap());
        // On a busy computer even this can take longer than it may.
        for _ in 0..200 {
            if status(WORKERS.run("b", |_| ()).await).is_none() {
                return;
            }
        }
        panic!("the turn was not given back");
    }

    #[tokio::test]
    async fn a_vault_that_hangs_leaves_turns_for_the_others() {
        static WORKERS: Workers = workers(2, LONG, LONG);
        let (sender, hangs) = mpsc::channel::<()>();
        let (begins, has_begun) = oneshot::channel();
        let first = tokio::spawn(WORKERS.run("a", move |_| {
            begins.send(()).unwrap();
            hangs.recv().unwrap_or(());
        }));
        timeout(LONG, has_begun).await.unwrap().unwrap();
        // Nobody waits for it any more.
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        // Whoever waits for a turn of that vault takes none from the others either.
        let mut waits = Box::pin(WORKERS.run("a", |_| ()));
        assert!(timeout(SHORT, &mut waits).await.is_err());
        let other = timeout(LONG / 4, WORKERS.run("b", |_| ())).await;
        assert_eq!(status(other.expect("no turn is left")), None);
        drop(sender);
        assert_eq!(status(waits.await), None);
    }

    /// What the request gets, and whether the work may change something. It asks before the time runs out or after that.
    async fn decided(asks_first: bool) -> (Option<StatusCode>, bool) {
        static WORKERS: Workers = workers(1, LONG, SHORT);
        for _ in 0..200 {
            let (sender, told) = mpsc::channel();
            let (answered, is_answered) = mpsc::channel::<()>();
            let began = Instant::now();
            let work = move |waiting: &Waiting| {
                if !asks_first {
                    let _ = is_answered.recv();
                }
                let may_change = waiting.may_change();
                sender.send((may_change, began.elapsed())).unwrap();
                thread::sleep(SHORT * 6);
                // The answer stays the same.
                sender.send((waiting.may_change(), SHORT)).unwrap();
            };
            let answer = timeout(LONG, WORKERS.run("a", work)).await;
            let answer = status(answer.expect("no answer comes"));
            drop(answered);
            let (may_change, asked_after) = told.recv_timeout(LONG).unwrap();
            assert_eq!(told.recv_timeout(LONG).unwrap().0, may_change);
            // On a busy computer the work can begin too late to ask first.
            if asks_first && !may_change && asked_after >= SHORT {
                assert_eq!(answer, BUSY);
                continue;
            }
            return (answer, may_change);
        }
        panic!("this computer is too busy for the test");
    }

    #[tokio::test]
    async fn the_answer_and_the_change_agree() {
        assert_eq!(decided(true).await, (None, true));
        assert_eq!(decided(false).await, (BUSY, false));
    }

    #[tokio::test]
    async fn work_goes_on_if_whoever_asked_has_gone() {
        static WORKERS: Workers = workers(1, LONG, LONG);
        let (sender, told) = mpsc::channel();
        let (go_on, hangs) = mpsc::channel::<()>();
        let work = move |waiting: &Waiting| {
            let _ = hangs.recv();
            sender.send(waiting.may_change()).unwrap();
        };
        assert!(timeout(SHORT, WORKERS.run("a", work)).await.is_err());
        drop(go_on);
        assert_eq!(told.recv_timeout(LONG), Ok(true));
    }

    #[tokio::test]
    async fn work_that_panics_gives_an_error_and_its_turn_back() {
        static WORKERS: Workers = workers(1, LONG, LONG);
        for _ in 0..3 {
            let answer = WORKERS
                .run::<()>("a", |_| panic!("as the test wants"))
                .await;
            let answer = answer.err().unwrap();
            assert_eq!(answer.status(), StatusCode::INTERNAL_SERVER_ERROR);
        }
    }
}
