//! What changes in a note when its document does, and what stays because the user wrote it.
//!
//! - Properties that are not ours stay, byte for byte.
//! - Ours that say which document it is and when it was read always get the new value: `source_path`, `source_hash`, `source_mtime`,
//!   `ingested_at` and `text_hash`. Without them, the next pass would not know the document again.
//! - Each other one only if it looks like one of ours: a `title` that is also the heading of our text or the name of the file, a `status`
//!   that we use, a count that is a number, and a `reason` beside a status of ours that needs one. A property that the user has taken
//!   away does not come back. `source_type` never changes, as it goes with the name of the file.
//! - The text, if it is still the one that we wrote. `text_hash` says which one that was.

use notesmith_vault::{
    NotChangeable, change_properties, ends_with_line, extract_frontmatter, line_ending,
    parse_frontmatter_mapping,
};
use serde_yaml::{Mapping, Value};

use crate::{
    ItemOutcome, STATUS_FAILED, STATUS_INGESTED, STATUS_UNSUPPORTED, file_name, hash_bytes, stem,
};

/// What a pass found out about a raw file.
pub(crate) struct Document {
    pub title: String,
    pub source_type: String,
    pub source_path: String,
    pub source_hash: String,
    pub source_mtime: Option<String>,
    pub ingested_at: String,
    pub status: &'static str,
    /// The name of the property and the number, such as `page_count`.
    pub count: Option<(String, usize)>,
    /// Why there is no text.
    pub reason: Option<String>,
    pub body: String,
    pub outcome: ItemOutcome,
}

/// What [`update_note`] made of a note.
pub(crate) struct Changed {
    pub note: String,
    /// The text is the new one.
    pub has_new_text: bool,
    /// There is a new text, but this note keeps that of the user.
    pub keeps_text: bool,
}

/// The note with the new state of its document. It is the same as before if there is nothing new to say.
pub(crate) fn update_note(old: &str, document: &Document) -> Result<Changed, NotChangeable> {
    let before = properties_of(old);
    let (_, text) = extract_frontmatter(old);
    let top = &old[..old.len() - text.len()];
    let status = said(&before, "status");
    let is_error = |status| matches!(status, Some(STATUS_FAILED | STATUS_UNSUPPORTED));
    let has_own_status =
        before.contains_key("status") && status != Some(STATUS_INGESTED) && !is_error(status);
    let is_read = document.outcome == ItemOutcome::Ingested;

    if has_own_status && document.outcome == ItemOutcome::Failed {
        // Only the status could say that this has to be tried again. The old hash says it too.
        return Ok(Changed {
            note: old.to_string(),
            has_new_text: false,
            keeps_text: false,
        });
    }

    let new_text = text_of(document);
    let new_hash = hash_text(&new_text);
    let old_hash = said(&before, "text_hash");
    let is_ours = is_our_text(text, &before);
    // Without a status that says why, nobody would know where the text went.
    let has_new_text = is_ours && (is_read || !has_own_status);
    // The hash can be that of the new text: if only the file is another one, or if the user took this text over.
    let is_known = old_hash == Some(&new_hash) || hash_text(text) == new_hash;
    let keeps_text = is_read && !is_ours && !is_known;

    let change = |is_new: bool| {
        change_properties(top, |properties| {
            if let Some(title) = said(&before, "title") {
                let name = file_name(&document.source_path);
                let is_ours = is_heading(text, title) || title == name || title == stem(name);
                if has_new_text && is_ours {
                    properties.set("title", document.title.as_str());
                }
            }
            properties.set("source_hash", document.source_hash.as_str());
            if let Some(mtime) = &document.source_mtime {
                properties.set("source_mtime", mtime.as_str());
            }
            if is_new {
                properties.set("ingested_at", document.ingested_at.as_str());
            }
            if !has_own_status && (status.is_some() || !is_read) {
                properties.set("status", document.status);
            }
            if let Some((name, count)) = &document.count {
                match before.get(name.as_str()) {
                    Some(Value::Number(_)) => properties.set(name, *count as u64),
                    None if is_error(status) => properties.set(name, *count as u64),
                    _ => {}
                }
            } else if has_new_text {
                for name in ["page_count", "chapter_count"] {
                    if matches!(before.get(name), Some(Value::Number(_))) {
                        properties.remove(name);
                    }
                }
            }
            match &document.reason {
                Some(_) if has_own_status => {}
                Some(reason) if is_error(status) || !before.contains_key("reason") => {
                    properties.set("reason", reason.as_str());
                }
                None if is_error(status) => properties.remove("reason"),
                _ => {}
            }
            if has_new_text || is_read {
                properties.set("text_hash", new_hash.as_str());
            }
        })
    };
    let finish = |mut note: String| {
        if !has_new_text {
            return note + text;
        }
        if !ends_with_line(&note) {
            note.push('\n');
        }
        // An editor can have given all lines the other ending.
        match line_ending(top) {
            Some("\r\n") => note + &new_text.replace("\r\n", "\n").replace('\n', "\r\n"),
            _ => note + &new_text,
        }
    };

    let mut note = finish(change(false)?);
    // A file that cannot be read is tried in each pass. The time alone is no reason to save the note.
    if note != old {
        note = finish(change(true)?);
    }
    Ok(Changed {
        note,
        has_new_text,
        keeps_text,
    })
}

