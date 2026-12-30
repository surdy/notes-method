//! What links, tags and inline fields from the tree (#326) change in the index: which ones it did not have, which it had and are none,
//! and why. `notesmith vault index-changes` reports it, and the tests see to it that every difference has a reason.
//!
//! "Before" is [`before`]. All of this can go when nobody comes from a version of before any more. Links and tags in properties are not
//! compared, as they are found as ever.

pub mod before;

use crate::syntax::{extract, references};
use notesmith_core::{LinkType, TaskStatusMap};
use notesmith_ofm::{Document, Kind, Refusal, parse};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

/// What the index has of a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum What {
    /// `[[a]]`
    Link,
    /// `![[a]]`, and an image of the vault.
    Embed,
    /// `[a](b.md)`
    MarkdownLink,
    /// `[a](https://b)`
    ExternalLink,
    /// The same tag counts once in each note.
    Tag,
    /// `[a:: b]`
    Field,
}

/// Why something is new, gone or another one. If there are several reasons, it is the first one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// Gone: the parser refuses the note, so nobody knows.
    Unknown,
    /// Gone.
    InHtml,
    /// Gone.
    InFormula,
    /// Gone.
    InCode,
    /// Gone: Obsidian has the properties of the note there.
    InProperties,
    /// Gone: it is a part of a link or an address, or behind a backslash.
    InOther,
    /// Gone: a part of the note is too deep to be read, and nobody knows whether this is a part of that.
    TooDeep,
    /// Gone: Obsidian reads it as text.
    IsText,
    /// New: for Obsidian the properties end sooner.
    BelowProperties,
    /// New: something before it looked like code, and is none.
    NoCode,
    /// New: `![a](b.png)`.
    Image,
    /// New: with a title, spaces, brackets or something else that the expressions did not know.
    OtherForm,
    /// New: with letters beyond A to Z, or a digit at its start.
    Letters,
    /// New: right behind something else than a space, such as the mark of formatting.
    Beside,
    /// In both, but it says something else.
    OtherText,
    /// In both, but only its kind is another one, such as `mailto:` that is not a file.
    OtherKind,
    /// None of these. There should not be any.
    NotKnown,
}

impl Why {
    /// For people.
    pub fn text(self) -> &'static str {
        match self {
            Self::Unknown => "in a note that is too large to be read as Obsidian does",
            Self::InHtml => "in HTML",
            Self::InFormula => "in a formula",
            Self::InCode => "in code",
            Self::InProperties => "in the properties",
            Self::InOther => "part of something else, such as a link or an address",
            Self::TooDeep => "in a note with a part that is nested too deep to be read",
            Self::IsText => "is text for Obsidian",
            Self::BelowProperties => "where the properties end sooner",
            Self::NoCode => "behind something that looked like code",
            Self::Image => "an image of the vault in Markdown, `![a](b.png)`",
            Self::OtherForm => "written in a way that was not known",
            Self::Letters => "with letters beyond A to Z, or a digit at its start",
            Self::Beside => "right behind a mark, as in `*#a*`",
            Self::OtherText => "says something else",
            Self::OtherKind => "of another kind",
            Self::NotKnown => "for another reason",
        }
    }
}

/// Something that is not the same in both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// What it is now, or was, if it is gone.
    pub what: What,
    /// In the file.
    pub line: usize,
    /// Where it stands, in bytes of the file.
    pub at: usize,
    /// Whether the index had it.
    pub was: bool,
    /// Whether it has it now. If both, it is another one.
    pub is: bool,
    /// The first reason.
    pub why: Why,
}

/// A note, before and now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// How many of each there were.
    pub before: BTreeMap<What, usize>,
    /// How many there are.
    pub now: BTreeMap<What, usize>,
    /// How many links are in both, but had the number of another line, because lines were counted without the properties.
    pub moved: usize,
    /// If so, nobody knows them any more, and all that the note had is among the changes.
    pub refused: Option<Refusal>,
    /// A part of the note is nested too deep, so what is now may lack something.
    pub is_cut_off: bool,
    /// In the order of the note.
    pub changes: Vec<Change>,
}

/// One of them, in both the same way.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    what: What,
    range: Range<usize>,
    line: usize,
    says: [String; 2],
}

fn of_link(link: &LinkType) -> What {
    match link {
        LinkType::Embed => What::Embed,
        LinkType::MarkdownLink => What::MarkdownLink,
        LinkType::ExternalLink => What::ExternalLink,
        LinkType::WikiLink | LinkType::HeadingRef | LinkType::BlockRef | LinkType::Anchor => {
            What::Link
        }
    }
}

