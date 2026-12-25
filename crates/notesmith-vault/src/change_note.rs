use std::path::Path;

use notesmith_core::{NotesmithError, VaultEngine, VaultPath, WriteResult};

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
    mut change: impl FnMut(&str) -> Result<String, E>,
) -> Result<WriteResult, E> {
    let mut tries = 1;
    loop {
        let content = engine.read(root, path).map_err(&to_error)?;
        let hash = blake3::hash(content.as_bytes()).to_hex();
        let changed = change(&content)?;
        let result = engine
            .write(root, path, Some(hash.as_str()), &changed)
            .map_err(&to_error)?;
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
    use crate::NativeVaultEngine;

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
    fn a_note_that_is_saved_each_time_is_left_as_it_is() {
        let (result, tries, saved) = add_while_saved(usize::MAX);
        assert!(matches!(result, WriteResult::Conflict { .. }));
        assert_eq!(tries, MAX_TRIES);
        assert_eq!(saved, format!("start{}", " theirs".repeat(MAX_TRIES)));
    }
}