/// All that is below the properties in a new note.
pub(crate) fn text_of(document: &Document) -> String {
    let Document { title, body, .. } = document;
    let heading = format!("\n# {title}\n");
    match body.as_str() {
        "" => heading,
        _ if ends_with_line(body) => format!("{heading}\n{body}"),
        _ => format!("{heading}\n{body}\n"),
    }
}

/// The hash of a text, which is the same after an editor has changed the line endings or the end of the file.
pub(crate) fn hash_text(text: &str) -> String {
    hash_bytes(plain(text).as_bytes())
}

fn plain(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.trim_end_matches('\n').to_string()
}

fn is_heading(text: &str, title: &str) -> bool {
    let text = plain(text);
    let heading = plain(&format!("\n# {title}"));
    text.strip_prefix(&heading)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('\n'))
}

/// Whether nobody has changed the text that we wrote.
fn is_our_text(text: &str, properties: &Mapping) -> bool {
    if let Some(hash) = said(properties, "text_hash") {
        return hash_text(text) == hash;
    }
    // A note of an older version. Its text was in a document that is gone, except if there was none: then we wrote the heading only.
    // Of all others nobody can say whether the user has changed them.
    let name = file_name(said(properties, "source_path").unwrap_or_default());
    [name, stem(name)]
        .iter()
        .any(|title| !title.is_empty() && plain(text) == plain(&format!("\n# {title}")))
}

pub(crate) fn properties_of(note: &str) -> Mapping {
    let (yaml, _) = extract_frontmatter(note);
    yaml.and_then(|yaml| parse_frontmatter_mapping(&yaml))
        .unwrap_or_default()
}

/// The text that is the value of a property.
pub(crate) fn said<'a>(properties: &'a Mapping, name: &str) -> Option<&'a str> {
    properties.get(name)?.as_str()
}