/// Things of one sort are found again by one end: a link by its last byte, as `[a [b](c)` began somewhere else before, and others by
/// their first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Sort {
    Link,
    Tag,
    Field,
}

impl Item {
    fn key(&self) -> (Sort, usize) {
        match self.what {
            What::Tag => (Sort::Tag, self.range.start),
            What::Field => (Sort::Field, self.range.start),
            _ => (Sort::Link, self.range.end),
        }
    }
}

type Items = BTreeMap<(Sort, usize), Item>;

fn put(items: &mut Items, item: Item) {
    items.insert(item.key(), item);
}

/// Of the text without properties, which starts at `start` in the file.
fn items_before(body: &str, start: usize, above: usize) -> Items {
    let mut items = Items::new();
    let place = |at: notesmith_core::SourcePosition| {
        let from = start + at.offset;
        (from..from + at.length, at.line + above)
    };
    let links = [
        before::parse_links(body),
        before::parse_embeds(body),
        before::parse_markdown_links(body),
    ];
    for link in links.into_iter().flatten() {
        let (range, line) = place(link.position);
        let what = of_link(&link.link_type);
        let says = [link.target, link.display_text.unwrap_or_default()];
        put(
            &mut items,
            Item {
                what,
                range,
                line,
                says,
            },
        );
    }
    for (tag, position) in before::parse_tags(body) {
        let (range, line) = place(position);
        let says = [tag, String::new()];
        put(
            &mut items,
            Item {
                what: What::Tag,
                range,
                line,
                says,
            },
        );
    }
    for field in before::parse_inline_fields(body) {
        let (range, line) = place(field.position);
        let says = [field.key, field.value];
        put(
            &mut items,
            Item {
                what: What::Field,
                range,
                line,
                says,
            },
        );
    }
    items
}

fn items_now(tree: &Document) -> Result<Items, Refusal> {
    let mut items = Items::new();
    let place = |at: notesmith_core::SourcePosition| (at.offset..at.offset + at.length, at.line);
    let found = references(tree, "")?;
    for link in found.links {
        let (range, line) = place(link.position);
        let what = of_link(&link.link_type);
        let says = [link.target, link.display_text.unwrap_or_default()];
        put(
            &mut items,
            Item {
                what,
                range,
                line,
                says,
            },
        );
    }
    for tag in found.tags {
        let (range, line) = place(tag.position);
        let says = [tag.tag, String::new()];
        put(
            &mut items,
            Item {
                what: What::Tag,
                range,
                line,
                says,
            },
        );
    }
    for field in extract(tree, &TaskStatusMap::default()).inline_fields {
        let (range, line) = place(field.position);
        let says = [field.key, field.value];
        put(
            &mut items,
            Item {
                what: What::Field,
                range,
                line,
                says,
            },
        );
    }
    Ok(items)
}

fn tags(items: &Items) -> HashSet<String> {
    let tags = items.values().filter(|it| it.what == What::Tag);
    tags.map(|it| it.says[0].clone()).collect()
}

fn count(items: &Items) -> BTreeMap<What, usize> {
    let mut counts = BTreeMap::new();
    for item in items.values().filter(|it| it.what != What::Tag) {
        *counts.entry(item.what).or_default() += 1;
    }
    let tags = tags(items).len();
    if tags > 0 {
        counts.insert(What::Tag, tags);
    }
    counts
}

