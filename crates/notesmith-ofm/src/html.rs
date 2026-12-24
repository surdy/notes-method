//! Writes a note as the HTML that Obsidian makes of it.
//!
//! The target are the captures: the same elements, attributes and white space, except for the
//! colours of code, which need another program. To add a kind of node, say in `Writer::start` what
//! comes before its children, and in `Writer::end` what comes after them.

use crate::chars::is_white_space;
use crate::entity::{self, Rules};
use crate::raw_html::{is_mail, without_scheme};
use crate::source::{Steps, lines};
use crate::wikilink::Wikilink;
use std::borrow::Cow;

use crate::{Document, Kind, NodeId, Refusal, Resolver};

/// The settings of Obsidian that change a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// If not, which is what Obsidian starts with, each line ending in a text is a line break.
    pub strict_line_breaks: bool,
    /// How many bytes the page may have, or it is refused. More than [`MOST_HTML`] counts as that.
    pub most_html: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            strict_line_breaks: false,
            most_html: MOST_HTML,
        }
    }
}

/// In bytes. A short block of code becomes 70 times as long, so the note alone is no bound.
pub const MOST_HTML: usize = 128 << 20;

/// The icon is Lucide's, see `THIRD-PARTY.md`. It is here because Obsidian's page has it.
const COPY_BUTTON: &str = concat!(
    r#"<button class="copy-code-button"><svg xmlns="http://www.w3.org/2000/svg" width="24" "#,
    r#"height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" "#,
    r#"stroke-linecap="round" stroke-linejoin="round" class="svg-icon lucide-copy">"#,
    r#"<rect x="8" y="8" width="14" height="14" rx="2" ry="2"></rect>"#,
    r#"<path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"></path></svg></button>"#,
);

/// Goes over the tree once. Fails if the page is longer than [`Options::most_html`], or if there
/// is no memory.
///
/// The page has no HTML of the note: all of its text is escaped, and no address runs a script.
/// `path`, that of the note, and `resolver` are for embeds, which the parser does not find yet. A link
/// does not say on the page whether its file is there.
pub fn write(
    note: &Document,
    _path: &str,
    options: &Options,
    _resolver: &dyn Resolver,
) -> Result<String, Refusal> {
    let mut writer = Writer {
        note,
        strict: options.strict_line_breaks,
        html: Html::new(
            note.source(note.root()).len(),
            options.most_html.min(MOST_HTML),
        ),
        code: Code::No,
        trim: Trim::No,
        is_after_line: false,
        is_after_bare_text: false,
    };
    let mut next = Some(note.root());
    while let Some(id) = next {
        writer.start(id);
        next = note
            .first_child(id)
            .filter(|_| !matches!(note.kind(id), Kind::Info | Kind::Wikilink));
        // What has no children left ends, and with the last child its parent.
        let mut last = next.is_none().then_some(id);
        while let Some(id) = last {
            writer.end(id);
            next = note.next_sibling(id);
            last = note.parent(id).filter(|_| next.is_none());
        }
    }
    writer.html.finish()
}

struct Writer<'a> {
    note: &'a Document<'a>,
    strict: bool,
    html: Html,
    code: Code,
    trim: Trim,
    /// The last thing was a line ending that is no line break.
    is_after_line: bool,
    /// The last block that ended was a paragraph without its element.
    is_after_bare_text: bool,
}

/// What the text is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Code {
    No,
    Block,
    /// A block with a language.
    Coloured,
    Span,
}

/// After a line break, Obsidian takes white space off the start of the next node, but not of those
/// after it, even if nothing is left. For it, text goes on across line endings that are no breaks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trim {
    No,
    Next,
    /// It is a text, and so far all of it was white space.
    Text,
}

