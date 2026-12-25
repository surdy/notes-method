//! Addresses without markers: `https://…`, `www.…` and `a@b.cd`.
//!
//! Based on remark-parse 8.0.3, `lib/tokenize/url.js`, `lib/tokenize/email.js`, `lib/locate/url.js` and
//! `lib/locate/email.js`, © Titus Wormer, © Christopher Jeffrey, MIT, see THIRD-PARTY.md. Changed: ported to work
//! on lines, and nothing is searched twice. There each `www.` and each character before an `@` is tried on its
//! own. But all in one host, and all before one `@`, fail for the same reason, so the first of them decides.

use crate::chars::is_white_space;
use crate::source::{Answer, Content, Place, Steps, offset};

/// Finds the next one, in the order of the note.
#[derive(Debug, Default)]
pub(crate) struct Bare {
    /// Where one with `http://`, `https://` or `www.` can start.
    web: Answer<u32>,
    mail: Answer<Mail>,
}

/// An `@` with something before it that can be the name in a mail address.
#[derive(Clone, Copy, Debug)]
struct Mail {
    start: u32,
    sign: u32,
}

/// What is known about the rest of one content. Another one has another end.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Known {
    /// Before these places no `www.` starts an address, and no name of a mail does.
    host: u32,
    mail: u32,
    /// Before this, nothing starts an address: it is all in one that would go on over the end of what is around it.
    cut: u32,
    path: Option<Path>,
}

impl Known {
    /// For what is in this content. Its end is another one, but it is in the same address.
    pub(crate) fn inside(&self) -> Self {
        Self {
            cut: self.cut,
            ..Self::default()
        }
    }
}

impl Bare {
    /// Where the next one can start on this line.
    pub(crate) fn next(
        &mut self,
        content: &Content,
        from: Place,
        steps: &mut Steps,
    ) -> Option<u32> {
        let mail = self.mail(content, from, steps);
        // Once per character, if there is none: another inline can start in its name, as in `_a_@`.
        let mail = mail.map(|mail| mail.start.max(from.at));
        let web = self.web(content, from, steps);
        let next = web.into_iter().chain(mail).min();
        next.filter(|at| *at < content.end.at)
    }

    /// Where the address ends that starts here. One that would go on over `limit` is none.
    pub(crate) fn find(
        &mut self,
        content: &Content,
        start: Place,
        limit: u32,
        known: &mut Known,
        steps: &mut Steps,
    ) -> Option<u32> {
        if let Some(end) = web_end(content, start, limit, known, steps) {
            return Some(end);
        }
        let mail = self.mail(content, start, steps)?;
        if mail.start > start.at || mail.sign <= known.mail || mail.sign < known.cut {
            return None;
        }
        let after = start.after(mail.sign + 1 - start.at);
        let is_last = content.next_line(start).is_none();
        let length = host_of_mail(content.rest(after), is_last, steps);
        if length.is_none() {
            known.mail = mail.sign;
        }
        length.map(|length| after.at + length)
    }

    /// Whether the text is cut in here, because an `@` comes after the rest. What is on both sides of a cut is read
    /// alone, so an entity cannot go over it.
    pub(crate) fn cuts(
        &mut self,
        content: &Content,
        start: Place,
        end: u32,
        steps: &mut Steps,
    ) -> bool {
        let mail = self.mail(content, start, steps);
        mail.is_some_and(|mail| mail.start < end)
    }

    fn mail(&mut self, content: &Content, from: Place, steps: &mut Steps) -> Option<Mail> {
        let line = content.lines.get(from.line)?;
        let mail = self.mail.get(from, || {
            let text = content.bytes(from.at, line.text_end);
            let mut at = 0;
            while let Some(length) = text.get(at..).and_then(sign) {
                let is_name = |byte: &&u8| is_part_of_host(**byte) || **byte == b'+';
                let before = text.get(at..at + length).unwrap_or_default();
                let name = before.iter().rev().take_while(is_name).count();
                at += length;
                steps.add(length + name + 1);
                if name > 0 {
                    let sign = from.at + offset(at);
                    let start = sign - offset(name);
                    // Those from the sign on have to look for another one.
                    return (sign - 1, Some(Mail { start, sign }));
                }
                at += 1;
            }
            steps.add(text.len() - at.min(text.len()) + 1);
            (line.text_end, None)
        });
        mail.filter(|mail| mail.sign < content.end.at)
    }

