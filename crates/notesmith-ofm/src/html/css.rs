//! What a declaration of a style says, for [`Look`](super::look::Look).
//!
//! It reads what `style.rs` lets through, so there is no `var()` or `calc()`, no comment, and all brackets and quotes are closed.

use crate::style::length_of_number;

/// A value, and whether it is sure that a browser takes the declaration for that. Nothing if it is sure that a browser takes it for none.
pub(super) type Said<T> = Option<(T, bool)>;

/// What counts of several declarations, with the one that counts most first. `own` is there without them.
///
/// **A declaration that is not sure never makes that something is seen**: it counts as `lesser` of what it could say, and of what
/// counts without it.
pub(super) fn decide<T: Copy>(
    said: impl Iterator<Item = Said<T>>,
    own: T,
    lesser: impl Fn(T, T) -> T,
) -> T {
    let mut doubtful = None;
    let join = |doubtful: Option<T>, it| doubtful.map_or(it, |other| lesser(other, it));
    for (value, is_sure) in said.flatten() {
        let value = join(doubtful, value);
        if is_sure {
            return value;
        }
        doubtful = Some(value);
    }
    join(doubtful, own)
}

/// What the words mean that each property has.
#[derive(Clone, Copy)]
pub(super) struct Resets<T> {
    /// The one of the element around this one.
    pub(super) inherit: T,
    pub(super) initial: T,
    pub(super) unset: T,
    /// As if no page had said anything, so what the browser has for the element itself.
    pub(super) revert: T,
    /// As if the note had said nothing.
    pub(super) revert_layer: T,
}

impl<T: Copy> Resets<T> {
    /// If the value is only such a word.
    pub(super) fn find(&self, value: &str) -> Said<T> {
        Some(match only_token(value)? {
            "inherit" => (self.inherit, true),
            "initial" => (self.initial, true),
            "unset" => (self.unset, true),
            "revert" => (self.revert, true),
            "revert-layer" => (self.revert_layer, true),
            // Not every browser knows it.
            "revert-rule" => (self.revert_layer, false),
            _ => return None,
        })
    }
}

/// They are for a whole declaration only.
pub(super) fn is_reset(word: &str) -> bool {
    let words = [
        "inherit",
        "initial",
        "unset",
        "revert",
        "revert-layer",
        "revert-rule",
    ];
    words.contains(&word)
}

/// The declarations of these properties, and the one that counts most first. The style is in lower case.
pub(super) fn declared<'s>(
    style: &'s str,
    names: &'static [&'static str],
) -> impl Iterator<Item = (&'s str, &'s str)> {
    let all = move |important: bool| {
        // No value has a `;` in quotes, see `style.rs`.
        style.rsplit(';').filter_map(move |it| {
            let (name, value) = it.split_once(':')?;
            let name = name.trim();
            if !names.contains(&name) {
                return None;
            }
            let (value, is_important) = importance(value.trim())?;
            (is_important == important).then_some((name, value))
        })
    };
    all(true).chain(all(false))
}

/// The value without its `!important`, and whether it has one. Nothing if there is another `!`.
fn importance(value: &str) -> Option<(&str, bool)> {
    let mut all = tokens(value);
    let Some(mark) = all.find(|it| *it == "!") else {
        return Some((value, false));
    };
    let is_whole = all.next() == Some("important") && all.next().is_none();
    let length = mark.as_ptr() as usize - value.as_ptr() as usize;
    is_whole.then_some((value.get(..length)?.trim_end(), true))
}

/// The parts of a value as a browser reads them, without the blanks. They need none between them: `1px#f00` is two. What has brackets is one, as are quotes.
#[derive(Clone)]
pub(super) struct Tokens<'s>(&'s str);

pub(super) fn tokens(text: &str) -> Tokens<'_> {
    Tokens(text)
}

impl<'s> Iterator for Tokens<'s> {
    type Item = &'s str;

