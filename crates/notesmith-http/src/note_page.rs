//! Makes the page of a note in parts, with the notes that it embeds.
//!
//! The vault can come from anybody. A note that is asked for by its path is read as everywhere else, also over a link that the
//! user made. **What a note embeds nobody has asked for**, so that is only read if it really lies in the vault, see
//! [`may_be_embedded`].
//!
//! All of this waits for the disk and can take seconds, so it runs in [`Workers`](crate::off_thread::Workers).

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::OsStr,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, Weak},
    time::{Duration, Instant},
};

use notesmith_core::{
    NotesmithError, StatusGroup, TaskStatusMap, VaultPath, is_markdown_file_name,
    is_reserved_folder,
};
use notesmith_ofm::{
    Files, Resolver,
    html::{Asked, At, MOST_HTML, Options, media_type, write_copy, write_parts_for},
    normal_path, parse,
};
use notesmith_vault::syntax::extract;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    opened_file::{self, Opened},
    routes::files::{file_address, may_be_sent},
    vault_files::FileList,
};

/// Of a note, in bytes. The page of a longer one would be too long in nearly all cases.
pub(crate) const MOST_NOTE: u64 = 16 << 20;
/// Of all parts together. The app has bounds of its own for what it reads, above these.
const MOST_PAGE: usize = 16 << 20;
const _: () = assert!(MOST_PAGE < MOST_HTML);
const MOST_ANSWER: usize = 32 << 20;
const MOST_TASKS: usize = 100_000;
/// What is read for one page besides its own note.
const MOST_EMBEDDED: u64 = 64 << 20;
/// After that no more notes are read for a page, and those that are missing have a card. The library bounds what it does with
/// them, but not how long the disk takes.
const LONGEST_READING: Duration = Duration::from_secs(5);

/// The note to show, and what of its vault changes the page.
pub(crate) struct NotePage {
    pub vault: String,
    pub root: PathBuf,
    pub path: VaultPath,
    pub files: Arc<FileList>,
    pub statuses: Arc<TaskStatusMap>,
    pub strict_line_breaks: bool,
    /// Where the reader wants to be, as in a link after the first `#`.
    pub at: Option<String>,
    /// Or a place that a search has found.
    pub hit: Option<Hit>,
}

/// As in [`notesmith_index::Hit`].
pub(crate) struct Hit {
    /// How many bytes the file has from there on.
    pub rest: usize,
    pub text: String,
}

impl Hit {
    fn last_before(&self, text: &str, at: usize) -> Option<usize> {
        let mut end = (at + self.text.len()).saturating_sub(1).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.get(..end)?.rfind(&self.text)
    }

    fn first_from(&self, text: &str, at: usize) -> Option<usize> {
        let mut start = at.min(text.len());
        while !text.is_char_boundary(start) {
            start += 1;
        }
        Some(start + text.get(start..)?.find(&self.text)?)
    }

    /// Where it is in the text, and whether that is sure. The text can be newer than what was searched, so it is the same text that is the
    /// nearest, and if there are several, it can be another one.
    fn find(&self, text: &str) -> Option<(usize, bool)> {
        if self.text.is_empty() {
            return None;
        }
        let at = text.len().saturating_sub(self.rest);
        // A text that is shorter now has no such place.
        let is_there = text.len() >= self.rest;
        let rest = text.get(at..).filter(|_| is_there);
        if rest.is_some_and(|rest| rest.starts_with(&self.text)) {
            return Some((at, true));
        }
        // They can overlap, as `a a` does in `a a a`. So one step is one character.
        let before = self.last_before(text, at);
        let nearest = match (before, self.first_from(text, at)) {
            (Some(before), Some(after)) if at - before <= after - at => before,
            (before, after) => after.or(before)?,
        };
        let is_only = self.last_before(text, nearest).is_none()
            && self.first_from(text, nearest + 1).is_none();
        Some((nearest, is_only))
    }
}

