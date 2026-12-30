//! For tests that read the log of their own thread.

use tracing::Dispatch;
use tracing::subscriber::NoSubscriber;

/// Keep this for as long as the test listens.
///
/// `tracing` remembers for each place that logs whether anybody listens to it. While there is only one listener in the process, it asks
/// just the thread that comes to the place first. If that is a thread of another test, nobody listens there, and the place stays
/// silent for all. With a second listener it asks all of them.
pub(crate) fn second_listener() -> Dispatch {
    Dispatch::new(NoSubscriber::default())
}
