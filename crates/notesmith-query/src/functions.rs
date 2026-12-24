//! Functions of SQLite that compare every part of one text with every part of another.
//!
//! One call is one step, which a time limit cannot stop, and with two long texts it takes
//! minutes. Here are the same functions with a time that grows only with the length of the
//! texts, and an error for those that no query on notes needs.

use rusqlite::{
    Connection, Error,
    functions::{Context, FunctionFlags},
    types::{Value, ValueRef},
};

/// Replaces the functions for a connection. The connection keeps them: SQLite cannot give
/// the ones it had before back.
pub(crate) fn replace_slow_functions(conn: &Connection, max_length: usize) -> rusqlite::Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_INNOCUOUS;

    conn.create_scalar_function("instr", 2, flags, instr)?;
    conn.create_scalar_function("replace", 3, flags, move |ctx| replace(ctx, max_length))?;
    conn.create_scalar_function("trim", 2, flags, |ctx| trim(ctx, true, true))?;
    conn.create_scalar_function("ltrim", 2, flags, |ctx| trim(ctx, true, false))?;
    conn.create_scalar_function("rtrim", 2, flags, |ctx| trim(ctx, false, true))?;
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

    use super::replace_slow_functions;

    fn changed() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        replace_slow_functions(&conn, 1_000_000).unwrap();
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
