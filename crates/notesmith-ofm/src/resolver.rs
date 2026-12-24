//! Which file a link leads to.

use crate::wikilink::normal_characters;
use std::collections::HashMap;

/// Knows the files of the vault, which this library does not: it reads none itself.
///
/// The caller supplies it. [`Files`] has Obsidian's rules.
pub trait Resolver {
    /// The path in the vault of the file that a link leads to, if there is one.
    ///
    /// `note` is the path of the note that has the link in its text, because links can start from its
    /// folder. In an embed that is the embedded note, not the one that is shown. `link` is what the
    /// note says, without a heading, a block or an alias. It is empty for the note itself.
    fn file(&self, note: &str, link: &str) -> Option<String>;
}

/// Finds nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFiles;

impl Resolver for NoFiles {
    fn file(&self, _note: &str, _link: &str) -> Option<String> {
        None
    }
}

/// The files of a vault, by their names. Made once, and then asked for each link.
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
            let path = normal(path);
            let key = path.to_lowercase();
            let files = by_name.entry(name(&key).to_string()).or_default();
            files.push(File { path, key });
        }
        for files in by_name.values_mut() {
            files.sort_by_cached_key(|file| (file.path.encode_utf16().count(), file.path.clone()));
        }
        Self { by_name }
    }

    fn find(&self, link: &str, folder: &str, is_whole: bool) -> Option<String> {
        let files = self.by_name.get(name(link))?;
        let whole = files.iter().find(|file| file.key == link);
        let found = whole.or_else(|| {
            let ending = || files.iter().filter(|file| file.key.ends_with(link));
            let near = ending().find(|file| file.key.starts_with(folder));
            near.or_else(|| ending().next()).filter(|_| !is_whole)
        });
        found.map(|file| file.path.clone())
    }
}

/// In bytes. Longer than any path that a file can have, so that no copies are made of longer links.
const LONGEST: usize = 1 << 16;

impl Resolver for Files {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        if link.is_empty() {
            return Some(normal(note));
        }
        if link.len() > LONGEST {
            return None;
        }
        let link = normal(link).to_lowercase();
        // With a `/` at the end, unless it is the top of the vault.
        let folder = normal(folder(note)).to_lowercase();
        let (link, is_whole) = match link.strip_prefix('/') {
            Some(link) => (link.to_string(), true),
            None => (without_dots(&link, &folder), false),
        };
        self.find(&link, &folder, is_whole)
            .or_else(|| self.find(&(link + ".md"), &folder, is_whole))
    }
}

fn normal(path: &str) -> String {
    normal_characters(path).collect()
}

/// The last part of a path.
fn name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// All but the last part of a path.
fn folder(path: &str) -> &str {
    path.strip_suffix(name(path)).unwrap_or_default()
}

/// Without `./` and `../` at the start. More of them than there are folders do no harm.
fn without_dots(link: &str, from: &str) -> String {
    let mut above = from;
    let mut rest = link;
    loop {
        if let Some(after) = rest.strip_prefix("./") {
            rest = after;
        } else if let Some(after) = rest.strip_prefix("../") {
            rest = after;
            above = folder(above.trim_end_matches('/'));
        } else if rest.len() == link.len() {
            return link.to_string();
        } else {
            return format!("{above}{rest}");
        }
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
        let found = files.file(note, link);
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
    fn a_link_that_no_file_can_have_is_not_looked_for() {
        let files = Files::new(["a.md"]);
        let dots = |count: usize| files.file("b.md", &("./".repeat(count) + "a"));
        assert_eq!(dots(LONGEST / 2 - 1).as_deref(), Some("a.md"));
        assert_eq!(dots(LONGEST / 2), None);
        let files = Files::new(["ab.md", "abc.md"]);
        let long = |name: &str| files.file("b.md", &("./".repeat(LONGEST / 2 - 1) + name));
        assert_eq!(long("ab").as_deref(), Some("ab.md"));
        assert_eq!(long("abc"), None);
    }

    /// As JavaScript counts: neither bytes nor characters. Not captured.
    #[test]
    fn the_shortest_path_is_that_in_utf_16() {
        let first = |paths: [&'static str; 2]| Files::new(paths).file("n/b.md", "a");
        let two_bytes = "\u{e9}\u{e9}/a.md";
        assert_eq!(first(["xyz/a.md", two_bytes]).as_deref(), Some(two_bytes));
        // As long as the other, so the alphabet decides.
        assert_eq!(
            first(["\u{1f389}/a.md", "xy/a.md"]).as_deref(),
            Some("xy/a.md")
        );
        assert_eq!(first(["xy/a.md", "wz/a.md"]).as_deref(), Some("wz/a.md"));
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