    fn web(&mut self, content: &Content, from: Place, steps: &mut Steps) -> Option<u32> {
        let line = content.lines.get(from.line)?;
        self.web.get(from, || {
            let text = content.bytes(from.at, line.text_end);
            let mut at = 0;
            while let Some(length) = text.get(at..).and_then(dot_or_colon) {
                at += length;
                let (before, after) = text.split_at_checked(at).unwrap_or_default();
                let start = |(start, end): &(&[u8], &[u8])| {
                    let start = before.strip_suffix(*start)?;
                    after.starts_with(end).then_some(start.len())
                };
                if let Some(start) = STARTS.iter().find_map(start) {
                    steps.add(at + 1);
                    let start = from.at + offset(start);
                    return (start, Some(start));
                }
                at += 1;
            }
            steps.add(text.len() + 1);
            (line.text_end, None)
        })
    }
}

const WWW: &str = "www.";
/// What an address starts with where a text goes on, divided at its first dot or colon.
const STARTS: [(&[u8], &[u8]); 3] = [(b"www", b"."), (b"http", b"://"), (b"https", b"://")];

fn sign(text: &[u8]) -> Option<usize> {
    text.iter().position(|byte| *byte == b'@')
}

/// Rarer in most texts than the first letters of [`STARTS`].
fn dot_or_colon(text: &[u8]) -> Option<usize> {
    text.iter().position(|byte| matches!(byte, b'.' | b':'))
}

fn is_part_of_host(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_')
}

/// Whether a scheme is there. In the middle of a text only one in lower case ends that text, but where any inline
/// can start, others count too.
pub(crate) fn has_scheme(text: &[u8]) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        let first = text.get(..scheme.len());
        first.is_some_and(|first| first.eq_ignore_ascii_case(scheme.as_bytes()))
    })
}

/// What a page has before the address that such an address says.
pub(crate) fn missing_scheme(address: &str) -> &'static str {
    let is_web = address.strip_prefix(WWW).is_some_and(|rest| {
        // A mail can start with `www.` too.
        !address.contains('@') || host(rest.as_bytes(), true).is_ok()
    });
    if is_web {
        "http://"
    } else if has_scheme(address.as_bytes()) {
        ""
    } else {
        "mailto:"
    }
}

/// Where an address of the web ends that starts here.
fn web_end(
    content: &Content,
    start: Place,
    limit: u32,
    known: &mut Known,
    steps: &mut Steps,
) -> Option<u32> {
    let text = content.text(start);
    let before_host = if text.starts_with(WWW) {
        // A scheme can only be at the end of a host, so what comes after it is read once.
        (start.at >= known.host).then_some(WWW.len())?
    } else if has_scheme(text.as_bytes()) {
        text.find("//")? + 2
    } else {
        return None;
    };
    if start.at < known.cut {
        return None;
    }
    let is_last = content.next_line(start).is_none();
    let host = host(text.get(before_host..)?.as_bytes(), is_last);
    let (Ok(length) | Err(length)) = host;
    steps.add(2 * length + before_host);
    let after = start.after(offset(before_host + length));
    if host.is_err() {
        known.host = after.at;
        return None;
    }
    let path = known.path.filter(|path| after.at < path.read_to);
    let path = if let Some(mut path) = path {
        path.skip_to(content, after.at, steps);
        path
    } else if let Some(path) = Path::read(content, after, limit, steps) {
        path
    } else {
        known.cut = limit;
        return None;
    };
    known.path = Some(path);
    let end = path.address_end(content, steps);
    let address = content.source.get(start.at as usize..end as usize)?;
    let without = without_entity(address);
    steps.add(address.len() - without.len());
    Some(start.at + offset(without.len()))
}

