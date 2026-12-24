//! Functions of SQLite that compare every part of one text with every part of another.
//!
//! One call is one step, which a time limit cannot stop, and with two long texts it takes
//! minutes. Here are the same functions with a time that grows only with the length of the
//! texts, or that end with an error when the query is out of time, and an error for those that
//! no query on notes needs.

use std::time::Instant;

use rusqlite::{
    Connection, Error,
    functions::{Context, FunctionFlags},
    types::{Value, ValueRef},
};

/// Replaces the functions for a connection, on which queries run until `until`.
pub(crate) fn replace_functions(
    conn: &Connection,
    max_length: usize,
    until: Instant,
) -> rusqlite::Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_INNOCUOUS;

    conn.create_scalar_function("length", 1, flags, move |ctx| {
        in_time(until)?;
        Ok(length(ctx.get_raw(0)))
    })?;
    conn.create_scalar_function("instr", 2, flags, move |ctx| {
        in_time(until)?;
        instr(ctx)
    })?;
    conn.create_scalar_function("replace", 3, flags, move |ctx| {
        in_time(until)?;
        replace(ctx, max_length)
    })?;
    for (name, start, end) in [
        ("trim", true, true),
        ("ltrim", true, false),
        ("rtrim", false, true),
    ] {
        conn.create_scalar_function(name, 2, flags, move |ctx| {
            in_time(until)?;
            trim(ctx, start, end)
        })?;
    }
    conn.create_scalar_function("like", 2, flags, move |ctx| like(ctx, until))?;
    conn.create_scalar_function("like", 3, flags, move |ctx| like(ctx, until))?;
    conn.create_scalar_function("glob", 2, flags, move |ctx| glob(ctx, until))?;
    for (name, arguments) in [("json_patch", 2), ("jsonb_patch", 2), ("unhex", 2)] {
        conn.create_scalar_function(
            name,
            arguments,
            flags,
            move |_| -> rusqlite::Result<Value> {
                Err(error(format!(
                    "{name} with {arguments} arguments is not available in queries"
                )))
            },
        )?;
    }
    Ok(())
}

fn error(message: String) -> Error {
    Error::UserFunctionError(message.into())
}

/// An error once the query is out of time. A row can call a function thousands of times.
fn in_time(until: Instant) -> rusqlite::Result<()> {
    if Instant::now() >= until {
        return Err(error("out of time".to_string()));
    }
    Ok(())
}

/// The characters of a text up to its first zero, or the bytes of a blob, as SQLite counts them.
fn length(value: ValueRef<'_>) -> Option<i64> {
    let bytes = match value {
        ValueRef::Null => return None,
        ValueRef::Blob(bytes) => return Some(bytes.len() as i64),
        ValueRef::Text(bytes) => bytes,
        ValueRef::Integer(_) | ValueRef::Real(_) => {
            return text(value).map(|text| text.len() as i64);
        }
    };
    let mut characters = 0;
    let mut in_character = false;
    for byte in bytes.iter().take_while(|byte| **byte != 0) {
        let continues = in_character && byte & 0xC0 == 0x80;
        if !continues {
            characters += 1;
            in_character = *byte >= 0xC0;
        }
    }
    Some(characters)
}

fn instr(ctx: &Context<'_>) -> rusqlite::Result<Option<i64>> {
    let (whole, part) = (ctx.get_raw(0), ctx.get_raw(1));
    let texts = match (whole, part) {
        // Here a position counts bytes: one character for each.
        (ValueRef::Blob(whole), ValueRef::Blob(part)) => {
            let characters = |bytes: &[u8]| bytes.iter().copied().map(char::from).collect();
            Some((characters(whole), characters(part)))
        }
        _ => text(whole).zip(text(part)),
    };
    Ok(texts.map(|(whole, part): (String, String)| {
        whole
            .find(&part)
            .map_or(0, |start| whole[..start].chars().count() as i64 + 1)
    }))
}

fn replace(ctx: &Context<'_>, max_length: usize) -> rusqlite::Result<Value> {
    let (Some(whole), Some(part)) = (text(ctx.get_raw(0)), text(ctx.get_raw(1))) else {
        return Ok(Value::Null);
    };
    if part.is_empty() || part.starts_with('\0') {
        return Ok(Value::Text(whole));
    }
    let Some(new) = text(ctx.get_raw(2)) else {
        return Ok(Value::Null);
    };
    // Before the text is made: it can be as long as both lengths multiplied.
    let count = whole.matches(&part).count();
    let length = (whole.len() - count * part.len()).saturating_add(count.saturating_mul(new.len()));
    if length > max_length {
        return Err(error("string or blob too big".to_string()));
    }
    Ok(Value::Text(whole.replace(&part, &new)))
}