#[derive(Serialize)]
struct Answer<'a> {
    parts: Vec<Part<'a>>,
    key: String,
    hash: String,
    tasks: Vec<Task>,
    /// How many lines are below the one where the place starts that was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    lines_below: Option<usize>,
    headings: Vec<Heading>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hit: Option<Place>,
}

#[derive(Serialize)]
struct Heading {
    mark: usize,
    level: u8,
    text: String,
}

/// Where the text of a search is. Both are only there if it is sure that it is this one.
#[derive(Serialize)]
struct Place {
    /// How much its line has before it, in UTF-16 code units.
    column: Option<usize>,
    /// How much text the element with the place has before it, if the page shows it.
    before: Option<usize>,
}

#[derive(Serialize)]
struct Part<'a> {
    file: &'a str,
    frame: &'a str,
    html: &'a str,
}

#[derive(Serialize)]
struct Task {
    mark: usize,
    hash: String,
    alike: usize,
    status_char: char,
    group: StatusGroup,
}

#[derive(Serialize)]
struct Refused {
    /// The end of a sentence that starts with "This note is shown as text, because".
    refused: String,
}

/// A note for other programs. Both are from one reading of its file.
#[derive(Debug, Serialize)]
pub struct CopiedNote {
    /// A whole document, with its styles.
    pub html: String,
    /// The note as it is, without its properties.
    pub markdown: String,
}

#[derive(Debug, thiserror::Error)]
pub enum NotCopied {
    #[error(transparent)]
    Unreadable(#[from] NotesmithError),
    #[error("this note cannot be copied as HTML, because {0}")]
    Refused(String),
}

/// Makes the copy without a daemon, from the files that are in the vault now. It waits for the disk.
pub fn copy_note(
    root: &Path,
    path: VaultPath,
    strict_line_breaks: bool,
) -> Result<CopiedNote, NotCopied> {
    let page = NotePage {
        vault: String::new(),
        root: root.to_path_buf(),
        path,
        files: Arc::new(FileList::read(root).map_err(NotesmithError::from)?),
        statuses: Arc::default(),
        strict_line_breaks,
        at: None,
        hit: None,
    };
    page.copy()
}

impl NotePage {
    /// For other programs. What it embeds is read by the same rules as for the page.
    pub fn copy(&self) -> Result<CopiedNote, NotCopied> {
        let refused = |refusal: notesmith_ofm::Refusal| NotCopied::Refused(refusal.to_string());
        let on_disk = self.path.resolve_file(&self.root)?;
        let opened = open(&self.root, &on_disk).map_err(|error| note_error(error, &self.path))?;
        let text = read(&opened, MOST_NOTE).map_err(|error| note_error(error, &self.path))?;
        let text = text.ok_or_else(|| NotCopied::Refused("the note is too long".to_string()))?;
        let path = path_in_vault(&opened, &on_disk).unwrap_or_else(|| self.path.to_string());
        let options = Options {
            strict_line_breaks: self.strict_line_breaks,
            most_html: MOST_PAGE,
            footnotes: random(),
        };
        let note = parse(&text).map_err(refused)?;
        let vault = Embedded::new(self);
        let pictures = |file: &str, most| vault.picture(file, most);
        let html = write_copy(&note, &path, &options, &vault, &pictures).map_err(refused)?;
        let markdown = match notesmith_ofm::frontmatter(&text) {
            Some(fences) => text[fences.body..].trim_start_matches(['\r', '\n']),
            None => &text,
        };
        Ok(CopiedNote {
            html,
            markdown: markdown.to_string(),
        })
    }

    /// The answer as JSON.
    pub fn make(&self) -> Result<Vec<u8>, NotesmithError> {
        let on_disk = self.path.resolve_file(&self.root)?;
        let opened = open(&self.root, &on_disk).map_err(|error| note_error(error, &self.path))?;
        let is_changeable = check_changeable(&opened, &on_disk, &self.path).is_ok();
        let text = read(&opened, MOST_NOTE).map_err(|error| note_error(error, &self.path))?;
        let answer = match &text {
            Some(text) => {
                let path = path_in_vault(&opened, &on_disk);
                let path = path.unwrap_or_else(|| self.path.to_string());
                self.answer(&path, text, is_changeable)
            }
            None => Err("the note is too long".to_string()),
        };
        let json = match answer {
            Ok(json) => json,
            Err(refused) => json(&Refused { refused })?,
        };
        Ok(json)
    }

