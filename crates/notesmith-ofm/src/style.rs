//! What the `style` of an element in a note may have: properties for text, colour, size and space, by what the
//! maintainer decided on 2026-12-26 (`plans/ofm-parser-design.md`, "HTML in notes").
//!
//! Nothing can lay an element over others, move it out of the note or load something. So all is refused that is not
//! known, and no value has a character that means more than it says: no `\` or comment, and no `;` in quotes. A style that has
//! a `\` or a comment is read as a browser does and written without them first (`declarations.rs`). `note-page.ts` in the app
//! reads a style again by the same rules, and both have `styles.txt` for their tests.

use std::borrow::Cow;

use crate::declarations::Declarations;

/// Besides these, what [`is_of_box`] says, and [`HEIGHTS`].
const NAMES: [&str; 73] = [
    "accent-color",
    "background",
    "background-color",
    "background-image",
    "border-collapse",
    "border-radius",
    "border-spacing",
    "box-sizing",
    "color",
    "column-count",
    "column-gap",
    "columns",
    "direction",
    "font",
    "font-family",
    "font-kerning",
    "font-size",
    "font-stretch",
    "font-style",
    "font-variant",
    "font-variant-alternates",
    "font-variant-caps",
    "font-variant-east-asian",
    "font-variant-ligatures",
    "font-variant-numeric",
    "font-variant-position",
    "font-weight",
    "gap",
    "hyphens",
    "inline-size",
    "letter-spacing",
    "line-break",
    "line-height",
    "list-style",
    "list-style-image",
    "list-style-position",
    "list-style-type",
    "max-inline-size",
    "max-width",
    "min-block-size",
    "min-height",
    "min-inline-size",
    "min-width",
    "object-fit",
    "opacity",
    "overflow-wrap",
    "row-gap",
    "tab-size",
    "text-align",
    "text-align-last",
    "text-decoration",
    "text-decoration-color",
    "text-decoration-line",
    "text-decoration-skip-ink",
    "text-decoration-style",
    "text-decoration-thickness",
    "text-indent",
    "text-justify",
    "text-shadow",
    "text-transform",
    "text-underline-offset",
    "text-underline-position",
    "text-wrap",
    "text-wrap-mode",
    "text-wrap-style",
    "unicode-bidi",
    "vertical-align",
    "white-space",
    "white-space-collapse",
    "width",
    "word-break",
    "word-spacing",
    "word-wrap",
];

/// With these the content can run out of an element, and be over an embedded note and its title.
const HEIGHTS: [&str; 4] = ["block-size", "height", "max-block-size", "max-height"];

/// What `border`, `margin` and `padding` can have after them.
const SIDES: [&str; 11] = [
    "",
    "-top",
    "-right",
    "-bottom",
    "-left",
    "-block",
    "-block-start",
    "-block-end",
    "-inline",
    "-inline-start",
    "-inline-end",
];
/// And `border` after a side.
const OF_BORDER: [&str; 4] = ["", "-color", "-style", "-width"];
/// Of `border-…-radius`.
const CORNERS: [&str; 8] = [
    "top-left",
    "top-right",
    "bottom-left",
    "bottom-right",
    "start-start",
    "start-end",
    "end-start",
    "end-end",
];

/// Colours, and nothing that could stand for something else, such as `var()` or `attr()`, or that has an address.
const FUNCTIONS: [&str; 14] = [
    "rgb",
    "rgba",
    "hsl",
    "hsla",
    "hwb",
    "lab",
    "lch",
    "oklab",
    "oklch",
    "color",
    "color-mix",
    "contrast-color",
    "device-cmyk",
    "light-dark",
];
/// Colours that run into one another, only for a background. These have lengths too.
const GRADIENTS: [&str; 6] = [
    "linear-gradient",
    "radial-gradient",
    "conic-gradient",
    "repeating-linear-gradient",
    "repeating-radial-gradient",
    "repeating-conic-gradient",
];
/// In one declaration. They lie over one another, and each is painted: with forty, WebKit takes half a minute.
const MOST_GRADIENTS: usize = 4;
/// Of a text. All of its letters are painted once more for each: with a hundred, WebKit takes half a minute.
const MOST_SHADOWS: usize = 4;
/// Of a text in place of the bullets of a list. Each item has it again: with 1,500 letters, WebKit takes half a minute for 10,000 items.
const LONGEST_MARKER: usize = 20;
/// Of an angle in a colour or a gradient. It goes round, so it has no limit.
const ANGLES: [&str; 4] = ["deg", "grad", "rad", "turn"];

