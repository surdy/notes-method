//! Links that follow a note which gets another name or place.
//!
//! Only the bytes that name the file are changed. What a link led to before is what it leads to afterwards.

use crate::engine::notes_and_files;
use crate::frontmatter::extract_frontmatter;
use crate::temp_file::{TempFile, lock_changes};
use notesmith_core::is_markdown_file_name;
use notesmith_ofm::metadata::{self, link_places_in_property};
use notesmith_ofm::properties::{Data, Value};
use notesmith_ofm::{Files, LinkPlace, NoFiles, Resolver, link_places, normal_path, parse};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::{fs, io};
use tracing::warn;

/// The files of a vault before and after one of them, or a folder, has moved.
pub struct Move {
    before: Files,
    after: Files,
    /// Of each file that moves.
    moved: BTreeMap<String, String>,
    came_from: BTreeMap<String, String>,
    /// A part of each old and new name, one of which is in each note that has to change. `None` if that is not known.
    parts: Option<BTreeSet<String>>,
}

/// With more it is as fast to parse each note.
const MOST_PARTS: usize = 20;

impl Move {
    /// `paths` are those of all files now, in the vault and with `/`, and `came_from` has the old one of a file that moved.
    pub fn new(paths: &[String], came_from: impl Fn(&str) -> Option<String>) -> Self {
        let files: Vec<_> = paths.iter().map(|now| (now, came_from(now))).collect();
        let before = files.iter().map(|(now, from)| from.as_ref().unwrap_or(now));
        // Two files can have names that only the disk tells apart. Links lead to the one written in the normal form, or else to the
        // first by the alphabet, as the index says. If the other one moves, they stay.
        let mut linked = BTreeMap::new();
        for (now, from) in &files {
            let old = from.as_ref().unwrap_or(*now);
            let normal = normal_path(old);
            let order = (normal != *old, old, *now);
            let first = linked.entry(normal).or_insert(order);
            *first = order.min(*first);
        }
        let changed = files
            .iter()
            .filter_map(|(now, from)| Some([from.as_ref()?, *now]));
        let parts = changed.flatten().map(|path| part_of_name(path));
        let parts: Option<BTreeSet<_>> = parts.take(2 * MOST_PARTS + 1).collect();
        let moved = linked.into_iter().filter(|(_, (_, old, now))| old != now);
        let moved = moved.map(|(normal, (_, _, now))| (normal, normal_path(now)));
        let came_from = files
            .iter()
            .filter_map(|(now, from)| Some((normal_path(now), normal_path(from.as_ref()?))));
        Self {
            before: Files::new(before.map(String::as_str)),
            after: Files::new(paths.iter().map(String::as_str)),
            came_from: came_from.collect(),
            moved: moved.collect(),
            parts: parts.filter(|it| it.len() <= MOST_PARTS),
        }
    }

    fn now<'a>(&'a self, path: &'a str) -> &'a str {
        self.moved.get(path).map_or(path, String::as_str)
    }

    /// Whether to parse the note, which takes much longer than this. A link in a note that did not move can only change if it has an old or a
    /// new name.
    fn can_change(&self, path: &str, content: &str) -> bool {
        // Each link has one of them, also one whose bracket is an entity's: that is no link.
        content.contains('[')
            && (self.came_from.contains_key(path)
                || can_hide_letters(content)
                || self.parts.as_ref().is_none_or(|parts| {
                    let content = content.to_ascii_lowercase();
                    parts.iter().any(|part| content.contains(part))
                }))
    }

