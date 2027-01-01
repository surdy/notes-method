//! Which file a link leads to.

use crate::source::{Steps, offset};
use crate::wikilink::normal_characters;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::ops::Range;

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

    /// The address from which a page loads a file, such as a picture, a sound or a film. `file` is a path that
    /// [`Resolver::file`] gave. The page has what this says, with nothing but its quotes and the like escaped, and
    /// an end such as `#t=0.001` for a film. So it has to be one that is safe there, in which characters such as `#`
    /// or `?` of the path are encoded, and it cannot have a `#` of its own.
    ///
    /// None, as here, if there is none. Then the page has the element, but without its `src`.
    fn address(&self, _file: &str) -> Option<String> {
        None
    }

    /// The text of a note that is embedded. `file` is a path that [`Resolver::file`] gave, with the end `.md`. A page can ask for the
    /// same one many times, so it should not take long. [`Files`] gives paths in Unicode's form C and with a space for each U+00A0, which
    /// need not be how the file system has them, see [`normal_path`](crate::normal_path).
    ///
    /// None, as here, if it cannot be read, is no text, or is longer than `most` bytes. Then the page has a card with the name of the
    /// file. Nobody asks for the note that the page is of, because its text is known.
    fn text(&self, _file: &str, _most: usize) -> Option<Cow<'_, str>> {
        None
    }
}

/// Finds nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFiles;

impl Resolver for NoFiles {
    fn file(&self, _note: &str, _link: &str) -> Option<String> {
        None
    }
}

/// The files of a vault. Made once, and then asked for each link.
///
/// The rules fit all links of the captures. In this order:
///
/// 1. `./` and `../` start at the folder of the note, `/` at the top of the vault.
/// 2. The file with this whole path, in any case.
/// 3. Not after `/`: files with this name whose path ends with the link. Those in or below the
///    folder of the note come first, then the one with the shortest path.
/// 4. The same with `.md` after the link.
///
/// However many files have the same name, and however the vault is made, a link looks at no more of
/// them than some times the root of their number.
#[derive(Clone, Debug, Default)]
pub struct Files {
    /// The paths, the best first: the shortest, then by the alphabet.
    paths: Texts,
    /// The same in lower case.
    keys: Texts,
    /// The files by their keys. Those of a folder are next to each other.
    by_start: Vec<u32>,
    /// The files by their keys from the end to the start, with a `/` before each. Those that a link
    /// can mean are next to each other.
    by_end: Vec<u32>,
    /// The files by both orders at once. The first node is the best file. After it come the nodes of
    /// one half of the others, and then those of the other half. Both are made in the same way, but
    /// divided by the other order.
    tree: Vec<Node>,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    file: u32,
    /// Where it is in `by_start` and in `by_end`. Below each node, they change sides.
    places: (u32, u32),
    /// The first place in the second half below it.
    split: u32,
}