/// What can have a gradient.
const BACKGROUNDS: [&str; 2] = ["background", "background-image"];

/// How an image fills its place, for `object-fit`.
const FITS: [&str; 5] = ["fill", "contain", "cover", "none", "scale-down"];

/// The most of each unit. More would move the rest of the note out of sight.
const UNITS: [(&str, f64); 14] = [
    ("", 1000.0),
    ("px", 1000.0),
    ("pt", 750.0),
    ("pc", 62.0),
    ("em", 60.0),
    ("rem", 60.0),
    ("ex", 120.0),
    ("ch", 120.0),
    // A line can be 10 `em` high.
    ("lh", 6.0),
    ("cm", 26.0),
    ("mm", 260.0),
    ("q", 1040.0),
    ("in", 10.0),
    ("deg", 360.0),
];

/// Only the declarations that are allowed. If all are and none was written anew, the style as it stands. `has_height` is for an
/// element whose content cannot run out of it, such as an image: only that can say how high it is.
pub(crate) fn allowed(style: &str, has_height: bool) -> impl Iterator<Item = Cow<'_, str>> {
    let is_allowed = |it: &str| is_allowed(it, has_height);
    let mut parts: Vec<_> = if style.contains('\\') || style.contains("/*") {
        Declarations::new(style).collect()
    } else {
        let parts = style.split(';');
        parts.map(|it| Some(Cow::Borrowed(it))).collect()
    };
    if parts
        .iter()
        .all(|it| matches!(it, Some(Cow::Borrowed(it)) if is_allowed(it)))
    {
        parts = vec![Some(Cow::Borrowed(style))];
    } else {
        parts.retain(|it| {
            it.as_ref()
                .is_some_and(|it| !is_blank(it) && is_allowed(it))
        });
        for part in parts.iter_mut().flatten() {
            *part = match part {
                Cow::Borrowed(it) => Cow::Borrowed(it.trim_matches(is_space)),
                Cow::Owned(it) => Cow::Owned(it.trim_matches(is_space).to_owned()),
            };
        }
    }
    parts.into_iter().flatten()
}

pub(crate) fn is_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

fn is_blank(text: &str) -> bool {
    text.chars().all(is_space)
}

fn is_allowed(declaration: &str, has_height: bool) -> bool {
    let Some((name, value)) = declaration.split_once(':') else {
        return is_blank(declaration);
    };
    let name = name.trim_matches(is_space);
    let is_height = has_height && is_one_of(&HEIGHTS, name);
    if is_one_of(&["columns", "column-count"], name) {
        return is_columns(name, value);
    }
    if name.eq_ignore_ascii_case("object-fit") {
        return without_important(value).is_some_and(|it| is_one_of(&FITS, it));
    }
    (is_height || is_of_box(name) || is_one_of(&NAMES, name)) && is_value(name, value)
}

fn is_one_of(names: &[&str], name: &str) -> bool {
    names.iter().any(|it| it.eq_ignore_ascii_case(name))
}

/// What is behind `start`, in any case.
pub(crate) fn behind<'n>(name: &'n str, start: &str) -> Option<&'n str> {
    let (before, after) = name.split_at_checked(start.len())?;
    before.eq_ignore_ascii_case(start).then_some(after)
}

