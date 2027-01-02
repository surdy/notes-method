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
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::{fs, io};
use tracing::warn;

/// A file by its place in the list of a [`Move`].
type File = usize;

/// The files of a vault before and after one of them, or a folder, has moved.
pub struct Move {
    before: Names,
    after: Names,
    files: Vec<Moved>,
    by_path: HashMap<String, File>,
    /// The [parts](parts_of_name) of each old and new name, and of each title that another note has now. Each note that has to change has all
    /// those of one of them. `None` if that is not known.
    names: Option<BTreeSet<Vec<String>>>,
}

/// The path of a file in the vault, with `/`, before and after. `None` if it was not or is not there.
#[derive(Clone, Debug)]
pub struct Moved {
    pub from: Option<String>,
    pub to: Option<String>,
}

/// What a [`Move`] made of a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rewritten {
    pub text: String,
    /// How many links changed.
    pub links: usize,
    /// Why one still leads elsewhere than before, or nowhere.
    pub left: Option<&'static str>,
}

/// To which file a link leads.
struct Names {
    files: Files,
    /// By the paths as [`Files`] writes them. Two files can have names that only the disk tells apart. Links lead to the one written in
    /// this form, or else to the first by the alphabet, as the index says.
    by_normal: HashMap<String, File>,
    /// The note that counts for each title, as it is written and by [its key](key_of).
    by_title: HashMap<String, File>,
    by_title_key: HashMap<String, File>,
}

impl Names {
    /// `titles` has those that are in the notes.
    fn new<'p>(paths: impl Iterator<Item = Option<&'p str>>, titles: &HashMap<File, &str>) -> Self {
        let mut best: HashMap<String, (bool, &str, File)> = HashMap::new();
        let (mut by_title, mut by_title_key) = (HashMap::new(), HashMap::new());
        for (file, path) in paths.enumerate() {
            let Some(path) = path else { continue };
            let normal = normal_path(path);
            let order = (normal != path, path, file);
            let first = best.entry(normal).or_insert(order);
            *first = order.min(*first);
            if is_markdown_file_name(Path::new(path)) {
                // Without one the name of the file is the title. It counts for what [`Files`] does not see, in a folder such as `.a`.
                let stem = Path::new(path).file_stem().and_then(|it| it.to_str());
                let title = titles.get(&file).copied().or(stem).unwrap_or_default();
                let order = (title_order(title, title, path), file);
                let first = by_title_key.entry(key_of(title)).or_insert(order.clone());
                *first = first.clone().min(order.clone());
                let first = by_title.entry(normal_path(title)).or_insert(order.clone());
                *first = first.clone().min(order);
            }
        }
        let file = |(title, (_, file))| (title, file);
        Self {
            files: Files::new(best.keys().map(String::as_str)),
            by_normal: (best.into_iter())
                .map(|(normal, (_, _, file))| (normal, file))
                .collect(),
            by_title: by_title.into_iter().map(file).collect(),
            by_title_key: by_title_key.into_iter().map(file).collect(),
        }
    }

    /// By the name of the file, or by the title if no file has it.
    fn any(&self, note: &str, link: &str) -> Option<File> {
        self.file(note, link).or_else(|| {
            let same = self.by_title.get(&normal_path(link));
            same.or_else(|| self.by_title_key.get(&key_of(link)))
                .copied()
        })
    }

    fn file(&self, note: &str, link: &str) -> Option<File> {
        let path = self.files.file(note, link)?;
        self.by_normal.get(&path).copied()
    }
}

/// What is the same for all titles that a link does not tell apart.
fn key_of(title: &str) -> String {
    normal_path(title).to_lowercase()
}

/// The least of these is the note to which a link by title leads, if more have it: one that is written with the same capitals, and then the one
/// with the shortest path.
pub fn title_order(link: &str, title: &str, path: &str) -> impl Ord + Clone + use<> {
    let normal = normal_path(path);
    let length = normal.encode_utf16().count();
    let is_not_normal = normal != path;
    let is_other = normal_path(title) != normal_path(link);
    (is_other, length, normal, is_not_normal, path.to_string())
}

/// With more it is as fast to parse each note.
const MOST_NAMES: usize = 20;

const NO_NAME: &str = "a link in it cannot say where it leads now";
const BY_TITLE: &str = "a link in it by title leads to another note now";