fn trim(ctx: &Context<'_>, start: bool, end: bool) -> rusqlite::Result<Option<String>> {
    let (Some(whole), Some(characters)) = (text(ctx.get_raw(0)), text(ctx.get_raw(1))) else {
        return Ok(None);
    };
    let characters = characters
        .chars()
        .take_while(|character| *character != '\0')
        .collect::<std::collections::HashSet<_>>();
    let mut rest = whole.as_str();
    if start {
        rest = rest.trim_start_matches(|character| characters.contains(&character));
    }
    if end {
        rest = rest.trim_end_matches(|character| characters.contains(&character));
    }
    Ok(Some(rest.to_string()))
}

/// `LIKE`: the arguments are the pattern, the text and perhaps the escape character.
fn like(ctx: &Context<'_>, until: Instant) -> rusqlite::Result<Option<bool>> {
    let escape = if ctx.len() == 3 {
        let Some(escape) = text(ctx.get_raw(2)) else {
            return Ok(None);
        };
        let mut characters = c_string(&escape).chars();
        match (characters.next(), characters.next()) {
            (Some(escape), None) => Some(escape),
            _ => {
                return Err(error(
                    "ESCAPE expression must be a single character".to_string(),
                ));
            }
        }
    } else {
        None
    };
    matches(ctx, until, escape.is_none(), |pattern| {
        Pattern::like(pattern, escape)
    })
}

fn glob(ctx: &Context<'_>, until: Instant) -> rusqlite::Result<Option<bool>> {
    matches(ctx, until, true, Pattern::glob)
}

/// `keep` the pattern for the next row, if it is the same there.
fn matches(
    ctx: &Context<'_>,
    until: Instant,
    keep: bool,
    parse: impl Fn(&str) -> Pattern,
) -> rusqlite::Result<Option<bool>> {
    in_time(until)?;
    let Some(whole) = text(ctx.get_raw(1)) else {
        return Ok(None);
    };
    let parse = |value: ValueRef<'_>| text(value).map(|pattern| parse(c_string(&pattern)));
    let kept;
    let parsed;
    let pattern = if keep {
        kept = ctx.get_or_create_aux(0, |value| Ok::<_, Error>(parse(value)))?;
        kept.as_ref().as_ref()
    } else {
        parsed = parse(ctx.get_raw(0));
        parsed.as_ref()
    };
    pattern
        .map(|pattern| pattern.matches(c_string(&whole), until))
        .transpose()
}

/// A text up to its first zero, where it ends for `LIKE` and `GLOB`.
fn c_string(text: &str) -> &str {
    text.split('\0').next().unwrap_or_default()
}

/// What `LIKE` or `GLOB` looks for: parts with anything between them.
#[derive(Debug)]
struct Pattern {
    parts: Vec<Part>,
    /// Whether `a` and `A` are the same, as they are for `LIKE`, in ASCII only.
    ignore_case: bool,
}

#[derive(Debug)]
enum Part {
    Text(String),
    Characters(Vec<Character>),
    /// Of a pattern that no text matches.
    Nothing,
}

#[derive(Debug)]
enum Character {
    Any,
    Is(char),
    /// One within these bounds, or one that is not.
    Among(Vec<(char, char)>, bool),
}

impl Character {
    fn is(&self, other: char) -> bool {
        match self {
            Self::Any => true,
            Self::Is(character) => *character == other,
            Self::Among(ranges, within) => {
                ranges
                    .iter()
                    .any(|(from, to)| (*from..=*to).contains(&other))
                    == *within
            }
        }
    }
}

impl Part {
    fn new(characters: Vec<Character>) -> Self {
        let text: Option<String> = characters
            .iter()
            .map(|character| match character {
                Character::Is(character) => Some(*character),
                _ => None,
            })
            .collect();
        text.map_or(Self::Characters(characters), Self::Text)
    }

    /// How many bytes of the start of `text` match, if they do.
    fn at_start(&self, text: &str) -> Option<usize> {
        match self {
            Self::Text(part) => text.starts_with(part.as_str()).then_some(part.len()),
            Self::Characters(part) => {
                let mut rest = text.chars();
                part.iter()
                    .all(|character| rest.next().is_some_and(|other| character.is(other)))
                    .then(|| text.len() - rest.as_str().len())
            }
            Self::Nothing => None,
        }
    }

