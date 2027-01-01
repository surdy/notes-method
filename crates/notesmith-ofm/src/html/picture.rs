//! Which bytes of a file are a picture that may go to others inside of a copy, and how they are written there.
//!
//! What a file is, its name does not say for sure, so this goes by the content alone.

use super::Html;
use std::ops::Range;

/// The type of a picture that every program shows in the same way: without a script, and without loading anything. None for all else.
pub(super) fn kind(bytes: &[u8]) -> Option<&'static str> {
    let has =
        |place: Range<usize>, all: &[&[u8]]| bytes.get(place).is_some_and(|it| all.contains(&it));
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if has(0..6, &[b"GIF87a", b"GIF89a"]) {
        Some("image/gif")
    } else if has(0..4, &[b"RIFF"]) && has(8..12, &[b"WEBP"]) {
        Some("image/webp")
    } else if has(4..12, &[b"ftypavif", b"ftypavis"]) {
        Some("image/avif")
    } else if has(0..2, &[b"BM"]) && has(6..10, &[&[0; 4]]) {
        Some("image/bmp")
    } else {
        let text = std::str::from_utf8(bytes).ok()?;
        is_plain_drawing(text).then_some("image/svg+xml")
    }
}

/// The bytes in an address with `data:`, if it says that they are a picture. They go through [`kind`] too, as nobody has to say the truth there.
/// None if there are more than `most`.
pub(super) fn in_address(address: &str, most: usize) -> Option<Vec<u8>> {
    let rest = super::copy::after(address, "data:")?;
    super::copy::after(rest, "image/")?;
    let (says, content) = rest.split_once(',')?;
    let content = content.split('#').next().unwrap_or_default();
    let in_base64 = says
        .rsplit_once(';')
        .is_some_and(|(_, last)| last.trim().eq_ignore_ascii_case("base64"));
    // A browser drops these before all else.
    let content = content.replace(['\t', '\n', '\r'], "");
    let bytes = percent_decoded(&content);
    let bytes = if in_base64 {
        from_base64(&bytes)?
    } else {
        bytes
    };
    (bytes.len() <= most).then_some(bytes)
}

/// With what `%` and two digits stand for. A `%` without them stays.
pub(super) fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let digit = |at: usize| char::from(*bytes.get(at)?).to_digit(16);
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        match (byte, digit(at + 1), digit(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                decoded.push((high << 4 | low) as u8);
                at += 3;
            }
            _ => {
                decoded.push(*byte);
                at += 1;
            }
        }
    }
    decoded
}

/// White space counts nothing, and the `=` at the end need not be there.
fn from_base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut bits, mut count, mut ends) = (0_u32, 0_usize, 0_usize);
    for byte in text.iter().filter(|it| !it.is_ascii_whitespace()) {
        let digit = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                ends += 1;
                continue;
            }
            _ => return None,
        };
        if ends > 0 {
            return None;
        }
        bits = bits << 6 | u32::from(digit);
        count += 1;
        if count % 4 != 1 {
            bytes.push((bits >> (6 - 2 * ((count - 1) % 4))) as u8);
        }
    }
    let is_whole = match count % 4 {
        0 => ends == 0,
        1 => false,
        rest => ends == 0 || ends == 4 - rest,
    };
    is_whole.then_some(bytes)
}

/// The elements of a drawing that only paint. In order. **Not there:** `script`, `foreignObject`, `a`, `image` and `feImage`, all that moves, and what can
/// repeat other parts, such as `use`, `pattern` and `marker`: some lines with these can keep a program busy for hours.
const ELEMENTS: [&str; 20] = [
    "circle",
    "clipPath",
    "defs",
    "desc",
    "ellipse",
    "g",
    "line",
    "linearGradient",
    "metadata",
    "path",
    "polygon",
    "polyline",
    "radialGradient",
    "rect",
    "stop",
    "style",
    "svg",
    "text",
    "title",
    "tspan",
];

/// How deep they may be in each other. Drawings have a few.
const MOST_DEPTH: usize = 100;

const NAMESPACE: &str = "http://www.w3.org/2000/svg";