/// A link to a note for a property, or only its path if a link cannot say it.
pub(crate) fn link_to(note_path: &str) -> String {
    let stem = note_path.strip_suffix(".md").unwrap_or(note_path);
    match stem.contains(['[', ']', '|', '#', '^']) {
        true => note_path.to_string(),
        false => format!("[[{stem}]]"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn document(title: &str, body: &str) -> Document {
        Document {
            title: title.to_string(),
            source_type: "pdf".to_string(),
            source_path: "raw/talk.pdf".to_string(),
            source_hash: "sha256:new".to_string(),
            source_mtime: None,
            ingested_at: "now".to_string(),
            status: STATUS_INGESTED,
            count: Some(("page_count".to_string(), 2)),
            reason: None,
            body: body.to_string(),
            outcome: ItemOutcome::Ingested,
        }
    }

    fn broken(outcome: ItemOutcome, status: &'static str) -> Document {
        Document {
            status,
            count: None,
            reason: Some("it is broken".to_string()),
            outcome,
            ..document("talk", "")
        }
    }

    /// A note with these properties and our text.
    fn note(properties: &str) -> String {
        let text = text_of(&document("Old", "one"));
        let hash = hash_text(&text);
        format!(
            "---\n{properties}source_hash: old\ningested_at: then\ntext_hash: {hash}\n---\n{text}"
        )
    }

    fn updated(old: &str, document: &Document) -> Changed {
        update_note(old, document).unwrap()
    }

    #[test]
    fn only_our_properties_change() {
        let own = "# mine\ntags: [a,  'b']   # why\n";
        let old = note(&format!(
            "title: Old\n{own}status: ingested\npage_count: 1\n"
        ));
        let found = updated(&old, &document("New", "two"));
        let text = "\n# New\n\ntwo\n";
        let hash = hash_text(text);
        assert_eq!(
            found.note,
            format!(
                "---\ntitle: New\n{own}status: ingested\npage_count: 2\nsource_hash: sha256:new\ningested_at: now\ntext_hash: {hash}\n---\n{text}"
            )
        );
        assert!(found.has_new_text && !found.keeps_text);
    }

    #[test]
    fn a_property_of_ours_that_the_user_has_changed_stays() {
        for own in [
            "title: My title\n",
            "title:\n",
            "status: reading # now\n",
            "status: 1\n",
            "page_count: many\n",
            "reason: I need it\n",
            // And one that is not there does not come.
            "",
        ] {
            let found = updated(&note(own), &document("New", "two")).note;
            assert!(
                found.starts_with(&format!("---\n{own}source_hash: ")),
                "{found}"
            );
            assert!(found.ends_with("\n# New\n\ntwo\n"), "{found}");
            let (yaml, _) = extract_frontmatter(&found);
            assert_eq!(yaml.unwrap().lines().count(), own.lines().count() + 3);
        }
    }

    #[test]
    fn a_text_of_the_user_stays() {
        let old = note("title: Old\nstatus: ingested\n") + "mine  \n\n";
        let found = updated(&old, &document("New", "two"));
        assert!(found.keeps_text && !found.has_new_text);
        assert!(found.note.ends_with("\n# Old\n\none\nmine  \n\n"));
        assert!(found.note.contains("title: Old\n"), "it goes with the text");
        assert!(found.note.contains("source_hash: sha256:new\n"));

        // The same text from another file is nothing new.
        let file = Document {
            source_hash: "sha256:newer".to_string(),
            ..document("New", "two")
        };
        let found = updated(&found.note, &file);
        assert!(!found.keeps_text && !found.has_new_text);

        // Who takes over the new text gets the next one in its place again.
        let (_, text) = extract_frontmatter(&found.note);
        let taken = found.note.replace(text, "\n# New\n\ntwo\n");
        let found = updated(&taken, &document("New", "three"));
        assert!(found.has_new_text && !found.keeps_text);
    }

    #[test]
    fn other_line_endings_and_dates_are_no_change_of_the_text() {
        let old = note("title: Old\nstatus: ingested\n");
        for changed in [
            old.replace('\n', "\r\n"),
            old.trim_end().to_string(),
            format!("{old}\n\n"),
            old.replacen("---\n", "---\ncreated: 2020-01-01 10:00\nupdated: x\n", 1),
        ] {
            let found = updated(&changed, &document("New", "two"));
            assert!(found.has_new_text, "{changed:?}");
            let lines = found.note.matches('\n').count();
            let windows = found.note.matches("\r\n").count();
            let wanted = if changed.contains('\r') { lines } else { 0 };
            assert_eq!(windows, wanted, "{:?}", found.note);
        }
    }

    #[test]
    fn a_note_without_a_hash_counts_as_changed_unless_it_is_empty() {
        let old = |text: &str| {
            format!(
                "---\nsource_path: raw/talk.pdf\nsource_hash: old\nstatus: failed\nreason: x\n---\n{text}"
            )
        };
        for text in ["\n# talk\n", "\n# talk.pdf\n", "\r\n# talk"] {
            let found = updated(&old(text), &document("New", "two"));
            assert!(found.has_new_text, "{text:?}");
            assert!(!found.note.contains("reason"), "{}", found.note);
            assert!(found.note.contains("page_count: 2\n"));
        }
        for text in ["\n# Other\n", "\n# talk\n\none\n", "\n# talk\nmine", ""] {
            let found = updated(&old(text), &document("New", "two"));
            assert!(found.keeps_text && !found.has_new_text, "{text:?}");
            assert!(found.note.ends_with(text));
        }
    }

    #[test]
    fn a_document_that_cannot_be_read_takes_no_text_of_the_user_away() {
        let failed = broken(ItemOutcome::Failed, STATUS_FAILED);
        let ours = note("title: Old\nstatus: ingested\npage_count: 1\n");
        let found = updated(&ours, &failed).note;
        assert!(found.ends_with("\n# talk\n"), "{found}");
        assert!(found.contains("reason: it is broken\n"), "{found}");
        assert!(!found.contains("page_count"), "{found}");

        let mine = ours.clone() + "mine\n";
        let found = updated(&mine, &failed);
        assert!(!found.keeps_text && !found.has_new_text);
        assert!(found.note.ends_with("one\nmine\n"));
        assert!(found.note.contains("status: failed\n"));
        // The next pass has nothing new to say, also later.
        let later = Document {
            ingested_at: "later".to_string(),
            ..broken(ItemOutcome::Failed, STATUS_FAILED)
        };
        assert_eq!(updated(&found.note, &later).note, found.note);

        // A status of the user cannot say that it failed.
        let own = note("title: Old\nstatus: reading\n");
        assert_eq!(updated(&own, &failed).note, own);
        let unsupported = broken(ItemOutcome::Unsupported, STATUS_UNSUPPORTED);
        let found = updated(&own, &unsupported).note;
        assert!(found.contains("status: reading\nsource_hash: sha256:new\n"));
        assert!(found.ends_with("\n# Old\n\none\n"), "{found}");
    }

    #[test]
    fn a_link_is_only_written_if_it_leads_there() {
        assert_eq!(link_to("ingested/a b.md"), "[[ingested/a b]]");
        for path in ["a#b.md", "a|b.md", "a[b.md", "a]b.md", "a^b.md"] {
            assert_eq!(link_to(path), path);
        }
    }
}
