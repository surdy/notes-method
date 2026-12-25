//! Message dialogs of the system: the only place that opens one.
//!
//! What a dialog says can come from a page, a file or a server. So the text has to arrive as it
//! is, fit on the screen, and hide nothing. [`quoted`] and [`fit`] see to that.

/// Columns of a line. An unbroken line makes the dialog wider than the screen.
const MAX_COLUMNS: usize = 56;
/// What fits on a small screen. macOS shows the text in a narrow column and breaks lines again.
const MAX_ROWS: usize = if cfg!(target_os = "macos") { 16 } else { 24 };
/// At the end of a line that goes on in the next one without a space. [`quoted`] writes this
/// character out, so it never comes from the text.
const GOES_ON: char = '\u{21a9}';

const ALLOW: &str = "Allow";

/// Ask, and return whether the user allowed it. Blocks until there is an answer.
pub fn allows(text: &str) -> bool {
    let answer = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title("Notesmith")
        .set_description(description(text))
        .set_buttons(buttons())
        .show();
    is_allowed(&answer)
}

/// `text` as `set_description` needs it.
///
/// rfd 0.15 with GTK passes the description to `gtk_message_dialog_format_secondary_text` as the
/// format, so a `%` would show something else, or end the app. This holds for the description
/// only, not for the title and the buttons. The other backends (portal, macOS, Windows) take the
/// text as it is. rfd 0.18 has it corrected, and doubled signs would show there: see the tests.
fn description(text: &str) -> String {
    if cfg!(target_os = "linux") {
        text.replace('%', "%%")
    } else {
        text.to_string()
    }
}

/// The first button is the one that Return and Space press. A page chooses when the question
/// comes, and that can be in the middle of typing, so the first button must not allow anything.
/// Windows shows its own labels whatever they are here, so there the order has to stay.
fn buttons() -> rfd::MessageButtons {
    if cfg!(windows) {
        rfd::MessageButtons::OkCancel
    } else {
        rfd::MessageButtons::OkCancelCustom("Cancel".to_string(), ALLOW.to_string())
    }
}

/// Closing the question is `Cancel` on every system.
fn is_allowed(answer: &rfd::MessageDialogResult) -> bool {
    match answer {
        rfd::MessageDialogResult::Custom(button) => button == ALLOW,
        rfd::MessageDialogResult::Ok => cfg!(windows),
        _ => false,
    }
}

/// `text` in quotes. Everything that cannot be seen, or that moves the text around it, is written
/// as an escape: controls, line breaks, marks, letters written from right to left, and all but
/// the first of several spaces.
pub fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    let mut before = ' ';
    for c in text.chars() {
        match c {
            ' ' if before == ' ' => out.push_str("\\u{20}"),
            '"' | '\\' => out.extend(['\\', c]),
            ' '..='~' => out.push(c),
            _ if is_plain_letter(c) => out.push(c),
            _ => out.extend(c.escape_default()),
        }
        before = c;
    }
    // A space at the end would be lost if the line breaks there.
    if out.ends_with(' ') {
        out.pop();
        out.push_str("\\u{20}");
    }
    out.push('"');
    out
}

fn is_plain_letter(c: char) -> bool {
    let fillers = ['\u{115f}', '\u{1160}', '\u{3164}', '\u{ffa0}'];
    let right_to_left = matches!(
        c,
        '\u{590}'..='\u{8ff}'
            | '\u{fb1d}'..='\u{fdff}'
            | '\u{fe70}'..='\u{feff}'
            | '\u{10800}'..='\u{10fff}'
            | '\u{1e800}'..='\u{1efff}'
    );
    c.is_alphanumeric() && !fillers.contains(&c) && !right_to_left
}

/// `text` in lines that fit the dialog, or `None` if there are too many of them.
pub fn fit(text: &str) -> Option<String> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let mut row = String::new();
        let mut used = 0;
        for word in line.split(' ') {
            let width: usize = units(word).map(columns).sum();
            if !row.is_empty() {
                if used + 1 + width <= MAX_COLUMNS {
                    row.push(' ');
                    used += 1;
                } else {
                    rows.push(std::mem::take(&mut row));
                    used = 0;
                }
            }
            for unit in units(word) {
                if used + columns(unit) > MAX_COLUMNS {
                    row.push(GOES_ON);
                    rows.push(std::mem::take(&mut row));
                    used = 0;
                }
                row.push_str(unit);
                used += columns(unit);
            }
        }
        rows.push(row);
    }
    (rows.len() <= MAX_ROWS).then(|| rows.join("\n"))
}

/// The characters of `word`, with an escape of [`quoted`] in one piece.
fn units(word: &str) -> impl Iterator<Item = &str> {
    let mut rest = word;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let end = if rest.starts_with("\\u{") {
            rest.find('}').map_or(rest.len(), |end| end + 1)
        } else if first == '\\' {
            rest.char_indices().nth(2).map_or(rest.len(), |(at, _)| at)
        } else {
            first.len_utf8()
        };
        let (unit, after) = rest.split_at(end);
        rest = after;
        Some(unit)
    })
}