impl Files {
    /// Of all paths, with `/` between their parts. Only those count that [`is_seen`] says. A path is found in the form that Obsidian
    /// has, see [`Resolver::text`].
    pub fn new<'p>(paths: impl IntoIterator<Item = &'p str>) -> Self {
        let paths = paths.into_iter().filter(|path| is_seen(path));
        let mut paths: Vec<_> = paths.map(normal).collect();
        paths.sort_by_cached_key(|path| (path.encode_utf16().count(), path.clone()));
        let keys = Texts::new(paths.iter().map(|path| path.to_lowercase()));
        let paths = Texts::new(paths.into_iter());
        let mut by_start: Vec<_> = (0..).take(keys.ends.len()).collect();
        let mut by_end = by_start.clone();
        // The best comes first of those that differ only in case.
        by_start.sort_by_key(|file| (keys.get(*file), *file));
        by_end.sort_by(|a, b| from_end(keys.get(*a)).cmp(from_end(keys.get(*b))));
        let node = |file| Node {
            file,
            places: (0, 0),
            split: 0,
        };
        let mut tree: Vec<_> = (0..).take(keys.ends.len()).map(node).collect();
        for (place, file) in (0..).zip(&by_start) {
            if let Some(node) = tree.get_mut(*file as usize) {
                node.places.0 = place;
            }
        }
        for (place, file) in (0..).zip(&by_end) {
            if let Some(node) = tree.get_mut(*file as usize) {
                node.places.1 = place;
            }
        }
        divide(&mut tree);
        Self {
            paths,
            keys,
            by_start,
            by_end,
            tree,
        }
    }

    fn find(&self, link: &str, folder: &str, is_whole: bool, steps: &mut Steps) -> Option<&str> {
        let start = place(&self.by_start, |file| {
            let key = self.keys.get(file);
            steps.add(key.len().min(link.len()) + 1);
            key < link
        });
        let first = self.by_start.get(start as usize);
        let whole = first.filter(|file| self.keys.get(**file) == link);
        if let Some(file) = whole {
            return Some(self.paths.get(*file));
        }
        if is_whole {
            return None;
        }
        // A link without folders is a whole name, otherwise the first folder can be cut.
        let slash = if link.contains('/') { "" } else { "/" };
        let end = || link.bytes().rev().chain(slash.bytes());
        // A key that has nothing before the end is none of them. As a whole path it would have been
        // found, but for `.//a` in a note at the top of the vault: that is `/a`, and does not mean `a`.
        let after = place(&self.by_end, |file| {
            let key = self.keys.get(file);
            steps.add(key.len().min(link.len()) + 1);
            from_end(key).cmp(end()).is_le()
        });
        // Most links have few files after this place, or none.
        let more = self.by_end.get(after as usize..).unwrap_or_default();
        let count = near_place(more, |file| {
            let key = self.keys.get(file);
            steps.add(key.len().min(link.len()) + 1);
            let length = link.len() + slash.len();
            from_end(key).take(length).cmp(end()).is_le()
        });
        if count == 0 {
            return None;
        }
        let ends = after..after + count;
        let mut starts = |is_before: fn(Ordering) -> bool| {
            place(&self.by_start, |file| {
                let key = self.keys.get(file).as_bytes();
                steps.add(key.len().min(folder.len()) + 1);
                is_before(
                    key.get(..folder.len())
                        .unwrap_or(key)
                        .cmp(folder.as_bytes()),
                )
            })
        };
        let near = if folder.is_empty() {
            0..0
        } else {
            starts(Ordering::is_lt)..starts(Ordering::is_le)
        };
        let mut best = |starts: Range<u32>| {
            let found = best(&self.tree, &starts, &ends, u32::MAX, steps);
            (found < u32::MAX).then_some(found)
        };
        let found = best(near).or_else(|| best(0..u32::MAX));
        found.map(|file| self.paths.get(file))
    }
}

/// Texts one after another, which takes less than half as much as a `String` for each.
#[derive(Clone, Debug, Default)]
struct Texts {
    all: String,
    ends: Vec<usize>,
}

impl Texts {
    fn new(texts: impl Iterator<Item = String>) -> Self {
        let mut new = Self::default();
        for text in texts {
            new.all.push_str(&text);
            new.ends.push(new.all.len());
        }
        new.all.shrink_to_fit();
        new.ends.shrink_to_fit();
        new
    }

    fn get(&self, index: u32) -> &str {
        let index = index as usize;
        let start = index.checked_sub(1).and_then(|index| self.ends.get(index));
        let end = self.ends.get(index).copied().unwrap_or_default();
        let text = self.all.get(start.copied().unwrap_or_default()..end);
        text.unwrap_or_default()
    }
}

fn from_end(key: &str) -> impl Iterator<Item = u8> + '_ {
    key.bytes().rev().chain(std::iter::once(b'/'))
}

/// The first place where this is no longer true.
fn place(files: &[u32], mut is_before: impl FnMut(u32) -> bool) -> u32 {
    offset(files.partition_point(|file| is_before(*file)))
}

/// The same, for one that is probably among the first.
fn near_place(files: &[u32], mut is_before: impl FnMut(u32) -> bool) -> u32 {
    let mut size = 1;
    while files.get(size - 1).is_some_and(|file| is_before(*file)) {
        size *= 2;
    }
    let half = size / 2;
    let files = files.get(half..size.min(files.len())).unwrap_or_default();
    offset(half) + place(files, is_before)
}