impl Move {
    /// With all files. `titles` has the old path and the title of each note that has one in its properties.
    pub fn new(files: Vec<Moved>, titles: &[(String, String)]) -> Self {
        let by_old: HashMap<_, _> = (files.iter().enumerate())
            .filter_map(|(file, it)| Some((it.from.as_deref()?, file)))
            .collect();
        let titles: HashMap<_, _> = titles
            .iter()
            .filter_map(|(path, title)| Some((*by_old.get(path.as_str())?, title.as_str())))
            .collect();
        let before = Names::new(files.iter().map(|it| it.from.as_deref()), &titles);
        let after = Names::new(files.iter().map(|it| it.to.as_deref()), &titles);
        let changed = |old: &HashMap<String, File>, new: &HashMap<String, File>| {
            let changed = old
                .iter()
                .filter(|(title, file)| new.get(*title) != Some(file));
            changed.map(|(title, _)| title.clone()).collect::<Vec<_>>()
        };
        let titles = changed(&before.by_title, &after.by_title).into_iter();
        let titles = titles.chain(changed(&before.by_title_key, &after.by_title_key));
        let names = files.iter().filter(|it| it.from != it.to);
        let names = names.flat_map(|it| [it.from.clone(), it.to.clone()]);
        let names = names.flatten().chain(titles).map(|it| parts_of_name(&it));
        let names: Option<BTreeSet<_>> = names.collect();
        let by_path = files.iter().enumerate();
        let by_path = by_path.filter_map(|(file, it)| Some((it.to.clone()?, file)));
        Self {
            before,
            after,
            by_path: by_path.collect(),
            names: names.filter(|it| it.len() <= MOST_NAMES),
            files,
        }
    }

    /// Whether to parse the note, which takes much longer than this. A link in a note that did not move can only change if it has an old or a
    /// new name, or a title.
    fn can_change(&self, note: &Note, content: &str) -> bool {
        // Each link has one of them, also one whose bracket is an entity's: that is no link.
        content.contains('[')
            && (note.before != note.after
                || can_hide_letters(content)
                || self.names.as_ref().is_none_or(|names| {
                    let content = content.to_ascii_lowercase();
                    let has = |parts: &Vec<String>| parts.iter().all(|it| content.contains(it));
                    names.iter().any(has)
                }))
    }

    fn note<'a>(&'a self, path: &'a str) -> Note<'a> {
        let file = self.by_path.get(path).map(|file| &self.files[*file]);
        Note {
            files: self,
            before: file.and_then(|it| it.from.as_deref()).unwrap_or(path),
            after: path,
        }
    }

    /// The note with its links as they have to be. `path` is where the note is now. An error says why nothing may be changed in it.
    pub fn rewrite(&self, path: &str, content: &str) -> Result<Rewritten, String> {
        let note = self.note(path);
        let mut result = Rewritten {
            text: content.to_string(),
            links: 0,
            left: None,
        };
        if !self.can_change(&note, content) {
            return Ok(result);
        }
        let old = Links::of(content)?;
        let mut edits = Vec::new();
        let mut edit =
            |place: &LinkPlace, text: &str, edits: &mut Vec<_>| match note.edit(place, text) {
                Ok(edit) => edits.extend(edit),
                Err(reason) => result.left = Some(reason),
            };
        for place in &old.in_body {
            edit(place, content, &mut edits);
        }
        let mut wanted = Vec::with_capacity(old.values.len());
        // What is in a list or mapping is there again for each of its aliases.
        let mut seen = HashSet::new();
        for value in &old.values {
            let Told::Text(text) = &value.told else {
                wanted.push(value.told.clone());
                continue;
            };
            let mut in_text = Vec::new();
            for place in link_places_in_property(text).map_err(|it| it.to_string())? {
                edit(&place, text, &mut in_text);
            }
            wanted.push(Told::Text(replaced(text, &in_text)));
            let raw = &content[value.span.clone()];
            // An alias `*a` has the text of its anchor, which is changed there.
            if in_text.is_empty() || raw.starts_with('*') || !seen.insert(value.span.start) {
                continue;
            }
            let places = Places::of(raw, text);
            for (range, name) in &in_text {
                let at = (places.as_ref())
                    .and_then(|it| it.range(range))
                    .ok_or("a link in its properties is written in a way that cannot be changed")?;
                let at = value.span.start + at.start..value.span.start + at.end;
                edits.push((at, quoted(raw, name)));
            }
        }
        if !edits.is_empty() {
            edits.sort_by_key(|(range, _)| range.start);
            let new = replaced(content, &edits);
            note.check(&old, &wanted, &new)?;
            (result.text, result.links) = (new, edits.len());
        }
        Ok(result)
    }