/// A part of `margin`, `padding` or `border`.
fn is_of_box(name: &str) -> bool {
    let space = behind(name, "margin").or_else(|| behind(name, "padding"));
    if let Some(side) = space {
        return is_one_of(&SIDES, side);
    }
    let Some(rest) = behind(name, "border") else {
        return false;
    };
    let mut sides = SIDES.iter().filter_map(|it| behind(rest, it));
    is_corner(name) || sides.any(|it| is_one_of(&OF_BORDER, it))
}

fn is_corner(name: &str) -> bool {
    let corner = behind(name, "border-").and_then(|name| {
        let mut corners = CORNERS.iter().filter_map(|it| behind(name, it));
        corners.find(|it| it.eq_ignore_ascii_case("-radius"))
    });
    corner.is_some()
}

/// A value without the `!important` behind it, if there is no other `!`.
fn without_important(value: &str) -> Option<&str> {
    let (value, after) = value.split_once('!').unwrap_or((value, "important"));
    let is_it = after
        .trim_matches(is_space)
        .eq_ignore_ascii_case("important");
    is_it.then_some(value.trim_matches(is_space))
}

/// How many columns, as a plain number, and for `columns` also how wide they are at least.
fn is_columns(name: &str, value: &str) -> bool {
    let Some(value) = without_important(value) else {
        return false;
    };
    let mut counts = 0;
    let mut widths = 0;
    for part in value.split(is_space).filter(|it| !it.is_empty()) {
        let digits = part.strip_prefix('+').unwrap_or(part);
        if is_one_of(&["1", "2", "3", "4"], digits.trim_start_matches('0')) {
            counts += 1;
        } else if name.eq_ignore_ascii_case("columns") && is_width(part) {
            widths += 1;
        } else {
            return false;
        }
    }
    counts == 1 && widths <= 1
}

/// One number with a unit.
fn is_width(part: &str) -> bool {
    let is_part = |it: char| it.is_ascii_alphanumeric() || "+-.".contains(it);
    part.chars().all(is_part)
        && !part.starts_with(|it: char| it.is_ascii_alphabetic())
        && part.ends_with(|it: char| it.is_ascii_alphabetic())
        && is_value("width", part)
}