impl Writer<'_> {
    fn start(&mut self, id: NodeId) {
        let kind = self.note.kind(id);
        let text = self.note.source(id);
        let parent = self.note.parent(id).map(|parent| self.note.kind(parent));
        if matches!(
            parent,
            Some(Kind::Document | Kind::Quote | Kind::List { .. } | Kind::Item)
        ) {
            let first = self
                .note
                .parent(id)
                .and_then(|id| self.note.first_child(id));
            if !self.html.text.is_empty() && !(self.is_bare(id) && first == Some(id)) {
                self.html.push("\n");
            }
            self.trim = Trim::No;
            self.is_after_line = false;
            self.is_after_bare_text = false;
        }
        match kind {
            Kind::Document | Kind::Info | Kind::Target | Kind::Fragment | Kind::Alias => {}
            Kind::Wikilink => {
                match Wikilink::of(self.note, id) {
                    Ok(link) => self.wikilink(&link),
                    Err(refusal) => self.html.refusal = Some(refusal),
                }
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            Kind::Address => {
                self.address(text);
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            // Until it is made safe (#322), HTML is text, like all that is in it.
            Kind::InlineHtml => {}
            Kind::Html if parent == Some(Kind::Document) => {
                self.html.push(r#"<p dir="auto">"#);
            }
            Kind::Html => self.html.push("<p>"),
            Kind::Frontmatter => self.html.push(concat!(
                r#"<pre class="frontmatter language-yaml" style="display: none;">"#,
                r#"<code class="language-yaml is-loaded">"#
            )),
            Kind::Yaml => self.yaml(text),
            Kind::Paragraph if parent == Some(Kind::Document) => {
                self.html.push(r#"<p dir="auto">"#);
            }
            Kind::Paragraph if self.is_bare(id) => {}
            Kind::Paragraph => self.html.push("<p>"),
            Kind::Quote => self.html.push(r#"<blockquote dir="auto">"#),
            Kind::List { is_ordered, .. } => {
                self.html.push(if is_ordered { "<ol" } else { "<ul" });
                let number = first_number(text);
                if is_ordered && number != "1" {
                    self.html.push_attribute("start", &number);
                }
                self.html.push(">");
            }
            Kind::Item => self.html.push(r#"<li dir="auto">"#),
            Kind::Heading(level) => {
                self.html.push("<h");
                self.html.push(digit(level));
                let content = self.note.content(id);
                self.html.push_attribute("data-heading", content);
                self.html.push(r#" dir="auto">"#);
            }
            Kind::ThematicBreak => self.html.push("<hr>"),
            Kind::IndentedCode => {
                self.code = Code::Block;
                self.html.push("<pre><code>");
            }
            Kind::FencedCode => {
                self.fence(id);
            }
            Kind::CodeSpan => {
                self.code = Code::Span;
                if self.trim == Trim::Text {
                    self.trim = Trim::No;
                }
                self.html.push("<code>");
            }
            Kind::Emphasis => self.open_inline("<em>"),
            Kind::Strong => self.open_inline("<strong>"),
            Kind::Strikethrough => self.open_inline("<del>"),
            Kind::Escape => {
                self.html.push_text(text.get(1..).unwrap_or_default());
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            Kind::Entity => self.entity(text),
            Kind::HardBreak => self.line_break(),
            Kind::Text => {
                for (line, is_ended) in lines(text) {
                    self.text(line, is_ended);
                    if is_ended {
                        self.line_ending();
                    }
                }
            }
        }
    }

    /// The paragraphs of a list without blank lines have no element.
    fn is_bare(&self, id: NodeId) -> bool {
        let mut above = std::iter::successors(self.note.parent(id), |id| self.note.parent(*id));
        let above = [above.next(), above.next()].map(|id| id.map(|id| self.note.kind(id)));
        let is_tight = |list| matches!(list, Kind::List { is_loose, .. } if !is_loose);
        self.note.kind(id) == Kind::Paragraph
            && matches!(above, [Some(Kind::Item), Some(list)] if is_tight(list))
    }

    fn end(&mut self, id: NodeId) {
        let kind = self.note.kind(id);
        if kind == Kind::Item {
            if self.note.first_child(id).is_some() && !self.is_after_bare_text {
                self.html.push("\n");
            }
            self.html.push("</li>");
        }
        if matches!(kind, Kind::Item | Kind::List { .. } | Kind::Quote) {
            self.is_after_bare_text = false;
        }
        match kind {
            Kind::Paragraph if self.is_bare(id) => self.is_after_bare_text = true,
            Kind::List { is_ordered, .. } => {
                self.html
                    .push(if is_ordered { "\n</ol>" } else { "\n</ul>" });
            }
            Kind::Frontmatter => self.end_code(),
            Kind::Paragraph | Kind::Html => self.html.push("</p>"),
            Kind::Address => self.html.push("</a>"),
            Kind::Emphasis => self.close_inline("</em>"),
            Kind::Strong => self.close_inline("</strong>"),
            Kind::Strikethrough => self.close_inline("</del>"),
            Kind::Quote => self.html.push("\n</blockquote>"),
            Kind::Heading(level) => {
                self.html.push("</h");
                self.html.push(digit(level));
                self.html.push(">");
            }
            Kind::IndentedCode | Kind::FencedCode => {
                self.code = Code::No;
                let has_content = |id| self.note.kind(id) != Kind::Info;
                if self.note.children(id).take(2).any(has_content) {
                    self.html.push("\n");
                }
                if self.is_diagram(id) {
                    self.html.push("</div>");
                } else {
                    self.end_code();
                }
            }
            Kind::CodeSpan => {
                self.code = Code::No;
                self.trim = Trim::No;
                self.is_after_line = false;
                self.html.push("</code>");
            }
            _ => {}
        }
    }

    /// Its first child counts as the node after a line break, by a guess.
    fn open_inline(&mut self, tag: &str) {
        self.html.push(tag);
        if self.trim == Trim::Text {
            self.trim = Trim::No;
        }
        self.is_after_line = false;
    }

    fn close_inline(&mut self, tag: &str) {
        self.html.push(tag);
        self.trim = Trim::No;
        self.is_after_line = false;
    }

    fn end_code(&mut self) {
        self.html.push("</code>");
        self.html.push(COPY_BUTTON);
        self.html.push("</pre>");
    }

    /// Obsidian draws only this spelling. The page has the source, for whoever draws it.
    fn is_diagram(&self, code: NodeId) -> bool {
        self.note.kind(code) == Kind::FencedCode && language(self.note, code).eq("mermaid".chars())
    }

    /// The classes are those that Prism, which colours the code in Obsidian, leaves behind. It takes
    /// any language of ASCII word characters and `-`, also if it does not know it.
    fn fence(&mut self, code: NodeId) {
        self.code = Code::Block;
        let language = || language(self.note, code);
        if language().next().is_none() {
            self.html.push("<pre><code>");
        } else if language().eq("mermaid".chars()) {
            self.html.push(r#"<div class="mermaid node-insert-event">"#);
        } else if language().all(|it| it.is_ascii_alphanumeric() || matches!(it, '_' | '-')) {
            for start in [r#"<pre class="language-"#, r#""><code class="language-"#] {
                self.html.push(start);
                language().for_each(|it| self.html.push_lower_case(it));
            }
            self.html.push(r#" is-loaded">"#);
            self.code = Code::Coloured;
        } else {
            self.html
                .push(r#"<pre class="language-none"><code class="language-"#);
            language().for_each(|it| self.html.push_class(it));
            self.html.push(r#" language-none is-loaded">"#);
            self.code = Code::Coloured;
        }
    }

    /// An address in `<…>`. If it runs a program, it is left out, as in a wikilink. Its entities are read
    /// before that is asked, or `&#106;avascript:` would be none.
    fn address(&mut self, text: &str) {
        let address = text.get(1..text.len() - 1).unwrap_or_default();
        let is_mail = is_mail(address);
        // As the note has it, or `mailto:`.
        let (scheme, address) = match without_scheme(address) {
            rest if is_mail && rest.len() == address.len() => ("mailto:", rest),
            rest if is_mail => (address.strip_suffix(rest).unwrap_or_default(), rest),
            _ => ("", address),
        };
        // The text on the page follows other rules: `&copy` is one there.
        let source = address;
        let decoded = |rules| entity::decoded(address, rules);
        let (address, shown) = match (decoded(Rules::Address), decoded(Rules::Text)) {
            (Ok(address), Ok(shown)) => (address, shown),
            (Err(refusal), _) | (_, Err(refusal)) => {
                self.html.refusal = Some(refusal);
                return;
            }
        };
        self.html.push("<a");
        if is_mail || !is_program(address.chars()) {
            self.html.push(" href=\"");
            self.html.push(scheme);
            self.html.push_address(&address);
            self.html.push("\"");
        }
        self.html
            .push(r#" class="external-link" rel="noopener nofollow""#);
        let is_plain = |(at, _)| !needs_encoding(&address, at);
        if is_mail || address != source || address != shown || !address.char_indices().all(is_plain)
        {
            self.html.push(" aria-label=\"");
            self.html.push(scheme);
            self.html.push_address(&address);
            self.html.push(r#"" data-tooltip-position="top""#);
        }
        self.html.push(r#" target="_blank">"#);
    }

    /// Obsidian leaves out the address if a browser would run it as a program. That is captured for
    /// other links, by `raw-html/boundary-javascript-link` and `boundary-data-url-link`.
    fn wikilink(&mut self, link: &Wikilink) {
        self.html.push(r#"<a class="internal-link""#);
        // The address is written as it stands. A browser ignores white space and control characters before the
        // scheme and in it.
        if !is_program(link.link.chars().filter(|it| *it > ' ')) {
            self.html.push_attribute("href", &link.link);
        }
        self.html.push_attribute("data-href", &link.link);
        if let Some(hidden) = &link.hidden {
            self.html.push_attribute("aria-label", hidden);
            self.html.push(r#" data-tooltip-position="top""#);
        }
        self.html
            .push(r#" target="_blank" rel="noopener nofollow">"#);
        self.html.push_text(&link.shown);
        self.html.push("</a>");
    }

    /// It is coloured too.
    fn yaml(&mut self, text: &str) {
        for (line, is_ended) in lines(text) {
            self.html.push_coloured(line);
            if is_ended {
                self.html.push("\n");
            }
        }
    }

    /// For Obsidian it is a text of its own, by how remark-parse 8 puts texts together. So only white space
    /// right after a line break goes.
    fn entity(&mut self, entity: &str) {
        let Some((_, meaning)) = entity::find(entity, Rules::Text, &mut Steps::default()) else {
            return;
        };
        for character in meaning.characters() {
            if self.trim != Trim::Next || !is_white_space(character) {
                self.trim = Trim::No;
                self.html.push_text(character.encode_utf8(&mut [0; 4]));
            }
        }
        self.trim = Trim::No;
        self.is_after_line = false;
    }

    /// A line of text, or a part of one.
    fn text(&mut self, text: &str, is_ended: bool) {
        let mut text = text;
        match self.code {
            Code::Block => return self.html.push_text(text),
            Code::Coloured => return self.html.push_coloured(text),
            Code::No | Code::Span => {}
        }
        if self.trim != Trim::No {
            text = text.trim_start_matches(is_white_space);
            if !text.is_empty() {
                self.trim = Trim::No;
            } else if self.trim == Trim::Next {
                self.trim = Trim::Text;
            }
        }
        if self.code == Code::No {
            if self.is_after_line {
                text = text.trim_start_matches([' ', '\t']);
            }
            self.is_after_line = false;
            if is_ended {
                // A tab before a line break stays.
                let blank: &[char] = if self.strict { &[' ', '\t'] } else { &[' '] };
                text = text.trim_end_matches(blank);
            }
        }
        self.html.push_text(text);
    }

    fn line_ending(&mut self) {
        match self.code {
            Code::Block | Code::Coloured => self.html.push("\n"),
            Code::No if !self.strict => self.line_break(),
            _ if self.trim != Trim::No => self.trim = Trim::Text,
            Code::Span => self.html.push(" "),
            Code::No => {
                self.html.push("\n");
                self.is_after_line = true;
            }
        }
    }

    fn line_break(&mut self) {
        self.html.push("<br>\n");
        self.trim = Trim::Next;
        self.is_after_line = false;
    }
}

/// Of an ordered list, as JavaScript writes it: without the zeros before it, and with more than 15 digits as
/// the nearest number of 64 bits, by `lists/malformed-start-of-…-digits`.
fn first_number(list: &str) -> Cow<'_, str> {
    let list = list.trim_start_matches([' ', '\t']);
    let end = list.find(|it: char| !it.is_ascii_digit());
    let digits = list.get(..end.unwrap_or(list.len())).unwrap_or_default();
    match digits.trim_start_matches('0') {
        "" if !digits.is_empty() => "0".into(),
        number if number.len() <= 15 => number.into(),
        number => match number.parse::<f64>() {
            // A guess.
            Ok(f64::INFINITY) => "Infinity".into(),
            Ok(number) if number >= 1e21 => format!("{number:e}").replace('e', "e+").into(),
            Ok(number) => number.to_string().into(),
            Err(_) => number.into(),
        },
    }
}

/// Of a heading.
fn digit(level: u8) -> &'static str {
    match level {
        1 => "1",
        2 => "2",
        3 => "3",
        4 => "4",
        5 => "5",
        _ => "6",
    }
}

/// Whether the character that starts here is written as `%` and its bytes in an address, by
/// `autolinks/unicode-path`. What has that form already stays, by `external-link--bare-before-markup`.
fn needs_encoding(address: &str, at: usize) -> bool {
    match address.as_bytes().get(at..).unwrap_or_default() {
        [b'%', first, second, ..] => !(first.is_ascii_hexdigit() && second.is_ascii_hexdigit()),
        [first, ..] => !(first.is_ascii_alphanumeric() || b";/?:@&=+$,-_.!~*'()#".contains(first)),
        [] => false,
    }
}

/// Whether a browser may take the address for a program, whatever the case. With [`Html::push_address`] white
/// space and control characters are written as `%09` and the like, and then there is no scheme:
/// `java%09script:` is the name of a file.
fn is_program(address: impl Iterator<Item = char> + Clone) -> bool {
    ["javascript:", "vbscript:", "data:"].iter().any(|scheme| {
        let start = address
            .clone()
            .map(|character| character.to_ascii_lowercase());
        start.take(scheme.len()).eq(scheme.chars())
    })
}

/// The language of code: up to the first space or tab after the fence, which can be an entity too. No text, because a copy of it can be as long as the note.
fn language<'a>(note: &'a Document<'a>, code: NodeId) -> impl Iterator<Item = char> + use<'a> {
    let info = note.first_child(code);
    let info = info.filter(|id| note.kind(*id) == Kind::Info);
    let parts = info.into_iter().flat_map(|info| note.children(info));
    let characters = parts.flat_map(|id| {
        let text = note.source(id);
        let (text, entity) = match note.kind(id) {
            Kind::Escape => (text.get(1..), None),
            Kind::Entity => (None, entity::find(text, Rules::Text, &mut Steps::default())),
            _ => (Some(text), None),
        };
        let meaning = entity.map(|(_, meaning)| meaning.characters());
        let text = text.unwrap_or_default().chars();
        text.chain(meaning.into_iter().flatten())
    });
    characters.take_while(|it| !matches!(it, ' ' | '\t'))
}

/// The page so far. If it cannot get longer, it stays as it is, and [`Html::finish`] says why.
struct Html {
    text: String,
    most: usize,
    refusal: Option<Refusal>,
}

impl Html {
    /// Most pages are little longer than their note.
    fn new(note: usize, most: usize) -> Self {
        let mut html = Self {
            text: String::new(),
            most,
            refusal: None,
        };
        html.reserve((note + note / 8 + 512).min(most));
        html
    }

    fn reserve(&mut self, more: usize) {
        if self.text.try_reserve_exact(more).is_err() {
            self.refusal = Some(Refusal::OutOfMemory);
        }
    }

    /// Does not escape anything.
    fn push(&mut self, html: &str) {
        if self.refusal.is_some() {
            return;
        }
        let length = self.text.len() + html.len();
        if length > self.most {
            self.refusal = Some(Refusal::TooMuchHtml);
            return;
        }
        if length > self.text.capacity() {
            // Twice as much, so that few copies are made, but not beyond the most.
            let capacity = (2 * self.text.capacity()).min(self.most).max(length);
            self.reserve(capacity - self.text.len());
        }
        if self.refusal.is_none() {
            self.text.push_str(html);
        }
    }

    /// As a browser writes text. It drops a NUL when it reads one, which some programs do not.
    fn push_text(&mut self, text: &str) {
        self.push_escaped(text, |character| match character {
            '&' => Some("&amp;"),
            '<' => Some("&lt;"),
            '>' => Some("&gt;"),
            '\u{a0}' => Some("&nbsp;"),
            '\0' => Some(""),
            _ => None,
        });
    }

    /// The colours have cost code each U+00A0, by `code-blocks/unicode-nbsp-in-coloured-code` and
    /// `frontmatter/unicode-nbsp-before-value`. Plain code keeps it (`unicode-nbsp-in-plain-code`). That a
    /// language that Obsidian does not know is like one that it knows is a guess.
    fn push_coloured(&mut self, text: &str) {
        for (index, part) in text.split('\u{a0}').enumerate() {
            if index > 0 {
                self.push(" ");
            }
            self.push_text(part);
        }
    }

    /// In double quotes. All that is not encoded is ASCII, and only `&` of it has to be escaped.
    fn push_address(&mut self, address: &str) {
        const DIGITS: &str = "0123456789ABCDEF";
        for (at, character) in address.char_indices() {
            let character = address
                .get(at..at + character.len_utf8())
                .unwrap_or_default();
            if !needs_encoding(address, at) {
                self.push(if character == "&" { "&amp;" } else { character });
                continue;
            }
            for byte in character.bytes() {
                self.push("%");
                for digit in [byte / 16, byte % 16] {
                    let digit = digit as usize;
                    self.push(DIGITS.get(digit..=digit).unwrap_or_default());
                }
            }
        }
    }

    /// With a space before it. The name is ours.
    fn push_attribute(&mut self, name: &str, value: &str) {
        self.push(" ");
        self.push(name);
        self.push("=\"");
        self.push_escaped(value, |character| match character {
            '&' => Some("&amp;"),
            '<' => Some("&lt;"),
            '>' => Some("&gt;"),
            '"' => Some("&quot;"),
            '\u{a0}' => Some("&nbsp;"),
            '\0' => Some("\u{fffd}"),
            _ => None,
        });
        self.push("\"");
    }

    fn push_lower_case(&mut self, character: char) {
        self.push(character.to_ascii_lowercase().encode_utf8(&mut [0; 4]));
    }

    /// A part of a class, in double quotes. No character of it can start another class.
    fn push_class(&mut self, character: char) {
        self.push_escaped(character.encode_utf8(&mut [0; 4]), |it| match it {
            '&' => Some("&amp;"),
            '<' => Some("&lt;"),
            '>' => Some("&gt;"),
            '"' => Some("&quot;"),
            '\u{a0}' => Some("&nbsp;"),
            '\0' | '\t' | '\n' | '\u{c}' | '\r' | ' ' => Some("\u{fffd}"),
            _ => None,
        });
    }

    fn push_escaped(&mut self, text: &str, escape: fn(char) -> Option<&'static str>) {
        let mut start = 0;
        for (at, character) in text.char_indices() {
            if let Some(escaped) = escape(character) {
                self.push(text.get(start..at).unwrap_or_default());
                self.push(escaped);
                start = at + character.len_utf8();
            }
        }
        self.push(text.get(start..).unwrap_or_default());
    }

    fn finish(self) -> Result<String, Refusal> {
        match self.refusal {
            Some(refusal) => Err(refusal),
            None => Ok(cut_to_size(self.text)),
        }
    }
}

/// Gives back what the page did not need, if it is much. `shrink_to_fit` could abort the program.
fn cut_to_size(text: String) -> String {
    let mut copy = String::new();
    if text.len() >= text.capacity() / 4 * 3 || copy.try_reserve_exact(text.len()).is_err() {
        return text;
    }
    copy.push_str(&text);
    copy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_is_too_long_is_refused() {
        let page = |pushes: usize| {
            let mut html = Html::new(1, 1000);
            (0..pushes).for_each(|_| html.push_text("ab"));
            assert!(html.text.capacity() <= 1000);
            html.finish()
        };
        assert_eq!(page(500), Ok("ab".repeat(500)));
        assert_eq!(page(501), Err(Refusal::TooMuchHtml));
    }

    #[test]
    fn a_page_is_cut_to_size() {
        let mut html = Html::new(1000, 5000);
        html.push("a");
        let page = html.finish().unwrap();
        assert_eq!((page.as_str(), page.capacity()), ("a", 1));
    }
}
