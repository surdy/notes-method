//! Which file a link leads to.

use crate::wikilink::normal;
use std::collections::HashMap;

/// Knows the files of the vault, which this library does not: it reads none itself.
///
/// The caller supplies it, for the note that the links are in. [`Files`] has Obsidian's rules.
pub trait Resolver {
    /// The path in the vault of the file that a link leads to, if there is one. `link` is what the
    /// note says, without a heading, a block or an alias. It is empty for the note itself.
    fn file(&self, link: &str) -> Option<String>;
}

/// A vault without any files.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFiles;

impl Resolver for NoFiles {
    fn file(&self, _link: &str) -> Option<String> {
        None
    }
}

/// The files of a vault, by their names. Made once, and then asked for each note.
///
/// The rules fit all links of the captures. In this order:
///
/// 1. `./` and `../` start at the folder of the note, `/` at the top of the vault.
/// 2. The file with this whole path, in any case.
/// 3. Not after `/`: files with this name whose path ends with the link. Those in or below the
///    folder of the note come first, then the one with the shortest path.
/// 4. The same with `.md` after the link.
#[derive(Clone, Debug, Default)]
pub struct Files {
    /// By the last part of the path, in lower case. The best comes first.
    by_name: HashMap<String, Vec<File>>,
}

#[derive(Clone, Debug)]
struct File {
    path: String,
    /// In lower case.
    key: String,
}

impl Files {
    /// Of all paths, with `/` between their parts. Obsidian does not see what starts with a dot.
    pub fn new<'p>(paths: impl IntoIterator<Item = &'p str>) -> Self {
        let mut by_name: HashMap<_, Vec<_>> = HashMap::new();
        for path in paths {
            if path.split('/').any(|part| part.starts_with('.')) {
                continue;
            }
            let path = normal(path).into_owned();
            let key = path.to_lowercase();
            let files = by_name.entry(name(&key).to_string()).or_default();
            files.push(File { path, key });
        }
        for files in by_name.values_mut() {
            files.sort_by_cached_key(|file| (file.path.encode_utf16().count(), file.path.clone()));
        }
        Self { by_name }
    }

    /// For the links of the note with this path.
    pub fn links_of<'f>(&'f self, note: &str) -> impl Resolver + use<'f> {
        let note = normal(note).into_owned();
        let folder = note.strip_suffix(name(&note)).unwrap_or_default();
        FromNote {
            files: self,
            folder: folder.to_lowercase(),
            note,
        }
    }
}

/// The last part of a path.
fn name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

struct FromNote<'f> {
    files: &'f Files,
    note: String,
    /// In lower case, and with a `/` at the end, unless it is the top of the vault.
    folder: String,
}

impl Resolver for FromNote<'_> {
    fn file(&self, link: &str) -> Option<String> {
        if link.is_empty() {
            return Some(self.note.clone());
        }
        let link = normal(link).to_lowercase();
        let (link, is_whole) = match link.strip_prefix('/') {
            Some(link) => (link.to_string(), true),
            None => (self.without_dots(&link), false),
        };
        self.find(&link, is_whole)
            .or_else(|| self.find(&(link + ".md"), is_whole))
    }
}

impl FromNote<'_> {
    /// Without `./` and `../` at the start. More of them than there are folders do no harm.
    fn without_dots(&self, link: &str) -> String {
        let mut folder = self.folder.as_str();
        let mut rest = link;
        loop {
            if let Some(after) = rest.strip_prefix("./") {
                rest = after;
            } else if let Some(after) = rest.strip_prefix("../") {
                rest = after;
                let above = folder.trim_end_matches('/');
                folder = above.strip_suffix(name(above)).unwrap_or_default();
            } else if rest.len() == link.len() {
                return link.to_string();
            } else {
                return format!("{folder}{rest}");
            }
        }
    }

    fn find(&self, link: &str, is_whole: bool) -> Option<String> {
        let files = self.files.by_name.get(name(link))?;
        let whole = files.iter().find(|file| file.key == link);
        let found = whole.or_else(|| {
            let ending = || files.iter().filter(|file| file.key.ends_with(link));
            let near = ending().find(|file| file.key.starts_with(&self.folder));
            near.or_else(|| ending().next()).filter(|_| !is_whole)
        });
        found.map(|file| file.path.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: [&str; 17] = [
        "shared/Tower.md",
        "shared/old/Tower.md",
        "shared/old/attic/Tower.md",
        "shared/west/Fog.md",
        "shared/far east/fog.md",
        "shared/Harbour.md",
        "shared/Tides.md.md",
        "shared/Release 1.2.md",
        "shared/Sea chart.png",
        "shared/Stra\u{df}e.md",
        "shared/\u{130}zmir.md",
        "shared/Hard\u{a0}space.md",
        "shared/Bu\u{308}cher.md",
        "shared/link-nearest.md",
        "link-nearest/link-nearest.md",
        "link-nearest/below/Fog.md",
        ".trash/Gone.md",
    ];

    fn check(note: &str, link: &str, expected: Option<&str>) {
        let files = Files::new(FILES);
        let found = files.links_of(note).file(link);
        assert_eq!(found.as_deref(), expected, "{link} in {note}");
    }

    /// Cases of links/.
    #[test]
    fn finds_what_obsidian_finds() {
        for (link, expected) in [
            ("", Some("a/b.md")),
            ("Tower", Some("shared/Tower.md")),
            ("old/Tower", Some("shared/old/Tower.md")),
            ("ld/Tower", Some("shared/old/Tower.md")),
            ("attic/Tower", Some("shared/old/attic/Tower.md")),
            ("shared/attic/Tower", None),
            ("ower", None),
            ("SHARED/Old/ATTIC/tower", Some("shared/old/attic/Tower.md")),
            ("/old/Tower", None),
            ("/shared/old/Tower", Some("shared/old/Tower.md")),
            ("../old/Tower", Some("shared/old/Tower.md")),
            ("../../shared/Tower", Some("shared/Tower.md")),
            ("shared/old/../Tower", None),
            ("shared//Tower", None),
            ("shared/Tower/", None),
            ("fog", Some("shared/west/Fog.md")),
            ("Harbour.MD", Some("shared/Harbour.md")),
            ("Harbour ", None),
            ("Harbour.", None),
            ("Tides.md", Some("shared/Tides.md.md")),
            ("Release 1.2", Some("shared/Release 1.2.md")),
            ("Sea chart", None),
            ("sea chart.PNG", Some("shared/Sea chart.png")),
            ("STRA\u{1e9e}E", Some("shared/Stra\u{df}e.md")),
            ("STRASSE", None),
            ("izmir", None),
            ("\u{130}zmir", Some("shared/\u{130}zmir.md")),
            ("Hard space", Some("shared/Hard space.md")),
            ("B\u{fc}cher", Some("shared/B\u{fc}cher.md")),
            ("BU\u{308}CHER", Some("shared/B\u{fc}cher.md")),
            ("Gone", None),
        ] {
            check("a/b.md", link, expected);
        }
    }

    #[test]
    fn files_near_the_note_come_first() {
        let own = Some("link-nearest/link-nearest.md");
        check("link-nearest/a.md", "LINK-Nearest", own);
        check("link-nearest/a.md", "./link-nearest", own);
        check(
            "link-nearest/a.md",
            "fog",
            Some("link-nearest/below/Fog.md"),
        );
        let other = Some("shared/link-nearest.md");
        check("link-nearest/a.md", "shared/link-nearest", other);
        check("a.md", "link-nearest", other);
    }
}