    /// Those of the paths from where a link leads elsewhere than before. The note is at all of them, and had the text `old`.
    fn elsewhere<'p>(&self, paths: &[&'p str], old: &str, new: &str) -> Vec<&'p str> {
        let can_change = |path: &&str| self.can_change(&self.note(path), old);
        if old == new && !paths.iter().any(can_change) {
            return Vec::new();
        }
        let links = |text| Links::of(text).and_then(Links::all);
        let (Ok(old), Ok(new)) = (links(old), links(new)) else {
            return paths.to_vec();
        };
        let is_wrong = |path: &&&str| {
            let note = self.note(path);
            old.len() != new.len() || !old.iter().zip(&new).all(|(old, new)| note.leads(old, new))
        };
        paths.iter().filter(is_wrong).copied().collect()
    }
}

/// Each row of letters from `a` to `z` and digits in the name of a file, or `None` if there is none. A link has those as they are, in small
/// letters or capitals, unless the note [can hide them](can_hide_letters).
fn parts_of_name(path: &str) -> Option<Vec<String>> {
    let path = normal_path(path).to_ascii_lowercase();
    let name = last(&path);
    let name = name.strip_suffix(".md").unwrap_or(name);
    let parts = name.split(|it: char| !it.is_ascii_alphanumeric());
    let parts: Vec<_> = (parts.filter(|it| !it.is_empty()))
        .map(str::to_string)
        .collect();
    (!parts.is_empty()).then_some(parts)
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
    /// The paths in the vault of the notes that may have links which lead elsewhere than before, and of
    /// folders that could not be looked into. Those end in `/`.
    pub not_updated: Vec<String>,
}

/// What the index has of the notes before the move. Without it, links by title are not looked at.
#[derive(Debug, Default, Clone)]
pub struct Known {
    /// The path and the title of each note that has one in its properties.
    pub titles: Vec<(String, String)>,
    /// The notes with a link to one that moves.
    pub linking: BTreeSet<String>,
}

