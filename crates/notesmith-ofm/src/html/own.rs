//! How the page has an element before the note says anything, as far as [`Look`] needs it: by `note.css` of the app, and by what browsers do.

use super::copy::Tag;
use super::look::{Letter, Look, Own};
use super::room::{Frame, Kind, Size, size_of_attribute};

pub(super) fn own_look(tag: &Tag, around: &Look) -> Own {
    let has_class = |all: &[&str]| all.iter().any(|it| tag.has_class(it));
    let mut own = Own {
        frame: frame(tag),
        ..Own::default()
    };
    (own.has_colour_of_browser, own.has_colour) = match tag.name {
        "mark" => (true, true),
        "li" | "blockquote" => (false, true),
        "button" | "select" | "textarea" => (true, false),
        "a" => {
            let is_link = tag.value("href").is_some();
            let has_colour = is_link || has_class(&["tag", "internal-link"]);
            // There it has that of the text around it.
            (is_link, has_colour && !around.is_in_highlight())
        }
        // Browsers take nearly anything for a colour there.
        "font" => {
            let colour = tag.value("color").unwrap_or_default().trim();
            let is_colour = !colour.is_empty() && !colour.eq_ignore_ascii_case("transparent");
            (false, is_colour)
        }
        // The last two are of what is not there.
        _ => {
            let classes = [
                "callout",
                "callout-title",
                "mod-empty",
                "mod-empty-attachment",
            ];
            (false, has_class(&classes))
        }
    };
    let both = |size| (size, size);
    (own.size_of_browser, own.size) = match tag.name {
        // The app has fixed sizes for these three.
        "h1" => (Letter::Of(2.0), Letter::Fixed(37.6)),
        "h2" => (Letter::Of(1.5), Letter::Fixed(24.8)),
        "h3" => (Letter::Of(1.17), Letter::Fixed(19.2)),
        "h5" => both(Letter::Of(0.83)),
        "h6" => both(Letter::Of(0.67)),
        "small" | "sub" | "sup" => both(Letter::Of(1.0 / 1.2)),
        "big" => both(Letter::Of(1.2)),
        "rt" => both(Letter::Of(0.5)),
        "button" | "select" | "textarea" => (Letter::Fixed(13.0), Letter::Around),
        "font" => {
            let size = tag.value("size").and_then(size_of_font);
            (Letter::Around, size.map_or(Letter::Around, Letter::Fixed))
        }
        "code" => (Letter::Around, Letter::Of(0.9)),
        _ if has_class(&["math-inline", "math-block", "footnotes"]) => {
            (Letter::Around, Letter::Of(0.9))
        }
        _ => (Letter::Around, Letter::Around),
    };
    own.line = match tag.name {
        "h1" => Some(1.12),
        "h2" => Some(1.2),
        _ => None,
    };
    own.is_highlight =
        tag.name == "mark" && tag.value("data-highlight").is_some_and(|it| !it.is_empty());
    let is_painted = matches!(
        tag.name,
        "mark" | "code" | "pre" | "button" | "select" | "textarea"
    );
    let classes = [
        "callout",
        "math-inline",
        "math-block",
        "file-embed",
        "pdf-embed",
        "canvas-embed",
    ];
    own.has_no_shadow = matches!(tag.name, "button" | "select" | "textarea");
    own.has_background = is_painted || has_class(&classes) || tag.value("bgcolor").is_some();
    own
}

/// By a number up to 7, also one that is added to 3.
fn size_of_font(value: &str) -> Option<f64> {
    let value = value.trim_start();
    let digits = value.trim_start_matches(['+', '-']);
    let end = digits.find(|it: char| !it.is_ascii_digit());
    let number: i64 = digits.get(..end.unwrap_or(digits.len()))?.parse().ok()?;
    let number = match value.chars().next() {
        Some('+') => number.saturating_add(3),
        Some('-') => 3 - number,
        _ => number,
    };
    Some(match number {
        ..=1 => 10.0,
        2 => 13.0,
        3 => 16.0,
        4 => 18.0,
        5 => 24.0,
        6 => 32.0,
        _ => 48.0,
    })
}

fn frame(tag: &Tag) -> Frame {
    let attribute = |name| tag.value(name).map_or(Size::Auto, size_of_attribute);
    let has_class = |all: &[&str]| all.iter().any(|it| tag.has_class(it));
    let (width, height) = match tag.name {
        "img" | "video" => {
            // A part of a height means nothing, as nothing around it has one that is known.
            let is_part = tag.value("height").is_some_and(|it| it.contains('%'));
            let height = if is_part {
                Size::Auto
            } else {
                attribute("height")
            };
            (attribute("width"), height)
        }
        "marquee" => (attribute("width"), Size::Auto),
        _ => (Size::Auto, Size::Auto),
    };
    let kind = match tag.name {
        "slot" => Kind::Content,
        "img" | "video" | "audio" => Kind::Picture,
        // What is in these is beside one another.
        _ if has_class(&["callout-title", "file-embed-title", "embed-title"]) => Kind::Other,
        // By the styles of the page, also if a note has such a class.
        _ if has_class(&["callout-icon", "callout-fold", "svg-icon"]) => Kind::Row,
        _ if has_class(&["markdown-embed", "math-block"]) => Kind::Block,
        "address" | "article" | "aside" | "blockquote" | "center" | "dd" | "details" | "dir"
        | "div" | "dl" | "dt" | "figcaption" | "figure" | "footer" | "h1" | "h2" | "h3" | "h4"
        | "h5" | "h6" | "header" | "hgroup" | "li" | "main" | "menu" | "nav" | "ol" | "p"
        | "pre" | "section" | "summary" | "ul" => Kind::Block,
        "a" | "abbr" | "acronym" | "b" | "bdi" | "bdo" | "big" | "cite" | "code" | "del"
        | "dfn" | "em" | "font" | "i" | "ins" | "kbd" | "label" | "mark" | "output" | "q" | "s"
        | "samp" | "small" | "span" | "strike" | "strong" | "sub" | "sup" | "time" | "tt" | "u"
        | "var" => Kind::Inline,
        _ => Kind::Other,
    };
    let is_source = tag.name == "pre" || has_class(&["math-block"]);
    // By the styles of the page, and the same on both sides. Others only have less than that, or it is not known.
    let padding = match tag.name {
        _ if is_source => "1em",
        _ if has_class(&["callout"]) => "16px",
        "blockquote" => "1em",
        "td" | "th" => "12px",
        _ => "0",
    };
    Frame {
        kind,
        width,
        height,
        is_cutting: is_source || matches!(tag.name, "marquee" | "select" | "textarea"),
        padding,
        is_table: tag.name == "table",
        // The other one is a `pre`, but that goes by what is in it.
        is_boxed: tag.name == "table",
        has_box_inside: tag.name == "details",
    }
}

/// How the element is in a copy, where only the browser says something for it. What the page has besides is in the style of the copy.
pub(super) fn own_look_in_copy(tag: &Tag, own: &Own) -> Own {
    // These are attributes, and the copy has them too.
    let is_font = tag.name == "font";
    Own {
        has_colour: if is_font {
            own.has_colour
        } else {
            own.has_colour_of_browser
        },
        size: if is_font {
            own.size
        } else {
            own.size_of_browser
        },
        has_colour_of_browser: own.has_colour_of_browser,
        size_of_browser: own.size_of_browser,
        has_background: tag.name == "mark" || tag.value("bgcolor").is_some(),
        frame: own.frame,
        ..Own::default()
    }
}
