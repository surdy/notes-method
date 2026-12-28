//! Every normalization rule. Each one risks hiding a real defect from the whole project,
//! so there are few, and tests/rules.rs shows for each what it still lets through.

use crate::html::{self, Data, Node, Tree, subtree_ends};
use crate::json::Json;
use std::collections::BTreeMap;

pub struct Rule {
    pub id: &'static str,
    pub removes: &'static str,
    pub why: &'static str,
    /// What nobody will notice because of this rule.
    pub blind_to: &'static str,
}

pub const VAULT_ID: Rule = Rule {
    id: "vault-id",
    removes: "the vault's id in URLs, `app://<id>/` becomes `app://vault-id/`",
    why: "Obsidian makes up a new id at every start. Only the id that capture.json records \
          for this capture is replaced, and only in Obsidian's HTML.",
    blind_to: "nothing",
};
pub const FOOTNOTE_ID: Rule = Rule {
    id: "footnote-id",
    removes: "the random end of footnote ids, `fn-1-<16 hex digits>` becomes `fn-1-random1`",
    why: "Obsidian draws a new number for every render. Different numbers stay different, so \
          references must still lead to their footnotes.",
    blind_to: "nothing",
};
pub const MATH: Rule = Rule {
    id: "math-source",
    removes: "what MathJax drew; its input, `data-latex` on `mjx-math`, becomes the text of the container",
    why: "Typesetting is MathJax's work. MathJax records its input unchanged, also when it \
          reports an error.",
    blind_to: "how the formula looks",
};
pub const MERMAID: Rule = Rule {
    id: "mermaid-source",
    removes: "what Mermaid drew; its input, which capture.json records, becomes the text of the container, \
              which loses the `style` it got for the drawing, exactly `position: relative;`",
    why: "Drawing is Mermaid's work. The HTML has only the drawing, so the capture tool records \
          what Obsidian gave Mermaid. Only in Obsidian's HTML, and not for an element that the \
          note contains as HTML, which is recorded without a source. A page with more or fewer \
          such elements than recorded is an error. The style is there on some boxes only, and \
          comes from the drawing, not from the note.",
    blind_to: "how the diagram looks",
};
pub const PDF: Rule = Rule {
    id: "pdf-viewer",
    removes: "what is inside the viewer of an embedded PDF, and the `height` that the viewer gives the embed",
    why: "The viewer is a program of Obsidian's, and what it draws comes from the PDF, not from \
          the note. The embed stays, and `src`, `alt`, `width` and `height` have all that the \
          note says. Only in Obsidian's HTML, and only for a viewer that Obsidian has made.",
    blind_to: "how the PDF looks, how high its viewer is, and that the file is broken or locked",
};
pub const HIGHLIGHTING: Rule = Rule {
    id: "code-highlighting",
    removes: "`span.token` in `code.language-*`; the text inside stays",
    why: "Colouring is Prism's work. It gives an entity a `title` with what it stands for, `&` for \
          `&amp;`, or its text if it stands for nothing. A span with one is only removed from \
          Obsidian's HTML, and only if it has the class `entity` and exactly this `title`.",
    blind_to: "how the code is coloured",
};
pub const OFFSETS: Rule = Rule {
    id: "utf16-offsets",
    removes: "nothing; offsets become byte offsets into the file",
    why: "Obsidian counts UTF-16 code units after a byte order mark, Notesmith counts bytes. \
          An offset that is not on a character boundary is left alone and so never matches.",
    blind_to: "nothing",
};
pub const LINE_AND_COLUMN: Rule = Rule {
    id: "line-and-column",
    removes: "`line` and `col` of a position",
    why: "They repeat the offset. Each pair is checked against its offset first, and stays if \
          it says anything else.",
    blind_to: "wrong lines and columns on Notesmith's side, which counts them differently",
};
pub const FOOTNOTE_SECTIONS: Rule = Rule {
    id: "footnote-sections",
    removes: "`line` and `col` of the two empty sections, `text` and `element`, that Obsidian \
              adds behind the last one if a note has footnotes, and of the block that `element` \
              names",
    why: "They have the offset where the note's text ends, but the start of the line below it, so \
          they do not repeat the offset. They follow from it, which is checked first. Both \
          sections and the block stay, with their type, id and offset. Only on Obsidian's side, \
          and only in exactly this shape.",
    blind_to: "nothing about the note",
};
pub const KEY_ORDER: Rule = Rule {
    id: "key-order",
    removes: "the order of the keys of an object",
    why: "In Obsidian's own objects it means nothing. In frontmatter it is the order of the \
          properties, which is compared as a field of its own, `frontmatterOrder`.",
    blind_to: "nothing beyond what `frontmatterOrder` reports",
};
pub const CACHE_VERSION: Rule = Rule {
    id: "cache-version",
    removes: "`v: 2` in the cache",
    why: "It is the same for every note and says nothing about any. Another value stays.",
    blind_to: "nothing",
};