/// Updates the links of all notes after files or folders moved. `moved` has their paths in the vault, from where and to where, and for a
/// file the first that fits counts. Each note is written as a whole, and only if nobody saved it meanwhile. One that cannot be updated
/// does not keep the others from it, and is named in the result. It is an error if the vault folder itself cannot be read.
///
/// A note that is a link on the disk to a file which is none of the notes, such as one outside of the vault, is neither read nor changed.
pub fn update_links(
    vault_root: &Path,
    moved: &[(&str, &str)],
    known: &Known,
) -> io::Result<UpdatedLinks> {
    let mut result = UpdatedLinks::default();
    // A vault whose folder is gone must not look like an empty one.
    fs::read_dir(vault_root)?;
    let real_root = fs::canonicalize(vault_root)?;
    let moved: Vec<_> = moved
        .iter()
        .map(|(from, to)| [from, to].map(|path| seen_path(vault_root, &real_root, path)))
        .collect();
    let found = notes_and_files(vault_root);
    result.not_updated = (found.unreadable.into_iter())
        .map(|path| {
            let is_folder = vault_root.join(&path).is_dir();
            path + if is_folder { "/" } else { "" }
        })
        .collect();
    let mut notes = found.found;
    for to in moved.iter().filter_map(|[_, to]| to.as_ref()) {
        // Whoever moves one again meanwhile updates the links once more.
        let file = vault_root.join(to);
        let is_note = is_markdown_file_name(&file) && !file.is_dir();
        if is_note && !notes.iter().any(|(path, _)| path == to) {
            notes.push((to.clone(), file));
        }
    }
    notes.sort();
    let paths = notes.iter().map(|(path, _)| path.clone());
    let files = paths.chain(found.others).map(|path| {
        let moved = moved.iter().find_map(|[from, to]| {
            let below = path.strip_prefix(to.as_deref()?)?;
            let is_it = below.is_empty() || below.starts_with('/');
            is_it.then(|| from.as_ref().map(|from| format!("{from}{below}")))
        });
        Moved {
            from: moved.unwrap_or_else(|| Some(path.clone())),
            to: Some(path),
        }
    });
    let gone = moved.iter().filter(|[_, to]| to.is_none());
    let gone = gone.map(|[from, _]| Moved {
        from: from.clone(),
        to: None,
    });
    let files = Move::new(files.chain(gone).collect(), &known.titles);

    // By links on the disk, a note can be there several times. It is changed where it is.
    let is_note: HashSet<_> = notes.iter().map(|(path, _)| Path::new(path)).collect();
    let mut others: HashMap<PathBuf, Vec<&str>> = HashMap::new();
    let mut real_notes = Vec::new();
    for (path, file) in &notes {
        if !is_link_on_disk(file) {
            real_notes.push((path, file));
            continue;
        }
        let Ok(real) = fs::canonicalize(file) else {
            continue;
        };
        let real = real.strip_prefix(&real_root).ok();
        match real.filter(|it| is_note.contains(it)) {
            Some(real) => others.entry(real.to_path_buf()).or_default().push(path),
            None if known.linking.contains(files.note(path).before) => {
                result.not_updated.push(path.clone());
            }
            None => {}
        }
    }
    for (path, file) in real_notes {
        let others = others.get(Path::new(path));
        let (mut left, mut texts) = (None, None);
        let updated = fs::read_to_string(file).and_then(|content| {
            rewrite_note(file, content, |content| {
                if others.is_some() {
                    texts = Some((content.to_string(), content.to_string()));
                }
                let new = files.rewrite(path, content)?;
                left = new.left;
                if let Some((_, text)) = &mut texts {
                    text.clone_from(&new.text);
                }
                Ok((new.text, new.links))
            })
        });
        let reason = match &updated {
            Ok(count) => {
                if *count > 0 {
                    result.notes.push(path.clone());
                    result.links += count;
                }
                left.map(str::to_string)
            }
            // Deleted or moved meanwhile.
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => Some(err.to_string()),
        };
        if let Some(reason) = reason {
            warn!(path, reason, "links in this note were not updated");
            result.not_updated.push(path.clone());
        }
        let (Some(others), Some((old, mut new))) = (others, texts) else {
            continue;
        };
        if updated.is_err() {
            new.clone_from(&old);
        }
        for path in files.elsewhere(others, &old, &new) {
            warn!(path, "from here, links in this note lead elsewhere now");
            result.not_updated.push(path.to_string());
        }
    }
    Ok(result)
}

