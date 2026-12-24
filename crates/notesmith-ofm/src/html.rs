//! Writes a note as the HTML that Obsidian makes of it.
//!
//! The target are the captures: the same elements, attributes and white space, except for the
//! colours of code, which need another program. To add a kind of node, say in [`Writer::start`] what
//! comes before its children, and in [`Writer::end`] what comes after them.

use crate::chars::is_white_space;
use crate::source::lines;
use crate::wikilink::Wikilink;
use crate::{Document, Kind, NodeId, Refusal, Resolver};

/// The settings of Obsidian that change a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// If not, which is what Obsidian starts with, each line ending in a text is a line break.
    pub strict_line_breaks: bool,
}

/// In bytes. A short block of code becomes 70 times as long, so the note alone is no bound.
const MOST_HTML: usize = 128 << 20;

const COPY_BUTTON: &str = concat!(
    r#"<button class="copy-code-button"><svg xmlns="http://www.w3.org/2000/svg" width="24" "#,
    r#"height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" "#,
    r#"stroke-linecap="round" stroke-linejoin="round" class="svg-icon lucide-copy">"#,
    r#"<rect x="8" y="8" width="14" height="14" rx="2" ry="2"></rect>"#,
    r#"<path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"></path></svg></button>"#,
);

/// Goes over the tree once. Fails if the page is longer than 128 MiB, or if there is no memory.
///
/// The page has no HTML of the note: all of its text is escaped, and no address runs a script.
/// `resolver` is for embeds, which the parser does not find yet. A link does not say on the page
/// whether its file is there.
pub fn write(
    note: &Document,
    options: &Options,
    _resolver: &dyn Resolver,
) -> Result<String, Refusal> {
    let mut writer = Writer {
        note,
        strict: options.strict_line_breaks,
        html: Html::new(note.source(note.root()).len(), MOST_HTML),
        code: Code::No,
        trim: Trim::No,
        is_after_line: false,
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
}

/// What the text is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Code {
    No,
    Block,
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
        if self.note.parent(id) == Some(self.note.root()) {
            if !self.html.text.is_empty() {
                self.html.push("\n");
            }
            self.trim = Trim::No;
            self.is_after_line = false;
        }
        match kind {
            Kind::Document | Kind::Info | Kind::Target | Kind::Fragment | Kind::Alias => {}
            Kind::Wikilink => {
                self.wikilink(&Wikilink::of(self.note, id));
                self.trim = Trim::No;
                self.is_after_line = false;
            }
            Kind::Frontmatter => self.html.push(concat!(
                r#"<pre class="frontmatter language-yaml" style="display: none;">"#,
                r#"<code class="language-yaml is-loaded">"#
            )),
            Kind::Yaml => self.yaml(text),
            Kind::Paragraph => self.html.push(r#"<p dir="auto">"#),
            Kind::IndentedCode => {
                self.code = Code::Block;
                self.html.push("<pre><code>");
            }
            Kind::FencedCode => {
                self.code = Code::Block;
                self.fence(&self.language(id));
            }
            Kind::CodeSpan => {
                self.code = Code::Span;
                if self.trim == Trim::Text {
                    self.trim = Trim::No;
                }
                self.html.push("<code>");
            }
            Kind::Escape => {
                self.html.push_text(text.get(1..).unwrap_or_default());
                self.trim = Trim::No;
                self.is_after_line = false;
            }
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

    fn end(&mut self, id: NodeId) {
        match self.note.kind(id) {
            Kind::Frontmatter => self.end_code(),
            Kind::Paragraph => self.html.push("</p>"),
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

    fn end_code(&mut self) {
        self.html.push("</code>");
        self.html.push(COPY_BUTTON);
        self.html.push("</pre>");
    }

    /// Up to the first space or tab after the fence, which may be nothing.
    fn language(&self, code: NodeId) -> String {
        let mut language = String::new();
        let info = self.note.first_child(code);
        let Some(info) = info.filter(|id| self.note.kind(*id) == Kind::Info) else {
            return language;
        };
        for id in self.note.children(info) {
            let text = self.note.source(id);
            if self.note.kind(id) == Kind::Escape {
                language.push_str(text.get(1..).unwrap_or_default());
                continue;
            }
            let end = text.find([' ', '\t']);
            language.push_str(text.get(..end.unwrap_or(text.len())).unwrap_or_default());
            if end.is_some() {
                break;
            }
        }
        language
    }

    /// Obsidian draws only this spelling. The page has the source, for whoever draws it.
    fn is_diagram(&self, code: NodeId) -> bool {
        self.note.kind(code) == Kind::FencedCode && self.language(code) == "mermaid"
    }

    /// The classes are those that Prism, which colours the code in Obsidian, leaves behind. It takes
    /// any language of ASCII word characters and `-`, also if it does not know it.
    fn fence(&mut self, language: &str) {
        if language.is_empty() {
            self.html.push("<pre><code>");
        } else if language == "mermaid" {
            self.html.push(r#"<div class="mermaid node-insert-event">"#);
        } else if language
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            let language = language.to_ascii_lowercase();
            for start in [r#"<pre class="language-"#, r#""><code class="language-"#] {
                self.html.push(start);
                self.html.push(&language);
            }
            self.html.push(r#" is-loaded">"#);
        } else {
            self.html
                .push(r#"<pre class="language-none"><code class="language-"#);
            self.html.push_class(language);
            self.html.push(r#" language-none is-loaded">"#);
        }
    }

    /// Obsidian leaves out the address if a browser would run it as a program. That is captured for
    /// other links, by `raw-html/boundary-javascript-link` and `boundary-data-url-link`.
    fn wikilink(&mut self, link: &Wikilink) {
        self.html.push(r#"<a class="internal-link""#);
        if !is_program(&link.link) {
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

    /// Its colours have cost it each U+00A0, by `frontmatter/unicode-nbsp-before-value`. Whether the
    /// same is true of other code with a language is not captured.
    fn yaml(&mut self, text: &str) {
        for (line, is_ended) in lines(text) {
            self.html.push_yaml(line);
            if is_ended {
                self.html.push("\n");
            }
        }
    }

    /// A line of text, or a part of one.
    fn text(&mut self, text: &str, is_ended: bool) {
        let mut text = text;
        if self.code == Code::Block {
            self.html.push_text(text);
            return;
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
            Code::Block => self.html.push("\n"),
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

/// Whether a browser may take the address for a program. It ignores the case, and white space and
/// control characters before the scheme and in it.
fn is_program(address: &str) -> bool {
    let mut start = address.chars().filter(|character| *character > ' ');
    let start: String = start.by_ref().take("javascript:".len()).collect();
    let start = start.to_ascii_lowercase();
    ["javascript:", "vbscript:", "data:"]
        .iter()
        .any(|scheme| start.starts_with(scheme))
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

    fn push_yaml(&mut self, text: &str) {
        for (index, part) in text.split('\u{a0}').enumerate() {
            if index > 0 {
                self.push(" ");
            }
            self.push_text(part);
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

    /// A part of a class, in double quotes. No character of it can start another class.
    fn push_class(&mut self, text: &str) {
        self.push_escaped(text, |character| match character {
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
            None => Ok(self.text),
        }
    }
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
}