pub const ALL: [&Rule; 11] = [
    &VAULT_ID,
    &FOOTNOTE_ID,
    &MATH,
    &MERMAID,
    &PDF,
    &HIGHLIGHTING,
    &OFFSETS,
    &LINE_AND_COLUMN,
    &FOOTNOTE_SECTIONS,
    &KEY_ORDER,
    &CACHE_VERSION,
];

/// How often each rule applied.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Counts(BTreeMap<&'static str, usize>);

impl Counts {
    pub fn add(&mut self, rule: &Rule, times: usize) {
        if times > 0 {
            *self.0.entry(rule.id).or_default() += times;
        }
    }

    pub fn get(&self, rule: &Rule) -> usize {
        self.0.get(rule.id).copied().unwrap_or(0)
    }

    pub fn merge(&mut self, other: &Counts) {
        for (rule, times) in &other.0 {
            *self.0.entry(rule).or_default() += times;
        }
    }
}

/// What capture.json says about a page. There is nothing for a candidate, which writes
/// `app://vault-id/` and the source of a diagram itself.
#[derive(Default, Clone, Copy)]
pub struct Recorded<'a> {
    pub is_obsidian: bool,
    pub vault_id: Option<&'a str>,
    /// The source of each `.mermaid` container, in document order, or `None` if Mermaid did
    /// not draw it.
    pub mermaid: Option<&'a [Option<String>]>,
}

/// Apply the HTML rules. Fails if the page does not fit what was recorded about it.
pub fn normalize_html(tree: Tree, recorded: Recorded, counts: &mut Counts) -> Result<Tree, String> {
    let tree = replace_vault_id(tree, recorded.vault_id, counts);
    let tree = number_footnote_ids(tree, counts);
    let tree = undraw(tree, recorded.mermaid, counts)?;
    Ok(remove_highlighting(tree, recorded.is_obsidian, counts))
}

fn replace_vault_id(mut tree: Tree, vault_id: Option<&str>, counts: &mut Counts) -> Tree {
    let Some(vault_id) = vault_id else {
        return tree;
    };
    let url = format!("app://{vault_id}/");
    for value in tree.iter_mut().flat_map(attribute_values) {
        counts.add(&VAULT_ID, value.matches(&url).count());
        *value = value.replace(&url, "app://vault-id/");
    }
    tree
}

fn attribute_values(node: &mut Node) -> impl Iterator<Item = &mut String> {
    match &mut node.data {
        Data::Element { attrs, .. } => Some(attrs.values_mut()),
        _ => None,
    }
    .into_iter()
    .flatten()
}

fn number_footnote_ids(mut tree: Tree, counts: &mut Counts) -> Tree {
    let mut randoms: Vec<String> = Vec::new();
    for id in tree.iter().filter_map(|node| node.attr("data-footnote-id")) {
        let Some((start, random)) = id.rsplit_once('-') else {
            continue;
        };
        let is_random = random.len() == 16
            && random
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        let is_footnote = start.starts_with("fn-") || start.starts_with("fnref-");
        if is_footnote && is_random && !randoms.iter().any(|known| known == random) {
            randoms.push(random.to_string());
        }
    }
    for node in &mut tree {
        let Data::Element { attrs, .. } = &mut node.data else {
            continue;
        };
        for (name, value) in attrs {
            if !matches!(name.as_str(), "data-footnote-id" | "id" | "href") {
                continue;
            }
            let Some((start, random)) = value.rsplit_once('-') else {
                continue;
            };
            if let Some(index) = randoms.iter().position(|known| known == random) {
                *value = format!("{start}-random{}", index + 1);
                counts.add(&FOOTNOTE_ID, 1);
            }
        }
    }
    tree
}