/// Words, numbers, colours, and texts in quotes for the name of a font.
fn is_value(name: &str, value: &str) -> bool {
    let is_it = |it: &str| it.eq_ignore_ascii_case(name);
    let mut rest = value;
    let mut depth = 0;
    // No unit is needed for the first to be something.
    let mut has_any = false;
    let is_font = is_it("font") || is_it("font-family");
    // A list can have a text in place of its bullets.
    let has_text = is_font || is_it("list-style") || is_it("list-style-type");
    // WebKit then takes up to seventy times as long to break a paragraph into lines.
    let is_slow = is_it("text-wrap") || is_it("text-wrap-style");
    let is_background = is_one_of(&BACKGROUNDS, name);
    let is_shadow = is_it("text-shadow");
    let mut shadows = 1;
    // Directly in one, and not in a colour there.
    let mut is_in_gradient = false;
    let mut gradients = 0;
    // In `font`, what is behind the `/` is the height of a line.
    let mut is_line = is_it("line-height");
    loop {
        rest = rest.trim_start_matches(is_space);
        let Some(first) = rest.chars().next() else {
            break;
        };
        has_any = true;
        let is_word = |it: char| it.is_ascii_alphanumeric() || it == '-';
        let (length, is_known) = match first {
            ',' => {
                shadows += usize::from(is_shadow && depth == 0);
                (1, shadows <= MOST_SHADOWS)
            }
            '/' => {
                is_line |= depth == 0 && is_it("font");
                (1, true)
            }
            '!' => (1, true),
            ')' if depth > 0 => {
                depth -= 1;
                is_in_gradient &= depth > 0;
                (1, true)
            }
            '#' => {
                let digits = rest.get(1..).unwrap_or_default();
                let length = digits.len() - digits.trim_start_matches(is_word).len();
                (
                    1 + length,
                    digits.bytes().take(length).all(|it| it.is_ascii_hexdigit()),
                )
            }
            '"' | '\'' => {
                let text = rest.get(1..).unwrap_or_default();
                // A browser ends the text at a line ending, and reads on behind it.
                let is_part = |it: char| it != first && it != '\\' && !it.is_control();
                let length = text.len() - text.trim_start_matches(is_part).len();
                let is_ended = text.get(length..).is_some_and(|it| it.starts_with(first));
                let is_short = || {
                    let marker = text.get(..length).unwrap_or_default();
                    marker.chars().count() <= LONGEST_MARKER
                };
                (length + 2, is_ended && has_text && (is_font || is_short()))
            }
            // Such as `-apple-system`.
            '-' if is_it("font-family") && depth == 0 => {
                let is_part = |it: char| is_word(it) || is_letter(it);
                let length = rest.len() - rest.trim_start_matches(is_part).len();
                let word = rest.get(..length).unwrap_or_default();
                let is_name = word.trim_start_matches('-').starts_with(is_letter);
                (length, is_name)
            }
            // The name of a font without quotes.
            _ if is_font && depth == 0 && is_letter(first) && !first.is_ascii_alphabetic() => {
                let is_part = |it: char| is_word(it) || is_letter(it);
                (rest.len() - rest.trim_start_matches(is_part).len(), true)
            }
            _ if first.is_ascii_alphabetic() => {
                let is_word = |it: char| is_word(it) || is_font && is_letter(it);
                let length = rest.len() - rest.trim_start_matches(is_word).len();
                let (word, after) = rest.split_at_checked(length).unwrap_or_default();
                if after.starts_with('(') {
                    let is_gradient = is_background && depth == 0 && is_one_of(&GRADIENTS, word);
                    is_in_gradient |= is_gradient;
                    gradients += usize::from(is_gradient);
                    depth += 1;
                    let is_known = is_gradient || is_one_of(&FUNCTIONS, word);
                    (length + 1, is_known && gradients <= MOST_GRADIENTS)
                } else {
                    (
                        length,
                        !(is_slow && is_one_of(&["balance", "pretty"], word)),
                    )
                }
            }
            _ => {
                let length = length_of_number(rest);
                let (digits, after) = rest.split_at_checked(length).unwrap_or_default();
                let is_unit = |it: char| it.is_ascii_alphabetic() || it == '%';
                let unit = after.len() - after.trim_start_matches(is_unit).len();
                let (unit, after) = after.split_at_checked(unit).unwrap_or_default();
                // For a browser that is in the unit too.
                let goes_on = |it: char| is_word(it) || is_letter(it);
                let is_known = !after.starts_with(goes_on)
                    && digits.parse().is_ok_and(|it| {
                        let is_length = depth == 0 || depth == 1 && is_in_gradient;
                        if depth > 0 && is_one_of(&ANGLES, unit) {
                            true
                        } else if is_length {
                            is_size(name, it, unit, is_line)
                        } else {
                            // Of a colour. A browser takes the most that there is for more.
                            matches!(unit, "" | "%")
                        }
                    });
                (length + unit.len(), is_known)
            }
        };
        if !is_known {
            return false;
        }
        rest = rest.get(length..).unwrap_or_default();
    }
    has_any && depth == 0
}

/// Of the number at the start, as a browser reads it, such as `1`, `.5`, `+1.5` and `1e3`. None has a `-`, but the power can.
pub(crate) fn length_of_number(text: &str) -> usize {
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        let rest = bytes.get(from..).unwrap_or_default();
        rest.iter().take_while(|it| it.is_ascii_digit()).count()
    };
    let start = usize::from(text.starts_with('+'));
    let mut end = start + digits(start);
    if bytes.get(end) == Some(&b'.') && digits(end + 1) > 0 {
        end += 1 + digits(end + 1);
    }
    if end == start {
        return 0;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let power = digits(end + 1 + sign);
        end += if power > 0 { 1 + sign + power } else { 0 };
    }
    end
}