    /// The note with its links as they have to be, and how many of them changed. `path` is where the note is now. An error says why
    /// nothing may be changed in it.
    pub fn rewrite(&self, path: &str, content: &str) -> Result<(String, usize), String> {
        let path = normal_path(path);
        if !self.can_change(&path, content) {
            return Ok((content.to_string(), 0));
        }
        let note = Note {
            files: self,
            before: self.came_from.get(&path).unwrap_or(&path),
            after: &path,
        };
        let old = Links::of(content)?;
        let mut edits = Vec::new();
        for place in &old.in_body {
            if let Some(name) = note.new_name(place)? {
                edits.push((place.range.clone(), written(place, &name, content)));
            }
        }
        let mut wanted = Vec::with_capacity(old.values.len());
        for value in &old.values {
            let Told::Text(text) = &value.told else {
                wanted.push(value.told.clone());
                continue;
            };
            let mut in_text = Vec::new();
            for place in link_places_in_property(text).map_err(|it| it.to_string())? {
                if let Some(name) = note.new_name(&place)? {
                    in_text.push((place.range.clone(), written(&place, &name, text)));
                }
            }
            wanted.push(Told::Text(replaced(text, &in_text)));
            for (range, name) in &in_text {
                // An alias `*a` has the text of its anchor, which is changed there.
                let raw = &content[value.span.clone()];
                if raw.starts_with('*') {
                    continue;
                }
                let at = place_in_raw(raw, text, range.clone())
                    .ok_or("a link in its properties is written in a way that cannot be changed")?;
                let at = value.span.start + at.start..value.span.start + at.end;
                edits.push((at, quoted(raw, name)));
            }
        }
        if edits.is_empty() {
            return Ok((content.to_string(), 0));
        }
        edits.sort_by_key(|(range, _)| range.start);
        // Two aliases of one anchor give the same edit.
        edits.dedup();
        let new = replaced(content, &edits);
        note.check(&old, &wanted, &new)?;
        Ok((new, edits.len()))
    }
}

/// The longest row of letters from `a` to `z` and digits in the name of a file. A link has those as they are, in small letters or capitals,
/// unless the note [can hide them](can_hide_letters).
fn part_of_name(path: &str) -> Option<String> {
    let path = normal_path(path).to_ascii_lowercase();
    let name = last(&path);
    let name = name.strip_suffix(".md").unwrap_or(name);
    let parts = name.split(|it: char| !it.is_ascii_alphanumeric());
    parts
        .max_by_key(|it| it.len())
        .filter(|it| !it.is_empty())
        .map(str::to_string)
}

/// Whether a letter or digit may be written in another way: as `%41` in an address, `&#65;` or `&fjlig;` in Markdown, `"\u0041"` or over the
/// end of a line in a property, or as one of the two signs that are `k` and `i` in small letters.
fn can_hide_letters(content: &str) -> bool {
    let is_code = |(at, sign): (usize, &str)| {
        let mut next = content[at + sign.len()..].chars();
        match (sign, next.next()) {
            ("\\", Some(it)) => matches!(it, 'u' | 'U' | 'x' | '\n' | '\r'),
            ("%", Some('3'..='7')) => next.next().is_some_and(|it| it.is_ascii_hexdigit()),
            _ => false,
        }
    };
    content.contains(['\u{212a}', '\u{130}'])
        || content.contains("&#")
        || content.contains("&fjlig;")
        || content.match_indices('\\').any(is_code)
        || content.match_indices('%').any(is_code)
}

/// How often to rewrite a note that is saved again each time.
const MAX_TRIES: usize = 5;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UpdatedLinks {
    /// The paths in the vault of the notes that were written.
    pub notes: Vec<String>,
    pub links: usize,
    /// The paths in the vault of the notes that may still have links to the old name, and of
    /// folders that could not be looked into. Those end in `/`.
    pub not_updated: Vec<String>,
}