/// What the box of a diagram gets while it is drawn.
const DRAWN_STYLE: &str = "position: relative;";

/// Replace what MathJax and Mermaid drew with what they were given.
fn undraw(
    tree: Tree,
    mermaid: Option<&[Option<String>]>,
    counts: &mut Counts,
) -> Result<Tree, String> {
    let ends = subtree_ends(&tree);
    let mut result = Tree::with_capacity(tree.len());
    let mut diagrams = 0;
    let mut index = 0;
    while let Some(node) = tree.get(index) {
        result.push(node.clone());
        let source = if let Some(source) = math_source(&tree, &ends, index) {
            counts.add(&MATH, 1);
            source
        } else if let (Some(sources), true) = (mermaid, node.has_class("mermaid")) {
            diagrams += 1;
            // One too many is reported below.
            let Some(source) = sources.get(diagrams - 1).and_then(Option::as_deref) else {
                index += 1;
                continue;
            };
            counts.add(&MERMAID, 1);
            if let Some(Data::Element { attrs, .. }) = result.last_mut().map(|it| &mut it.data)
                && attrs.get("style").is_some_and(|it| it == DRAWN_STYLE)
            {
                attrs.remove("style");
            }
            source
        } else {
            index += 1;
            continue;
        };
        if !source.is_empty() {
            result.push(Node {
                depth: node.depth + 1,
                data: Data::Text(source.to_string()),
            });
        }
        index = ends[index];
    }
    match mermaid {
        Some(sources) if sources.len() != diagrams => Err(format!(
            "{diagrams} diagrams, but {} recorded sources",
            sources.len()
        )),
        _ => Ok(result),
    }
}

/// MathJax puts `mjx-container` with one `mjx-math` in the container, and nothing else.
fn math_source<'a>(tree: &'a [Node], ends: &[usize], index: usize) -> Option<&'a str> {
    let end = ends[index];
    let [node, container, math, ..] = &tree[index..end] else {
        return None;
    };
    let alone = ends[index + 1] == end && ends[index + 2] == end;
    (node.has_class("math")
        && container.name() == "mjx-container"
        && math.name() == "mjx-math"
        && alone)
        .then(|| math.attr("data-latex"))
        .flatten()
}

fn remove_highlighting(tree: Tree, is_obsidian: bool, counts: &mut Counts) -> Tree {
    let entities: Vec<bool> = (0..tree.len())
        .map(|index| is_obsidian && is_entity(&tree[index..]))
        .collect();
    let mut result = Tree::with_capacity(tree.len());
    // Depths of the `code` element and of the removed spans that the node is inside of.
    let mut code: Option<usize> = None;
    let mut removed: Vec<usize> = Vec::new();
    for (mut node, is_entity) in tree.into_iter().zip(entities) {
        let depth = node.depth;
        removed.retain(|span| *span < depth);
        code = code.filter(|code| *code < depth);
        if code.is_some() && (is_token(&node) || is_entity) {
            removed.push(depth);
            counts.add(&HIGHLIGHTING, 1);
            continue;
        }
        node.depth -= removed.len();
        if code.is_none() && is_highlighted(&node) {
            code = Some(depth);
        }
        // Text that a span had separated is one text again.
        if let (Some(_), Data::Text(text), Some(last)) = (code, &node.data, result.last_mut()) {
            if let (Data::Text(before), true) = (&mut last.data, last.depth == node.depth) {
                before.push_str(text);
                continue;
            }
        }
        result.push(node);
    }
    result
}

fn is_highlighted(node: &Node) -> bool {
    node.name() == "code" && node.classes().any(|class| class.starts_with("language-"))
}

fn is_token(node: &Node) -> bool {
    matches!(&node.data, Data::Element { name, attrs } if name == "span" && attrs.len() == 1)
        && node.classes().next() == Some("token")
}