    /// `path` is that of the note, from which its links start.
    fn answer(&self, path: &str, text: &str, is_changeable: bool) -> Result<Vec<u8>, String> {
        let refused = |refusal: notesmith_ofm::Refusal| refusal.to_string();
        let note = parse(text).map_err(refused)?;
        let mut tasks = Vec::new();
        if is_changeable {
            tasks = extract(&note, &self.statuses).tasks;
        }
        if tasks.len() > MOST_TASKS {
            return Err("the note has too many tasks".to_string());
        }
        let key = random();
        let options = Options {
            strict_line_breaks: self.strict_line_breaks,
            most_html: MOST_PAGE,
            footnotes: random(),
        };
        let vault = Embedded::new(self);
        let hit = self.hit.as_ref().and_then(|it| it.find(text));
        let asked = Asked {
            at: hit
                .map(|(at, _)| At::Byte(at))
                .or(self.at.as_deref().map(At::Link)),
            has_headings: true,
        };
        let page = write_parts_for(&note, path, &options, key, &vault, asked);
        let page = page.map_err(refused)?;
        let part = |(number, part)| {
            let part: &notesmith_ofm::html::Part = part;
            Part {
                file: if number == 0 {
                    path
                } else {
                    vault.links.on_disk(&part.file)
                },
                frame: &part.frame,
                html: &part.html,
            }
        };
        let below = page.at.and_then(|at| text.get(at..));
        let answer = Answer {
            parts: page.parts.iter().enumerate().map(part).collect(),
            key: format!("{key:016x}"),
            hash: blake3::hash(text.as_bytes()).to_hex().to_string(),
            tasks: tasks
                .into_iter()
                .map(|it| Task {
                    mark: it.mark.start,
                    hash: it.task.content_hash.unwrap_or_default(),
                    alike: it.alike,
                    status_char: it.task.status_char,
                    group: it.task.status_group,
                })
                .collect(),
            lines_below: below.map(line_endings),
            headings: page
                .headings
                .into_iter()
                .map(|it| Heading {
                    mark: it.start,
                    level: it.level,
                    text: it.text.trim().to_string(),
                })
                .collect(),
            hit: hit.map(|(at, is_sure)| Place {
                column: is_sure.then(|| column(text, at)),
                before: page.before.filter(|_| is_sure),
            }),
        };
        let json = json(&answer).map_err(|error| error.to_string())?;
        if json.len() > MOST_ANSWER {
            return Err("its page would be too long".to_string());
        }
        Ok(json)
    }
}

/// As editors count them: of a line feed, a carriage return, or both together.
fn line_endings(text: &str) -> usize {
    let returns = text.matches('\r').count() - text.matches("\r\n").count();
    text.matches('\n').count() + returns
}

fn column(text: &str, at: usize) -> usize {
    let before = text.get(..at).unwrap_or_default();
    let line = before.rsplit(['\n', '\r']).next().unwrap_or_default();
    line.encode_utf16().count()
}

fn json(answer: &impl Serialize) -> Result<Vec<u8>, NotesmithError> {
    serde_json::to_vec(answer).map_err(|error| NotesmithError::Other(error.to_string()))
}

/// From the random numbers of the system. The bits of a version 4 UUID that are always the same are not in the same places of the
/// two halves.
fn random() -> u64 {
    let (one, other) = Uuid::new_v4().as_u64_pair();
    one ^ other
}

fn open(root: &Path, on_disk: &Path) -> io::Result<Opened> {
    let (Some(folder), Some(name)) = (on_disk.parent(), on_disk.file_name()) else {
        return Err(io::ErrorKind::NotFound.into());
    };
    let opened = opened_file::open(root, folder, name)?;
    // A pipe would never end, and a folder has no text.
    if opened.file.metadata()?.is_file() {
        Ok(opened)
    } else {
        Err(io::ErrorKind::NotFound.into())
    }
}

/// The path that the list of files, the index and the watcher have for a note, if there is one. They do not go into folders that are
/// links, so for `link/n.md` it is the one in the folder where that leads. A note that is a link itself is in the list where the
/// link is.
///
/// None also if that folder belongs to Notesmith, Obsidian or git, because no request may name it.
fn path_in_vault(opened: &Opened, on_disk: &Path) -> Option<String> {
    let folder = opened.folder.strip_prefix(&opened.root).ok()?;
    let path = folder.join(on_disk.file_name()?);
    let names: Option<Vec<_>> = path.iter().map(OsStr::to_str).collect();
    let names = names?;
    let is_allowed = !names.iter().any(|name| is_reserved_folder(name));
    is_allowed.then(|| names.join("/"))
}

/// None if it is longer than `most` bytes.
fn read(opened: &Opened, most: u64) -> io::Result<Option<String>> {
    // Whether it is too long comes before it is read as text, because the end can be in the middle of a character.
    let Some(text) = read_bytes(opened, most)? else {
        return Ok(None);
    };
    let text = String::from_utf8(text);
    text.map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn read_bytes(opened: &Opened, most: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    // It can grow meanwhile.
    (&opened.file).take(most + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= most).then_some(bytes))
}

fn note_error(error: io::Error, path: &VaultPath) -> NotesmithError {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
            NotesmithError::NoteNotFound { path: path.clone() }
        }
        io::ErrorKind::PermissionDenied => NotesmithError::NotReadable { path: path.clone() },
        io::ErrorKind::InvalidFilename => NotesmithError::InvalidPath {
            path: path.to_string(),
            reason: "a name in it is too long for this system",
        },
        _ => error.into(),
    }
}