/// How wide `unit` is at most, in columns of an average letter.
fn columns(unit: &str) -> usize {
    unit.chars()
        .map(|c| match c {
            'A'..='Z' | 'm' | 'w' | '@' | '%' => 2,
            ' '..='~' => 1,
            _ => 2,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_percent_sign_reaches_the_dialog_as_it_is() {
        let text = "https://mcp.example/files%2Fnotes%20x %5$x %n %%";
        let given = description(text);
        if cfg!(target_os = "linux") {
            // What printf makes of it.
            assert_eq!(given.replace("%%", "\0").matches('%').count(), 0);
            assert_eq!(given.replace("%%", "%"), text);
        } else {
            assert_eq!(given, text);
        }
    }

    /// [`description`] fits GTK in rfd 0.15 only. Before changing the version or the backend,
    /// look at a question with a `%` in the app, and adapt it.
    #[test]
    fn rfd_is_the_one_that_needs_doubled_signs() {
        let lock = include_str!("../Cargo.lock");
        let versions: Vec<_> = lock
            .split("[[package]]")
            .filter(|package| package.contains("\nname = \"rfd\"\n"))
            .filter_map(|package| package.lines().find(|line| line.starts_with("version")))
            .collect();
        assert_eq!(versions, ["version = \"0.15.4\""]);

        let manifest = include_str!("../Cargo.toml");
        let linux = manifest
            .split("[target.'cfg(target_os = \"linux\")'.dependencies]")
            .nth(1)
            .unwrap();
        assert!(linux.contains(
            "rfd = { version = \"0.15\", default-features = false, features = [\"gtk3\"] }"
        ));
        assert!(!manifest.contains("xdg-portal"));
    }

    #[test]
    fn message_dialogs_open_in_one_place_only() {
        let mut others = Vec::new();
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let path = entry.unwrap().path();
            assert!(path.is_file(), "look into {path:?} too");
            if path.ends_with("dialog.rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            others.extend(
                source
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"))
                    .map(|line| line.replace("rfd::FileDialog", ""))
                    .filter(|line| {
                        line.contains("MessageDialog")
                            || line
                                .split(|c: char| !c.is_alphanumeric() && c != '_')
                                .any(|word| word == "rfd" || word == "gtk")
                    }),
            );
        }
        assert_eq!(others, [""; 0]);
    }

    #[cfg(not(windows))]
    #[test]
    fn only_the_second_button_allows() {
        let rfd::MessageButtons::OkCancelCustom(first, second) = buttons() else {
            panic!("other buttons");
        };
        let answer = |button| is_allowed(&rfd::MessageDialogResult::Custom(button));
        assert!(!answer(first));
        assert!(answer(second));
        assert!(!is_allowed(&rfd::MessageDialogResult::Cancel));
        assert!(!is_allowed(&rfd::MessageDialogResult::Ok));
    }

    #[test]
    fn quoted_text_hides_nothing() {
        for (text, shown) in [
            ("/home/me/Büro/ノート", "\"/home/me/Büro/ノート\""),
            ("a\nb\t\0", r#""a\nb\t\u{0}""#),
            (
                "\u{202e}x\u{200b}\u{feff}",
                r#""\u{202e}x\u{200b}\u{feff}""#,
            ),
            ("\u{5d0}1", r#""\u{5d0}1""#),
            ("\u{3164}\u{a0}\u{2028}", r#""\u{3164}\u{a0}\u{2028}""#),
            ("a  b ", r#""a \u{20}b\u{20}""#),
            (" ", r#""\u{20}""#),
            ("e\u{301}\u{21a9}", r#""e\u{301}\u{21a9}""#),
            (r#"a" "b\"#, r#""a\" \"b\\""#),
        ] {
            assert_eq!(quoted(text), shown);
        }
    }

    #[test]
    fn long_text_is_broken_and_stays_whole() {
        let text = format!(
            "runs\n{} {} {}",
            quoted("tool"),
            quoted(&"x".repeat(300)),
            quoted(&"\u{202e}é W".repeat(40))
        );
        let shown = fit(&text).unwrap();
        for row in shown.lines() {
            let row = row.trim_end_matches(GOES_ON);
            let width: usize = units(row).map(columns).sum();
            assert!((1..=MAX_COLUMNS).contains(&width), "{row}");
            // No escape is cut.
            assert_eq!(row.matches("\\u").count(), row.matches('}').count());
        }
        let joined = shown.replace("\u{21a9}\n", "");
        assert_eq!(joined.replace('\n', " "), text.replace('\n', " "));

        assert_eq!(fit("a b\n\nc").as_deref(), Some("a b\n\nc"));
        assert!(fit(&"a\n".repeat(MAX_ROWS)).is_some());
        assert_eq!(fit(&"a\n".repeat(MAX_ROWS + 1)), None);
        assert_eq!(fit(&"x".repeat(MAX_ROWS * MAX_COLUMNS + 1)), None);
    }
}
