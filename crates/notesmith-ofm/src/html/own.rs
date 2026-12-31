//! How the page has an element before the note says anything, as far as [`Look`] needs it: by `note.css` of the app, and by what browsers do.

use super::copy::Tag;
use super::css::number;
use super::look::{Look, Own, Size};
use super::room::{Columns, Frame, Kind, Width};

/// `columns` is of a table.
pub(super) fn own_look(tag: &Tag, around: &Look, columns: Columns) -> Own {
    let has_class = |all: &[&str]| all.iter().any(|it| tag.has_class(it));
    let mut own = Own {
        frame: frame(tag, columns),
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
        "h1" => (Size::Of(2.0), Size::Fixed(37.6)),
        "h2" => (Size::Of(1.5), Size::Fixed(24.8)),
        "h3" => (Size::Of(1.17), Size::Fixed(19.2)),
        "h5" => both(Size::Of(0.83)),
        "h6" => both(Size::Of(0.67)),
        "small" | "sub" | "sup" => both(Size::Of(1.0 / 1.2)),
        "big" => both(Size::Of(1.2)),
        "rt" => both(Size::Of(0.5)),
        "button" | "select" | "textarea" => (Size::Fixed(13.0), Size::Around),
        "font" => {
            let size = tag.value("size").and_then(size_of_font);
            (Size::Around, size.map_or(Size::Around, Size::Fixed))
        }
        "code" => (Size::Around, Size::Of(0.9)),
        _ if has_class(&["math-inline", "math-block", "footnotes"]) => {
            (Size::Around, Size::Of(0.9))
        }
        _ => (Size::Around, Size::Around),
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

fn frame(tag: &Tag, columns: Columns) -> Frame {
    let across = |right, left| [0.0, right, 0.0, left];
    let block = Frame {
        kind: Kind::Block,
        ..Frame::default()
    };
    let has_class = |all: &[&str]| all.iter().any(|it| tag.has_class(it));
    let width = attribute(tag, "width");
    match tag.name {
        "slot" => Frame {
            kind: Kind::Content,
            ..block
        },
        "img" | "video" | "audio" => {
            let line = match tag.value("border").map(size_of_attribute) {
                Some(Width::Px(line)) if tag.name == "img" => line,
                _ => 0.0,
            };
            Frame {
                kind: Kind::Picture,
                width: if tag.name == "audio" {
                    Width::Auto
                } else {
                    width
                },
                height: match tag.name {
                    "audio" => Width::Auto,
                    _ => attribute(tag, "height"),
                },
                border: [line; 4],
                ..block
            }
        }
        "table" => Frame {
            kind: Kind::Table,
            width: not_zero(width),
            border: across(1.0, 1.0),
            columns,
            ..block
        },
        "thead" | "tbody" | "tfoot" | "tr" => Frame {
            kind: Kind::Rows,
            ..block
        },
        "col" | "colgroup" => Frame {
            kind: Kind::Rows,
            width,
            ..block
        },
        "td" | "th" => Frame {
            kind: Kind::Cell,
            width: not_zero(width),
            padding: across(12.0, 12.0),
            border: across(1.0, 1.0),
            ..block
        },
        "button" => Frame {
            kind: Kind::Loose,
            padding: across(6.0, 6.0),
            border: across(2.0, 2.0),
            ..block
        },
        "legend" => Frame {
            kind: Kind::Loose,
            padding: across(2.0, 2.0),
            ..block
        },
        "select" | "textarea" => Frame {
            kind: Kind::Control,
            cuts: true,
            ..block
        },
        "marquee" => Frame {
            kind: Kind::Moving,
            cuts: true,
            width,
            ..block
        },
        "pre" => Frame {
            padding_of_text: across(1.0, 1.0),
            border: across(1.0, 1.0),
            cuts: true,
            ..block
        },
        "ul" | "ol" => Frame {
            padding_of_text: across(0.0, 1.5),
            ..block
        },
        "menu" | "dir" => Frame {
            padding: across(0.0, 40.0),
            ..block
        },
        "dd" => Frame {
            margin: across(0.0, 40.0),
            ..block
        },
        "figure" => Frame {
            margin: across(40.0, 40.0),
            ..block
        },
        "blockquote" => Frame {
            padding_of_text: across(1.0, 1.0),
            border: across(0.0, 3.0),
            ..block
        },
        "fieldset" => Frame {
            margin: across(2.0, 2.0),
            padding_of_text: across(0.75, 0.75),
            border: across(2.0, 2.0),
            ..block
        },
        _ if tag.is_embedded_note() => Frame {
            padding_of_text: across(0.0, 1.0),
            border: across(0.0, 3.0),
            ..block
        },
        _ if has_class(&["callout"]) => Frame {
            padding: across(16.0, 16.0),
            border: across(1.0, 4.0),
            ..block
        },
        // Beside it is a picture of the page.
        _ if has_class(&["callout-title"]) => Frame {
            padding: across(0.0, 26.0),
            ..block
        },
        _ if has_class(&["math-block"]) => Frame {
            padding_of_text: across(1.0, 1.0),
            border: across(1.0, 1.0),
            cuts: true,
            ..block
        },
        "address" | "article" | "aside" | "caption" | "center" | "details" | "div" | "dl"
        | "dt" | "figcaption" | "footer" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header"
        | "hgroup" | "hr" | "li" | "main" | "nav" | "optgroup" | "option" | "p" | "section"
        | "summary" => block,
        _ => Frame::default(),
    }
}

/// For a table and its parts, such a one is nothing.
fn not_zero(width: Width) -> Width {
    match width {
        Width::Px(0.0) | Width::Part(0.0) => Width::Auto,
        width => width,
    }
}

fn attribute(tag: &Tag, name: &str) -> Width {
    tag.value(name).map_or(Width::Auto, size_of_attribute)
}

/// A number, and all behind it but a `%` means nothing.
fn size_of_attribute(value: &str) -> Width {
    let value = value.trim_start();
    let digits = value.trim_start_matches(|it: char| it.is_ascii_digit() || it == '.');
    let length = value.len() - digits.len();
    let size = value.get(..length).and_then(number);
    match size {
        Some((size, "")) if digits.starts_with('%') => Width::Part(size / 100.0),
        Some((size, "")) => Width::Px(size),
        _ => Width::Auto,
    }
}