/// Updates the links of all notes after files or folders moved. `moved` has their paths in the vault, from where and to where, and for a
/// file the first that fits counts. Each note is written as a whole, and only if nobody saved it meanwhile. One that cannot be updated
/// does not keep the others from it, and is named in the result. It is an error if the vault folder itself cannot be read.
pub fn update_links(vault_root: &Path, moved: &[(&str, &str)]) -> io::Result<UpdatedLinks> {
    let mut result = UpdatedLinks::default();
    // A vault whose folder is gone must not look like an empty one.
    fs::read_dir(vault_root)?;
    let found = notes_and_files(vault_root);
    result.not_updated = (found.unreadable.into_iter())
        .map(|path| {
            let is_folder = vault_root.join(&path).is_dir();
            path + if is_folder { "/" } else { "" }
        })
        .collect();
    let mut notes = found.found;
    for (_, to) in moved {
        // Whoever moves one again meanwhile updates the links once more.
        let file = vault_root.join(to);
        let is_note = is_markdown_file_name(&file) && !file.is_dir();
        if is_note && !notes.iter().any(|(path, _)| path == to) {
            notes.push((to.to_string(), file));
        }
    }
    notes.sort();
    let paths = notes.iter().map(|(path, _)| path.clone());
    let paths: Vec<_> = paths.chain(found.others).collect();
    let came_from = |path: &str| {
        moved.iter().find_map(|(from, to)| {
            let below = path.strip_prefix(to)?;
            (below.is_empty() || below.starts_with('/')).then(|| format!("{from}{below}"))
        })
    };
    let files = Move::new(&paths, came_from);
    let real_root = fs::canonicalize(vault_root)?;
    // By a link on the disk, a note can be there twice. It is changed where it is.
    let is_elsewhere_too = |file: &Path| {
        let real = fs::canonicalize(file).ok();
        let path = real.and_then(|it| Some(it.strip_prefix(&real_root).ok()?.to_path_buf()));
        path.is_some_and(|it| notes.iter().any(|(path, _)| Path::new(path) == it))
    };
    for (path, file) in &notes {
        if is_link_on_disk(file) && is_elsewhere_too(file) {
            continue;
        }
        let updated = fs::read_to_string(file).and_then(|content| {
            rewrite_note(file, content, |content| files.rewrite(path, content))
        });
        match updated {
            Ok(0) => {}
            Ok(count) => {
                result.notes.push(path.clone());
                result.links += count;
            }
            // Deleted or moved meanwhile.
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                warn!(path, error = %err, "links in this note were not updated");
                result.not_updated.push(path.clone());
            }
        }
    }
    Ok(result)
}

fn is_link_on_disk(file: &Path) -> bool {
    fs::symlink_metadata(file).is_ok_and(|it| it.is_symlink())
}

/// Replace a note, which had the text `content`, by what `rewrite` makes of it, and return how
/// many links that changed. If somebody saved the note meanwhile, their text is rewritten.
fn rewrite_note(
    path: &Path,
    mut content: String,
    mut rewrite: impl FnMut(&str) -> Result<(String, usize), String>,
) -> io::Result<usize> {
    for _ in 0..MAX_TRIES {
        let (new_content, count) = rewrite(&content).map_err(io::Error::other)?;
        if count == 0 {
            return Ok(0);
        }
        // The new file would take the place of the link, and the other one is not in the vault.
        if is_link_on_disk(path) {
            return Err(io::Error::other("it is a link to a file elsewhere"));
        }
        // A note marked as read-only is not for us to change unasked.
        if fs::metadata(path)?.permissions().readonly() {
            return Err(io::Error::other("it is read-only"));
        }
        let temp = TempFile::write(path, new_content.as_bytes())?;
        let _lock = lock_changes(path);
        let current = fs::read_to_string(path)?;
        if current == content {
            temp.replace(path)?;
            return Ok(count);
        }
        content = current;
    }
    Err(io::Error::other("it was saved again each time"))
}

struct Note<'a> {
    files: &'a Move,
    before: &'a str,
    after: &'a str,
}