/// Whether a note may be read because another one embeds it, by its real path: it lies in the vault, and nothing on the way there
/// is hidden or belongs to Notesmith, Obsidian or git. **Unlike a picture, a note outside of the vault is not shown**, also
/// if the user has made a link to it: its text would be on the page, and each program that asks for pages could read it.
fn may_be_embedded(opened: &Opened) -> bool {
    let is_shown = |name: &OsStr| {
        let name = name.to_string_lossy();
        !name.starts_with('.') && !is_reserved_folder(&name)
    };
    let below = opened.path.strip_prefix(&opened.root);
    below.is_ok_and(|below| below.iter().all(is_shown)) && is_markdown_file_name(&opened.path)
}

/// Why a click on a page may not change its note.
#[derive(Debug, thiserror::Error)]
pub(crate) enum NotChangeable {
    #[error(transparent)]
    Unreadable(#[from] NotesmithError),
    /// Saving puts a file in the place of the link, and the file that it leads to stays as it was.
    #[error("the note is a link to another file, so its tasks cannot be changed here")]
    IsLink,
    #[error("the note lies outside of the vault, so its tasks cannot be changed here")]
    Outside,
}

/// Whether what is saved at this path gets into the vault, and changes the note that was read.
pub(crate) fn may_be_changed(root: &Path, path: &VaultPath) -> Result<(), NotChangeable> {
    let on_disk = path.resolve_for_writing(root)?;
    let opened = open(root, &on_disk).map_err(|error| note_error(error, path))?;
    check_changeable(&opened, &on_disk, path)
}

fn check_changeable(
    opened: &Opened,
    on_disk: &Path,
    path: &VaultPath,
) -> Result<(), NotChangeable> {
    // The second is for one that was a link only when it was opened.
    if on_disk.is_symlink() || opened.path.parent() != Some(opened.folder.as_path()) {
        return Err(NotChangeable::IsLink);
    }
    let below = opened.folder.strip_prefix(&opened.root);
    let below = below.map_err(|_| NotChangeable::Outside)?;
    if below
        .iter()
        .any(|name| is_reserved_folder(&name.to_string_lossy()))
    {
        return Err(NotChangeable::Outside);
    }
    path.resolve_for_writing(&opened.root)?;
    Ok(())
}

/// Where the links of a vault lead. Made once for each list of files, because it takes about a second for half a million.
struct Links {
    files: Files,
    /// The paths on the disk, for those that [`Files`] writes in another way.
    on_disk: HashMap<String, String>,
}

impl Links {
    fn new(paths: &[String]) -> Self {
        let mut on_disk = HashMap::new();
        for path in paths.iter().filter(|path| !path.is_ascii()) {
            let normal = normal_path(path);
            if normal != *path {
                on_disk.entry(normal).or_insert_with(|| path.clone());
            }
        }
        // If a file has exactly this name, it is that one.
        if !on_disk.is_empty() {
            for path in paths {
                on_disk.remove(path);
            }
        }
        Self {
            files: Files::new(paths.iter().map(String::as_str)),
            on_disk,
        }
    }

