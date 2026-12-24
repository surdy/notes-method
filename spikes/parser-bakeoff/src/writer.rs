//! Renders the common tree as Obsidian would. All candidates use this one writer, so that what
//! still differs from Obsidian comes from parsing. It must not know which candidate it is for.
//!
//! It is written from the captures, not from Obsidian's code, and only as far as the CommonMark
//! and GFM cases need it.

use crate::tree::{Align, Kind, Node, Target};
use notesmith_parity::html::{self, Data, Tree, subtree_ends};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// The page as the tree that `notesmith-parity` compares.
pub fn render(document: &Node, source: &str, strict_line_breaks: bool) -> Result<Tree, String> {
    let writer = Writer {
        source,
        strict_line_breaks,
    };
    let blocks: Vec<_> = document
        .children
        .iter()
        .filter(|block| is_rendered(block))
        .collect();
    let mut page = String::new();
    writer.blocks(&blocks, "\n", true, &mut page);
    let mut tree = sanitize(html::parse(&page)?);
    // Obsidian measures the direction of a cell only if the table is alone on the page.
    if blocks.len() == 1 {
        set_cell_directions(&mut tree);
    }
    Ok(tree)
}

fn is_rendered(block: &Node) -> bool {
    !matches!(block.kind, Kind::Definition | Kind::Comment)
}

struct Writer<'a> {
    source: &'a str,
    strict_line_breaks: bool,
}

