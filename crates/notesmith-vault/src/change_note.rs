use std::path::Path;

use notesmith_core::{NotesmithError, VaultEngine, VaultPath, WriteResult};

use crate::engine::{NativeVaultEngine, write_with};

/// How often to try a change of a note that is saved again each time.
const MAX_TRIES: usize = 5;

/// Save what `change` makes of the text of a note. If somebody saved the note meanwhile,
/// `change` gets their text, so nothing of it is lost.
///
/// The result is a [`WriteResult::Conflict`] if that happened each time. Callers that know which
/// text they have read use [`VaultEngine::write`] with its hash, and get a conflict at once.
pub fn change_note<E>(
    engine: &dyn VaultEngine,
    root: &Path,
    path: &VaultPath,
    to_error: impl Fn(NotesmithError) -> E,
    change: impl FnMut(&str) -> Result<String, E>,
) -> Result<WriteResult, E> {
    let save = |hash: &str, changed: &str| {
        let result = engine.write(root, path, Some(hash), changed);
        result.map_err(&to_error)
    };
    change_and_save(engine, root, path, &to_error, change, save)
}

/// [`change_note`] on the disk, which asks `may_save` right before the new text takes the place of the old one, each time that it
/// is tried. If that fails, nothing is saved. It must not take long, because others wait to save.
///
/// Only a moment is left between the answer and the change, in which another program could put a link there.
pub fn change_note_if<E>(
    root: &Path,
    path: &VaultPath,
    to_error: impl Fn(NotesmithError) -> E,
    change: impl FnMut(&str) -> Result<String, E>,
    may_save: impl Fn() -> Result<(), E>,
) -> Result<WriteResult, E> {
    let save = |hash: &str, changed: &str| {
        let may_save = || may_save().map_err(Failed::Refused);
        write_with(root, path, Some(hash), changed, &may_save).map_err(|failed| match failed {
            Failed::Refused(error) => error,
            Failed::Save(error) => to_error(error),
        })
    };
    change_and_save(&NativeVaultEngine, root, path, &to_error, change, save)
}

enum Failed<E> {
    Refused(E),
    Save(NotesmithError),
}

impl<E> From<NotesmithError> for Failed<E> {
    fn from(error: NotesmithError) -> Self {
        Self::Save(error)
    }
}

fn change_and_save<E>(
    engine: &dyn VaultEngine,
    root: &Path,
    path: &VaultPath,
    to_error: &impl Fn(NotesmithError) -> E,
    mut change: impl FnMut(&str) -> Result<String, E>,
    save: impl Fn(&str, &str) -> Result<WriteResult, E>,
) -> Result<WriteResult, E> {
    let mut tries = 1;
    loop {
        let content = engine.read(root, path).map_err(to_error)?;
        let hash = blake3::hash(content.as_bytes()).to_hex();
        let changed = change(&content)?;
        let result = save(hash.as_str(), &changed)?;
        if tries == MAX_TRIES || matches!(result, WriteResult::Written { .. }) {
            return Ok(result);
        }
        tries += 1;
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// Add "mine" to a note that somebody else saves during the first `saves` tries.
    fn add_while_saved(saves: usize) -> (WriteResult, usize, String) {
        let root = tempfile::tempdir().unwrap();
        let note = root.path().join("n.md");
        fs::write(&note, "start").unwrap();
        let mut tries = 0;
        let result = change_note(
            &NativeVaultEngine,
            root.path(),
            &"n.md".into(),
            |error| error,
            |content| {
                tries += 1;
                if tries <= saves {
                    fs::write(&note, format!("{content} theirs")).unwrap();
                }
                Ok(format!("{content} mine"))
            },
        );
        (result.unwrap(), tries, fs::read_to_string(note).unwrap())
    }

    #[test]
    fn a_text_saved_meanwhile_is_changed_and_not_replaced() {
        let (result, tries, saved) = add_while_saved(2);
        assert!(matches!(result, WriteResult::Written { .. }));
        assert_eq!((tries, saved.as_str()), (3, "start theirs theirs mine"));
    }

    #[test]
    fn the_last_word_is_asked_for_when_all_else_is_done() {
        let root = tempfile::tempdir().unwrap();
        let note = root.path().join("n.md");
        fs::write(&note, "start").unwrap();
        let names = || fs::read_dir(root.path()).unwrap().count();
        let change = |may_save: &dyn Fn() -> Result<(), String>| {
            let to_error = |error: NotesmithError| error.to_string();
            let change = |text: &str| Ok(format!("{text} mine"));
            change_note_if(root.path(), &"n.md".into(), to_error, change, may_save)
        };
        let refused = change(&|| {
            // The new text is there under its hidden name.
            assert_eq!(names(), 2);
            Err("no".to_string())
        });
        assert_eq!(refused.unwrap_err(), "no");
        assert_eq!(names(), 1);
        assert_eq!(fs::read_to_string(&note).unwrap(), "start");
        assert!(matches!(
            change(&|| Ok(())),
            Ok(WriteResult::Written { .. })
        ));
        assert_eq!(fs::read_to_string(&note).unwrap(), "start mine");
    }

    #[test]
    fn a_note_that_is_saved_each_time_is_left_as_it_is() {
        let (result, tries, saved) = add_while_saved(usize::MAX);
        assert!(matches!(result, WriteResult::Conflict { .. }));
        assert_eq!(tries, MAX_TRIES);
        assert_eq!(saved, format!("start{}", " theirs".repeat(MAX_TRIES)));
    }
}
