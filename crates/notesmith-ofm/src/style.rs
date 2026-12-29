//! What the `style` of an element in a note may have: properties for text, colour, size and space, by what the
//! maintainer decided on 2026-12-26 (`plans/ofm-parser-design.md`, "HTML in notes").
//!
//! Nothing can lay an element over others, move it out of the note or load something. So all is refused that is not
//! known, and no value has a character that means more than it says: no `\` or comment, and no `;` in quotes.

/// Besides these, what [`is_of_box`] says, and [`HEIGHTS`].
const NAMES: [&str; 63] = [
    "accent-color",
    "background",
    "background-color",
    "border-collapse",
    "border-radius",
    "border-spacing",
    "color",
    "column-gap",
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
    "max-inline-size",
    "max-width",
    "min-block-size",
    "min-height",
    "min-inline-size",
    "min-width",
    "opacity",
    "overflow-wrap",
    "row-gap",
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

/// Colours, and nothing that could stand for something else, such as `var()` or `attr()`.
const FUNCTIONS: [&str; 9] = [
    "rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch",
];

/// The most of each unit. More would move the rest of the note out of sight.
const UNITS: [(&str, f64); 15] = [
    ("", 1000.0),
    // Of a size or a space. Of the size of text it is as much as in `em`, and elsewhere it is no size.
    ("%", 100.0),
    ("px", 1000.0),
    ("pt", 750.0),
    ("pc", 62.0),
    ("em", 60.0),
    ("rem", 60.0),
    ("ex", 120.0),
    ("ch", 120.0),
    ("lh", 40.0),
    ("cm", 26.0),
    ("mm", 260.0),
    ("q", 1040.0),
    ("in", 10.0),
    ("deg", 360.0),
];

/// Only the declarations that are allowed. If all are, the style as it stands. `has_height` is for an element whose
/// content cannot run out of it, such as an image: only that can say how high it is.
pub(crate) fn allowed(style: &str, has_height: bool) -> impl Iterator<Item = &str> {
    let is_allowed = move |it: &str| is_allowed(it, has_height);
    let all = Some(style).filter(|it| it.split(';').all(is_allowed));
    let some = style.split(';').filter(|it| !is_blank(it));
    let some = some
        .filter(move |it| is_allowed(it))
        .map(|it| it.trim_matches(is_space));
    let count = if all.is_some() { 0 } else { usize::MAX };
    all.into_iter().chain(some.take(count))
}

fn is_space(character: char) -> bool {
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
    (is_height || is_of_box(name) || is_one_of(&NAMES, name)) && is_value(name, value)
}

fn is_one_of(names: &[&str], name: &str) -> bool {
    names.iter().any(|it| it.eq_ignore_ascii_case(name))
}

/// What is behind `start`, in any case.
fn behind<'n>(name: &'n str, start: &str) -> Option<&'n str> {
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