/// Whether this is an SVG with nothing in it that runs, moves, or leads or loads from outside of it.
///
/// Whatever is not known makes it none, also if it does no harm, so nothing has to be understood here that is not on the list.
/// It is not checked whether the elements end where they should: a program that reads this either sees these same elements or an error.
fn is_plain_drawing(text: &str) -> bool {
    let mut rest = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut is_first = true;
    if let Some(inside) = rest.strip_prefix("<?xml ") {
        let Some((declaration, behind)) = inside.split_once("?>") else {
            return false;
        };
        // In another encoding it would be another text.
        let declaration = declaration.to_ascii_lowercase();
        if declaration.contains("encoding") && !declaration.contains("utf-8") {
            return false;
        }
        rest = behind;
    }
    let mut style = false;
    let mut depth = 0_usize;
    let mut in_clip = false;
    while let Some((before, behind)) = rest.split_once('<') {
        // An address there could be for something in a clip.
        if style && (!is_plain_style(before) || before.to_ascii_lowercase().contains("url(")) {
            return false;
        }
        // Text is only in the drawing, and an entity could only come from a document type, which is none of the known.
        if is_first && !before.trim().is_empty() {
            return false;
        }
        if let Some(comment) = behind.strip_prefix("!--") {
            // Within a style, what is on both sides of it is read as one.
            let Some((_, behind)) = comment.split_once("-->").filter(|_| !style) else {
                return false;
            };
            rest = behind;
            continue;
        }
        let Some((tag, behind)) = tag(behind) else {
            return false;
        };
        rest = behind;
        // The text of a style goes on behind an element in it.
        if style && tag.trim_end() != "/style" {
            return false;
        }
        style = false;
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim_end();
            if ELEMENTS.binary_search(&name).is_err() {
                return false;
            }
            in_clip &= name != "clipPath";
            depth = depth.saturating_sub(1);
            continue;
        }
        let is_empty = tag.ends_with('/');
        let tag = tag.strip_suffix('/').unwrap_or(tag);
        let end = tag.find(is_space).unwrap_or(tag.len());
        let (name, attributes) = tag.split_at_checked(end).unwrap_or_default();
        if ELEMENTS.binary_search(&name).is_err() || (is_first && name != "svg") {
            return false;
        }
        let Some(is_drawing) = has_plain_attributes(attributes) else {
            return false;
        };
        // One that is clipped by others, which are clipped by others, is as bad as those that repeat.
        if in_clip || name == "clipPath" {
            if attributes.to_ascii_lowercase().contains("url(") || (in_clip && name == "clipPath") {
                return false;
            }
            in_clip |= !is_empty;
        }
        depth += usize::from(!is_empty);
        if depth > MOST_DEPTH {
            return false;
        }
        // Without its namespace it is no drawing for a browser.
        if is_first && !is_drawing {
            return false;
        }
        is_first = false;
        style = name == "style" && !is_empty;
    }
    !is_first && !style && rest.trim().is_empty()
}

fn is_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r')
}

/// What is up to the `>` of a tag, which can also be in a value, and what is behind it.
fn tag(text: &str) -> Option<(&str, &str)> {
    let mut quote = None;
    for (at, byte) in text.bytes().enumerate() {
        match (quote, byte) {
            (None, b'>') => return Some((text.get(..at)?, text.get(at + 1..)?)),
            (None, b'"' | b'\'') => quote = Some(byte),
            (Some(open), _) if open == byte => quote = None,
            (_, b'<') => return None,
            _ => {}
        }
    }
    None
}

/// None if one is not known to be harmless. Else whether they say that this is a drawing.
fn has_plain_attributes(mut rest: &str) -> Option<bool> {
    let mut is_drawing = false;
    loop {
        rest = rest.trim_start_matches(is_space);
        if rest.is_empty() {
            return Some(is_drawing);
        }
        let (name, behind) = rest.split_once('=')?;
        let name = name.trim_end_matches(is_space);
        let behind = behind.trim_start_matches(is_space);
        let quote = behind
            .chars()
            .next()
            .filter(|it| matches!(it, '"' | '\''))?;
        let (value, behind) = behind.get(1..)?.split_once(quote)?;
        rest = behind;
        let is_name = |it: char| it.is_ascii_alphanumeric() || matches!(it, '-' | '_');
        match name {
            "xmlns" if value == NAMESPACE => is_drawing = true,
            "xmlns" => return None,
            "href" | "xlink:href" if value.starts_with('#') => {}
            "xml:space" | "xml:lang" => {}
            _ if name.starts_with("xmlns:") => {}
            _ if name.chars().all(is_name)
                && name != "href"
                && !name.to_ascii_lowercase().starts_with("on") => {}
            _ => return None,
        }
        if !name.starts_with("xmlns") && !is_plain_style(value) {
            return None;
        }
    }
}