/// Puts the nodes in the order of [`Files::tree`]. Each call halves them, so few are open
/// at once.
///
/// The halves are made by the first of the two places. Then each node changes its places, so that the
/// halves of the halves are made by the other one, and so on in turn. The node before the halves has the
/// smallest number of all below it, which is the best file.
fn divide(nodes: &mut [Node]) {
    let files = nodes.iter().enumerate();
    let Some((best, _)) = files.min_by_key(|(_, node)| node.file) else {
        return;
    };
    nodes.swap(0, best);
    let Some((first, others)) = nodes.split_first_mut() else {
        return;
    };
    let half = others.len() / 2;
    if others.is_empty() {
        return;
    }
    let (_, middle, _) = others.select_nth_unstable_by_key(half, |node| node.places.0);
    first.split = middle.places.0;
    for node in &mut *others {
        node.places = (node.places.1, node.places.0);
    }
    let (before, after) = others.split_at_mut(half);
    divide(before);
    divide(after);
}

/// The best file with both places in these ranges, if it is better than `found`.
fn best(
    nodes: &[Node],
    these: &Range<u32>,
    others: &Range<u32>,
    found: u32,
    steps: &mut Steps,
) -> u32 {
    let Some((first, below)) = nodes.split_first() else {
        return found;
    };
    steps.add(1);
    // All below are worse than the first, see `divide`. So there is nothing to look for below it if it is
    // worse than `found`, nor if it is in both ranges.
    if first.file >= found {
        return found;
    }
    if these.contains(&first.places.0) && others.contains(&first.places.1) {
        return first.file;
    }
    let (before, after) = below.split_at(below.len() / 2);
    let mut found = found;
    if these.start < first.split {
        found = best(before, others, these, found, steps);
    }
    if these.end > first.split {
        found = best(after, others, these, found, steps);
    }
    found
}

/// In bytes. Longer than any path that a file can have, so that no copies are made of longer links.
const LONGEST: usize = 1 << 16;

impl Resolver for Files {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.file_counting(note, link, &mut Steps::default())
    }
}

impl Files {
    fn file_counting(&self, note: &str, link: &str, steps: &mut Steps) -> Option<String> {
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
        self.find(&link, &folder, is_whole, steps)
            .or_else(|| self.find(&(link + ".md"), &folder, is_whole, steps))
            .map(str::to_string)
    }
}

/// Whether a link can lead to a file at this path. Obsidian does not see what starts with a dot, nor a file whose name has no ending,
/// such as `Makefile`.
pub fn is_seen(path: &str) -> bool {
    let is_hidden = path.split('/').any(|part| part.starts_with('.'));
    let (_, ending) = path.rsplit_once('.').unwrap_or_default();
    !is_hidden && !ending.is_empty() && !ending.contains('/')
}