/// Words, numbers, colours, and texts in quotes for the name of a font.
fn is_value(name: &str, value: &str) -> bool {
    let is_it = |it: &str| it.eq_ignore_ascii_case(name);
    let mut rest = value;
    let mut depth = 0;
    // No unit is needed for the first to be something.
    let mut has_any = false;
    let is_font = is_it("font") || is_it("font-family");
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
            ',' => (1, true),
            '/' => {
                is_line |= depth == 0 && is_it("font");
                (1, true)
            }
            '!' => (1, true),
            ')' if depth > 0 => {
                depth -= 1;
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
                (length + 2, is_ended && is_font)
            }
            // The name of a font without quotes.
            _ if is_font && depth == 0 && is_letter(first) && !first.is_ascii_alphabetic() => {
                let is_part = |it: char| is_word(it) || is_letter(it);
                (rest.len() - rest.trim_start_matches(is_part).len(), true)
            }
            // Such as in `lab(50% -20 30)`.
            '-' | '+' if depth > 0 => (1, true),
            _ if first.is_ascii_alphabetic() => {
                let is_word = |it: char| is_word(it) || is_font && is_letter(it);
                let length = rest.len() - rest.trim_start_matches(is_word).len();
                let (word, after) = rest.split_at_checked(length).unwrap_or_default();
                if after.starts_with('(') {
                    depth += 1;
                    (
                        length + 1,
                        FUNCTIONS.iter().any(|it| it.eq_ignore_ascii_case(word)),
                    )
                } else {
                    (length, true)
                }
            }
            _ => {
                let number = |it: char| it.is_ascii_digit() || it == '.';
                let length = rest.len() - rest.trim_start_matches(number).len();
                let (digits, after) = rest.split_at_checked(length).unwrap_or_default();
                let is_unit = |it: char| it.is_ascii_alphabetic() || it == '%';
                let unit = after.len() - after.trim_start_matches(is_unit).len();
                let unit = after.get(..unit).unwrap_or_default();
                let is_known = digits
                    .parse()
                    .is_ok_and(|it| depth > 0 || is_size(name, it, unit, is_line));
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
        // By the size of the text, and else no lower than small text is.
        return if is_unit("") || is_unit("em") || is_unit("lh") {
            (1.0..=10.0).contains(&number)
        } else if is_unit("%") {
            (100.0..=1000.0).contains(&number)
        } else {
            most.is_some_and(|(_, most)| (most / 100.0..=*most).contains(&number))
        };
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
        let is_no_size = ["opacity", "font-stretch", "border-radius", "background"];
        let most = if is_it("font") || is_it("font-size") {
            6000.0
        } else if is_one_of(&is_no_size, name) || is_corner(name) {
            1000.0
        } else {
            100.0
        };
        return number <= most;
    }
    // It is beside its text, and over other text there.
    let part = if is_it("text-shadow") { 50.0 } else { 1.0 };
    most.is_some_and(|(_, most)| number <= most / part)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(style: &str, expected: &str) {
        let found: Vec<_> = allowed(style, false).collect();
        assert_eq!(found.join("; "), expected, "{style:?}");
    }

    #[test]
    fn text_colour_size_and_space_stay() {
        for style in [
            "",
            ";",
            "color: red",
            "color:red;",
            " COLOR : #F00 !important ; background-color:rgb(1 2 3 / 50%)",
            "background: hsla(120deg, 50%, 50%, .5)",
            "font-family: 'Fira Code', \"a b\", serif",
            "font: bold 12px serif",
            "margin: 0 auto 1.5em; padding-left:20px",
            "MARGIN-Top: 1px",
            "border: 1px solid #ccc; border-radius: 4px",
            "text-decoration: underline wavy #f00",
            "line-height: 1.5; line-height: normal",
            "width: 50%; max-width: 1000px",
            "vertical-align: middle",
            "min-height: 100%; min-block-size: 0; Inline-Size: 2em; max-inline-size: 60em",
            "margin-inline: 1px auto; padding-block-start: 2lh; MARGIN-Inline-End: 1040Q; gap: 1px 2px; row-gap: 40lh",
            "border-top-left-radius: 5px / 10px; border-start-end-radius: 1000%; border-inline-start-color: red",
            "border-width: 1px; border-top: 0; border-left-style: solid; border-block: 1px solid",
            "text-shadow: 0 0 2px red, 1px 20px .4pc rgb(0 0 0 / 50%)",
            "text-decoration-color: red; text-decoration-line: underline; text-decoration-thickness: from-font",
            "text-underline-offset: auto; direction: rtl; unicode-bidi: isolate; font-variant-caps: small-caps",
            "overflow-wrap: anywhere; word-wrap: break-word; hyphens: auto; accent-color: red; font-stretch: 200%",
            "font-size: 6000%; font: 6000%/1000% a; opacity: 150%; width: 100%; text-indent: 100%",
            "line-height: 1lh; line-height: 10LH; line-height: 11q",
            "line-height: 150%; line-height: 1.5em; line-height: 24px; line-height: 18PT; line-height: 1rem",
            "font: 12px/1.5 serif; font: 12px / 150% serif; font: 1em/normal a; font: 12px/1000px a",
            "border-radius: 5px / 10px",
            "font-family: 'Café', \"a: b\", 'a\"b', \"a's\", '\u{65b0}\u{5b8b}\u{4f53}'",
            "font-family: 'url(a) /* {} </p> <!--'",
            "font-family: Café, \u{65b0}\u{5b8b}, Fira_Code, _a",
            "color: lab(50% -20 30 / .5); color: hsl(-20deg 50% 50%)",
        ] {
            check(style, style);
        }
    }

    #[test]
    fn heights_are_for_what_nothing_runs_out_of() {
        for name in HEIGHTS {
            for value in ["0", "2em", "1000px", "100%"] {
                let style = format!("{name}: {value}");
                assert!(allowed(&style, true).eq([style.as_str()]));
                check(&style, "");
            }
            for value in ["-1px", "1001px", "101%", "41lh"] {
                assert_eq!(allowed(&format!("{name}: {value}"), true).count(), 0);
            }
        }
    }

    #[test]
    fn all_else_goes() {
        for style in [
            "position: fixed",
            "position:absolute",
            "z-index: 9",
            "inset: 0",
            "top: 0",
            "transform: none",
            "float: left",
            "display: none",
            "content: 'a'",
            "animation: a 1s",
            "transition: all",
            "filter: none",
            "clip-path: none",
            "outline: 9px solid",
            "box-shadow: 0 0 9px red",
            "cursor: none",
            "all: unset",
            "min-height: 101%",
            "width: 101%",
            "margin: 101%",
            "padding-inline: 0 101%",
            "gap: 101%",
            "text-indent: 101%",
            "font-size: 6001%",
            "font: 6001% a",
            "border-top-left-radius: 1001%",
            "margin-block: -1px",
            "margin-inline-start: 1001px",
            "padding: 41lh",
            "padding: 1041q",
            "border-top-middle-radius: 1px",
            "border-left-radius: 1px",
            "border-top-image: none",
            "border-topcolor: red",
            "text-shadow: 21px 0 red",
            "text-shadow: 0 0 2em red",
            "text-shadow: -1px 0 red",
            "text-decoration-thickness: 9px",
            "text-underline-offset: 9px",
            "line-height: .9lh",
            "line-height: 11lh",
            "line-height: 9q",
            "aspect-ratio: 1 / 1000",
            "zoom: 9",
            "font-size-adjust: 9",
            "--a: 1",
            "color: var(--a)",
            "color: attr(b)",
            "width: calc(1px + 2px)",
            "width: min(1px, 2px)",
            "width: env(a)",
            "background: url(https://example.com/a)",
            "background: url('a')",
            "background: URL(a)",
            "background: image-set('a' 1x)",
            "background: linear-gradient(red, blue)",
            "background: u\\72l(a)",
            "background-image: none",
            "border-image: none",
            "list-style: none",
            "width: expression(alert(1))",
            "behavior: none",
            "-moz-binding: none",
            "margin: -1px",
            "margin: 0 -1px",
            "margin: +1px",
            "margin: 1e9px",
            "margin: 1001px",
            "margin: 1vw",
            "margin: .px",
            "margin-: 1px",
            "letter-spacing: -1em",
            "text-indent: -999px",
            "line-height: 0",
            "line-height: .9",
            "line-height: 90%",
            "line-height: 1001%",
            "line-height: .9em",
            "line-height: 11em",
            "line-height: 1px",
            "line-height: 1001px",
            "line-height: 61rem",
            "line-height: 11",
            "line-height: 2vh",
            "line-height: -2em",
            "font: 12px/0 serif",
            "font: 12px/1px serif",
            "font: 12px/1001px serif",
            "font: 12px/11 serif",
            "font: 12px/-1 serif",
            "font: 1001px/1 serif",
            "font: 12px/**/ serif",
            "font: 12px//* a */1 serif",
            "font-family: url(a)",
            "font-family: é(a)",
            "font-family: aé(a)",
            "font-family: 'a\nb'",
            "font-family: 'a\0'",
            "color: é",
            "color: a_b",
            "margin: 1px / -1px",
            "font-size: 1001px",
            "vertical-align: 9px",
            "text-decoration: underline 9px",
            "color: \"red\"",
            "font-family: 'a",
            "font-family: 'a\\'",
            "font-family: \"a'",
            "color: red}",
            "color: {red",
            "color: rgb(1",
            "color: rgb(1))",
            "color: (1)",
            "color: [a]",
            "color: @a",
            "color: <",
            "color: a:b",
            "color: \0",
            "color: \u{212a}",
            "color/**/: red",
            "color: re/**/d",
            "color:",
            "color",
            "c\\6flor: red",
        ] {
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
        check(
            "color: red /* ; position: fixed */; color: blue",
            "color: blue",
        );
        check("a{color: red; position: fixed; color: blue", "color: blue");
        check("color: red\u{a0}; width: 1px", "width: 1px");
    }
}
