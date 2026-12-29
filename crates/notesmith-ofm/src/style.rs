//! What the `style` of an element in a note may have: properties for text, colour, size and space, by what the
//! maintainer decided on 2026-12-26 (`plans/ofm-parser-design.md`, "HTML in notes").
//!
//! Nothing can lay an element over others, move it out of the note or load something. So all is refused that is not
//! known, and no value has a character that means more than it says: no `\` or comment, and no `;` in quotes.

/// Besides these, `line-height`, `margin` and `padding` with their sides, and `height` for some elements.
const NAMES: [&str; 46] = [
    "background",
    "background-color",
    "border",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-style",
    "border-top-width",
    "border-width",
    "color",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "letter-spacing",
    "max-width",
    "min-height",
    "min-width",
    "opacity",
    "text-align",
    "text-decoration",
    "text-indent",
    "text-transform",
    "vertical-align",
    "white-space",
    "width",
    "word-break",
    "word-spacing",
];

/// Colours, and nothing that could stand for something else, such as `var()` or `attr()`.
const FUNCTIONS: [&str; 9] = [
    "rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch",
];

/// The most of each unit. More would move the rest of the note out of sight.
const UNITS: [(&str, f64); 13] = [
    ("", 1000.0),
    ("%", 1000.0),
    ("px", 1000.0),
    ("pt", 750.0),
    ("pc", 62.0),
    ("em", 60.0),
    ("rem", 60.0),
    ("ex", 120.0),
    ("ch", 120.0),
    ("cm", 26.0),
    ("mm", 260.0),
    ("in", 10.0),
    ("deg", 360.0),
];

/// Only the declarations that are allowed. If all are, the style as it stands. `has_height` is for an element whose
/// content cannot run out of it, such as an image: only that can say how high it is.
pub(crate) fn allowed(style: &str, has_height: bool) -> impl Iterator<Item = &str> {
    let is_allowed = move |it: &&str| is_allowed(it, has_height);
    let all = Some(style).filter(|it| it.split(';').all(|it| is_allowed(&it)));
    let some = style.split(';').filter(|it| !is_blank(it));
    let some = some.filter(is_allowed).map(|it| it.trim_matches(is_space));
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
    let is_it = |it: &str| it.eq_ignore_ascii_case(name);
    let is_height = has_height && (is_it("height") || is_it("max-height"));
    let is_side = |start: &str| {
        let sides = ["", "-top", "-right", "-bottom", "-left"];
        let after = name
            .get(..start.len())
            .filter(|it| it.eq_ignore_ascii_case(start))
            .and_then(|_| name.get(start.len()..));
        after.is_some_and(|after| sides.iter().any(|it| it.eq_ignore_ascii_case(after)))
    };
    let is_space = is_side("margin") || is_side("padding");
    (is_height || is_space || is_it("line-height") || NAMES.iter().any(|it| is_it(it)))
        && is_value(name, value)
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
        return if is_unit("") || is_unit("em") {
            (1.0..=10.0).contains(&number)
        } else if is_unit("%") {
            (100.0..=1000.0).contains(&number)
        } else {
            most.is_some_and(|(_, most)| (most / 100.0..=*most).contains(&number))
        };
    }
    // The line of an underline can be as thick as this says, and is over what is around it.
    if is_it("vertical-align") || is_it("text-decoration") {
        return false;
    }
    most.is_some_and(|(_, most)| number <= *most)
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
        assert!(allowed("height: 2em", true).eq(["height: 2em"]));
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
            "text-shadow: 0 0 9px red",
            "cursor: none",
            "all: unset",
            "height: 0",
            "max-height: 0",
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
            "margin-inline: 1px",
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