    fn at_end(&self, text: &str) -> bool {
        match self {
            Self::Text(part) => text.ends_with(part.as_str()),
            Self::Characters(part) => {
                let mut rest = text.chars();
                part.iter()
                    .rev()
                    .all(|character| rest.next_back().is_some_and(|other| character.is(other)))
            }
            Self::Nothing => false,
        }
    }

    /// Where the first match in `text` ends.
    fn find(&self, text: &str, until: Instant) -> rusqlite::Result<Option<usize>> {
        if let Self::Text(part) = self {
            return Ok(text.find(part.as_str()).map(|start| start + part.len()));
        }
        for (count, (start, _)) in text.char_indices().enumerate() {
            if count % 1000 == 0 {
                in_time(until)?;
            }
            if let Some(length) = self.at_start(&text[start..]) {
                return Ok(Some(start + length));
            }
        }
        Ok(None)
    }
}

impl Pattern {
    fn like(pattern: &str, escape: Option<char>) -> Self {
        let mut parts = Vec::new();
        let mut part = Vec::new();
        let mut characters = pattern.chars();
        while let Some(character) = characters.next() {
            if Some(character) == escape {
                match characters.next() {
                    Some(character) => part.push(Character::Is(character.to_ascii_lowercase())),
                    None => parts.push(Part::Nothing),
                }
            } else if character == '%' {
                parts.push(Part::new(std::mem::take(&mut part)));
            } else if character == '_' {
                part.push(Character::Any);
            } else {
                part.push(Character::Is(character.to_ascii_lowercase()));
            }
        }
        parts.push(Part::new(part));
        Self {
            parts,
            ignore_case: true,
        }
    }

    fn glob(pattern: &str) -> Self {
        let mut parts = Vec::new();
        let mut part = Vec::new();
        let mut characters = pattern.chars();
        while let Some(character) = characters.next() {
            match character {
                '*' => parts.push(Part::new(std::mem::take(&mut part))),
                '?' => part.push(Character::Any),
                '[' => match among(&mut characters) {
                    Some(character) => part.push(character),
                    None => parts.push(Part::Nothing),
                },
                _ => part.push(Character::Is(character)),
            }
        }
        parts.push(Part::new(part));
        Self {
            parts,
            ignore_case: false,
        }
    }

    fn matches(&self, text: &str, until: Instant) -> rusqlite::Result<bool> {
        let lowercase;
        let mut rest = text;
        if self.ignore_case {
            lowercase = text.to_ascii_lowercase();
            rest = &lowercase;
        }
        let [first, others @ ..] = self.parts.as_slice() else {
            return Ok(false);
        };
        let Some(length) = first.at_start(rest) else {
            return Ok(false);
        };
        rest = &rest[length..];
        let [middle @ .., last] = others else {
            return Ok(rest.is_empty());
        };
        for part in middle {
            match part.find(rest, until)? {
                Some(end) => rest = &rest[end..],
                None => return Ok(false),
            }
        }
        Ok(last.at_end(rest))
    }
}

/// The set of characters after a `[`, up to its `]`, or `None` if there is no end.
fn among(characters: &mut std::str::Chars<'_>) -> Option<Character> {
    let mut ranges = Vec::new();
    let mut character = characters.next()?;
    let mut within = true;
    if character == '^' {
        within = false;
        character = characters.next()?;
    }
    if character == ']' {
        ranges.push((']', ']'));
        character = characters.next()?;
    }
    let mut before = None;
    while character != ']' {
        let next = characters.clone().next();
        match before {
            Some(from) if character == '-' && !matches!(next, None | Some(']')) => {
                ranges.push((from, characters.next()?));
                before = None;
            }
            _ => {
                ranges.push((character, character));
                before = Some(character);
            }
        }
        character = characters.next()?;
    }
    Some(Character::Among(ranges, within))
}

/// A value as SQLite makes it a text, or `None` for `NULL`.
fn text(value: ValueRef<'_>) -> Option<String> {
    match value {
        ValueRef::Null => None,
        ValueRef::Integer(number) => Some(number.to_string()),
        ValueRef::Real(number) => Some(real_text(number)),
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
            Some(String::from_utf8_lossy(bytes).into_owned())
        }
    }
}