/// Compares both ways for one note.
pub fn compare(content: &str) -> Changes {
    let (_, body) = crate::extract_frontmatter(content);
    let start = content.len() - body.len();
    let above = content[..start].matches('\n').count();
    let mut old = items_before(body, start, above);
    let mut found = Changes {
        before: count(&old),
        ..Changes::default()
    };
    let read = parse(content).and_then(|tree| Ok((items_now(&tree)?, tree)));
    let (new, tree) = match read {
        Ok(read) => read,
        Err(refusal) => {
            found.refused = Some(refusal);
            let mut seen = HashSet::new();
            for item in old.into_values() {
                if item.what != What::Tag || seen.insert(item.says[0].clone()) {
                    found.changes.push(gone(&item, Why::Unknown));
                }
            }
            found.changes.sort_by_key(|it| it.at);
            return found;
        }
    };
    found.now = count(&new);
    found.is_cut_off = tree.is_cut_off();
    let otherwise = if found.is_cut_off {
        Why::TooDeep
    } else {
        Why::IsText
    };
    let (mut tags_before, mut tags_now) = (tags(&old), tags(&new));
    let taken = Taken::new(&tree);
    let first_code = content.find(['`', '~']).unwrap_or(content.len());
    for (key, item) in new {
        let was = old.remove(&key);
        if item.what == What::Tag {
            // Whoever had the tag has it still, and another one at the same place is no change by itself.
            if tags_before.insert(item.says[0].clone()) {
                let why = why_new(content, &item, start, first_code);
                found.changes.push(change(&item, false, true, why));
            }
            if let Some(was) = was.filter(|was| tags_now.insert(was.says[0].clone())) {
                found.changes.push(gone(&was, Why::OtherText));
            }
            continue;
        }
        let Some(was) = was else {
            let why = why_new(content, &item, start, first_code);
            found.changes.push(change(&item, false, true, why));
            continue;
        };
        if was.line == item.line && above > 0 && item.what != What::Field {
            found.moved += 1;
        }
        if was.says != item.says {
            found
                .changes
                .push(change(&item, true, true, Why::OtherText));
        } else if was.what != item.what {
            found
                .changes
                .push(change(&item, true, true, Why::OtherKind));
        }
    }
    for item in old.into_values() {
        if item.what == What::Tag && !tags_now.insert(item.says[0].clone()) {
            continue;
        }
        let why = taken.at(item.range.start).unwrap_or(otherwise);
        found.changes.push(gone(&item, why));
    }
    found.changes.sort_by_key(|it| (it.at, it.what));
    found
}

fn change(item: &Item, was: bool, is: bool, why: Why) -> Change {
    Change {
        what: item.what,
        line: item.line,
        at: item.range.start,
        was,
        is,
        why,
    }
}

fn gone(item: &Item, why: Why) -> Change {
    change(item, true, false, why)
}

fn why_new(content: &str, item: &Item, start: usize, first_code: usize) -> Why {
    let at = item.range.start;
    if at < start {
        return Why::BelowProperties;
    }
    let text = &content[item.range.clone()];
    let mut letters = text.chars().skip(1);
    let is_known = |it: char| it.is_ascii_alphanumeric() || "/_-".contains(it);
    let before = content[start..at].chars().next_back();
    match item.what {
        What::Embed if text.starts_with("![") && !text.starts_with("![[") => Why::Image,
        What::Tag
            if !letters.next().is_some_and(|it| it.is_ascii_alphabetic())
                || !letters.all(is_known) =>
        {
            Why::Letters
        }
        What::Tag if before.is_some_and(|it| !it.is_whitespace() && it != '(') => Why::Beside,
        // Whatever the expressions read as it stands here, they would have found.
        What::Link | What::Embed | What::MarkdownLink | What::ExternalLink
            if !is_link_before(text) =>
        {
            Why::OtherForm
        }
        _ if first_code < at + text.len() => Why::NoCode,
        What::Tag => Why::NotKnown,
        _ => Why::OtherForm,
    }
}

/// Whether the expressions took all of it for one link.
fn is_link_before(text: &str) -> bool {
    let mut links = before::parse_links(text);
    links.extend(before::parse_embeds(text));
    links.extend(before::parse_markdown_links(text));
    links.iter().any(|it| it.position.length == text.len())
}

/// Where no link, tag or field can be, in the order of the note. None is in another one.
struct Taken(Vec<(Range<usize>, Why)>);

impl Taken {
    fn new(tree: &Document) -> Self {
        let mut taken: Vec<(Range<usize>, Why)> = Vec::new();
        for id in tree.walk() {
            let why = match tree.kind(id) {
                Kind::Frontmatter => Why::InProperties,
                Kind::IndentedCode | Kind::FencedCode | Kind::CodeSpan => Why::InCode,
                Kind::Html | Kind::InlineHtml => Why::InHtml,
                Kind::Math { .. } | Kind::MathBlock => Why::InFormula,
                Kind::Wikilink
                | Kind::Embed
                | Kind::Escape
                | Kind::Address
                | Kind::Definition
                | Kind::Destination
                | Kind::Title
                | Kind::Alt
                | Kind::Label => Why::InOther,
                _ => continue,
            };
            let span = tree.span(id);
            if taken.last().is_none_or(|last| last.0.end <= span.start) {
                taken.push((span, why));
            }
        }
        Self(taken)
    }

