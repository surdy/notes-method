use std::sync::atomic::{AtomicBool, Ordering};

static IS_STOPPING: AtomicBool = AtomicBool::new(false);

/// Makes everything in this process that indexes notes fail soon, and take back what it has
/// changed: to index a large vault can take many minutes. For a process that is about to end.
pub fn stop_indexing() {
    IS_STOPPING.store(true, Ordering::Relaxed);
}

/// Asked between the notes of a load, so it has to be quick. An error ends the load, and what it
/// changed is taken back.
pub type IsWanted<'a> = &'a dyn Fn() -> anyhow::Result<()>;

/// To be called between the notes.
pub(crate) fn check_not_stopping() -> anyhow::Result<()> {
    anyhow::ensure!(
        !IS_STOPPING.load(Ordering::Relaxed),
        "stopped indexing, because the program ends"
    );
    Ok(())
}