    fn of(list: &Arc<FileList>) -> Arc<Self> {
        /// Of each vault that had a page, for as long as its list is in use.
        static KEPT: Mutex<Vec<(Weak<FileList>, Arc<Links>)>> = Mutex::new(Vec::new());
        // Held meanwhile, so that many pages at once make it once.
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|(of, _)| of.strong_count() > 0);
        let this = Arc::downgrade(list);
        if let Some((_, links)) = kept.iter().find(|(of, _)| of.ptr_eq(&this)) {
            return links.clone();
        }
        let links = Arc::new(Self::new(list.paths()));
        kept.push((this, links.clone()));
        links
    }

    fn on_disk<'a>(&'a self, file: &'a str) -> &'a str {
        self.on_disk.get(file).map_or(file, String::as_str)
    }
}

/// The files of the vault for one page, and the texts that were read for it.
struct Embedded<'a> {
    root: &'a Path,
    links: Arc<Links>,
    vault: &'a str,
    read: RefCell<HashMap<String, Found>>,
    /// How many bytes may still be read, and until when.
    left: Cell<u64>,
    until: Instant,
}

enum Found {
    Text(String),
    /// It has so many bytes, which was too much for the place where it was asked for.
    TooLong(u64),
    Nothing,
}

impl<'a> Embedded<'a> {
    fn new(page: &'a NotePage) -> Self {
        Self {
            root: &page.root,
            links: Links::of(&page.files),
            vault: &page.vault,
            read: RefCell::default(),
            left: Cell::new(MOST_EMBEDDED),
            until: Instant::now() + LONGEST_READING,
        }
    }

    fn read(&self, file: &str, most: u64) -> Found {
        if Instant::now() > self.until {
            return Found::Nothing;
        }
        let path = VaultPath::new(self.links.on_disk(file));
        let Ok(on_disk) = path.resolve_file(self.root) else {
            return Found::Nothing;
        };
        let opened = open(self.root, &on_disk).ok().filter(may_be_embedded);
        let Some(opened) = opened else {
            return Found::Nothing;
        };
        let length = opened.file.metadata().map_or(u64::MAX, |it| it.len());
        if length > most {
            return Found::TooLong(length);
        }
        match read(&opened, most.min(self.left.get())) {
            Ok(Some(text)) => {
                self.left.set(self.left.get() - text.len() as u64);
                Found::Text(text)
            }
            _ => Found::Nothing,
        }
    }
}