impl Writer<'_> {
    fn blocks(&self, blocks: &[&Node], between: &str, top: bool, out: &mut String) {
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                out.push_str(between);
            }
            self.block(block, top, out);
        }
    }

    fn block(&self, node: &Node, top: bool, out: &mut String) {
        match &node.kind {
            Kind::Paragraph => {
                out.push_str(if top { r#"<p dir="auto">"# } else { "<p>" });
                self.inlines(&node.children, out);
                out.push_str("</p>");
            }
            Kind::Heading(level) => {
                let raw = match (node.children.first(), node.children.last()) {
                    (Some(first), Some(last)) => self.between(first, last),
                    _ => "",
                };
                let _ = write!(
                    out,
                    r#"<h{level} data-heading="{}" dir="auto">"#,
                    escape(raw)
                );
                self.inlines(&node.children, out);
                let _ = write!(out, "</h{level}>");
            }
            Kind::Quote => {
                out.push_str("<blockquote dir=\"auto\">\n");
                for block in node.children.iter().filter(|block| is_rendered(block)) {
                    self.block(block, false, out);
                    out.push('\n');
                }
                out.push_str("</blockquote>");
            }
            Kind::List { start, loose } => self.list(node, *start, *loose, out),
            Kind::Item { .. } => self.item(node, false, out),
            Kind::CodeBlock { info, text } => {
                let language = info.split_ascii_whitespace().next().unwrap_or_default();
                let known = language
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
                let _ = match (language, known) {
                    ("", _) => write!(out, "<pre><code>"),
                    (_, true) => write!(
                        out,
                        r#"<pre class="language-{language}"><code class="language-{language} is-loaded">"#
                    ),
                    (_, false) => write!(
                        out,
                        r#"<pre class="language-none"><code class="language-{} language-none is-loaded">"#,
                        escape(language)
                    ),
                };
                let _ = write!(out, "{}</code></pre>", escape(text));
            }
            Kind::HtmlBlock(html) => out.push_str(html.trim_end_matches(['\n', '\r'])),
            Kind::Rule => out.push_str("<hr>"),
            Kind::Table(align) => self.table(&node.children, align, out),
            Kind::Frontmatter(yaml) => {
                let _ = write!(
                    out,
                    r#"<pre class="frontmatter language-yaml" style="display: none;"><code class="language-yaml is-loaded">{}</code></pre>"#,
                    escape(yaml)
                );
            }
            Kind::Math { source, .. } => {
                let source = escape(source.trim_matches('\n'));
                let _ = write!(
                    out,
                    r#"<div class="math math-block is-loaded">{source}</div>"#
                );
            }
            _ => self.inlines(std::slice::from_ref(node), out),
        }
    }

    fn list(&self, node: &Node, start: Option<u64>, loose: bool, out: &mut String) {
        let tag = if start.is_some() { "ol" } else { "ul" };
        let is_task = |item: &Node| matches!(item.kind, Kind::Item { task: Some(_) });
        let _ = write!(out, "<{tag}");
        if node.children.iter().any(is_task) {
            out.push_str(r#" class="contains-task-list""#);
        }
        if let Some(start) = start.filter(|&start| start != 1) {
            let _ = write!(out, r#" start="{start}""#);
        }
        out.push_str(">\n");
        for item in &node.children {
            self.item(item, loose, out);
            out.push('\n');
        }
        let _ = write!(out, "</{tag}>");
    }

    fn item(&self, node: &Node, loose: bool, out: &mut String) {
        let mut checkbox = String::new();
        match node.kind {
            Kind::Item { task: Some(task) } => {
                let (class, checked) = match task {
                    ' ' => ("", ""),
                    _ => (" is-checked", r#" checked="""#),
                };
                let _ = write!(
                    out,
                    r#"<li class="task-list-item{class}" data-task="{}" dir="auto">"#,
                    escape(task.to_string().trim())
                );
                checkbox =
                    format!(r#"<input class="task-list-item-checkbox" type="checkbox"{checked}>"#);
            }
            _ => out.push_str(r#"<li dir="auto">"#),
        }
        let blocks: Vec<_> = node
            .children
            .iter()
            .filter(|block| is_rendered(block))
            .collect();
        for (index, block) in blocks.iter().enumerate() {
            let bare = !loose && block.kind == Kind::Paragraph;
            if index > 0 || !bare {
                out.push('\n');
            }
            let checkbox = std::mem::take(&mut checkbox);
            if bare {
                out.push_str(&checkbox);
                self.inlines(&block.children, out);
            } else if block.kind == Kind::Paragraph {
                let _ = write!(out, "<p>{checkbox}");
                self.inlines(&block.children, out);
                out.push_str("</p>");
            } else {
                out.push_str(&checkbox);
                self.block(block, false, out);
            }
        }
        if blocks
            .last()
            .is_some_and(|last| loose || last.kind != Kind::Paragraph)
        {
            out.push('\n');
        }
        out.push_str(&checkbox);
        out.push_str("</li>");
    }

    fn table(&self, rows: &[Node], align: &[Align], out: &mut String) {
        out.push_str("<table>\n<thead>\n");
        for (index, row) in rows.iter().enumerate() {
            if index == 1 {
                out.push_str("<tbody>\n");
            }
            out.push_str("<tr>\n");
            let tag = if index == 0 { "th" } else { "td" };
            for (column, align) in align.iter().enumerate() {
                let _ = write!(out, "<{tag}");
                match align {
                    Align::None => {}
                    Align::Left => out.push_str(r#" align="left""#),
                    Align::Center => out.push_str(r#" align="center""#),
                    Align::Right => out.push_str(r#" align="right""#),
                }
                out.push('>');
                if let Some(cell) = row.children.get(column) {
                    self.inlines(&cell.children, out);
                }
                let _ = writeln!(out, "</{tag}>");
            }
            out.push_str("</tr>\n");
            if index == 0 {
                out.push_str("</thead>\n");
            }
        }
        if rows.len() > 1 {
            out.push_str("</tbody>\n");
        }
        out.push_str("</table>");
    }

    fn inlines(&self, nodes: &[Node], out: &mut String) {
        for node in nodes {
            self.inline(node, out);
        }
    }

    fn inline(&self, node: &Node, out: &mut String) {
        let wrap = |open: &str, close: &str, out: &mut String| {
            out.push_str(open);
            self.inlines(&node.children, out);
            out.push_str(close);
        };
        match &node.kind {
            Kind::Text(text) => out.push_str(&escape(text)),
            Kind::Emphasis => wrap("<em>", "</em>", out),
            Kind::Strong => wrap("<strong>", "</strong>", out),
            Kind::Strike => wrap("<del>", "</del>", out),
            Kind::Highlight => wrap(r#"<mark data-highlight="">"#, "</mark>", out),
            Kind::Code(text) => {
                let _ = write!(out, "<code>{}</code>", escape(text));
            }
            Kind::SoftBreak if self.strict_line_breaks => out.push('\n'),
            Kind::SoftBreak | Kind::HardBreak => out.push_str("<br>\n"),
            Kind::Link(target) => self.link(node, target, out),
            Kind::Image(target) => self.image(node, target, out),
            Kind::Wiki {
                target,
                embed: true,
            } => embed(target, target, "", out),
            Kind::Wiki { target, .. } => {
                let target = escape(target);
                let open = format!(
                    r#"<a class="internal-link" href="{target}" data-href="{target}" target="_blank" rel="noopener nofollow">"#
                );
                wrap(&open, "</a>", out);
            }
            Kind::Html(html) => out.push_str(html),
            Kind::Math { source, display } => {
                let kind = if *display { "block" } else { "inline" };
                let _ = write!(
                    out,
                    r#"<span class="math math-{kind} is-loaded">{}</span>"#,
                    escape(source)
                );
            }
            Kind::FootnoteRef(name) => {
                let _ = write!(out, "<sup>{}</sup>", escape(name));
            }
            Kind::Comment | Kind::Definition => {}
            _ => self.block(node, false, out),
        }
    }

    fn link(&self, node: &Node, target: &Target, out: &mut String) {
        let title = attribute("title", &target.title);
        let is_internal = !target.reference && !target.url.is_empty() && !target.url.contains(':');
        if is_internal {
            let url = escape(&percent_decode(&target.url)).into_owned();
            let _ = write!(
                out,
                r#"<a href="{url}" data-href="{url}" class="internal-link"{title} target="_blank" rel="noopener nofollow">"#
            );
        } else {
            let url = escape(&percent_encode(&target.url)).into_owned();
            let _ = write!(
                out,
                r#"<a href="{url}"{title} class="external-link" rel="noopener nofollow" target="_blank""#
            );
            // A tooltip shows the address if the text does not.
            if plain_text(&node.children) != percent_encode(&target.url) {
                let _ = write!(out, r#" aria-label="{url}" data-tooltip-position="top""#);
            }
            out.push('>');
        }
        self.inlines(&node.children, out);
        out.push_str("</a>");
    }

    fn image(&self, node: &Node, target: &Target, out: &mut String) {
        // As it is in the file, with the markup in it.
        let alt = self.alt(node);
        if target.reference || target.url.contains(':') {
            let url = escape(&percent_encode(&target.url)).into_owned();
            let (alt, title) = (attribute("alt", alt), attribute("title", &target.title));
            let _ = write!(
                out,
                r#"<img src="{url}"{alt}{title} referrerpolicy="no-referrer">"#
            );
        } else {
            embed(&percent_decode(&target.url), alt, "", out);
        }
    }

    /// What is between `![` and the bracket that closes it.
    fn alt(&self, node: &Node) -> &str {
        let text = node
            .span
            .clone()
            .and_then(|span| self.source.get(span))
            .unwrap_or_default();
        let Some(text) = text.strip_prefix("![") else {
            return "";
        };
        let mut depth = 0;
        let mut escaped = false;
        for (index, char) in text.char_indices() {
            match char {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '[' => depth += 1,
                ']' if depth == 0 => return &text[..index],
                ']' => depth -= 1,
                _ => {}
            }
        }
        ""
    }

    fn between(&self, first: &Node, last: &Node) -> &str {
        let (Some(first), Some(last)) = (&first.span, &last.span) else {
            return "";
        };
        self.source
            .get(first.start..last.end)
            .unwrap_or_default()
            .trim()
    }
}

/// The corpus of the specifications has no files that a link could lead to.
fn embed(target: &str, alt: &str, title: &str, out: &mut String) {
    let name = target.rsplit('/').next().unwrap_or_default();
    let is_note = !name.contains('.') || name.ends_with(".md");
    let (class, message) = if is_note {
        (
            "mod-empty",
            format!("“{target}” is not created yet. Click to create."),
        )
    } else {
        (
            "mod-empty-attachment",
            format!("“{target}” could not be found."),
        )
    };
    let _ = write!(
        out,
        r#"<span class="internal-embed is-loaded file-embed {class}" src="{}"{}{title}>{}</span>"#,
        escape(target),
        attribute("alt", alt),
        escape(&message)
    );
}

fn attribute(name: &str, value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        format!(r#" {name}="{}""#, escape(value))
    }
}

fn plain_text(nodes: &[Node]) -> String {
    let mut text = String::new();
    for node in nodes {
        match &node.kind {
            Kind::Text(part) | Kind::Code(part) => text.push_str(part),
            _ => text.push_str(&plain_text(&node.children)),
        }
    }
    text
}

fn escape(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains(['&', '<', '>', '"']) {
        return text.into();
    }
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;").replace('"', "&quot;").into()
}

pub fn percent_decode(url: &str) -> String {
    let bytes = url.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| url.get(at + 1..at + 3))
            .flatten()
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        decoded.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(decoded).unwrap_or_else(|_| url.to_string())
}

fn percent_encode(url: &str) -> String {
    let mut encoded = String::with_capacity(url.len());
    for byte in url.bytes() {
        if byte.is_ascii_alphanumeric()
            || b"-_.!~*'();/?:@&=+$,#%[]".contains(&byte) && byte != b'['
        {
            encoded.push(byte.into());
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

const COPY_BUTTON: &str = r#"<button class="copy-code-button"><svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="svg-icon lucide-copy"><rect x="8" y="8" width="14" height="14" rx="2" ry="2"></rect><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"></path></svg></button>"#;

/// Elements that Obsidian lets through. Enough for the corpus, and nothing to rely on.
const ALLOWED: &[&str] = &[
    "a",
    "abbr",
    "b",
    "blockquote",
    "br",
    "button",
    "center",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "details",
    "div",
    "dl",
    "dt",
    "em",
    "font",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "i",
    "iframe",
    "img",
    "input",
    "ins",
    "kbd",
    "li",
    "mark",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "u",
    "ul",
    "var",
];

/// What Obsidian does to the elements after rendering, whoever wrote them.
pub fn sanitize(tree: Tree) -> Tree {
    let button = html::parse(COPY_BUTTON).unwrap_or_default();
    let ends = subtree_ends(&tree);
    let mut result = Tree::with_capacity(tree.len());
    // Depths of the elements that were taken out from around their content.
    let mut unwrapped: Vec<usize> = Vec::new();
    // Where each open `pre` ends, and its depth now.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut index = 0;
    while index < tree.len() {
        close_code(&mut open, index, &button, &mut result);
        let mut node = tree[index].clone();
        unwrapped.retain(|depth| *depth < node.depth);
        let depth = node.depth - unwrapped.len();
        node.depth = depth;
        let name = node.name().to_string();
        match &mut node.data {
            Data::Comment(_) => {
                index += 1;
                continue;
            }
            Data::Text(text) => {
                index += 1;
                if let Some(last) = result.last_mut().filter(|last| last.depth == depth)
                    && let Data::Text(before) = &mut last.data
                {
                    before.push_str(text);
                    continue;
                }
            }
            Data::Element { attrs, .. } => {
                if matches!(name.as_str(), "script" | "style") {
                    index = ends[index];
                    continue;
                }
                if !ALLOWED.contains(&name.as_str()) {
                    unwrapped.push(tree[index].depth);
                    index += 1;
                    continue;
                }
                attrs.retain(|name, _| is_allowed(name));
                if name == "a" {
                    attrs.insert("target".into(), "_blank".into());
                    attrs.insert("rel".into(), "noopener nofollow".into());
                }
                if name == "pre" {
                    open.push((ends[index], depth));
                }
                index += 1;
            }
        }
        result.push(node);
    }
    close_code(&mut open, tree.len(), &button, &mut result);
    result
}

fn close_code(open: &mut Vec<(usize, usize)>, index: usize, button: &Tree, result: &mut Tree) {
    while let Some((_, depth)) = open.pop_if(|(end, _)| *end <= index) {
        result.extend(button.iter().cloned().map(|mut node| {
            node.depth += depth + 1;
            node
        }));
    }
}

fn is_allowed(attribute: &str) -> bool {
    const NAMES: &[&str] = &[
        "align",
        "alt",
        "checked",
        "class",
        "dir",
        "height",
        "href",
        "id",
        "referrerpolicy",
        "rel",
        "src",
        "start",
        "style",
        "target",
        "title",
        "type",
        "width",
    ];
    NAMES.contains(&attribute) || attribute.starts_with("data-") || attribute == "aria-label"
}

/// `ltr` or `rtl` by the first letter that has a direction, or else `auto`.
fn set_cell_directions(tree: &mut Tree) {
    let ends = subtree_ends(tree);
    for index in 0..tree.len() {
        if !matches!(tree[index].name(), "td" | "th") {
            continue;
        }
        let texts = tree[index..ends[index]]
            .iter()
            .filter_map(|node| match &node.data {
                Data::Text(text) => Some(text.as_str()),
                _ => None,
            });
        let first = texts.flat_map(str::chars).find(|char| char.is_alphabetic());
        let direction = match first {
            Some('\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}') => {
                "rtl"
            }
            Some(_) => "ltr",
            None => "auto",
        };
        if let Data::Element { attrs, .. } = &mut tree[index].data {
            let attrs: &mut BTreeMap<String, String> = attrs;
            attrs.insert("dir".into(), direction.into());
        }
    }
}