/// What a word can have besides letters of ASCII, digits and `-`.
fn is_letter(character: char) -> bool {
    character == '_' || character.is_alphabetic()
}

/// In lines that are lower than their text, and with text that is moved up or down, it is over other lines.
fn is_size(name: &str, number: f64, unit: &str, is_line: bool) -> bool {
    let is_it = |it: &str| it.eq_ignore_ascii_case(name);
    let is_unit = |it: &str| it.eq_ignore_ascii_case(unit);
    let most = UNITS.iter().find(|(it, _)| is_unit(it));
    if is_line {
        // With a unit or a `%`, what is inside has the same height, however large its text is.
        return is_unit("") && (1.0..=10.0).contains(&number);
    }
    // The line of an underline can be as thick as this says or as far away, and is over what is around it.
    let is_moved = [
        "vertical-align",
        "text-decoration",
        "text-decoration-thickness",
        "text-underline-offset",
    ];
    if is_one_of(&is_moved, name) {
        return false;
    }
    if is_unit("%") {
        // Of the size of text it is as much as in `em`, and elsewhere it is no size.
        let is_no_size = ["opacity", "font-stretch", "border-radius"];
        let most = if is_it("font") || is_it("font-size") {
            6000.0
        } else if is_one_of(&is_no_size, name) || is_one_of(&BACKGROUNDS, name) || is_corner(name) {
            1000.0
        } else {
            100.0
        };
        return number <= most;
    }
    // It is beside its text, and over other text there. In a unit of large text it would be far away, also from small text inside.
    let is_shadow = is_it("text-shadow");
    if is_shadow && is_one_of(&["em", "ex", "ch", "lh"], unit) {
        return false;
    }
    let part = if is_shadow { 50.0 } else { 1.0 };
    most.is_some_and(|(_, most)| number <= most / part)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(style: &str, expected: &str) {
        let found: Vec<_> = allowed(style, false).collect();
        assert_eq!(found.join("; "), expected, "{style:?}");
    }

    /// The app has the same list for its cleaner, in `note-page.test.ts`.
    fn listed(start: &str) -> impl Iterator<Item = &str> {
        let lines = include_str!("styles.txt").lines();
        lines.filter_map(move |it| it.strip_prefix(start))
    }

    #[test]
    fn text_colour_size_and_space_stay() {
        for style in ["", ";"].into_iter().chain(listed("= ")) {
            check(style, style);
        }
    }

    #[test]
    fn heights_are_for_what_nothing_runs_out_of() {
        for style in listed("^ ") {
            assert!(allowed(style, true).eq([style]), "{style}");
            check(style, "");
        }
        for style in listed("- ") {
            assert_eq!(allowed(style, true).count(), 0, "{style}");
        }
    }

    #[test]
    fn all_else_goes() {
        let others = [
            "font-family: 'a\nb'",
            "font-family: 'a\0'",
            "color: \0",
            "color: \u{212a}",
            "list-style-type: 'a\nb'",
        ];
        for style in others.into_iter().chain(listed("- ")) {
            check(style, "");
            check(&format!("color: red; {style}"), "color: red");
            check(&format!("{style}; color: red"), "color: red");
        }
    }

    #[test]
    fn what_a_browser_would_read_otherwise() {
        // The `;` is in the text for a browser, which reads no other declaration.
        check("font-family: 'a; position: fixed; color: red'", "");
        check("font-family: 'a;color:red;b'", "color:red");
        check("a{color: red; position: fixed; color: blue", "color: blue");
        check("color: red\u{a0}; width: 1px", "width: 1px");
    }

    #[test]
    fn comments_and_escapes_are_read_as_a_browser_does() {
        let mut count = 0;
        for line in listed("~ ") {
            let (style, written) = line.split_once(" => ").expect("both are there");
            check(style, written);
            let has_any = |it: &str| allowed(it, false).any(|it| !it.is_empty());
            assert_eq!(has_any(written), !written.is_empty(), "{style}");
            count += 1;
        }
        assert!(count > 50);
        for (style, written) in [
            // A line ending behind a `\` is nothing in a text, and broken without it.
            (
                "font-family: 'a\\\nb\\\r\nc\\\u{c}d\\\re'",
                "font-family: 'abcde'",
            ),
            ("font-family: 'a\\\n\nb'; color: red", ""),
            (
                "font-family: 'a\n; color: red /**/; b'; width: 1px",
                "color: red",
            ),
            ("font-family: 'a\nb /**/; color: red", "color: red"),
            ("color: r\\\ned; width: 1px", "width: 1px"),
            ("col\\6f\r\nr: red", "color: red"),
            ("col\\6f\u{c}r: red", "color: red"),
            ("col\\6f\n\nr: red", ""),
            (
                "background: url(a\\\n;color: red) ; width: 1px",
                "width: 1px",
            ),
            ("color: r\\\u{e9}d", ""),
            ("font-family: 'a\\", ""),
            ("color: red;\\", "color: red"),
            // No other declaration changes.
            (
                "color:red ;\n\\77idth:  1px; margin:0",
                "color:red; width:  1px; margin:0",
            ),
        ] {
            check(style, written);
        }
        // Nothing is written anew, so it stands as it is.
        check(
            "color:red;font-family:'/*' ;",
            "color:red;font-family:'/*' ;",
        );
        assert!(allowed("h\\65ight: 1px", true).eq(["height: 1px"]));
        check("h\\65ight: 1px", "");
    }

    /// Whatever is written has no `\` and no comment, and is the same when it is read again.
    #[test]
    fn what_is_written_is_read_the_same_again() {
        let parts = [
            "\\",
            "/*",
            "*/",
            "'",
            "\"",
            ";",
            ":",
            "(",
            ")",
            "[",
            "{",
            "}",
            "\n",
            " ",
            "a",
            "65 ",
            "3",
            "1",
            "e",
            "+",
            "-",
            ".",
            "#",
            "@",
            "!",
            ",",
            "/",
            "url",
            "u\\72l",
            "rgb",
            "color",
            "width",
            "font-family",
            "position",
            "px",
            "red",
            "é",
            "\\3b ",
            "\\27 ",
            "\\5c ",
            "\\0",
            "color: red",
            "font-family: 'a'",
            "width: 1px",
        ];
        let mut state = 1_u64;
        let mut some = 0;
        for _ in 0..200_000 {
            let mut style = String::new();
            for _ in 0..12 {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let at = usize::try_from(state >> 33).unwrap_or_default() % parts.len();
                style.push_str(parts.get(at).copied().unwrap_or_default());
            }
            let written = allowed(&style, false).collect::<Vec<_>>().join("; ");
            assert!(!written.contains('\\'), "{style:?} {written:?}");
            some += usize::from(style.contains('\\') && !written.is_empty());
            check(&written, &written);
            let again = Declarations::new(&written).all(|it| matches!(it, Some(Cow::Borrowed(_))));
            assert!(
                again || !style.contains('\\') && !style.contains("/*"),
                "{style:?} {written:?}"
            );
        }
        assert!(some > 1000, "{some}");
    }

    #[test]
    fn long_styles_take_no_longer_than_they_are() {
        for part in [
            "/*",
            "/**/",
            "\\",
            "\\6",
            "\\\n",
            "(",
            "url(",
            "'",
            "'\\",
            "a\\61",
            "1\\65",
            "[;",
            "a:\\62;",
            "color:/**/red;",
        ] {
            let start = std::time::Instant::now();
            allowed(&part.repeat(1_000_000 / part.len()), false).for_each(drop);
            assert!(start.elapsed().as_secs() < 5, "{part}");
        }
    }
}
