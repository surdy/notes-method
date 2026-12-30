//! Reads the declarations of a style as a browser does (CSS Syntax, <https://www.w3.org/TR/css-syntax-3/>), and writes
//! them without comments and without `\`, so that `style.rs` can check what a browser would see.
//!
//! What is written is made of what was read. A declaration goes if that cannot be written so that a browser reads the
//! same again: if an escape stands for a character that means something else without its `\`, or if a text does not end.
//! `style.rs` checks the written text by all of its rules, so a fault here could change a value, but not get past them.

use std::borrow::Cow;

use crate::Refusal;
use crate::style::{behind, is_space, length_of_number};

/// The declarations with a `;` between them, and nowhere else if any was written anew or taken out. If none was, the style as it stands.
pub(crate) fn read(style: &str) -> Result<Cow<'_, str>, Refusal> {
    if !style.contains('\\') && !style.contains("/*") {
        return Ok(Cow::Borrowed(style));
    }
    let mut reader = Reader {
        rest: style,
        last: None,
        text: String::new(),
        start: 0,
        is_new: false,
        is_bad: false,
        is_out_of_memory: false,
        open: Vec::new(),
    };
    // The most that anything grows is `\0`, which stands for a character of three bytes, or a `\` at the end.
    let most = style.len() + style.len() / 2 + 4;
    let room = reader.text.try_reserve_exact(most);
    room.map_err(|_| Refusal::OutOfMemory)?;
    loop {
        reader.declaration();
        if reader.is_out_of_memory {
            return Err(Refusal::OutOfMemory);
        }
        if reader.is_bad {
            reader.text.truncate(reader.start);
            reader.is_new = true;
        }
        let Some(after) = reader.rest.strip_prefix(';') else {
            break;
        };
        reader.rest = after;
        reader.text.push(';');
    }
    let Reader { text, is_new, .. } = reader;
    Ok(if is_new {
        Cow::Owned(text)
    } else {
        Cow::Borrowed(style)
    })
}

struct Reader<'s> {
    rest: &'s str,
    /// What was read before `rest`.
    last: Option<char>,
    /// It has room for all.
    text: String,
    /// Where this declaration starts in it.
    start: usize,
    is_new: bool,
    /// This declaration goes.
    is_bad: bool,
    is_out_of_memory: bool,
    /// What ends each bracket that is open. A `;` in one ends nothing.
    open: Vec<char>,
}