    fn at(&self, byte: usize) -> Option<Why> {
        let before = self.0.partition_point(|(span, _)| span.start <= byte);
        let (span, why) = self.0.get(before.checked_sub(1)?)?;
        span.contains(&byte).then_some(*why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(text: &str) -> Vec<(char, What, usize, Why)> {
        let sign = |it: &Change| match (it.was, it.is) {
            (false, _) => '+',
            (true, false) => '-',
            _ => '~',
        };
        let found = compare(text).changes;
        found
            .iter()
            .map(|it| (sign(it), it.what, it.line, it.why))
            .collect()
    }

    #[test]
    fn every_reason_has_its_example() {
        use What::*;
        for (text, sign, what, why) in [
            ("<!-- [[a]] -->", '-', Link, Why::InHtml),
            ("<div>\n#a\n</div>", '-', Tag, Why::InHtml),
            ("$$\n[[a]]\n$$", '-', Link, Why::InFormula),
            ("a\n\n    ![[b]]", '-', Embed, Why::InCode),
            ("\\[a:: b]", '-', Field, Why::InOther),
            ("(#a)", '-', Tag, Why::IsText),
            ("[[a\nb]]", '-', Link, Why::IsText),
            (
                "---\na: b\n--- \n[[a]]\n---\n",
                '+',
                Link,
                Why::BelowProperties,
            ),
            ("a ` b\n\n[[c]]\n\nd ` e", '+', Link, Why::NoCode),
            ("![a](b.png)", '+', Embed, Why::Image),
            ("[a](<b c.md>)", '+', MarkdownLink, Why::OtherForm),
            ("#\u{fc}ber", '+', Tag, Why::Letters),
            ("#2a", '+', Tag, Why::Letters),
            ("*#a*", '+', Tag, Why::Beside),
            ("[a](b%20c.md)", '~', MarkdownLink, Why::OtherText),
            ("[a](mailto:b@c.de)", '~', ExternalLink, Why::OtherKind),
        ] {
            let found = changes(text);
            let is_it =
                matches!(found[..], [(its, of, _, it)] if (its, of, it) == (sign, what, why));
            assert!(is_it, "{text:?} {found:?}");
        }
        let same = "[[a]] ![[b|c]] [d](e.md) [f](https://g) #h [i:: j] %%[[k]] #l%%\n";
        assert_eq!(changes(same), []);
    }

    #[test]
    fn a_tag_counts_once_in_a_note() {
        // One is in HTML, and the note has it still.
        assert_eq!(changes("#a\n\n<!-- #a -->\n"), []);
        // Two of the same are one change.
        let html = "<!-- #a --> <!-- #a -->\n";
        assert_eq!(changes(html), [('-', What::Tag, 1, Why::InHtml)]);
        // It was cut off, which is another tag.
        let cut = changes("b #caf\u{e9}");
        let wanted = [
            ('+', What::Tag, 1, Why::Letters),
            ('-', What::Tag, 1, Why::OtherText),
        ];
        assert_eq!(cut, wanted);
        let found = compare("#a #a [[b]]");
        let wanted = BTreeMap::from([(What::Link, 1), (What::Tag, 1)]);
        assert_eq!((&found.before, &found.now), (&wanted, &wanted));
    }

    #[test]
    fn lines_count_from_the_start_of_the_file() {
        let found = compare("---\na: b\n---\n[[a]]\n<!-- [[b]] -->\n");
        assert_eq!(found.moved, 1);
        assert_eq!(found.changes.len(), 1);
        assert_eq!((found.changes[0].line, found.changes[0].at), (5, 24));
    }

    #[test]
    fn what_may_be_too_deep_is_not_called_text() {
        let deep = |count: usize| {
            let text = format!("{}[[a]]{}", "[b </a> ".repeat(count), "](c)".repeat(count));
            let found = compare(&format!("{text}\n\n(#d) <!-- #e -->\n"));
            let gone = |it: &&Change| it.was && !it.is && it.what != What::MarkdownLink;
            let gone: Vec<_> = found.changes.iter().filter(gone).cloned().collect();
            let whys = gone.iter().map(|it| (it.what, it.why)).collect::<Vec<_>>();
            (found.is_cut_off, whys)
        };
        let in_html = (What::Tag, Why::InHtml);
        assert_eq!(deep(100), (false, vec![(What::Tag, Why::IsText), in_html]));
        let too_deep = |what| (what, Why::TooDeep);
        let wanted = vec![too_deep(What::Link), too_deep(What::Tag), in_html];
        assert_eq!(deep(101), (true, wanted));
    }

    #[test]
    fn a_note_that_is_refused_loses_all_that_it_had() {
        let text = format!("[[a]] #b #b\n{}", "\n".repeat((1 << 22) + 1));
        let found = compare(&text);
        assert_eq!(found.refused, Some(Refusal::TooManyLines));
        assert!(found.now.is_empty());
        let whys: Vec<_> = found.changes.iter().map(|it| (it.what, it.why)).collect();
        assert_eq!(
            whys,
            [(What::Link, Why::Unknown), (What::Tag, Why::Unknown)]
        );
    }
}