/// A number with 15 digits and at least one after the point, as SQLite writes it.
fn real_text(number: f64) -> String {
    if number.is_infinite() {
        return if number > 0.0 { "Inf" } else { "-Inf" }.to_string();
    }
    if number == 0.0 {
        return "0.0".to_string();
    }
    let scientific = format!("{:.14e}", number.abs());
    let (digits, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits = digits.replace('.', "");
    let digits = digits.trim_end_matches('0');
    let point_after = |digits: &str, count: usize| {
        let digits = format!("{digits:0<width$}", width = count + 1);
        format!("{}.{}", &digits[..count], &digits[count..])
    };
    let sign = if number < 0.0 { "-" } else { "" };
    match exponent {
        -4..=-1 => format!(
            "{sign}0.{}{digits}",
            "0".repeat(exponent.unsigned_abs() as usize - 1)
        ),
        0..=14 => format!("{sign}{}", point_after(digits, exponent as usize + 1)),
        _ => format!("{sign}{}e{exponent:+03}", point_after(digits, 1)),
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, types::Value};

    use std::time::{Duration, Instant};

    use super::replace_functions;

    fn changed() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        let until = Instant::now() + Duration::from_secs(600);
        replace_functions(&conn, 1_000_000, until).unwrap();
        conn
    }

    fn answer(conn: &Connection, sql: &str) -> Value {
        conn.query_row(sql, [], |row| row.get(0))
            .unwrap_or_else(|error| panic!("{sql}: {error}"))
    }

    #[test]
    fn the_functions_answer_as_those_of_sqlite() {
        let (sqlite, changed) = (Connection::open_in_memory().unwrap(), changed());
        let values = [
            "NULL",
            "''",
            "' '",
            "'a'",
            "'aa'",
            "'ab'",
            "'ba'",
            "'abab a'",
            "'äöä'",
            "'ö'",
            "'🦀ä'",
            "'1'",
            "'.0'",
            "'-'",
            "1",
            "-12",
            "0",
            "1.0",
            "-0.5",
            "1e15",
            "1.5e-7",
            "x''",
            "x'61'",
            "x'6261'",
            "x'c3a4'",
            "char(0)",
            "'a' || char(0) || 'b'",
            "'b' || char(0)",
        ];
        for a in values {
            for b in values {
                let mut calls = ["instr", "trim", "ltrim", "rtrim"]
                    .map(|name| format!("{name}({a}, {b})"))
                    .to_vec();
                calls.extend(values.map(|c| format!("replace({a}, {b}, {c})")));
                for call in calls {
                    for sql in [format!("SELECT {call}"), format!("SELECT typeof({call})")] {
                        assert_eq!(answer(&changed, &sql), answer(&sqlite, &sql), "{sql}");
                    }
                }
            }
        }
    }

    #[test]
    fn like_glob_and_length_answer_as_those_of_sqlite() {
        let (sqlite, changed) = (Connection::open_in_memory().unwrap(), changed());
        let compare = |sql: &str, values: &[&str]| {
            let ask = |conn: &Connection| {
                conn.prepare_cached(sql)
                    .unwrap()
                    .query_row(rusqlite::params_from_iter(values), |row| {
                        row.get::<_, Value>(0)
                    })
                    .map_err(|error| error.to_string())
            };
            assert_eq!(ask(&changed), ask(&sqlite), "{sql} {values:?}");
        };

        // Every text of a few characters.
        fn all(characters: &[&str], length: usize) -> Vec<String> {
            let mut texts = vec![String::new()];
            let mut last = texts.clone();
            for _ in 0..length {
                last = last
                    .iter()
                    .flat_map(|text| characters.iter().map(move |next| format!("{text}{next}")))
                    .collect();
                texts.extend(last.clone());
            }
            texts
        }
        for pattern in all(&["%", "_", "a", "B", "\\"], 4) {
            for text in [
                "", "a", "b", "ab", "AB", "aab", "abab", "%", "_a", "a%", "\\", "äb",
            ] {
                compare("SELECT ?2 LIKE ?1", &[&pattern, text]);
                compare("SELECT ?2 LIKE ?1 ESCAPE '\\'", &[&pattern, text]);
                compare("SELECT ?2 LIKE ?1 ESCAPE '_'", &[&pattern, text]);
                compare("SELECT ?2 LIKE ?1 ESCAPE '%'", &[&pattern, text]);
                compare("SELECT ?2 LIKE ?1 ESCAPE 'A'", &[&pattern, text]);
            }
        }
        for pattern in all(&["*", "?", "a", "[", "]", "^", "-", "c"], 5) {
            for text in [
                "", "a", "b", "ab", "aB", "-", "]", "a]", "[a", "^", "abc", "cab",
            ] {
                compare("SELECT ?2 GLOB ?1", &[&pattern, text]);
            }
        }
        for (a, b) in [
            ("Ä", "ä"),
            ("ä%", "äö"),
            ("_", "🦀"),
            ("a%\0b", "axx"),
            ("a%b", "ab\0c"),
        ] {
            compare("SELECT ?2 LIKE ?1", &[a, b]);
            compare("SELECT ?2 GLOB ?1", &[a, b]);
        }
        for sql in [
            "SELECT length(NULL) || 'a'",
            "SELECT length('')",
            "SELECT length('aä🦀é')",
            "SELECT length('a' || char(0) || 'b')",
            "SELECT length(x'610062')",
            "SELECT length(-12)",
            "SELECT length(1.0)",
            "SELECT length(1e300)",
            "SELECT length(CAST(x'80C38061FF80808041C3' AS TEXT))",
            "SELECT NULL LIKE 'a'",
            "SELECT 'a' LIKE NULL",
            "SELECT 'a' LIKE 'a' ESCAPE NULL",
            "SELECT NULL GLOB 'a'",
            "SELECT 12.0 LIKE '1%0'",
            "SELECT x'6162' LIKE 'a_'",
            "SELECT 'a' LIKE 'a' ESCAPE 'ab'",
            "SELECT 'a' LIKE 'a' ESCAPE ''",
            "SELECT group_concat(a LIKE b) FROM (SELECT 'ab' a, 'a%' b UNION ALL SELECT 'b', 'a%'
             UNION ALL SELECT 'b', '%b')",
        ] {
            compare(sql, &[]);
        }
    }

    #[test]
    fn like_ends_when_the_query_is_out_of_time() {
        let conn = Connection::open_in_memory().unwrap();
        let started = Instant::now();
        replace_functions(&conn, 1_000_000, started + Duration::from_millis(100)).unwrap();
        // For SQLite's own this is 400 million characters to compare.
        let sql = "SELECT hex(zeroblob(400000)) LIKE '%' || replace(hex(zeroblob(1000)), '0', '_') || '1%'";
        assert!(conn.query_row(sql, [], |_| Ok(())).is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_position_in_a_blob_counts_bytes() {
        let conn = changed();
        for (whole, position) in [("x'c3a461'", 3), ("'ä' || x'61'", 2)] {
            let sql = format!("SELECT instr({whole}, x'61')");
            assert_eq!(answer(&conn, &sql), Value::Integer(position), "{sql}");
        }
    }

    #[test]
    fn a_number_becomes_the_text_that_sqlite_makes_of_it() {
        let (sqlite, changed) = (Connection::open_in_memory().unwrap(), changed());
        let mut bits: u64 = 1;
        let mut numbers = vec![
            0.1,
            0.5,
            1.0,
            100.0,
            123_456.789,
            1e14,
            1e15,
            999_999_999_999_999.9,
            1e-4,
            1e-5,
            1e100,
            0.1 + 0.2,
            2.0 / 3.0,
            -0.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::MAX,
            f64::MIN_POSITIVE,
        ];
        for index in 0..2000 {
            bits = bits
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            // Of a size that is found in notes; with exponents of hundreds, SQLite rounds the
            // last digit less exactly.
            numbers.push((bits >> 40) as f64 / 10f64.powi(index % 9));
        }
        for number in numbers.into_iter().filter(|number| !number.is_nan()) {
            let text = |conn: &Connection| -> String {
                conn.query_row("SELECT replace(?1, 'x', '')", [number], |row| row.get(0))
                    .unwrap()
            };
            assert_eq!(text(&changed), text(&sqlite), "{number:e}");
        }
    }

    #[test]
    fn the_time_does_not_grow_with_the_product_of_the_lengths() {
        // SQLite's own take minutes for these.
        let conn = changed();
        let many = "hex(zeroblob(400000))";
        for sql in [
            format!("SELECT instr({many}, substr({many}, 1, 400000) || '1')"),
            format!("SELECT length(replace({many}, substr({many}, 1, 400000) || '1', ''))"),
            format!("SELECT length(trim({many}, replace({many}, '0', '1')))"),
            format!("SELECT {many} LIKE '%' || substr({many}, 1, 400000) || '1%'"),
            format!("SELECT {many} GLOB '*' || substr({many}, 1, 400000) || '1*'"),
        ] {
            answer(&conn, &sql);
        }
    }

    #[test]
    fn a_text_that_would_become_too_long_is_an_error() {
        let sql = "SELECT replace(hex(zeroblob(5000)), '0', hex(zeroblob(5000)))";
        let error = changed()
            .query_row(sql, [], |row| row.get::<_, Value>(0))
            .unwrap_err();
        assert!(error.to_string().contains("too big"), "{error}");
    }

    #[test]
    fn functions_that_only_take_time_say_that_they_are_missing() {
        let error = changed()
            .query_row("SELECT json_patch('{}', '{}')", [], |row| {
                row.get::<_, Value>(0)
            })
            .unwrap_err();
        assert!(error.to_string().contains("not available"), "{error}");
    }
}