impl Embedded<'_> {
    /// The bytes of a picture that a copy may take along. The same files as on a page, by [`may_be_sent`], **but none outside of the vault, also if the
    /// user has made a link to it**: a copy goes to others, and the vault with the link can come from anybody.
    fn picture(&self, file: &str, most: usize) -> Option<Vec<u8>> {
        if Instant::now() > self.until {
            return None;
        }
        let path = VaultPath::new(self.links.on_disk(file));
        let on_disk = path.resolve_file(self.root).ok()?;
        let opened = open(self.root, &on_disk).ok()?;
        let may_be_sent = may_be_sent(&opened.root, &opened.folder, &opened.path);
        if !may_be_sent || !opened.path.starts_with(&opened.root) {
            return None;
        }
        let most = most as u64;
        // Without reading any of a long one.
        if opened.file.metadata().ok()?.len() > most {
            return None;
        }
        read_bytes(&opened, most).ok()?
    }
}

impl Resolver for Embedded<'_> {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.links.files.file(note, link)
    }

    fn address(&self, file: &str) -> Option<String> {
        // Nothing else is sent, and a page is not to have addresses that look as if it were.
        media_type(file)?;
        Some(file_address(self.vault, self.links.on_disk(file)))
    }

    fn text(&self, file: &str, most: usize) -> Option<Cow<'_, str>> {
        let mut read = self.read.borrow_mut();
        let most_bytes = most as u64;
        let is_known = match read.get(file) {
            Some(Found::TooLong(length)) => *length > most_bytes,
            Some(_) => true,
            None => false,
        };
        if !is_known {
            read.insert(file.to_string(), self.read(file, most_bytes));
        }
        match read.get(file) {
            // The library looks at each byte of it, some dozen times, so a copy does not matter.
            Some(Found::Text(text)) if text.len() <= most => Some(Cow::Owned(text.clone())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_found_as_they_are_on_the_disk() {
        let paths = [
            "a/e\u{301}.md",
            "b\u{a0}c.png",
            // Neither has the name that both get, so it is the first.
            "o\u{308} x.md",
            "plain.md",
            // Both are there, and the second has the name that both would get.
            "u\u{308}.md",
            "\u{f6}\u{a0}x.md",
            "\u{fc}.md",
        ];
        let links = Links::new(&paths.map(str::to_string));
        for (link, file, on_disk) in [
            ("\u{e9}", "a/\u{e9}.md", "a/e\u{301}.md"),
            ("b c.png", "b c.png", "b\u{a0}c.png"),
            ("\u{f6} x", "\u{f6} x.md", "o\u{308} x.md"),
            ("plain", "plain.md", "plain.md"),
            ("u\u{308}", "\u{fc}.md", "\u{fc}.md"),
        ] {
            let found = links.files.file("n.md", link).unwrap();
            assert_eq!((found.as_str(), links.on_disk(&found)), (file, on_disk));
        }
    }

    #[tokio::test]
    async fn each_list_of_files_has_its_own_links() {
        let dir = tempfile::tempdir().unwrap();
        let mut lists = Vec::new();
        for name in ["one", "two"] {
            let root = dir.path().join(name);
            std::fs::create_dir(&root).unwrap();
            std::fs::write(root.join(format!("{name}.md")), "").unwrap();
            let files = Arc::new(crate::vault_files::VaultFiles::default());
            lists.push((files.list(&root).await.unwrap(), name));
        }
        let first = Links::of(&lists[0].0);
        for (list, name) in &lists {
            let links = Links::of(list);
            assert!(links.files.file("n.md", name).is_some());
            assert!(Arc::ptr_eq(&links, &Links::of(list)));
        }
        assert!(Arc::ptr_eq(&first, &Links::of(&lists[0].0)));
    }

    async fn page_of(root: &Path) -> NotePage {
        let files = Arc::new(crate::vault_files::VaultFiles::default());
        NotePage {
            vault: "v".into(),
            root: root.canonicalize().unwrap(),
            path: VaultPath::new("n.md"),
            files: files.list(root).await.unwrap(),
            statuses: Default::default(),
            strict_line_breaks: false,
            at: None,
            hit: None,
        }
    }

    /// Here nothing ends a page that takes long, as a request does.
    #[tokio::test]
    async fn a_page_over_the_limits_is_refused_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let page = page_of(dir.path()).await;
        // The first limit is one of bytes, and the cut can be in the middle of a character.
        let longest = "a".repeat(16 << 20);
        for (note, reason) in [
            (format!("{longest}\u{e9}"), Some("the note is too long")),
            (format!("{longest}a"), Some("the note is too long")),
            // One that is just short enough is read, but its page is longer.
            (
                format!("{}\u{e9}", &longest[2..]),
                Some("the page of the note would be too long"),
            ),
            ("a\u{e9}".into(), None),
            (
                "```\na\n```\n".repeat(50_000),
                Some("the page of the note would be too long"),
            ),
            (
                "- [ ] a\n".repeat(100_001),
                Some("the note has too many tasks"),
            ),
        ] {
            std::fs::write(dir.path().join("n.md"), &note).unwrap();
            let answer = page.make().unwrap();
            let answer: serde_json::Value = serde_json::from_slice(&answer).unwrap();
            assert_eq!(answer["refused"].as_str(), reason, "{}", note.len());
            assert_eq!(answer["parts"].is_array(), reason.is_none());
        }
    }

    #[tokio::test]
    async fn embedded_notes_have_a_budget_of_bytes_and_of_time() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a", "b", "c"] {
            std::fs::write(dir.path().join(format!("{name}.md")), name.repeat(10)).unwrap();
        }
        let page = page_of(dir.path()).await;
        let mut vault = Embedded::new(&page);
        vault.left.set(25);
        let text = |vault: &Embedded, file, most| vault.text(file, most).map(Cow::into_owned);
        // Too long for one place is not too long for all.
        assert_eq!(text(&vault, "a.md", 9), None);
        assert_eq!(text(&vault, "a.md", 8), None);
        for _ in 0..5 {
            // It is read once.
            assert_eq!(text(&vault, "a.md", 10).unwrap(), "a".repeat(10));
        }
        assert_eq!(text(&vault, "a.md", 9), None);
        assert_eq!(text(&vault, "b.md", 99).unwrap(), "b".repeat(10));
        assert_eq!(text(&vault, "c.md", 99), None);

        vault = Embedded::new(&page);
        assert_eq!(text(&vault, "a.md", 99).unwrap(), "a".repeat(10));
        vault.until = Instant::now() - Duration::from_millis(1);
        assert_eq!(text(&vault, "a.md", 99).unwrap(), "a".repeat(10));
        assert_eq!(text(&vault, "b.md", 99), None);
    }

    #[test]
    fn random_numbers_use_all_bits() {
        let all: Vec<u64> = (0..200).map(|_| random()).collect();
        assert_eq!(all.iter().fold(0, |bits, it| bits | it), u64::MAX);
        assert_eq!(all.iter().fold(u64::MAX, |bits, it| bits & it), 0);
    }

    #[test]
    fn a_text_that_is_there_several_times_is_not_sure() {
        for (text, rest, found) in [
            // Where it was.
            ("a red red red", 7, Some((6, true))),
            // They overlap. The text was `red red`, and there is more below it now.
            ("head\nred red red\nend changed\n", 12, Some((9, false))),
            ("red red red", 0, Some((4, false))),
            ("red red red", 99, Some((0, false))),
            ("x red red y", 99, Some((2, true))),
            ("x red red y", 0, Some((2, true))),
            ("red red x red red y", 10, Some((10, false))),
            ("red red ............ red red", 20, Some((0, false))),
            // In the middle of a character.
            ("\u{1f600}red red", 9, Some((4, true))),
            ("red red\u{1f600}\u{1f600}", 3, Some((0, true))),
            ("red", 3, None),
            ("", 3, None),
        ] {
            let hit = Hit {
                rest,
                text: "red red".to_string(),
            };
            assert_eq!(hit.find(text), found, "{text:?} {rest}");
        }
        let hit = |text: &str| Hit {
            rest: 1,
            text: text.to_string(),
        };
        assert_eq!(
            hit("\u{e4}\u{e4}").find("\u{e4}\u{e4}\u{e4}"),
            Some((2, false))
        );
        assert_eq!(hit("").find("a"), None);
    }
}