/// Whether the first node is the colouring's span around an entity, with the `title` that belongs to it.
fn is_entity(tree: &[Node]) -> bool {
    let [span, text, rest @ ..] = tree else {
        return false;
    };
    let Data::Element { name, attrs } = &span.data else {
        return false;
    };
    let is_alone =
        text.depth == span.depth + 1 && rest.first().is_none_or(|next| next.depth <= span.depth);
    name == "span"
        && attrs.len() == 2
        && span.classes().next() == Some("token")
        && span.has_class("entity")
        && is_alone
        && matches!(&text.data, Data::Text(text) if title_of(text).as_deref() == span.attr("title"))
}

/// What an entity stands for. Other languages have entities that stand for nothing here, such as `#a;` in Mermaid. Their
/// `title` is their text.
fn title_of(entity: &str) -> Option<String> {
    let other = (!entity.contains('&')).then(|| entity.to_string());
    stands_for(entity).or(other)
}

/// What an entity stands for as part of an attribute, where the colouring writes it. An unknown one stays.
fn stands_for(entity: &str) -> Option<String> {
    let name = entity.strip_prefix('&')?.strip_suffix(';')?;
    let is_name = !name.is_empty()
        && name
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || char == '#');
    let element = html::parse(&format!("<i title=\"{entity}\"></i>"))
        .ok()
        .filter(|_| is_name)?;
    element.first()?.attr("title").map(String::from)
}

/// Turns Obsidian's offsets, UTF-16 code units, into byte offsets into the file.
pub struct Offsets {
    /// For every code unit: the byte it starts at, unless it is the second half of a pair,
    /// with its line and column.
    units: Vec<Option<Place>>,
}

/// The same point in all ways to count.
#[derive(Clone, Copy)]
pub struct Place {
    pub byte: usize,
    pub unit: usize,
    pub line: usize,
    pub column: usize,
}

impl Offsets {
    pub fn new(file: &[u8]) -> Self {
        let mark = if file.starts_with(b"\xef\xbb\xbf") {
            3
        } else {
            0
        };
        let mut units = Vec::with_capacity(file.len() + 1);
        let mut at = Place {
            byte: mark,
            unit: 0,
            line: 0,
            column: 0,
        };
        for chunk in file[mark..].utf8_chunks() {
            for char in chunk.valid().chars() {
                units.push(Some(at));
                units.extend((1..char.len_utf16()).map(|_| None));
                at.byte += char.len_utf8();
                at.unit += char.len_utf16();
                at.column += char.len_utf16();
                // A line ends at LF, at CR LF and at a CR without LF, but not at U+2028.
                if char == '\n' || char == '\r' && file.get(at.byte) != Some(&b'\n') {
                    at.line += 1;
                    at.column = 0;
                }
            }
            if !chunk.invalid().is_empty() {
                // Obsidian reads it as one U+FFFD.
                units.push(Some(at));
                at.byte += chunk.invalid().len();
                at.unit += 1;
                at.column += 1;
            }
        }
        units.push(Some(at));
        Self { units }
    }

    /// `None` in the middle of a character and past the end.
    pub fn place(&self, unit: usize) -> Option<Place> {
        self.units.get(unit).copied().flatten()
    }

    /// The code unit with which a line starts.
    pub fn line(&self, line: usize) -> Option<usize> {
        let mut places = self.units.iter().flatten();
        let start = places.find(|place| place.line == line)?;
        Some(start.unit)
    }

    /// `None` in the middle of a character and past the end.
    pub fn byte(&self, unit: usize) -> Option<usize> {
        self.place(unit).map(|place| place.byte)
    }
}

/// A point as Obsidian writes it: `{line, col, offset}`.
#[derive(Clone, Copy, PartialEq)]
struct Point {
    line: usize,
    column: usize,
    unit: usize,
}

impl Point {
    fn read(value: &Json) -> Option<Self> {
        let number = |name: &str| value.get(name).and_then(Json::as_index);
        let point = Self {
            line: number("line")?,
            column: number("col")?,
            unit: number("offset")?,
        };
        has_keys(value, 3).then_some(point)
    }

    /// Its byte offset, if line and column repeat the offset.
    fn byte(self, offsets: &Offsets) -> Option<usize> {
        let place = offsets.place(self.unit)?;
        (self.line == place.line && self.column == place.column).then_some(place.byte)
    }
}