impl Note<'_> {
    /// Where the link has to lead, if it led to a file.
    fn wanted(&self, file: &str) -> Option<String> {
        let target = self.files.before.file(self.before, file)?;
        Some(self.files.now(&target).to_string())
    }

    /// What the link has to say, if that is something else than it does.
    fn new_name(&self, place: &LinkPlace) -> Result<Option<String>, String> {
        let file = &place.file;
        let Some(old) = self.files.before.file(self.before, file) else {
            return Ok(None);
        };
        let wanted = self.files.now(&old);
        let leads = |link: &str| self.files.after.file(self.after, link).as_deref() == Some(wanted);
        if last(&old) == last(wanted) && leads(file) {
            return Ok(None);
        }
        let has_ending = file.to_lowercase().ends_with(".md") || !wanted.ends_with(".md");
        let as_written = |path: &str| {
            let short = path.strip_suffix(".md").filter(|_| !has_ending);
            short.unwrap_or(path).to_string()
        };
        // The folder stays as the author wrote it.
        let folder = &file[..file.len() - last(file).len()];
        let names = [
            format!("{folder}{}", as_written(last(wanted))),
            as_written(wanted),
            wanted.to_string(),
        ];
        let name = names.into_iter().find(|name| leads(name));
        let name = name.ok_or("a link in it cannot say where it leads now")?;
        Ok(Some(name).filter(|name| name != file))
    }

    /// Reads the new text again: it has to have the same links, and each leads where it should. All else in the properties is the same.
    fn check(&self, old: &Links, wanted: &[Told], new: &str) -> Result<(), String> {
        let new = Links::of(new)?;
        let leads = |old: &LinkPlace, new: &LinkPlace| {
            let wanted = self.wanted(&old.file);
            wanted.is_none_or(|it| self.files.after.file(self.after, &new.file) == Some(it))
        };
        let is_right = old.in_body.len() == new.in_body.len()
            && old
                .in_body
                .iter()
                .zip(&new.in_body)
                .all(|(old, new)| leads(old, new))
            && new.values.iter().map(|it| &it.told).eq(wanted);
        is_right
            .then_some(())
            .ok_or_else(|| "with the new name its links would be read in another way".to_string())
    }
}

struct Links {
    in_body: Vec<LinkPlace>,
    values: Vec<Found>,
}

/// A part of the properties.
struct Found {
    /// In bytes of the note.
    span: std::ops::Range<usize>,
    told: Told,
}

#[derive(Clone, Debug, PartialEq)]
enum Told {
    Text(String),
    /// Also a key.
    Other(String),
}

impl Links {
    fn of(content: &str) -> Result<Self, String> {
        let refused = |it: notesmith_ofm::Refusal| it.to_string();
        let tree = parse(content).map_err(refused)?;
        let mut links = Self {
            in_body: link_places(&tree).map_err(refused)?,
            values: Vec::new(),
        };
        let (_, body) = extract_frontmatter(content);
        let top = &content[..content.len() - body.len()];
        // By itself, so that a long note does not take its properties twice.
        let tree = parse(top).map_err(refused)?;
        let found = metadata::extract(&tree, "", &NoFiles).map_err(refused)?;
        if let Some(Ok(properties)) = found.frontmatter.map(|it| it.properties) {
            for (key, value) in properties.iter() {
                links.add_key(key);
                links.add(value);
            }
        }
        Ok(links)
    }

    fn add_key(&mut self, key: Value) {
        let told = Told::Other(format!("key {:?}", key.text()));
        self.values.push(Found {
            span: key.span(),
            told,
        });
    }

    /// It calls itself, but the parser lets no value be deeper than 512.
    fn add(&mut self, value: Value) {
        let other = match value.data() {
            Data::Text(text) => {
                let told = Told::Text(text.to_string());
                return self.values.push(Found {
                    span: value.span(),
                    told,
                });
            }
            Data::List(items) => {
                self.values.push(Found {
                    span: value.span(),
                    told: Told::Other(format!("list {}", items.len())),
                });
                return items.for_each(|it| self.add(it));
            }
            Data::Mapping(entries) => {
                self.values.push(Found {
                    span: value.span(),
                    told: Told::Other(format!("mapping {}", entries.len())),
                });
                return entries.for_each(|(key, value)| {
                    self.add_key(key);
                    self.add(value);
                });
            }
            other => format!("{other:?}"),
        };
        self.values.push(Found {
            span: value.span(),
            told: Told::Other(other),
        });
    }
}