impl Reader<'_> {
    /// Up to the `;`, or to the end.
    fn declaration(&mut self) {
        self.start = self.text.len();
        self.is_bad = false;
        self.last = None;
        self.open.clear();
        while let Some(first) = self.rest.chars().next() {
            match first {
                ';' if self.open.is_empty() => return,
                '/' if self.rest.starts_with("/*") => self.comment(),
                '"' | '\'' => self.quoted(first),
                '\\' if self.is_escape() => self.word(),
                _ if is_of_name(first) => self.word(),
                _ => {
                    self.is_bad |= matches!(first, ';' | '\\');
                    match first {
                        '(' => self.open(')'),
                        '[' => self.open(']'),
                        '{' => self.open('}'),
                        _ if self.open.last() == Some(&first) => {
                            self.open.pop();
                        }
                        _ => {}
                    }
                    self.take();
                    self.text.push(first);
                }
            }
        }
    }

    fn open(&mut self, end: char) {
        if self.open.try_reserve(1).is_err() {
            self.is_out_of_memory = true;
        } else {
            self.open.push(end);
        }
    }

    fn take(&mut self) -> Option<char> {
        let mut rest = self.rest.chars();
        let first = rest.next();
        self.rest = rest.as_str();
        self.last = first.or(self.last);
        first
    }

    /// It parts what is around it, as a space does.
    fn comment(&mut self) {
        let text = self.rest.get(2..).unwrap_or_default();
        self.rest = text.split_once("*/").map_or("", |(_, after)| after);
        self.last = Some('/');
        self.is_new = true;
        if self.text.len() > self.start && !self.text.ends_with(is_space) {
            self.text.push(' ');
        }
    }

    /// At a `\`. Before a line ending it is none.
    fn is_escape(&self) -> bool {
        let after = self.rest.get(1..).unwrap_or_default();
        !after.starts_with(is_line_ending)
    }

    /// What the `\` at the start stands for.
    fn escaped(&mut self) -> char {
        self.take();
        let digits = self.rest.bytes().take(6);
        let count = digits.take_while(u8::is_ascii_hexdigit).count();
        if count == 0 {
            return self.take().unwrap_or(char::REPLACEMENT_CHARACTER);
        }
        let (digits, after) = self.rest.split_at_checked(count).unwrap_or_default();
        self.rest = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix(is_space))
            .unwrap_or(after);
        self.last = digits.chars().last();
        let code = u32::from_str_radix(digits, 16).ok();
        code.filter(|it| *it != 0)
            .and_then(char::from_u32)
            .unwrap_or(char::REPLACEMENT_CHARACTER)
    }

    /// A text goes on over a line ending behind a `\`, and is broken by one alone.
    fn quoted(&mut self, quote: char) {
        self.take();
        let from = self.text.len();
        self.text.push(quote);
        let mut has_escape = false;
        loop {
            match self.rest.chars().next() {
                Some('\\') => {
                    has_escape = true;
                    if self.is_escape() {
                        // At the end of all, the text does not end either.
                        let it = self.escaped();
                        self.text.push(it);
                    } else {
                        self.take();
                        if self.take() == Some('\r') && self.rest.starts_with('\n') {
                            self.take();
                        }
                    }
                }
                Some(it) if it == quote => break,
                Some(it) if !is_line_ending(it) => {
                    self.take();
                    self.text.push(it);
                }
                // The declaration goes on behind it.
                _ => {
                    self.is_bad = true;
                    return;
                }
            }
        }
        self.take();
        let text = self.text.get(from + 1..).unwrap_or_default();
        // The `;` between two declarations is one that is in no text.
        self.is_bad |= text.contains(';');
        let mut end = quote;
        if has_escape {
            self.is_new = true;
            if text.contains(quote) {
                end = if quote == '"' { '\'' } else { '"' };
            }
            self.is_bad |= text.contains(|it: char| it == end || it == '\\' || it.is_control());
        }
        if end != quote {
            let end = if end == '"' { "\"" } else { "'" };
            self.text.replace_range(from..=from, end);
        }
        self.text.push(end);
    }

    /// A name, or what goes on as one: a unit behind a number, or a colour behind `#`.
    fn word(&mut self) {
        let before = self.last;
        let start = self.rest;
        let from = self.text.len();
        let mut has_escape = false;
        while let Some(first) = self.rest.chars().next() {
            if first == '\\' && self.is_escape() {
                has_escape = true;
                let it = self.escaped();
                self.is_bad |= !is_of_name(it);
                self.text.push(it);
            } else if is_of_name(first) {
                self.take();
                self.text.push(first);
            } else {
                break;
            }
        }
        let written = self.text.get(from..).unwrap_or_default();
        let is_in_name = matches!(before, Some('#' | '@'));
        let is_url = written.eq_ignore_ascii_case("url") && !is_in_name;
        if has_escape {
            self.is_new = true;
            if !is_in_name {
                self.is_bad |= if start.starts_with(|it: char| it.is_ascii_digit()) {
                    !is_same_number(start, written)
                } else {
                    !starts_name(written)
                };
            }
        }
        if is_url && self.rest.starts_with('(') {
            self.address();
        }
    }

    /// In `url(…)` without quotes, nothing but a `)` ends it, no `;` and no quote. Such a declaration always goes.
    fn address(&mut self) {
        let inside = self.rest.get(1..).unwrap_or_default();
        if inside.trim_start_matches(is_space).starts_with(['"', '\'']) {
            return;
        }
        self.is_bad = true;
        while let Some(first) = self.rest.chars().next() {
            if first == '\\' && self.is_escape() {
                self.escaped();
                continue;
            }
            self.take();
            if first == ')' {
                return;
            }
        }
    }
}

/// Whether the number at the start of a word is the same with what was written with `\` in the unit: `1\65 3` is no `1e3`,
/// and `1\32 px` is no `12px`.
fn is_same_number(before: &str, written: &str) -> bool {
    let length = length_of_number(before);
    let unit = written.get(length..).unwrap_or_default();
    // Behind `1\65` can be a `+3`.
    let could_be_power =
        behind(unit, "e").is_some_and(|it| !it.starts_with(|it: char| it.is_ascii_alphabetic()));
    length == length_of_number(written) && !could_be_power
}

/// Whether a browser takes this for a name, and not for a number or a sign.
fn starts_name(text: &str) -> bool {
    let is_start = |it: char| is_of_name(it) && it != '-' && !it.is_ascii_digit();
    let after = text.strip_prefix('-');
    after.unwrap_or(text).starts_with(is_start) || after.is_some_and(|it| it.starts_with('-'))
}

fn is_of_name(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '-' | '_') || !character.is_ascii()
}

fn is_line_ending(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{c}')
}