/// How [`Files`] writes a path: in Unicode's form C, and with a space for each U+00A0. Whoever has the files needs it to find the
/// path on the disk again.
pub fn normal(path: &str) -> String {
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
            (".//Tower", None),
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

    /// Not captured: no vault has such paths, but a caller can give them.
    #[test]
    fn a_path_can_start_with_a_slash() {
        let files = Files::new(["/x.md", "y.md"]);
        assert_eq!(files.file("a/b.md", "x").as_deref(), Some("/x.md"));
        assert_eq!(files.file("b.md", ".//x").as_deref(), Some("/x.md"));
        // This one means `/y`.
        assert_eq!(files.file("b.md", ".//y"), None);
        assert_eq!(files.file("b.md", "//y"), None);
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

    /// By trial captures, but for the last two. A file without an end is not there for Obsidian.
    #[test]
    fn a_file_needs_an_end() {
        let files = Files::new(["Makefile", "30", "x.y/z", "a.", "b.c"]);
        for link in ["Makefile", "30", "z", "x.y/z", "a.", "a"] {
            assert_eq!(files.file("n.md", link), None, "{link}");
        }
        assert_eq!(files.file("n.md", "B.c").as_deref(), Some("b.c"));
    }

    /// What `Files` did before it had an index: the rules in the order of their words.
    fn by_looking_at_all(
        paths: &[&str],
        link: &str,
        folder: &str,
        is_whole: bool,
    ) -> Option<String> {
        let mut paths: Vec<_> = paths.to_vec();
        paths.sort_by_key(|path| (path.encode_utf16().count(), *path));
        let key = |path: &&&str| path.to_lowercase();
        let whole = paths.iter().find(|path| key(path) == link);
        let ends = |path: &&&str| {
            let key = key(path);
            !is_whole && name(&key) == name(link) && key.ends_with(link)
        };
        let is_near = |path: &&&str| ends(path) && key(path).starts_with(folder);
        let found = whole
            .or_else(|| paths.iter().find(is_near))
            .or_else(|| paths.iter().find(ends));
        found.map(ToString::to_string)
    }

    #[test]
    fn finds_the_same_as_a_look_at_all_files() {
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        const NAMES: [&str; 8] = ["a", "b", "A", "ba", "aa", "\u{e9}", "\u{1f389}", "b a"];
        let mut found = [0; 3];
        for _ in 0..1_000 {
            let path = |next: &mut dyn FnMut(usize) -> usize, most: usize| {
                let folders = 0..next(most);
                let folders: String = folders.map(|_| NAMES[next(8)].to_string() + "/").collect();
                folders + NAMES[next(8)] + ".c"
            };
            let paths: Vec<_> = (0..40).map(|_| path(&mut next, 5)).collect();
            let paths: Vec<_> = paths.iter().map(String::as_str).collect();
            let files = Files::new(paths.iter().copied());
            for _ in 0..20 {
                // Also what starts in the middle of a folder, or with one `/` too many.
                let link = path(&mut next, 3).to_lowercase();
                let start = link.char_indices().nth(next(3)).map_or(0, |(at, _)| at);
                let link = ["", "", "", "/"][next(4)].to_string() + &link[start..];
                let folder = path(&mut next, 3).to_lowercase();
                let folder = &folder[..folder.rfind('/').map_or(0, |at| at + 1)];
                let is_whole = next(8) == 0;
                let expected = by_looking_at_all(&paths, &link, folder, is_whole);
                let result = files.find(&link, folder, is_whole, &mut Steps::default());
                assert_eq!(
                    result,
                    expected.as_deref(),
                    "{link} in {folder} of {paths:?}"
                );
                let is_near = expected.map(|path| path.to_lowercase().starts_with(folder));
                found[is_near.map_or(2, usize::from)] += 1;
            }
        }
        // Far, near, and nothing.
        assert!(found.iter().all(|count| *count > 1_000), "{found:?}");
    }

    /// The most steps of a link, over vaults that are hard for it.
    fn steps(count: usize) -> u64 {
        // The best files of the vault are in one folder, and those that fit the link in another.
        let crossed = |it: usize| match it % 2 {
            0 => format!("a/{it:07}/c/index.md"),
            _ => format!("b/{it:07}/dd/index.md"),
        };
        // Files that are near are far apart by their ends, and the other way round.
        let mixed = |it: usize| {
            let from_end: String = format!("{it:07}").chars().rev().collect();
            format!("a/{}/{from_end}/index.md", it % 700)
        };
        let vaults: [Vec<_>; 4] = [
            (0..count).map(|it| format!("{it:07}/index.md")).collect(),
            (0..count).map(crossed).collect(),
            (0..count).map(mixed).collect(),
            (0..count).map(|it| format!("{it:07}.md")).collect(),
        ];
        let mut most = 0;
        for paths in vaults {
            let files = Files::new(paths.iter().map(String::as_str));
            for note in [
                "a.md",
                "a/a.md",
                "b/a.md",
                "a/1/a.md",
                "b/0000001/a.md",
                "a/699/a.md",
                "z/a.md",
            ] {
                for link in [
                    "index",
                    "c/index",
                    "dd/index",
                    "0/index",
                    "1/dd/index",
                    "7/index",
                    "/index",
                    "x",
                    "3/c/index",
                    "0/0/index",
                    "0000001",
                    "a/index",
                ] {
                    let mut steps = Steps::default();
                    files.file_counting(note, link, &mut steps);
                    most = most.max(steps.count());
                }
            }
        }
        most
    }

    #[test]
    fn a_link_does_not_look_at_all_files() {
        let (some, many) = (steps(3_000), steps(48_000));
        println!("{some} steps for 3,000 files, {many} for 48,000");
        // The root of 16 is 4.
        assert!(many <= 5 * some, "{some} and then {many}");
        assert!(many <= 2_500, "{many}");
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