fn last(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn replaced(text: &str, edits: &[(std::ops::Range<usize>, String)]) -> String {
    let mut new = String::with_capacity(text.len());
    let mut at = 0;
    for (range, name) in edits {
        new.push_str(&text[at..range.start]);
        new.push_str(name);
        at = range.end;
    }
    new + &text[at..]
}

/// The name in the form of the link. `text` is what the place is in.
fn written(place: &LinkPlace, name: &str, text: &str) -> String {
    if !place.is_address {
        return name.to_string();
    }
    // An encoded folder stays as it is, if it is the same one.
    let old = &text[place.range.clone()];
    let folder = &old[..old.len() - last(old).len()];
    let is_same_folder = place.file.len() - last(&place.file).len()
        == name.len() - last(name).len()
        && place.file[..place.file.len() - last(&place.file).len()]
            == name[..name.len() - last(name).len()];
    let is_in_brackets = text[..place.range.start].ends_with('<');
    if is_same_folder {
        format!("{folder}{}", encoded(last(name), is_in_brackets))
    } else {
        encoded(name, is_in_brackets)
    }
}

/// As Obsidian writes it, `A%20(b)%20&%20c`, and what else would end the address or mean something else in it.
fn encoded(name: &str, is_in_brackets: bool) -> String {
    let mut open = 0i32;
    let is_balanced = name.chars().all(|it| {
        open += i32::from(it == '(') - i32::from(it == ')');
        open >= 0
    }) && open == 0;
    let mut all = String::new();
    let mut is_entity = false;
    for (at, character) in name.char_indices() {
        // `&amp;` would be a `&`, and `%26` stays as it is in an address. So the letter behind it is written in the other way.
        let is_in_entity = std::mem::replace(
            &mut is_entity,
            character == '&' && starts_with_entity(&name[at..]),
        );
        let is_plain = !is_in_entity
            && match character {
                ' ' => is_in_brackets,
                '(' | ')' => is_in_brackets || is_balanced,
                '%' | '<' | '>' | '\\' | '"' | '`' => false,
                other => !other.is_control() && !other.is_whitespace(),
            };
        if is_plain {
            all.push(character);
        } else {
            for byte in character.encode_utf8(&mut [0; 4]).bytes() {
                all.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    all
}

fn starts_with_entity(text: &str) -> bool {
    let end = text[1..].find(|it: char| !it.is_ascii_alphanumeric() && it != '#');
    end.is_some_and(|end| end > 0 && text[1 + end..].starts_with(';'))
}

/// Where this part of a property's text is in what the note has for it, with its quotes and escapes. `None` if it has other escapes
/// than [`quoted`] writes.
fn place_in_raw(
    raw: &str,
    text: &str,
    range: std::ops::Range<usize>,
) -> Option<std::ops::Range<usize>> {
    let part = &text[range.clone()];
    let as_written = quoted(raw, part);
    let in_raw: Vec<_> = raw.match_indices(&as_written).map(|(at, _)| at).collect();
    let mut in_text = text.match_indices(part).map(|(at, _)| at);
    let number = in_text.position(|at| at == range.start)?;
    let count = text.match_indices(part).count();
    (in_raw.len() == count).then(|| in_raw[number]..in_raw[number] + as_written.len())
}

fn quoted(raw: &str, name: &str) -> String {
    match raw.chars().next() {
        Some('\'') => name.replace('\'', "''"),
        Some('"') => name.replace('\\', "\\\\").replace('"', "\\\""),
        _ => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With `old.md` as `new.md`.
    fn renamed(content: &str) -> Result<(String, usize), String> {
        let came_from = |path: &str| (path == "new.md").then(|| "old.md".to_string());
        Move::new(&["n.md".to_string(), "new.md".to_string()], came_from).rewrite("n.md", content)
    }

    /// The two names are the same but for the disk.
    #[test]
    fn links_follow_the_note_they_lead_to() {
        let (one, two) = ("B\u{fc}cher", "Bu\u{308}cher");
        for (from, other, expected) in [(one, two, "[[new]]"), (two, one, "[[B\u{fc}cher]]")] {
            let from = format!("{from}.md");
            let paths = [
                "n.md".to_string(),
                "new.md".to_string(),
                format!("{other}.md"),
            ];
            let files = Move::new(&paths, |path| (path == "new.md").then(|| from.clone()));
            let (text, _) = files.rewrite("n.md", "[[B\u{fc}cher]]").unwrap();
            assert_eq!(text, expected, "{from:?}");
        }
    }

    #[test]
    fn integration_rewrites_files_in_vault() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("a.md"), "see [[Foo]] and [[Foo|x]]").unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/b.md"), "embed ![[Foo#h]]").unwrap();
        std::fs::write(root.join("c.md"), "no link here").unwrap();
        std::fs::create_dir_all(root.join(".notesmith")).unwrap();
        std::fs::write(root.join(".notesmith/skip.md"), "[[Foo]]").unwrap();

        let result = update_links(root, &[("Foo.md", "Bar.md")]).expect("rewrite");
        assert_eq!(result.notes.len(), 2);
        assert_eq!(result.links, 3);

        assert_eq!(
            std::fs::read_to_string(root.join("a.md")).unwrap(),
            "see [[Bar]] and [[Bar|x]]"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("sub/b.md")).unwrap(),
            "embed ![[Bar#h]]"
        );
        // Skipped dir untouched.
        assert_eq!(
            std::fs::read_to_string(root.join(".notesmith/skip.md")).unwrap(),
            "[[Foo]]"
        );
    }

    #[test]
    fn integration_skips_unreadable_files_gracefully() {
        // A directory ending in .md still exists on some platforms; we just
        // verify malformed/unreadable content doesn't abort the walk.
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("good.md"), "[[Foo]]").unwrap();
        // Write invalid UTF-8 bytes to a .md file — read_to_string will fail
        // and we expect the file to be skipped without aborting.
        std::fs::write(root.join("bad.md"), [0xFFu8, 0xFE, 0xFD]).unwrap();

        let result = update_links(root, &[("Foo.md", "Bar.md")]).expect("rewrite");
        assert_eq!(result.notes.len(), 1);
        assert_eq!(result.links, 1);
        assert_eq!(
            std::fs::read_to_string(root.join("good.md")).unwrap(),
            "[[Bar]]"
        );
    }

    #[test]
    fn a_text_saved_meanwhile_is_kept_and_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("n.md");
        let rewrite = |content: &str| renamed(content);
        fs::write(&note, "[[old]] [[old]] saved meanwhile").unwrap();
        let count = rewrite_note(&note, "[[old]] as read".to_string(), rewrite).unwrap();
        assert_eq!(count, 2);
        let saved = fs::read_to_string(&note).unwrap();
        assert_eq!(saved, "[[new]] [[new]] saved meanwhile");

        fs::write(&note, "no link any more").unwrap();
        let count = rewrite_note(&note, "[[old]] as read".to_string(), rewrite).unwrap();
        assert_eq!(count, 0);
        assert_eq!(fs::read_to_string(&note).unwrap(), "no link any more");
    }

    #[test]
    fn a_note_that_is_saved_again_each_time_is_left_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("n.md");
        let mut saves = 0;
        let result = rewrite_note(&note, "[[old]]".to_string(), |content| {
            saves += 1;
            fs::write(&note, format!("[[old]] save {saves}")).unwrap();
            renamed(content)
        });
        result.unwrap_err();
        assert_eq!(saves, MAX_TRIES);
        let last = format!("[[old]] save {MAX_TRIES}");
        assert_eq!(fs::read_to_string(&note).unwrap(), last);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// In a folder that takes no new files, a note cannot be replaced.
    #[cfg(unix)]
    #[test]
    fn says_which_notes_still_have_old_links() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("closed");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.md"), "[[Foo]]").unwrap();
        fs::write(folder.join("b.md"), "no link").unwrap();
        fs::write(root.path().join("c.md"), "[[Foo]]").unwrap();
        let allow = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
        allow(0o555);
        let is_root = fs::write(folder.join("probe"), "").is_ok();
        let result = update_links(root.path(), &[("Foo.md", "Bar.md")]).unwrap();
        allow(0o755);
        if !is_root {
            assert_eq!(result.not_updated, ["closed/a.md"]);
            assert_eq!(result.notes.len(), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_note_is_left_alone_and_others_keep_their_mode() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let notes = [
            ("read-only.md", "[[Foo]]", 0o444),
            ("read-only-no-link.md", "text", 0o444),
            ("private.md", "[[Foo]]", 0o600),
            ("shared.md", "[[Foo]]", 0o666),
        ];
        for (name, text, mode) in notes {
            fs::write(root.path().join(name), text).unwrap();
            fs::set_permissions(root.path().join(name), fs::Permissions::from_mode(mode)).unwrap();
        }
        let result = update_links(root.path(), &[("Foo.md", "Bar.md")]).unwrap();
        assert_eq!(result.not_updated, ["read-only.md"]);
        assert_eq!(result.notes.len(), 2);
        for (name, _, mode) in notes {
            let file = fs::metadata(root.path().join(name)).unwrap();
            assert_eq!(file.permissions().mode() & 0o777, mode, "{name}");
        }
        let left = fs::read_to_string(root.path().join("read-only.md")).unwrap();
        assert_eq!(left, "[[Foo]]");
    }

    #[test]
    fn a_note_that_is_not_utf_8_may_still_have_old_links() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("latin.md"), b"caf\xe9 [[Foo]]").unwrap();
        fs::write(root.path().join("ok.md"), "[[Foo]]").unwrap();
        let result = update_links(root.path(), &[("Foo.md", "Bar.md")]).unwrap();
        assert_eq!(result.not_updated, ["latin.md"]);
        assert_eq!(result.notes.len(), 1);
    }

    #[test]
    fn a_note_deleted_meanwhile_does_not_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("n.md");
        fs::write(&note, "[[old]]").unwrap();
        let result = rewrite_note(&note, "[[old]]".to_string(), |content| {
            fs::remove_file(&note).unwrap();
            renamed(content)
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// The index has such notes too. The file that a link on the disk leads to is never replaced, and the link stays one.
    #[cfg(unix)]
    #[test]
    fn links_on_the_disk_stay() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let (root, outside) = (dir.path().join("vault"), dir.path().join("outside.md"));
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(&outside, "[[Foo]]").unwrap();
        fs::write(root.join("sub/z.md"), "[[Foo]] [[Bar]]").unwrap();
        symlink("sub/z.md", root.join("a.md")).unwrap();
        symlink(&outside, root.join("b.md")).unwrap();
        // It already has the new name.
        symlink(&outside, root.join("sub/Bar.md")).unwrap();
        fs::write(root.join("Bar.md"), "").unwrap();

        let result = update_links(&root, &[("Foo.md", "Bar.md")]).unwrap();
        assert_eq!(result.notes, ["sub/z.md"]);
        assert_eq!(result.not_updated, ["b.md", "sub/Bar.md"]);
        let text = fs::read_to_string(root.join("a.md")).unwrap();
        assert_eq!(text, "[[Bar]] [[sub/Bar]]");
        assert!(is_link_on_disk(&root.join("a.md")) && is_link_on_disk(&root.join("b.md")));
        assert_eq!(fs::read_to_string(&outside).unwrap(), "[[Foo]]");
    }

    /// Neither the notes nor the folders of a vault that is gone or closed.
    #[test]
    fn a_vault_that_cannot_be_read_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        update_links(&root.path().join("gone"), &[("Foo.md", "Bar.md")]).unwrap_err();
    }

    #[cfg(unix)]
    #[test]
    fn says_what_could_not_be_read() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let (note, folder) = (root.path().join("a.md"), root.path().join("closed"));
        fs::create_dir(&folder).unwrap();
        fs::write(&note, "[[Foo]]").unwrap();
        fs::write(folder.join("b.md"), "[[Foo]]").unwrap();
        let allow = |path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode));
        allow(&note, 0).unwrap();
        allow(&folder, 0).unwrap();
        let is_root = fs::read(&note).is_ok();
        let mut result = update_links(root.path(), &[("Foo.md", "Bar.md")]).unwrap();
        allow(&folder, 0o755).unwrap();
        if !is_root {
            result.not_updated.sort();
            assert_eq!(result.not_updated, ["a.md", "closed/"]);
        }
    }
}
