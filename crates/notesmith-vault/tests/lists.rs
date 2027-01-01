//! Changing a list keeps the bytes of the items that stay, their comments, and the comments on lines of their own.

mod any_note;

use any_note::Dice;
use notesmith_vault::{NotChangeable, change_properties, set_properties, set_told_properties};
use pretty_assertions::assert_eq;
use serde_yaml::{Mapping, Value};

fn yaml(text: &str) -> Value {
    serde_yaml::from_str(text).unwrap()
}

fn list(items: Vec<Value>) -> Mapping {
    Mapping::from_iter([("k".into(), Value::Sequence(items))])
}

/// `list` is what is behind the colon, up to the next name.
fn note(list: &str) -> String {
    format!("---\na: 1 # one\nk:{list}\nz: 1 # last\n---\ntext # no comment")
}

#[test]
fn comments_go_where_their_items_go() {
    let block = "\n- 'a' # A\n# over b\n- \"b\"   # B\n- 1.0";
    let flow = " [\n  'a', # A\n  # over b\n  \"b\", # B\n  1.0\n]";
    let mut wrong = Vec::new();
    for (old, new, wanted) in [
        // One item.
        ("\n- a # A\n- b # B", "[new]", "\n- new"),
        ("\n- a # A\n- b # B", "[]", " []"),
        ("\n- a # A\n- b # B", "[b, a]", "\n- b # B\n- a # A"),
        (
            block,
            "[1, b, a]",
            "\n- 1.0\n# over b\n- \"b\"   # B\n- 'a' # A",
        ),
        (block, "[]", " []\n# over b"),
        (block, "[x]", "\n- x\n# over b"),
        (block, "[x, y, z]", "\n- x\n# over b\n- y\n- z"),
        (block, "[a, x, 1]", "\n- 'a' # A\n# over b\n- x\n- 1.0"),
        (
            block,
            "[a, x, b, 1]",
            "\n- 'a' # A\n- x\n# over b\n- \"b\"   # B\n- 1.0",
        ),
        (
            " # K\n  # own\n  - a # A\n  # end",
            "[]",
            " [] # K\n  # own\n  # end",
        ),
        (" &l # K\n- a", "[]", " &l [] # K"),
        ("\n  &l\n  - a", "[]", "\n  &l []"),
        // The empty lines are a part of the text.
        (
            "\n- |+\n  t\n\n- 'b'",
            "[b, \"t\\n\\n\"]",
            "\n- 'b'\n- |+\n  t\n",
        ),
        // An indented list between brackets.
        (
            "\n  ['a',\n  # own\n  'b']",
            "[a, x]",
            "\n  ['a',\n  # own\n  x]",
        ),
        (
            "\n  ['a',\n  # own\n  'b']",
            "[x, b]",
            "\n  [x,\n  # own\n  'b']",
        ),
        (
            "\n  [ # K\n  # own\n  'b']",
            "[x]",
            "\n  [ # K\n  # own\n  x]",
        ),
        ("\n- 'a'\n\n- 'b'", "[b, a]", "\n- 'b'\n\n- 'a'"),
        // Between brackets.
        // Who sets a list does not ask for its tag.
        (" !t # K\n- 'a' # A\n- b", "[c, a]", " # K\n- c\n- 'a' # A"),
        (" &l !t [ # A\n 'a']", "[a, b]", " &l [ # A\n 'a',\n b]"),
        (" !t ['a']", "[]", " []"),
        (flow, "[b, a]", " [\n  \"b\", # B\n  'a' # A\n  # over b\n]"),
        (flow, "[x]", " [\n  x\n  # over b\n]"),
        (flow, "[]", " [\n  # over b\n]"),
        (" ['a',  b]", "[]", " []"),
        (" [\n  a, # A\n  b\n]", "[]", " []"),
        (" [ # K\n  a ]", "[]", " [ # K\n ]"),
        (" [ # K\n  a ]", "[b, a]", " [ # K\n  b,\n  a ]"),
        (
            "  [a,\n # about c\n c, b]",
            "[a, b]",
            "  [a,\n # about c\n b]",
        ),
        (
            " [a # A\n  , 'b' # B\n  ]",
            "[b, a]",
            " ['b', # B\n   a # A\n  ]",
        ),
        (" [a # A\n  # own\n  , b]", "[a]", " [a # A\n  # own\n ]"),
        (" [\n  a, # A\n  b, # B\n]", "[b]", " [\n  b, # B\n]"),
        (" ['a', 'b'] # C", "[b, a]", " ['b', 'a'] # C"),
        (" ['a', 'b'] # C", "[x]", " [x] # C"),
        (" [] # C", "[x]", " # C\n- x"),
        (" [ # C\n ]", "[x]", " [ # C\n x\n ]"),
        (" ['a' , b, c]", "[a, c]", " ['a' , c]"),
        (" [a\n  ,\n  b, c]", "[a, c]", " [a, c]"),
        ("\n- .inf # I\n- a", "[a, .inf]", "\n- a\n- .inf # I"),
        (
            "\n- .nan # N\n- -.inf # I",
            "[-.inf, .nan]",
            "\n- -.inf # I\n- .nan # N",
        ),
        // Single values.
        ("\n  # own\n  ~ # K", "[new]", "\n  # own\n # K\n- new"),
        (" old # O", "[old, new]", "\n- old # O\n- new"),
        (" 'old' # O", "[new, old]", "\n- new\n- 'old' # O"),
        (" old # O", "[new]", "\n- new"),
        (" old # O", "[]", " []"),
        (
            " # K\n  # own\n  1.0 # O",
            "[1, new]",
            " # K\n  # own\n- 1.0 # O\n- new",
        ),
        (" # K\n  # own\n  old # O", "[]", " [] # K\n  # own"),
        (" # K", "[new]", " # K\n- new"),
        (" ~ # K", "[new]", " # K\n- new"),
        (" # K", "[]", " [] # K"),
    ] {
        for end in ["\n", "\r\n"] {
            let of = |list: &str| note(list).replace('\n', end);
            let new = yaml(new).as_sequence().unwrap().clone();
            let changed = set_properties(&of(old), &list_of(&new));
            if changed != Ok(of(wanted)) {
                wrong.push(format!("{old:?} to {new:?}: {changed:?}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{}",
        wrong.join(
            "
"
        )
    );
}

fn list_of(items: &[Value]) -> Mapping {
    list(items.to_vec())
}

#[test]
fn a_list_that_a_rule_empties_leaves_the_comments_on_their_own_lines() {
    for (old, wanted) in [
        ("\n- a # A\n  # over b\n- a", "\n  # over b"),
        ("\n\n- a\n\n# x\n\n- a", "\n# x"),
        (
            " [ # K\n  a, # A\n  # own\n  a\n  # end\n]",
            "\n  # own\n  # end",
        ),
        (" # K\n  # own\n  a # A", "\n  # own"),
        (" # K\n  # own\n  [a, a]", "\n  # own"),
        (" &l\n  # own\n  - a", "\n  # own"),
        (" &l\n  # own\n- a", "\n  # own"),
        (" # K\n  &l\n  # own\n  [a]", "\n  # own"),
        (" [\n  a,\n\n  # own\n  a\n]", "\n  # own"),
        (" [a, a] # K", ""),
        (" a # K", ""),
    ] {
        for end in ["\n", "\r\n"] {
            let of = |text: &str| text.replace('\n', end);
            let changed = change_properties(&of(&note(old)), |all| {
                all.change_items("k", |item| item == "a", vec![]);
            });
            let wanted = note("GONE").replace("\nk:GONE", wanted);
            assert_eq!(changed, Ok(of(&wanted)), "{old:?}");
        }
    }
}

/// No comment is lost where the list cannot be taken apart.
#[test]
fn what_would_lose_a_comment_or_a_value_is_refused() {
    let refused = Err(NotChangeable::NoPlace("k".to_string()));
    for old in [
        // Below `|` the comment would be a line of the text.
        "\n- a\n  # own\n- |\n  t",
    ] {
        let new = list(vec!["t\n".into(), "a".into()]);
        assert_eq!(set_properties(&note(old), &new), refused, "{old:?}");
    }
    // An alias cannot be before its anchor, and to write `null` for what was told as null would lose the value.
    let old = note(" [&i .inf, *i, a]");
    let told = list(vec![Value::Null, Value::Null, "a".into()]);
    let new = list(vec![Value::Null, "b".into()]);
    let changed = set_told_properties(&old, &new, &told).unwrap();
    assert_eq!(changed, note(" [&i .inf, b]"));
    let old = note(" [&i .inf, &j [*i], a]");
    let told = yaml("k: [null, [null], a]").as_mapping().unwrap().clone();
    let new = yaml("k: [[null], null, a]").as_mapping().unwrap().clone();
    assert_eq!(set_told_properties(&old, &new, &told), refused);
}

#[test]
fn an_item_is_found_wherever_it_goes() {
    for (old, told, new, wanted) in [
        ("[.inf, a]", "[null, a]", "[a, null]", "[a, .inf]"),
        ("['a', 'b']", "[a, b]", "[b, a]", "['b', 'a']"),
        // Of the same ones, that at the same place stays, and they keep their order.
        ("['a', \"a\"]", "[a, a]", "[x, a]", "[x, \"a\"]"),
        ("['a', \"a\", b]", "[a, a, b]", "[a, b]", "['a', b]"),
        ("[x, 'a', \"a\"]", "[x, a, a]", "[a, a]", "['a', \"a\"]"),
        (
            "[x, 'a', \"a\", y]",
            "[x, a, a, y]",
            "[a, a, z, z]",
            "['a', \"a\", z, z]",
        ),
        ("['a']", "[a]", "[a, a, a]", "['a', a, a]"),
        (
            "[{b: 1.0, a: '2'}, [ 0x10 ], 1e3]",
            "[{b: 1.0, a: '2'}, [16], 1000.0]",
            "[1000, [16], {a: '2', b: 1}]",
            "[1e3, [ 0x10 ], {b: 1.0, a: '2'}]",
        ),
        (
            "[18446744073709551615, 18446744073709551614]",
            "[1, 1]",
            "[18446744073709551614, 18446744073709551615]",
            "[18446744073709551614, 18446744073709551615]",
        ),
        ("[.inf, 1.0]", "[null, null]", "[x, null]", "[x, 1.0]"),
        ("['a', b, \"a\"]", "[a, b, a]", "[b, a]", "[b, \"a\"]"),
        (
            "[.inf, ~, c]",
            "[null, null, c]",
            "[x, y, z, null]",
            "[x, y, z, .inf]",
        ),
        // Nothing is known of what was told.
        (
            "[{2: 'x', 1: 1.0}, c]",
            "[0, 0]",
            "[c, {'1': 1, '2': x}]",
            "[c, {2: 'x', 1: 1.0}]",
        ),
        (
            "[{'!x': 1, b: 2.0}, c]",
            "[0, 0]",
            "[c, {'!x': 1, b: 2}]",
            "[c, {'!x': 1, b: 2.0}]",
        ),
        ("[!t a, 'a']", "[x, x]", "[y, z, a]", "[y, z, 'a']"),
    ] {
        let one = |items: &str| list_of(yaml(items).as_sequence().unwrap());
        let changed = set_told_properties(&note(&format!(" {old}")), &one(new), &one(told));
        assert_eq!(changed, Ok(note(&format!(" {wanted}"))), "{old} to {new}");
    }
}

/// An item of the model.
#[derive(Clone)]
struct Item {
    written: String,
    told: Value,
    comment: Option<String>,
}

struct Model {
    is_block: bool,
    items: Vec<Item>,
    /// Lines above each item, and behind the last one.
    own: Vec<Vec<String>>,
    text: String,
}

impl Model {
    fn any(dice: &mut Dice, round: usize) -> Self {
        let is_block = dice.roll(2) == 0;
        let count = match round % 500 {
            0 => 1_100,
            _ => 1 + dice.roll(7),
        };
        let mut odd = vec![
            (".inf", "~"),
            ("1.0", "1.0"),
            ("0x10", "16"),
            ("-0", "-0.0"),
            ("1e3", "1000.0"),
            ("2024-01-01", "'2024-01-01'"),
            ("{p: 1,  'q': \"2\"}", "{p: 1, q: '2'}"),
            ("[ r, 's' ]", "[r, s]"),
            ("\"u # v, w\"", "'u # v, w'"),
            ("'it''s'", "it's"),
            ("&m n", "n"),
        ];
        if is_block {
            odd.push(("e: 1 # in\n  # in too\n  f: 'g'", "{e: 1, f: g}"));
            odd.push(("|-\n  lines\n\n  # text", "\"lines\\n\\n# text\""));
        }
        let indent = ["", "  ", "    "][dice.roll(3)];
        let mut next = 0;
        let mut comment = |mark: &str| {
            next += 1;
            format!("# {mark}{next}.")
        };
        let items: Vec<_> = (0..count)
            .map(|at| {
                let (written, told) = match dice.roll(3) {
                    0 if !odd.is_empty() => {
                        let (written, told) = odd.swap_remove(dice.roll(odd.len()));
                        (written.replace('\n', &format!("\n{indent}")), yaml(told))
                    }
                    1 => (format!("'i{at}'"), format!("i{at}").into()),
                    _ => (format!("i{at}"), format!("i{at}").into()),
                };
                let has_comment = dice.roll(3) == 0 && !written.contains('\n');
                let comment = has_comment.then(|| comment("of"));
                Item {
                    written,
                    told,
                    comment,
                }
            })
            .collect();
        // Within the brackets, one way for all: on one line, or on more.
        let is_wide = is_block || dice.roll(3) > 0;
        let own = (0..=count).map(|_| match dice.roll(5) {
            0 if is_wide => (0..=dice.roll(2))
                .map(|_| format!("{indent}{}", comment("own")))
                .collect(),
            _ => Vec::new(),
        });
        let own: Vec<Vec<String>> = own.collect();
        let mut model = Self {
            is_block,
            items,
            own,
            text: String::new(),
        };
        model.text = match is_block {
            true => model.in_lines(indent),
            false => model.in_brackets(dice, is_wide, indent),
        };
        model
    }

    fn in_lines(&self, indent: &str) -> String {
        let mut text = String::new();
        for (item, own) in self.items.iter().zip(&self.own) {
            for line in own {
                text += &format!("\n{line}");
            }
            text += &format!("\n{indent}- {}", item.written);
            if let Some(comment) = &item.comment {
                text += &format!("  {comment}");
            }
        }
        for line in self.own.last().unwrap() {
            text += &format!("\n{line}");
        }
        text
    }

    fn in_brackets(&self, dice: &mut Dice, is_wide: bool, indent: &str) -> String {
        let mut text = [" [", " [", "\n  ["][dice.roll(3)].to_string();
        let is_comma_last = dice.roll(3) == 0;
        let spaces = [" ", "", "  "][dice.roll(3)];
        let count = self.items.len();
        let mut must_break = false;
        for (at, item) in self.items.iter().enumerate() {
            for line in &self.own[at] {
                text += &format!("\n{line}");
                must_break = true;
            }
            match is_wide || must_break {
                true => text += &format!("\n {indent}"),
                false if at > 0 => text += spaces,
                false => {}
            }
            text += &item.written;
            if at + 1 < count || is_comma_last {
                text += ",";
            }
            must_break = item.comment.is_some();
            if let Some(comment) = &item.comment {
                text += &format!(" {comment}");
            }
        }
        for line in &self.own[count] {
            text += &format!("\n{line}");
            must_break = true;
        }
        if is_wide || must_break {
            text += "\n ";
        }
        text + "]"
    }
}

/// The comment on the line of this item, which has to be there once.
fn comment_behind<'t>(text: &'t str, item: &Item, is_block: bool) -> Option<&'t str> {
    let starts = |at: usize| {
        let before = text[..at].trim_end_matches([' ', '\t']);
        let after = &text[at + item.written.len()..];
        let is_start = match is_block {
            true => before.ends_with('-'),
            false => before.ends_with(['[', ',', '\n']),
        };
        is_start && (after.is_empty() || after.starts_with([' ', ',', '\n', ']']))
    };
    let places = text.match_indices(&item.written).map(|(at, _)| at);
    let places: Vec<_> = places.filter(|at| starts(*at)).collect();
    assert_eq!(places.len(), 1, "{} in {text}", item.written);
    let line = text[places[0] + item.written.len()..].split('\n').next()?;
    let comment = line.trim_start_matches([' ', ',']);
    comment.starts_with('#').then_some(comment)
}

#[test]
fn any_list_keeps_what_stays_and_all_comments_on_lines_of_their_own() {
    let mut dice = Dice(5);
    let mut seen = [0; 5];
    for round in 0..6_000 {
        let model = Model::any(&mut dice, round);
        let count = model.items.len();
        // What the new list has: an old item, or a new value.
        let mut wanted: Vec<Result<usize, Value>> = (0..count).map(Ok).collect();
        let kind = dice.roll(5);
        let new = |at: usize| -> Value {
            match at % 5 {
                4 => yaml(&format!("{{n: {at}}}")),
                _ => format!("n{at}").into(),
            }
        };
        match kind {
            0 => {
                for at in (1..count).rev() {
                    wanted.swap(at, dice.roll(at + 1));
                }
            }
            1 => {
                for at in 0..count {
                    if dice.roll(2) == 0 {
                        wanted[at] = Err(new(at));
                    }
                }
            }
            2 => wanted.retain(|_| dice.roll(3) > 0),
            3 => wanted.clear(),
            _ => {
                wanted.retain(|_| dice.roll(4) > 0);
                for at in (1..wanted.len()).rev() {
                    if dice.roll(3) == 0 {
                        wanted.swap(at, dice.roll(at + 1));
                    }
                }
                for at in 0..dice.roll(4) {
                    wanted.insert(dice.roll(wanted.len() + 1), Err(new(at)));
                }
            }
        }
        seen[kind] += 1;

        let value = |it: &Result<usize, Value>| match it {
            Ok(at) => model.items[*at].told.clone(),
            Err(new) => new.clone(),
        };
        let told = list(model.items.iter().map(|item| item.told.clone()).collect());
        let end = ["\n", "\r\n"][dice.roll(2)];
        let before = note(&model.text);
        let new = list(wanted.iter().map(value).collect());
        // All properties can be further in.
        let shift = ["", "", "  "][dice.roll(3)];
        let changed = set_told_properties(&shifted(&before, shift).replace('\n', end), &new, &told);
        let changed = changed.unwrap_or_else(|error| panic!("{error}: {before} to {wanted:?}"));
        assert_eq!(
            changed.matches('\n').count(),
            changed.matches(end).count(),
            "{changed:?}"
        );
        let after = shifted_back(&changed.replace(end, "\n"), shift);
        let about = || format!("{before}\nto {wanted:?}\n{after}");

        if (0..count).eq(wanted
            .iter()
            .map(|it| *it.as_ref().unwrap_or(&usize::MAX))
            .take(count + 1))
        {
            assert!(after == before, "{}", about());
            continue;
        }
        // Around the list nothing changes.
        let (head, tail) = (
            "---\na: 1 # one\nk:",
            "\nz: 1 # last\n---\ntext # no comment",
        );
        let text = after
            .strip_prefix(head)
            .and_then(|it| it.strip_suffix(tail));
        let text = text.unwrap_or_else(|| panic!("{}", about()));

        // It is read as asked, and what stays is read as before.
        let read = |note: &str| {
            let yaml_text = note.split("---\n").nth(1).unwrap();
            yaml(yaml_text)["k"].as_sequence().unwrap().clone()
        };
        let old = read(&before);
        let right: Vec<_> = wanted
            .iter()
            .map(|it| it.as_ref().map_or_else(Clone::clone, |at| old[*at].clone()))
            .collect();
        assert!(
            format!("{:?}", read(&after)) == format!("{right:?}"),
            "{}",
            about()
        );

        // Each item that stays has its bytes and its own comment. Others have none, and nothing else is there.
        let mut comments = 0;
        for item in wanted
            .iter()
            .filter_map(|it| it.as_ref().ok())
            .map(|at| &model.items[*at])
        {
            if count < 1_000 {
                let found = comment_behind(text, item, model.is_block);
                assert!(
                    found == item.comment.as_deref() || item.written.contains('\n'),
                    "{}",
                    about()
                );
            }
            comments += item.comment.iter().count() + item.written.matches('#').count();
        }
        let own: Vec<_> = model.own.iter().flatten().collect();
        assert!(
            text.matches('#').count() == comments + own.len(),
            "{}",
            about()
        );
        let lines: Vec<_> = text.split('\n').collect();
        let found: Vec<_> = lines.iter().filter(|line| line.contains("# own")).collect();
        assert!(
            found.len() == own.len() && found.iter().zip(&own).all(|(a, b)| *a == b),
            "{}",
            about()
        );

        // With new ones at the places of old ones, each line is where it was.
        if kind < 2 && !model.items.iter().any(|item| item.written.contains('\n')) {
            let place = |text: &str| -> Vec<_> {
                let lines = text.split('\n').enumerate();
                lines
                    .filter(|(_, line)| line.contains("# own"))
                    .map(|(at, _)| at)
                    .collect()
            };
            assert!(place(text) == place(&model.text), "{}", about());
        }
    }
    assert!(seen.iter().all(|it| *it > 800), "{seen:?}");
}

/// In other orders too, the time only grows with the list.
#[test]
fn long_lists_in_another_order_take_no_longer_for_each_item() {
    let count = 64_000;
    let start = std::time::Instant::now();
    let numbers = |of: &dyn Fn(usize) -> String| -> Vec<String> { (0..count).map(of).collect() };
    for (written, told) in [
        (
            numbers(&|at| format!("'{at}'")),
            numbers(&|at| format!("\"{at}\"")),
        ),
        (numbers(&|_| ".inf".into()), numbers(&|_| "null".into())),
        (
            numbers(&|at| format!("{{a: {at}}}")),
            numbers(&|at| format!("{{\"a\":{at}}}")),
        ),
        (numbers(&|_| "!t a".into()), numbers(&|_| "\"a\"".into())),
        // As an `f64`, many of them are the same.
        (
            numbers(&|at| (u64::MAX - at as u64).to_string()),
            numbers(&|at| (u64::MAX - at as u64).to_string()),
        ),
    ] {
        let told = |texts: &[String]| -> Vec<Value> {
            serde_json::from_str(&format!("[{}]", texts.join(","))).unwrap()
        }(&told);
        let mut new = told.clone();
        new.reverse();
        new.pop();
        new.push("x".into());
        for text in [
            format!(" [{}]", written.join(", ")),
            format!("\n- {}", written.join("\n- ")),
        ] {
            let changed =
                set_told_properties(&note(&text), &list_of(&new), &list_of(&told)).unwrap();
            let kept = changed.matches(written[1].as_str()).count();
            assert!(
                kept > 0 && changed.contains(&written[count - 1]),
                "{}",
                &changed[..60]
            );
        }
    }
    let taken = start.elapsed();
    assert!(taken.as_secs() < 60, "{taken:?}");
}

/// A list becomes something else.
#[test]
fn comments_that_belong_to_no_item_stay_when_the_list_goes() {
    for (old, new, wanted) in [
        ("\n- a # A\n# over b\n- b # B", "x", " x\n# over b"),
        (" # K\n  # own\n- a", "x", " x # K\n  # own"),
        (" # K\n- a", "{b: 1}", " # K\n  b: 1"),
        (
            " [ # K\n  a, # A\n  # own\n  b ]",
            "\"x\\ny\"",
            " \"x\\ny\" # K\n  # own",
        ),
        (" [a] # C", "{b: 1}", " # C\n  b: 1"),
        (" [a] # C", "x", " x # C"),
        (" &l\n  # own\n- a", "x", " x\n  # own"),
        (" &l # K\n  # own\n- a", "x", " x # K\n  # own"),
        // Nor do those above any other value.
        (" # K\n  # own\n  a # A", "x", " # K\n  # own\n  x # A"),
        (" # K\n  &l\n  a", "x", " x # K"),
        ("\n  # own\n  'a' # A", "{b: 1}", " # A\n  b: 1\n  # own"),
        ("\n  # own\n  b: 1", "x", " x\n  # own"),
        ("\n- a\n- b", "x", " x"),
    ] {
        for end in ["\n", "\r\n"] {
            let of = |list: &str| note(list).replace('\n', end);
            let one = yaml(&format!("k: {new}")).as_mapping().unwrap().clone();
            assert_eq!(
                set_properties(&of(old), &one),
                Ok(of(wanted)),
                "{old:?} to {new}"
            );
        }
    }
}

#[test]
fn a_text_in_place_of_a_list_is_refused_if_a_comment_has_no_place() {
    for old in [" # K\n  [a] # C", " # K\n  &l a # A", "\n  &l # L\n  - a"] {
        let one = yaml("k: x").as_mapping().unwrap().clone();
        let refused = Err(NotChangeable::NoPlace("k".to_string()));
        assert_eq!(set_properties(&note(old), &one), refused, "{old:?}");
    }
}

/// One program reads the items behind a CR alone, and another one takes them for a part of the comment.
#[test]
fn where_a_comment_may_end_at_a_cr_alone_nothing_is_changed() {
    for old in [
        " [a, # c\rb, d]",
        " [a, # c\rb, d\n e]",
        " [a, b # c\r]",
        " [ # c\ra]",
        "\n- a # c\r- b\n- d",
        "\n- a\n# c\r- b",
        " a # c\rx",
        " # c\r a",
    ] {
        let note = note(old);
        for new in ["[a]", "[e, a]", "[d, x]", "[x]", "[]"] {
            let changed = set_properties(&note, &list_of(yaml(new).as_sequence().unwrap()));
            assert!(changed.is_err(), "{old:?} to {new}: {changed:?}");
        }
        for goes in ["a", "b", "d"] {
            let changed = change_properties(&note, |all| {
                all.change_items("k", |item| item == goes, vec![]);
            });
            assert!(
                changed.is_err() || changed.as_ref() == Ok(&note),
                "{old:?}: {changed:?}"
            );
        }
    }
}

/// At the end of the properties not all of the empty lines are read, so there such a text needs quotes to stay the same.
#[test]
fn a_text_with_empty_lines_below_it_is_the_same_wherever_it_goes() {
    let note = |list: &str| format!("---\na: 1\nk:{list}\n---\ntext");
    let block = "\n- |+\n  t\n\n- 'b' # B\n- 1.0";
    for (old, new, wanted) in [
        (
            block,
            "[b, \"t\\n\\n\", 1]",
            "\n- 'b' # B\n- |+\n  t\n\n- 1.0",
        ),
        (
            block,
            "[b, 1, \"t\\n\\n\"]",
            "\n- 'b' # B\n- 1.0\n- \"t\\n\\n\"",
        ),
        (block, "[\"t\\n\\n\"]", "\n- \"t\\n\\n\""),
        (
            "\n- |\n  t\n- 'b' # B",
            "[b, \"t\\n\"]",
            "\n- 'b' # B\n- |\n  t",
        ),
        // The last line ending belongs to the fence. All others stay where they are, and the text is the same.
        (
            "\n- 'b' # B\n- |+\n  t\n",
            "[\"t\\n\", b]",
            "\n- |+\n  t\n- 'b' # B\n",
        ),
        (
            "\n- 'b' # B\n- |+\n  t\n",
            "[b, \"t\\n\", c]",
            "\n- 'b' # B\n- |+\n  t\n- c\n",
        ),
        (
            "\n- 'b' # B\n- |+\n  t\n\n",
            "[\"t\\n\\n\", b]",
            "\n- \"t\\n\\n\"\n- 'b' # B\n\n",
        ),
        ("\n- 'b' # B\n- |\n  t", "[\"t\\n\", c]", "\n- |\n  t\n- c"),
    ] {
        for end in ["\n", "\r\n"] {
            let of = |list: &str| note(list).replace('\n', end);
            let new = yaml(new).as_sequence().unwrap().clone();
            let changed = set_properties(&of(old), &list_of(&new));
            assert_eq!(changed, Ok(of(wanted)), "{old:?} to {new:?}");
        }
    }
}

#[test]
fn numbers_that_were_rounded_are_found_too() {
    for (old, new, wanted) in [
        (
            "[18446744073709551615, a]",
            "[a, 1.8446744073709552e19]",
            "[a, 18446744073709551615]",
        ),
        (
            "[0.1000000000000000055, a]",
            "[a, 0.1]",
            "[a, 0.1000000000000000055]",
        ),
        (
            "[[9007199254740993.0, 1], a]",
            "[a, [9007199254740992.0, 1]]",
            "[a, [9007199254740993.0, 1]]",
        ),
        // All digits of a whole number count.
        (
            "[9007199254740993, a]",
            "[a, 9007199254740992]",
            "[a, 9007199254740992]",
        ),
    ] {
        let new = yaml(new).as_sequence().unwrap().clone();
        let changed = set_properties(&note(&format!(" {old}")), &list_of(&new));
        assert_eq!(changed, Ok(note(&format!(" {wanted}"))), "{old} to {new:?}");
    }
}

fn shifted(note: &str, shift: &str) -> String {
    let yaml = note.split("---\n").nth(1).unwrap();
    let lines = yaml.split_inclusive('\n').map(|line| match line {
        "\n" => line.to_string(),
        _ => format!("{shift}{line}"),
    });
    note.replacen(yaml, &lines.collect::<String>(), 1)
}

fn shifted_back(note: &str, shift: &str) -> String {
    let yaml = note.split("---\n").nth(1).unwrap();
    let lines = yaml.split_inclusive('\n').map(|line| match line {
        "\n" => line,
        _ => line.strip_prefix(shift).expect(note),
    });
    note.replacen(yaml, &lines.collect::<String>(), 1)
}

#[test]
fn a_rule_can_add_to_a_list_that_ends_with_a_text_below_a_mark() {
    let added = |note: &str| {
        change_properties(note, |all| {
            all.change_items("k", |_| false, vec!["new".into()]);
        })
    };
    let changed = added("---\nk:\n- 'a' # A\n- |\n  t\n---\nb");
    assert_eq!(
        changed.unwrap(),
        "---\nk:\n- 'a' # A\n- |\n  t\n- new\n---\nb"
    );
    // The comment would get lost.
    let changed = added("---\nk:\n- 'a'\n- |+ # why\n  t\n\n\n---\nb");
    assert_eq!(changed, Err(NotChangeable::NoPlace("k".to_string())));
}

/// The anchor goes with the value, and the comment is neither about the name nor on a line of its own.
#[test]
fn a_comment_between_an_anchor_and_a_single_value_is_not_lost() {
    for old in [" &l\n  # own\n  a", " &l # K\n  a"] {
        for new in ["[x]", "[a, x]", "[]"] {
            let new = yaml(new).as_sequence().unwrap().clone();
            let refused = Err(NotChangeable::NoPlace("k".to_string()));
            assert_eq!(
                set_properties(&note(old), &list_of(&new)),
                refused,
                "{old:?}"
            );
        }
    }
}
