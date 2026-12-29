//! Changes the status of a task that somebody has seen on the page of its note.

use notesmith_ofm::parse;
use serde::Deserialize;
use std::ops::Range;

use crate::syntax::{is_mark, mark_of};

/// Which task of a note is meant, by what [`extract`](crate::syntax::extract) said of it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TaskPlace {
    /// Where the character in its box starts, in bytes of the file.
    pub mark: usize,
    /// Of its line.
    pub hash: String,
    /// How many tasks have a line like it.
    pub alike: usize,
    /// Of the whole file. Without it, two sections with equal tasks that change places would look the same.
    pub note_hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotToggled {
    #[error("the note has changed since its page was made")]
    Changed,
    #[error("{0:?} cannot be in the box of a task")]
    NotInBox(char),
}

/// The note with another character in the box of this task, and nothing else changed.
///
/// Fails if this is not the text that the place was read from, letter by letter.
pub fn toggle_at(note: &str, task: &TaskPlace, status: char) -> Result<String, NotToggled> {
    if blake3::hash(note.as_bytes()).to_hex().as_str() != task.note_hash {
        return Err(NotToggled::Changed);
    }
    let tree = parse(note).map_err(|_| NotToggled::Changed)?;
    let mark = mark_of(&tree, task.mark, &task.hash, task.alike).ok_or(NotToggled::Changed)?;
    drop(tree);
    // As for a task that is named by its hash alone.
    let status = if status == 'X' { 'x' } else { status };
    replace_mark(note, mark, status).ok_or(NotToggled::NotInBox(status))
}

/// The note with another character in this box. None if it would be no task with that, as with a line ending or an emoji.
pub fn replace_mark(note: &str, mark: Range<usize>, status: char) -> Option<String> {
    let mut changed = note.to_string();
    let start = mark.start;
    changed.replace_range(mark, status.encode_utf8(&mut [0; 4]));
    let is_task = parse(&changed).is_ok_and(|tree| is_mark(&tree, start));
    is_task.then_some(changed)
}

#[cfg(test)]
mod tests {
    use notesmith_core::TaskStatusMap;

    use super::*;
    use crate::syntax::extract;

    fn places(note: &str) -> Vec<TaskPlace> {
        let found = extract(&parse(note).unwrap(), &TaskStatusMap::default());
        let tasks = found.tasks.into_iter();
        tasks
            .map(|it| TaskPlace {
                mark: it.mark.start,
                hash: it.task.content_hash.unwrap(),
                alike: it.alike,
                note_hash: blake3::hash(note.as_bytes()).to_hex().to_string(),
            })
            .collect()
    }

    const NOTE: &str = "---\nupdated: long ago\n---\n- [ ] a  \r\n* [/] ü\r\n1. [x] - [ ] two\n\n> [!todo]\n> + [-] c\n\ntext[^1]\n\n[^1]: - [?] d\n\n```\n- [ ] no\n```\n";

    #[test]
    fn each_kind_of_task_changes_by_one_character() {
        let places = places(NOTE);
        assert_eq!(places.len(), 6);
        for place in &places {
            for status in ['x', ' ', '!', 'ß', ']', '\t'] {
                let changed = toggle_at(NOTE, place, status).unwrap();
                let (before, after) = NOTE.split_at(place.mark);
                assert_eq!(changed, format!("{before}{status}{}", &after[1..]));
            }
            let changed = toggle_at(NOTE, place, 'X');
            assert_eq!(changed, toggle_at(NOTE, place, 'x'));
        }
    }

    #[test]
    fn what_cannot_be_in_a_box_is_refused() {
        for place in places(NOTE) {
            for status in ['\n', '\r', '😀'] {
                let refused = toggle_at(NOTE, &place, status);
                assert_eq!(refused, Err(NotToggled::NotInBox(status)));
            }
        }
    }

    #[test]
    fn a_note_that_is_another_one_is_refused() {
        let note = "# A\n\n- [ ] pay\n\n# B\n\n- [ ] pay\n";
        let place = &places(note)[0];
        for other in [
            // The two sections have changed places. The line, the place and the number of twins are the same.
            "# B\n\n- [ ] pay\n\n# A\n\n- [ ] pay\n",
            "# A\n\n- [ ] pay\n\n# B\n\n- [ ] pay\n\n",
            "# A\n\n- [ ] pay\n\n# B\n\n- [x] pay\n",
            "# A\n\n",
            "",
        ] {
            assert_eq!(toggle_at(other, place, 'x'), Err(NotToggled::Changed));
        }
    }

    /// Whoever asks can send any numbers, also with the right hash of the file.
    #[test]
    fn a_place_without_this_task_is_refused() {
        let place = places(NOTE).remove(1);
        let wrong = |change: fn(&mut TaskPlace)| {
            let mut wrong = place.clone();
            change(&mut wrong);
            wrong
        };
        for wrong in [
            wrong(|it| it.mark += 1),
            wrong(|it| it.mark = 0),
            // In the block of code.
            wrong(|it| it.mark = NOTE.find("[ ] no").unwrap() + 1),
            // In the middle of `ü`.
            wrong(|it| it.mark = NOTE.find('ü').unwrap() + 1),
            wrong(|it| it.mark = usize::MAX),
            wrong(|it| it.alike = 2),
            wrong(|it| it.alike = 0),
            wrong(|it| it.hash = String::new()),
        ] {
            assert_eq!(toggle_at(NOTE, &wrong, 'x'), Err(NotToggled::Changed));
        }
    }

    /// The place is asked for again, with the text that is about to be replaced.
    #[test]
    fn a_note_that_is_saved_meanwhile_keeps_what_was_saved() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("n.md");
        let (note, other) = ("- [ ] a\n- [ ] b\n", "- [ ] b\n- [ ] a\n");
        std::fs::write(&file, note).unwrap();
        let place = &places(note)[0];
        let mut tries = 0;
        let changed = crate::change_note(
            &crate::NativeVaultEngine,
            root.path(),
            &"n.md".into(),
            |error| panic!("{error}"),
            |note| {
                tries += 1;
                let changed = toggle_at(note, place, 'x');
                std::fs::write(&file, other).unwrap();
                changed
            },
        );
        assert_eq!(changed.err(), Some(NotToggled::Changed));
        assert_eq!(tries, 2);
        assert_eq!(std::fs::read_to_string(file).unwrap(), other);
    }
}