/// The start and end in `{start: {line, col, offset}, end: {line, col, offset}}`.
fn points(position: &Json) -> Option<(Point, Point)> {
    let point = |name: &str| Point::read(position.get(name)?);
    let points = (point("start")?, point("end")?);
    has_keys(position, 2).then_some(points)
}

fn byte_position(start: usize, end: usize) -> Json {
    let byte = |byte: usize| Json::integer(byte as i128);
    Json::object([("start", byte(start)), ("end", byte(end))])
}

/// Byte offsets for a position, if that is what this is and it is consistent.
fn position(value: &Json, offsets: &Offsets) -> Option<Json> {
    let (start, end) = points(value)?;
    Some(byte_position(start.byte(offsets)?, end.byte(offsets)?))
}

/// The two sections that Obsidian adds behind the last one of a note with footnotes.
pub struct FootnoteSections {
    /// Where both start and end: the start of the line below their offset.
    point: Point,
    byte: usize,
    /// Of `element`: the last block id in the footnotes. Then `blocks` has the position, too.
    id: Option<Json>,
}

impl FootnoteSections {
    /// Only if they are the last two, and if their line and column follow from their offset.
    pub fn find(sections: &Json, offsets: &Offsets) -> Option<Self> {
        let Json::List(sections) = sections else {
            return None;
        };
        let [.., last, text, element] = sections.as_slice() else {
            return None;
        };
        let (_, end) = points(last.get("position")?)?;
        end.byte(offsets)?;
        let (point, _) = points(text.get("position")?)?;
        let place = offsets.place(point.unit)?;
        let below = Point {
            line: place.line + 1,
            column: 0,
            unit: point.unit,
        };
        let id = element.get("id");
        let is_added = |section: &Json, kind: &str, keys: usize| {
            has_keys(section, keys)
                && section.get("type") == Some(&Json::text(kind))
                && section.get("position").and_then(points) == Some((below, below))
        };
        (point.unit >= end.unit
            && is_added(text, "text", 2)
            && is_added(element, "element", 2 + usize::from(id.is_some()))
            && matches!(id, None | Some(Json::Text(_))))
        .then(|| Self {
            point,
            byte: place.byte,
            id: id.cloned(),
        })
    }

    /// Byte offsets for the position of `value`, which is one of the two sections or their block.
    fn convert(&self, value: &mut Json, counts: &mut Counts) {
        let Json::Object(entries) = value else {
            return;
        };
        for (_, value) in entries.iter_mut().filter(|(key, _)| *key == *"position") {
            *value = byte_position(self.byte, self.byte);
            counts.add(&FOOTNOTE_SECTIONS, 1);
            counts.add(&OFFSETS, 2);
        }
    }

    pub fn convert_sections(&self, sections: &mut Json, counts: &mut Counts) {
        if let Json::List(sections) = sections {
            for section in sections.iter_mut().rev().take(2) {
                self.convert(section, counts);
            }
        }
    }

    /// The block that `element` names, if it is at the same place.
    pub fn convert_block(&self, blocks: &mut Json, counts: &mut Counts) {
        let Json::Object(blocks) = blocks else {
            return;
        };
        for (_, block) in blocks {
            if self.id.is_some()
                && has_keys(block, 2)
                && block.get("id") == self.id.as_ref()
                && block.get("position").and_then(points) == Some((self.point, self.point))
            {
                self.convert(block, counts);
            }
        }
    }
}

fn has_keys(value: &Json, count: usize) -> bool {
    matches!(value, Json::Object(entries) if entries.len() == count)
}

/// Apply the metadata rules to one of Obsidian's fields, except frontmatter, which holds
/// whatever the user wrote.
pub fn normalize_field(value: Json, offsets: &Offsets, counts: &mut Counts) -> Json {
    if let Some(position) = position(&value, offsets) {
        counts.add(&OFFSETS, 2);
        counts.add(&LINE_AND_COLUMN, 2);
        return position;
    }
    match value {
        Json::List(items) => Json::List(
            items
                .into_iter()
                .map(|item| normalize_field(item, offsets, counts))
                .collect(),
        ),
        Json::Object(entries) => Json::Object(
            entries
                .into_iter()
                .map(|(key, value)| (key, normalize_field(value, offsets, counts)))
                .collect(),
        ),
        other => other,
    }
}