    fn next(&mut self) -> Option<&'s str> {
        let text = self.0.trim_start();
        let first = text.chars().next()?;
        let words = |from: usize| {
            let rest = text.get(from..).unwrap_or_default();
            text.len() - rest.trim_start_matches(is_of_word).len()
        };
        let length = match first {
            '"' | '\'' => {
                let rest = text.get(1..).unwrap_or_default();
                rest.find(first).map_or(text.len(), |it| it + 2)
            }
            '#' => words(1),
            _ if first.is_ascii_digit() || matches!(first, '.' | '+') => {
                let digits = length_of_number(text).max(1);
                let is_part = text.get(digits..).is_some_and(|it| it.starts_with('%'));
                if is_part { digits + 1 } else { words(digits) }
            }
            _ if is_of_word(first) => {
                let end = words(0);
                match text.get(end..) {
                    Some(rest) if rest.starts_with('(') => end + length_of_brackets(rest),
                    _ => end,
                }
            }
            _ => first.len_utf8(),
        };
        let (token, rest) = text.split_at_checked(length)?;
        self.0 = rest;
        Some(token)
    }
}

fn is_of_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '-' | '_') || !character.is_ascii()
}

fn length_of_brackets(text: &str) -> usize {
    let mut depth = 0_usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' if depth <= 1 => return at + 1,
            b')' => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

pub(super) fn only_token(text: &str) -> Option<&str> {
    let mut all = tokens(text);
    all.next().filter(|_| all.next().is_none())
}

/// If this is all that the value is, and no number, no colour and no function. A browser can know a word that is not known here.
pub(super) fn is_word(text: &str) -> bool {
    only_token(text).is_some_and(|it| {
        it.chars().all(is_of_word) && !it.starts_with(|it: char| it.is_ascii_digit())
    })
}

/// The texts between the commas that are in no brackets or quotes.
pub(super) fn between_commas(text: &str) -> impl Iterator<Item = &str> + Clone {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let all = rest?;
        let start = all.as_ptr() as usize;
        match tokens(all).find(|it| *it == ",") {
            Some(comma) => {
                let at = comma.as_ptr() as usize - start;
                rest = all.get(at + 1..);
                all.get(..at)
            }
            None => {
                rest = None;
                Some(all)
            }
        }
    })
}

/// The name of a function, and what is in its brackets.
pub(super) fn function(token: &str) -> Option<(&str, &str)> {
    let (name, inside) = token.split_once('(')?;
    Some((name, inside.strip_suffix(')')?))
}

/// A number and its unit, which can be empty or a `%`.
pub(super) fn number(token: &str) -> Option<(f64, &str)> {
    let (digits, unit) = token.split_at_checked(length_of_number(token))?;
    Some((digits.parse().ok()?, unit))
}

/// As a part of 1.
pub(super) fn part(token: &str) -> Option<f64> {
    let number = match number(token)? {
        (number, "") => number,
        (number, "%") => number / 100.0,
        _ => return None,
    };
    Some(number.clamp(0.0, 1.0))
}

pub(super) fn is_angle(token: &str) -> bool {
    number(token).is_some_and(|(_, unit)| matches!(unit, "deg" | "grad" | "rad" | "turn"))
}

/// Of the text that a length is for.
#[derive(Clone, Copy)]
pub(super) struct Letters {
    /// In `px`.
    pub(super) size: f64,
    /// How high a line is, as a part of the size.
    pub(super) line: f64,
}

/// In `px`.
pub(super) fn length(token: &str, letters: Letters) -> Option<f64> {
    let (number, unit) = number(token)?;
    let unit = match unit {
        "" if number == 0.0 => 0.0,
        "px" => 1.0,
        "pt" => 4.0 / 3.0,
        "pc" | "rem" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 9.6 / 2.54,
        "q" => 2.4 / 2.54,
        "em" => letters.size,
        "ex" | "ch" => letters.size / 2.0,
        "lh" => letters.size * letters.line,
        _ => return None,
    };
    Some(number * unit)
}