/// The path that a scan of the vault has for this one, which may go through folders that are links on the disk. `None` if that is outside of
/// the vault. What is at the place itself may be a link, and may be gone.
fn seen_path(vault_root: &Path, real_root: &Path, path: &str) -> Option<String> {
    let mut folder = Path::new(path).parent().unwrap_or(Path::new(""));
    // A folder that has moved is not there any more.
    let real = loop {
        match fs::canonicalize(vault_root.join(folder)) {
            Ok(real) => break real,
            Err(_) => folder = folder.parent()?,
        }
    };
    let rest = Path::new(path).strip_prefix(folder).ok()?;
    let seen = real.strip_prefix(real_root).ok()?.join(rest);
    let seen = seen.to_string_lossy().replace('\\', "/");
    // Another spelling is for the disk to know.
    let is_same = key_of(&seen) == key_of(path);
    Some(if is_same { path.to_string() } else { seen })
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
        // Since a moment ago. The new file would take the place of the link.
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
    fn led_to(&self, link: &str) -> Option<File> {
        self.files.before.any(self.before, link)
    }

    fn leads_to(&self, link: &str) -> Option<File> {
        self.files.after.any(self.after, link)
    }

    /// Whether the new link leads where the old one did, if that led to a file.
    fn leads(&self, old: &LinkPlace, new: &LinkPlace) -> bool {
        let file = self.led_to(&old.file);
        file.is_none() || self.leads_to(&new.file) == file
    }

    /// What has to change in the text that the link is in. The error says why it stays, though it leads elsewhere then.
    fn edit(
        &self,
        place: &LinkPlace,
        text: &str,
    ) -> Result<Option<(Range<usize>, String)>, &'static str> {
        let link = place.file.as_str();
        let Some(file) = self.files.before.file(self.before, link) else {
            let file = self.led_to(link);
            let is_right = file.is_none() || self.leads_to(link) == file;
            return if is_right { Ok(None) } else { Err(BY_TITLE) };
        };
        let Moved { from, to } = &self.files.files[file];
        let to = to.as_deref().ok_or(NO_NAME)?;
        let wanted = normal_path(to);
        let leads = |link: &str| self.files.after.file(self.after, link) == Some(file);
        let had = from.as_deref().map(normal_path).unwrap_or_default();
        if last(&had) == last(&wanted) && leads(link) {
            return Ok(None);
        }
        let has_ending = link.to_lowercase().ends_with(".md") || !wanted.ends_with(".md");
        let as_written = |path: &str| {
            let short = path.strip_suffix(".md").filter(|_| !has_ending);
            short.unwrap_or(path).to_string()
        };
        // The folder stays as the author wrote it.
        let folder = &link[..link.len() - last(link).len()];
        let names = [
            format!("{folder}{}", as_written(last(&wanted))),
            as_written(&wanted),
            wanted.clone(),
        ];
        let name = names.into_iter().find(|name| leads(name));
        let name = name.ok_or(NO_NAME)?;
        if name == link {
            return Ok(None);
        }
        written(place, &name, text).map(Some).ok_or(NO_NAME)
    }

    /// Reads the new text again: it has to have the same links, and each leads where it should. All else in the properties is the same.
    fn check(&self, old: &Links, wanted: &[Told], new: &str) -> Result<(), String> {
        let new = Links::of(new)?;
        let is_same = |old: &LinkPlace, new: &LinkPlace| {
            // One that cannot be right stays.
            old.file == new.file || self.leads(old, new)
        };
        let is_right = old.in_body.len() == new.in_body.len()
            && (old.in_body.iter().zip(&new.in_body)).all(|(old, new)| is_same(old, new))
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
    span: Range<usize>,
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

    /// Also those in the properties.
    fn all(self) -> Result<Vec<LinkPlace>, String> {
        let mut all = self.in_body;
        for value in &self.values {
            if let Told::Text(text) = &value.told {
                all.extend(link_places_in_property(text).map_err(|it| it.to_string())?);
            }
        }
        Ok(all)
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

fn replaced(text: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut new = String::with_capacity(text.len());
    let mut at = 0;
    for (range, name) in edits {
        new.push_str(&text[at..range.start]);
        new.push_str(name);
        at = range.end;
    }
    new + &text[at..]
}

/// The bytes of the link that change, and what they become. Folders that are the same before and behind them stay as they are written.
/// `text` is what the place is in.
fn written(place: &LinkPlace, name: &str, text: &str) -> Option<(Range<usize>, String)> {
    let old: Vec<_> = place.file.split('/').collect();
    let new: Vec<_> = name.split('/').collect();
    if old.len() != place.parts.len() {
        return None;
    }
    let shorter = old.len().min(new.len());
    let is_same = |(old, new): &(&&str, &&str)| old == new;
    let before = old.iter().zip(&new).take(shorter - 1);
    let before = before.take_while(is_same).count();
    let behind = old.iter().rev().zip(new.iter().rev());
    let behind = behind.take(shorter - before).take_while(is_same).count();
    let mut name = new[before..new.len() - behind].join("/");
    if place.is_address {
        name = encoded(&name, text[..place.range.start].ends_with('<'));
    }
    let start = place.parts[before].start;
    let end = old.len() - behind;
    let range = if before == end {
        // Only folders are new. The last part is behind them.
        name.push('/');
        start..start
    } else if name.is_empty() {
        start..place.parts[end].start
    } else {
        start..place.parts[end - 1].end
    };
    Some((range, name))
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

/// Where each character of a property's text is in what the note has for it, with its quotes and escapes. White space is left out, as YAML
/// makes one of several or of a line ending.
struct Places(Vec<Place>);

struct Place {
    in_text: Range<usize>,
    in_raw: Range<usize>,
}

impl Places {
    /// `None` if the two do not fit. Goes over both once.
    fn of(raw: &str, text: &str) -> Option<Self> {
        let quote = raw.chars().next().filter(|it| matches!(it, '"' | '\''));
        // The first line of a text in lines only says how to read the others.
        let header = if raw.starts_with(['|', '>']) {
            raw.find(['\n', '\r']).unwrap_or(raw.len())
        } else {
            0
        };
        let mut at = header + quote.map_or(0, char::len_utf8);
        let mut places = Vec::new();
        for (start, character) in text.char_indices() {
            count_step();
            if character.is_whitespace() {
                continue;
            }
            let in_raw = loop {
                count_step();
                let (meant, length) = next_meant(&raw[at..], quote)?;
                at += length;
                match meant {
                    Some(it) if it == character => break at - length..at,
                    Some(it) if !it.is_whitespace() => return None,
                    _ => {}
                }
            };
            places.push(Place {
                in_text: start..start + character.len_utf8(),
                in_raw,
            });
        }
        Some(Self(places))
    }

    /// Of a part of the text. There is no white space before and behind it, or none in it there.
    fn range(&self, part: &Range<usize>) -> Option<Range<usize>> {
        let Self(places) = self;
        let first = places.partition_point(|it| it.in_text.start < part.start);
        let behind = places.partition_point(|it| it.in_text.start < part.end);
        let at_start = places
            .get(first)
            .filter(|it| it.in_text.start == part.start);
        let before = first.checked_sub(1).and_then(|it| places.get(it));
        let before = before.filter(|it| it.in_text.end == part.start);
        let start = before
            .map(|it| it.in_raw.end)
            .or(at_start.map(|it| it.in_raw.start))?;
        let last = behind.checked_sub(1).and_then(|it| places.get(it));
        let last = last.filter(|it| it.in_text.end == part.end);
        let next = places.get(behind).filter(|it| it.in_text.start == part.end);
        let end = next
            .map(|it| it.in_raw.start)
            .or(last.map(|it| it.in_raw.end))?;
        (start <= end).then_some(start..end)
    }
}

/// The next character that a scalar means, if it means one, and how many bytes it has for it.
fn next_meant(raw: &str, quote: Option<char>) -> Option<(Option<char>, usize)> {
    let mut all = raw.chars();
    let first = all.next()?;
    let second = all.next();
    match (quote, first) {
        (Some('\''), '\'') => (second == Some('\'')).then_some((Some('\''), 2)),
        (Some('"'), '"') => None,
        (Some('"'), '\\') => {
            let second = second?;
            let digits = match second {
                'x' => 2,
                'u' => 4,
                'U' => 8,
                _ => 0,
            };
            if digits > 0 {
                let code = u32::from_str_radix(raw.get(2..2 + digits)?, 16).ok()?;
                let length = 2 + digits;
                // Half of a character, with the other one behind it.
                if let (0xd800..0xdc00, Some(rest)) = (code, raw.get(length..length + 6))
                    && let Some(low) = rest.strip_prefix("\\u")
                    && let Some(low) = u32::from_str_radix(low, 16).ok()?.checked_sub(0xdc00)
                {
                    let code = 0x10000 + ((code - 0xd800) << 10) + low;
                    return Some((Some(char::from_u32(code)?), length + 6));
                }
                return Some((Some(char::from_u32(code)?), length));
            }
            let meant = match second {
                '0' => '\0',
                'a' => '\u{7}',
                'b' => '\u{8}',
                'v' => '\u{b}',
                'f' => '\u{c}',
                'e' => '\u{1b}',
                't' | 'n' | 'r' | 'N' | '_' | 'L' | 'P' => ' ',
                other => other,
            };
            Some((Some(meant), 1 + second.len_utf8()))
        }
        _ => Some((Some(first), first.len_utf8())),
    }
}

/// So that a test can tell how the time grows, without a clock.
#[cfg(not(test))]
fn count_step() {}

#[cfg(test)]
fn count_step() {
    tests::STEPS.with(|steps| steps.set(steps.get() + 1));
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

    thread_local! {
        pub(super) static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn files(moved: &[(&str, &str)]) -> Move {
        let file = |(from, to): &(&str, &str)| Moved {
            from: Some(from.to_string()),
            to: Some(to.to_string()),
        };
        Move::new(moved.iter().map(file).collect(), &[])
    }

    /// With `old.md` as `new.md`.
    fn renamed(content: &str) -> Result<(String, usize), String> {
        let files = files(&[("n.md", "n.md"), ("old.md", "new.md")]);
        let new = files.rewrite("n.md", content)?;
        Ok((new.text, new.links))
    }

    /// The two names are the same but for the disk.
    #[test]
    fn links_follow_the_note_they_lead_to() {
        const ONE: &str = "B\u{fc}cher.md";
        const TWO: &str = "Bu\u{308}cher.md";
        let text = "[[B\u{fc}cher]] [[Foo]]";
        for (moved, expected, is_left) in [
            (&[(ONE, "new.md"), (TWO, TWO)][..], "[[new]] [[Foo]]", false),
            (&[(ONE, ONE), (TWO, "new.md")], text, false),
            // Now each of these links would lead to the note with the new name.
            (
                &[("Foo.md", ONE), (TWO, TWO)],
                "[[B\u{fc}cher]] [[B\u{fc}cher]]",
                true,
            ),
            // And here it goes on leading to the one that had the name before.
            (&[("Foo.md", TWO), (ONE, ONE)], text, true),
        ] {
            let all: Vec<_> = moved.iter().copied().chain([("n.md", "n.md")]).collect();
            let new = files(&all).rewrite("n.md", text).unwrap();
            assert_eq!(new.text, expected, "{moved:?}");
            assert_eq!(new.left.is_some(), is_left, "{moved:?}");
        }
    }

    /// Whether a note is parsed goes by all names, also if a large folder has many that are the same.
    #[test]
    fn no_name_is_left_out_of_a_large_folder() {
        let moved = |name: &str| (format!("old/{name}.md"), format!("new/{name}.md"));
        let all = (0..100).map(|at| moved(&format!("{at}/index")));
        let all: Vec<_> = all.chain([moved("z/Foo")]).collect();
        let all: Vec<_> = (all.iter().map(|(from, to)| (from.as_str(), to.as_str())))
            .chain([("n.md", "n.md")])
            .collect();
        let new = files(&all).rewrite("n.md", "[[old/z/Foo]]").unwrap();
        assert_eq!(new.text, "[[new/z/Foo]]");
    }

    /// Each link is looked up in the text once, and not with all others.
    #[test]
    fn many_links_in_a_property_take_no_more_steps_each() {
        let steps = |count: usize, quote: &str| {
            let text = "[[old]] ".repeat(count);
            let text = format!("---\na: {quote}{text}{quote}\n---\n");
            STEPS.set(0);
            let (_, links) = renamed(&text).unwrap();
            assert_eq!(links, count);
            STEPS.get()
        };
        for quote in ["'", "\""] {
            let (few, many) = (steps(500, quote), steps(4000, quote));
            assert!(few > 0 && many <= few * 9, "{few} and {many}");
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

        let result =
            update_links(root, &[("Foo.md", "Bar.md")], &Known::default()).expect("rewrite");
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

        let result =
            update_links(root, &[("Foo.md", "Bar.md")], &Known::default()).expect("rewrite");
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
        let result = update_links(root.path(), &[("Foo.md", "Bar.md")], &Known::default()).unwrap();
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
        let result = update_links(root.path(), &[("Foo.md", "Bar.md")], &Known::default()).unwrap();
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
        let result = update_links(root.path(), &[("Foo.md", "Bar.md")], &Known::default()).unwrap();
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

        let result = update_links(&root, &[("Foo.md", "Bar.md")], &Known::default()).unwrap();
        assert_eq!(result.notes, ["sub/z.md"]);
        assert!(result.not_updated.is_empty(), "{:?}", result.not_updated);
        let text = fs::read_to_string(root.join("a.md")).unwrap();
        assert_eq!(text, "[[Bar]] [[sub/Bar]]");
        assert!(is_link_on_disk(&root.join("a.md")) && is_link_on_disk(&root.join("b.md")));
        assert_eq!(fs::read_to_string(&outside).unwrap(), "[[Foo]]");
    }

    /// The same note at two places. Its links count from both of them.
    #[cfg(unix)]
    #[test]
    fn a_note_is_named_if_its_links_are_wrong_from_another_place() {
        use std::os::unix::fs::symlink;

        for (text, moved, wanted, is_named) in [
            // From the top this leads to the other Foo.
            ("[[./Foo]]", ("sub/Foo.md", "sub/Bar.md"), "[[./Bar]]", true),
            // Nothing changes in the note, but what it leads to from the top.
            ("[[./Foo]]", ("Foo.md", "New.md"), "[[./Foo]]", true),
            (
                "---\na: '[x](./Foo.md)'\n---\n",
                ("Foo.md", "New.md"),
                "---\na: '[x](./Foo.md)'\n---\n",
                true,
            ),
            (
                "[[sub/Foo]]",
                ("sub/Foo.md", "sub/New.md"),
                "[[sub/New]]",
                false,
            ),
            ("[[./Foo]]", ("Else.md", "Other.md"), "[[./Foo]]", false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            fs::create_dir(root.join("sub")).unwrap();
            for path in ["Foo.md", "Bar.md", "sub/Foo.md", "Else.md"] {
                fs::write(root.join(path), path).unwrap();
            }
            fs::write(root.join("sub/z.md"), text).unwrap();
            symlink("sub/z.md", root.join("a.md")).unwrap();
            fs::rename(root.join(moved.0), root.join(moved.1)).unwrap();
            let result = update_links(root, &[moved], &Known::default()).unwrap();
            let new = fs::read_to_string(root.join("sub/z.md")).unwrap();
            assert_eq!(new, wanted, "{moved:?}");
            let named: &[&str] = if is_named { &["a.md"] } else { &[] };
            assert_eq!(result.not_updated, named, "{text} {moved:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn what_is_outside_of_the_vault_is_not_read() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().unwrap();
        let (root, outside) = (dir.path().join("vault"), dir.path().join("outside"));
        fs::create_dir_all(root.join(".notesmith")).unwrap();
        fs::create_dir(&outside).unwrap();
        for (file, link) in [
            (outside.join("a.md"), "a.md"),
            (outside.join("b.md"), "b.md"),
            (root.join(".notesmith/c.md"), "c.md"),
        ] {
            fs::write(&file, "[[Foo]]").unwrap();
            // Who reads it gets an error, which would be named.
            fs::set_permissions(&file, fs::Permissions::from_mode(0)).unwrap();
            symlink(&file, root.join(link)).unwrap();
        }
        // Behind a folder that is one, too.
        symlink(&outside, root.join("folder")).unwrap();
        fs::write(root.join("n.md"), "[[Foo]]").unwrap();
        let known = Known {
            linking: ["b.md", "n.md"].map(str::to_string).into(),
            ..Known::default()
        };
        let result = update_links(&root, &[("Foo.md", "Bar.md")], &known);
        // There is no such note, but it may have been moved on.
        let result = result.unwrap();
        assert_eq!(
            (result.notes, result.not_updated),
            (vec!["n.md".to_string()], vec!["b.md".to_string()])
        );
        let result = update_links(&root, &[("Bar.md", "folder/a.md")], &known).unwrap();
        assert_eq!(
            result.not_updated,
            ["b.md", "n.md"],
            "nothing can lead there"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_note_can_move_through_a_folder_that_is_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("real")).unwrap();
        std::os::unix::fs::symlink("real", root.join("link")).unwrap();
        fs::write(root.join("real/New.md"), "").unwrap();
        fs::write(root.join("n.md"), "[[Foo]] [[real/Foo]]").unwrap();
        let moved = [("link/Foo.md", "link/New.md")];
        let result = update_links(root, &moved, &Known::default()).unwrap();
        assert_eq!(result.notes, ["n.md"]);
        let text = fs::read_to_string(root.join("n.md")).unwrap();
        assert_eq!(text, "[[New]] [[real/New]]");
    }

    /// Neither the notes nor the folders of a vault that is gone or closed.
    #[test]
    fn a_vault_that_cannot_be_read_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        update_links(
            &root.path().join("gone"),
            &[("Foo.md", "Bar.md")],
            &Known::default(),
        )
        .unwrap_err();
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
        let mut result =
            update_links(root.path(), &[("Foo.md", "Bar.md")], &Known::default()).unwrap();
        allow(&folder, 0o755).unwrap();
        if !is_root {
            result.not_updated.sort();
            assert_eq!(result.not_updated, ["a.md", "closed/"]);
        }
    }
}