/// Whether a style, or any value that can be one, names nothing outside of the drawing and moves nothing. An `&` could stand for any character, and so
/// could a `\`.
fn is_plain_style(style: &str) -> bool {
    let style = style.to_ascii_lowercase();
    let has = |it: &str| style.contains(it);
    if [
        "\\",
        "&#",
        "@",
        "/*",
        "image",
        "src(",
        "animation",
        "transition",
        "://",
    ]
    .into_iter()
    .any(has)
    {
        return false;
    }
    style.split("url(").skip(1).all(|address| {
        let address = address.trim_start().trim_start_matches(['"', '\'']);
        address.starts_with('#') || address.starts_with("&quot;#")
    })
}

/// How long the bytes are in [`push`].
pub(super) fn length(bytes: usize) -> usize {
    bytes.div_ceil(3).saturating_mul(4)
}

/// As Base64, RFC 4648.
pub(super) fn push(html: &mut Html, bytes: &[u8]) {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut piece = String::with_capacity(4 * 1024);
    for some in bytes.chunks(3 * 1024) {
        piece.clear();
        for three in some.chunks(3) {
            let byte = |at: usize| u32::from(three.get(at).copied().unwrap_or_default());
            let all = byte(0) << 16 | byte(1) << 8 | byte(2);
            for at in 0..4 {
                let digit = DIGITS.get((all >> (18 - 6 * at) & 63) as usize);
                let digit = digit.copied().filter(|_| at <= three.len());
                piece.push(char::from(digit.unwrap_or(b'=')));
            }
        }
        html.push(&piece);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        for (bytes, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            let mut html = Html::new(0, 100);
            push(&mut html, bytes.as_bytes());
            assert_eq!(html.finish().unwrap(), expected);
            assert_eq!(length(bytes.len()), expected.len());
        }
        let mut html = Html::new(0, 100_000);
        push(&mut html, &[0xfb; 9_001]);
        let text = html.finish().unwrap();
        assert_eq!(text, format!("{}+w==", "+/v7".repeat(3_000)));
    }

    #[test]
    fn pictures_in_an_address() {
        for (address, expected) in [
            ("data:image/png;base64,Zm9vYmE=", Some("fooba")),
            ("DATA:IMAGE/x; BASE64 ,Zm9v YmE", Some("fooba")),
            ("data:image/x;base64,Zm9v%59mE%3D", Some("fooba")),
            ("data:image/x;base64,Zm9v\nYmFy#Zm9v", Some("foobar")),
            ("data:image/x;base64,+/v7", Some("\u{fffd}")),
            ("data:image/x;base64,Zg==", Some("f")),
            ("data:image/x;base64,", Some("")),
            ("data:image/x,a%20b%%2", Some("a b%%2")),
            ("data:image/x;charset=utf-8,Zm9v", Some("Zm9v")),
            ("data:image/x;base64,Zm9vY", None),
            ("data:image/x;base64,Zg=", None),
            ("data:image/x;base64,Zg=x", None),
            ("data:image/x;base64,Z*==", None),
            ("data:image/x;base64,Zm9vYmFyMQ==", None),
            ("data:image/x", None),
            ("data:text/html,x", None),
            ("https://a.example/x,y", None),
        ] {
            let found = in_address(address, 6);
            if address.ends_with("+/v7") {
                assert_eq!(found, Some(vec![0xfb, 0xfb, 0xfb]));
                continue;
            }
            assert_eq!(found.as_deref(), expected.map(str::as_bytes), "{address}");
        }
    }

    #[test]
    fn what_a_picture_is() {
        for (bytes, expected) in [
            (b"\x89PNG\r\n\x1a\nx".as_slice(), Some("image/png")),
            (b"\xff\xd8\xff\xe0", Some("image/jpeg")),
            (b"GIF89a", Some("image/gif")),
            (b"RIFF\0\0\0\0WEBPVP8 ", Some("image/webp")),
            (b"RIFF\0\0\0\0WAVE", None),
            (b"\0\0\0\x20ftypavif", Some("image/avif")),
            (b"\0\0\0\x20ftypisom", None),
            (b"BM\x10\0\0\0\0\0\0\0", Some("image/bmp")),
            (b"BM is a text", None),
            (b"%PDF-1.7", None),
            (b"<html>", None),
            (b"", None),
        ] {
            assert_eq!(kind(bytes), expected, "{bytes:?}");
        }
    }

    #[test]
    fn drawings_that_only_paint() {
        let svg = |inside: &str| format!("<svg xmlns=\"{NAMESPACE}\">{inside}</svg>");
        for good in [
            svg("<g><path d='M0 0' fill=\"#fff\"/></g>"),
            format!(
                "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- a <b> -->\n{}\n",
                svg("")
            ),
            format!(
                "<svg viewBox=\"0 0 1 1\"\n x = '1' xmlns='{NAMESPACE}' xmlns:xlink=\"http://www.w3.org/1999/xlink\"/>"
            ),
            svg(
                "<defs><linearGradient id=\"a\"/></defs><rect style=\"fill:url(#a)\" fill='url( \"#a\")' xlink:href=\"#a\"/>",
            ),
            svg("<clipPath id=\"a\"><rect/></clipPath><g clip-path=\"url(#a)\"/>"),
            svg(&format!("{}{}", "<g>".repeat(99), "</g>".repeat(99))),
            svg("<style>.a > .b { fill: red }</style><text>1 &lt; 2 &#8364; on</text>"),
        ] {
            assert!(is_plain_drawing(&good), "{good}");
        }
        for bad in [
            "<script/>",
            "<script>x()</script>",
            "<foreignObject/>",
            "<image href=\"#a\"/>",
            "<image href=\"https://a.example/x.png\"/>",
            "<a href=\"#a\"/>",
            "<use href=\"#a\"/>",
            "<marker/>",
            "<clipPath id=\"a\"><g clip-path=\"url(#b)\"/></clipPath>",
            "<clipPath clip-path=\"url(#b)\"/>",
            "<clipPath><clipPath/></clipPath>",
            "<style>rect{clip-path:url(#a)}</style>",
            &"<g>".repeat(100),
            "<animate/>",
            "<set/>",
            "<x:script/>",
            "<rect onload=\"x()\"/>",
            "<rect OnLoad='x()'/>",
            "<rect xml:base=\"https://a.example/\"/>",
            "<rect y:href=\"https://a.example/\"/>",
            "<path href=\"https://a.example/\"/>",
            "<path href=\" #a\"/>",
            "<g xmlns=\"http://www.w3.org/1999/xhtml\"/>",
            "<rect fill=\"url(https://a.example/#a)\"/>",
            "<rect fill=\"url(//a.example/#a)\"/>",
            "<rect fill=\"URL('a.svg#a')\"/>",
            "<rect fill=\"u\\72l(a)\"/>",
            "<rect fill=\"&#117;rl(a)\"/>",
            "<rect fill=url(#a) />",
            "<rect/ fill=\"url(a)\">",
            "<style>@import 'a.css';</style>",
            "<style>a{fill:url(#a);stroke:url(b)}</style>",
            "<style>a{fill:u<!-- -->rl(b)}</style>",
            "<style>a{animation:b 1s}</style>",
            "<style><title/>@import 'a.css';</style>",
            "<style><![CDATA[a{fill:url(b)}]]></style>",
            "<?xml-stylesheet href=\"a.css\"?>",
            "<!ENTITY a \"b\">",
            "<g",
        ] {
            let bad = svg(bad);
            assert!(!is_plain_drawing(&bad), "{bad}");
        }
        for bad in [
            "",
            "text",
            "<svg></svg>",
            "<g xmlns=\"http://www.w3.org/2000/svg\"/>",
            &format!("a{}", svg("")),
            &format!("{}a", svg("")),
            &format!("<!DOCTYPE svg [<!ENTITY a \"b\">]>{}", svg("")),
            &format!("<?xml version=\"1.0\" encoding=\"UTF-7\"?>{}", svg("")),
        ] {
            assert!(!is_plain_drawing(bad), "{bad}");
        }
    }
}