/// The length of the host at the start of a text, or how far there is none. A line ending after the text ends the
/// host in another way than the end of it all, which is `is_last`.
fn host(text: &[u8], is_last: bool) -> Result<usize, usize> {
    let mut length = 0;
    // As if there was a dot before it.
    let mut last = b'.';
    while let Some(byte) = text.get(length).filter(|byte| is_part_of_host(**byte)) {
        if last == b'.' && *byte == b'.' {
            break;
        }
        last = *byte;
        length += 1;
    }
    let read = length;
    let is_cut = match text.get(length) {
        Some(byte) => *byte == b'.',
        None => is_last && last == b'.',
    };
    if is_cut {
        length = length.checked_sub(1).ok_or(read)?;
    }
    let mut parts = text
        .get(..length)
        .unwrap_or_default()
        .rsplitn(3, |byte| *byte == b'.');
    let last = [parts.next(), parts.next()];
    let is_host = last
        .iter()
        .all(|part| part.is_some_and(|part| !part.contains(&b'_')));
    if is_host { Ok(length) } else { Err(read) }
}

/// What is after a host, up to white space or `<`. Of an address with a `)` too many the rest is text, and more of
/// them can start in there, so it is kept.
#[derive(Clone, Copy, Debug)]
struct Path {
    /// Where the parentheses are counted from.
    start: u32,
    /// Without the marks that are no part of an address.
    end: u32,
    /// Where it was read to.
    read_to: u32,
    /// How many `(` it has.
    open: usize,
}

impl Path {
    /// None, if it goes on over `limit`.
    fn read(content: &Content, start: Place, limit: u32, steps: &mut Steps) -> Option<Self> {
        // Nothing behind the limit is read.
        let before_limit = |text: &&str| start.at + offset(text.len()) > limit;
        let rest = content.text(start);
        let before_limit = Some(rest).filter(before_limit);
        let before_limit = before_limit.and_then(|it| it.get(..(limit - start.at) as usize));
        let is_end = |character| character == '<' || is_white_space(character);
        let text = before_limit.unwrap_or(rest).split(is_end).next()?;
        steps.add(4 * text.len());
        if before_limit == Some(text) {
            return None;
        }
        let path = text.trim_end_matches(['!', '*', ',', '.', ':', '?', '_', '~']);
        Some(Self {
            start: start.at,
            end: start.at + offset(path.len()),
            read_to: start.at + offset(text.len()),
            open: open(path.as_bytes()),
        })
    }

    /// The same for an address that starts later.
    fn skip_to(&mut self, content: &Content, start: u32, steps: &mut Steps) {
        let skipped = content.bytes(self.start, start);
        steps.add(skipped.len());
        self.open -= open(skipped);
        self.start = start;
    }

    /// Where the address ends. There can be only as many `)` as there are `(`.
    fn address_end(&self, content: &Content, steps: &mut Steps) -> u32 {
        let text = content.bytes(self.start, self.end);
        if text.last() != Some(&b')') {
            return self.end;
        }
        let mut ends = text.iter().enumerate().filter(|(_, byte)| **byte == b')');
        let end = ends.nth(self.open).map_or(text.len(), |(at, _)| at);
        steps.add(end + 1);
        self.start + offset(end)
    }
}

fn open(text: &[u8]) -> usize {
    text.iter().filter(|byte| **byte == b'(').count()
}

/// Without a `;` at the end, and the entity that this ends.
fn without_entity(address: &str) -> &str {
    let Some(before) = address.strip_suffix(';') else {
        return address;
    };
    let name = before.trim_end_matches(|it: char| it.is_ascii_alphabetic());
    let entity = name.strip_suffix('&').filter(|_| name.len() < before.len());
    entity.unwrap_or(before)
}

/// The length of what is after the `@`.
fn host_of_mail(text: &[u8], is_last: bool, steps: &mut Steps) -> Option<u32> {
    let length = text
        .iter()
        .take_while(|byte| is_part_of_host(**byte))
        .count();
    steps.add(2 * length + 1);
    let host = text.get(..length)?;
    let dot = host.iter().position(|byte| *byte == b'.')?;
    if dot + 1 == length {
        return None;
    }
    // Only the end of it all makes a difference between these.
    match host.last() {
        Some(b'-' | b'_') if is_last && length == text.len() => None,
        Some(b'.') if is_last && length == text.len() => Some(offset(length - 1)),
        _ => Some(offset(length)),
    }
}
