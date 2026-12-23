use notesmith_parity::compare;
use notesmith_parity::json::{Json, parse};

#[test]
fn keeps_the_order_of_keys_and_every_kind_of_value() {
    let json = parse(r#"{"z": [1, 2.50, -3], "a": {"n": null, "t": true}, "10": "é\n"}"#).unwrap();
    assert_eq!(
        json.to_string(),
        r#"{z: [1, 2.5, -3], a: {n: null, t: true}, 10: "é
"}"#
    );
}

#[test]
fn half_a_surrogate_pair_is_kept_apart_from_everything_else() {
    let half = parse(r#"{"\udc00": "a\ud83d"}"#).unwrap();
    assert_eq!(half.to_string(), r#"{\udc00: "a\ud83d"}"#);
    assert_ne!(parse(r#""\ud83d""#).unwrap(), parse(r#""\ufffd""#).unwrap());
    assert_ne!(
        parse(r#""\ud83d""#).unwrap(),
        parse(r#""\\ud83d""#).unwrap()
    );
    assert_eq!(parse(r#""\ud83d\ude00""#).unwrap(), Json::text("😀"));
}

#[test]
fn numbers_are_what_javascript_makes_of_them() {
    let number = |text: &str| parse(text).unwrap();
    assert_eq!(
        number(r#"{"$number": "Infinity"}"#),
        Json::float(f64::INFINITY)
    );
    assert_eq!(number(r#"{"$number": "NaN"}"#), Json::float(f64::NAN));
    assert_eq!(number("1"), Json::integer(1));
    assert_eq!(number("1.0"), Json::integer(1));
    assert_eq!(
        number("12345678901234567000"),
        Json::float(12345678901234567890.0)
    );
    assert_ne!(
        number("12345678901234567000"),
        Json::integer(12345678901234567890)
    );
}

#[test]
fn malformed_files_are_errors() {
    for text in ["", "{", "[1,]", "nul", r#"{"a" 1}"#, "1 2", "\"\\q\""] {
        assert!(parse(text).is_err(), "{text}");
    }
}

#[test]
fn deep_nesting_is_refused_without_a_stack_overflow() {
    for deep in ["[".repeat(100_000), "[".repeat(5_000) + &"]".repeat(5_000)] {
        assert!(parse(&deep).is_err());
    }
    // As deep as a page may be.
    let deep = |text: &str| parse(&("[".repeat(500) + text + &"]".repeat(500))).unwrap();
    assert!(compare::metadata("a", Some(&deep("1")), Some(&deep("1"))).is_none());
    assert!(compare::metadata("a", Some(&deep("1")), Some(&deep("2"))).is_some());
}

#[test]
fn a_key_that_is_there_twice_is_refused() {
    assert!(parse(r#"{"a": 1, "b": {"c": 1, "c": 1}}"#).is_err());
    let twice = Json::List(vec![Json::object([("a", Json::Null), ("a", Json::Null)])]);
    assert_eq!(twice.duplicate_key().unwrap().to_string(), "a");
    assert_eq!(
        parse(r#"[{"a": 1}, {"a": {"a": 1}}]"#)
            .unwrap()
            .duplicate_key(),
        None
    );
}
