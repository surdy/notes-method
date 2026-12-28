//! Work that takes long or waits for the disk, away from the threads that answer requests.

use std::{thread, time::Duration};

use axum::{
    Json,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;
use tokio::{
    sync::{Semaphore, oneshot},
    time::timeout,
};

use crate::routes::helpers::internal_error;

/// How much of one kind of work is done at once, for all requests.
pub(crate) struct Workers {
    pub name: &'static str,
    pub most: Semaphore,
    /// How long a request waits until it is its turn.
    pub longest_wait: Duration,
    /// How long it waits for the result then. The work goes on after that, and so does its turn.
    pub longest_work: Duration,
}

impl Workers {
    pub async fn run<T: Send + 'static>(
        &'static self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Response> {
        let permit = timeout(self.longest_wait, self.most.acquire()).await;
        let Ok(Ok(permit)) = permit else {
            return Err(busy());
        };
        let (sender, result) = oneshot::channel();
        // Not a thread of the runtime, which waits for all of those at its end: a drive can hang.
        let started = thread::Builder::new()
            .name(self.name.to_string())
            .spawn(move || {
                // Also given back if the work panics.
                let _permit = permit;
                let _ = sender.send(work());
            });
        started.map_err(|error| internal_error(error).into_response())?;
        match timeout(self.longest_work, result).await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(_)) => Err(internal_error("the work has stopped").into_response()),
            Err(_) => Err(busy()),
        }
    }
}

fn busy() -> Response {
    let body = json!({ "error": "too_many_pages", "message": "Too many notes are being read, or this one takes too long. Try again later." });
    let headers = [(header::RETRY_AFTER, "5")];
    (StatusCode::SERVICE_UNAVAILABLE, headers, Json(body)).into_response()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    const SHORT: Duration = Duration::from_millis(50);

    #[tokio::test]
    async fn only_so_much_is_done_at_once_and_the_turn_is_kept_until_the_work_ends() {
        static WORKERS: Workers = Workers {
            name: "test",
            most: Semaphore::const_new(1),
            longest_wait: SHORT,
            longest_work: SHORT,
        };
        let (sender, hangs) = mpsc::channel::<()>();
        let status = |answer: Result<(), Response>| answer.err().map(|it| it.status());
        let busy = Some(StatusCode::SERVICE_UNAVAILABLE);
        // It is the turn of the first one, and nobody waits for it any more.
        let first = WORKERS.run(move || hangs.recv().unwrap_or(())).await;
        assert_eq!(status(first), busy);
        assert_eq!(status(WORKERS.run(|| ()).await), busy);
        drop(sender);
        drop(WORKERS.most.acquire().await.unwrap());
        assert_eq!(status(WORKERS.run(|| ()).await), None);
    }

    #[tokio::test]
    async fn work_that_panics_gives_an_error_and_its_turn_back() {
        static WORKERS: Workers = Workers {
            name: "test",
            most: Semaphore::const_new(1),
            longest_wait: Duration::from_secs(20),
            longest_work: Duration::from_secs(20),
        };
        for _ in 0..3 {
            let answer = WORKERS.run::<()>(|| panic!("as the test wants")).await;
            let answer = answer.err().unwrap();
            assert_eq!(answer.status(), StatusCode::INTERNAL_SERVER_ERROR);
        }
    }
}
