//! Changes single properties of a note and leaves every other byte as it is.
//!
//! The author's comments, order, quotes and line endings belong to the author. So the YAML is never written anew: the places of the
//! properties come from the parser, only those that change are replaced, and the result is read again. If anything else would
//! change with it, as with an anchor that another property uses, nothing is changed at all.

use notesmith_core::Frontmatter;
use notesmith_ofm::NoFiles;
use notesmith_ofm::metadata;
use notesmith_ofm::properties::{Data, List, Properties, Value};
use serde_yaml::{Mapping, Number, Value as Yaml};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::comment_check::{Comment, Going, comments, has_all, to_line_end};
use crate::frontmatter::extract_frontmatter;
use crate::list_edit::{Item, Key, Matching, Single, own_comments, same_items, skip, with_items};
use crate::save_pipeline::parse_frontmatter_mapping;

/// Why no property was changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotChangeable {
    #[error("the properties of the note cannot be read")]
    Unreadable,
    /// Its name.
    #[error("the property {0:?} cannot be changed without changing others")]
    NoPlace(String),
}

/// The note with these properties. Those that have the value already stay as they are written, and so do all others.
///
/// New ones go to the end of the properties. A note without properties gets some if there is a new one.
///
/// Of a list, the items that it has already stay as they are written, also in another order, and only the others are written.
pub fn set_properties(note: &str, properties: &Mapping) -> Result<String, NotChangeable> {
    set_told_properties(note, properties, &Mapping::new())
}

/// [`set_properties`] for somebody who was told these values, which may not be all that the note says. An item of a list that comes back
/// as it was told stays as it is written.
pub fn set_told_properties(
    note: &str,
    properties: &Mapping,
    told: &Mapping,
) -> Result<String, NotChangeable> {
    let changes = properties.iter().map(|(key, value)| match name_of(key) {
        Some(name) => Ok((name, Wanted::Is(value.clone()))),
        None => Err(NotChangeable::NoPlace(String::new())),
    });
    apply(note, &changes.collect::<Result<Vec<_>, _>>()?, told)
}

/// [`set_properties`] for changes that depend on what is there, or take something away. Only what `change` sets or removes is written.
pub fn change_properties(
    note: &str,
    change: impl FnOnce(&mut Changes),
) -> Result<String, NotChangeable> {
    let before = match yaml_of(note) {
        Some(yaml) => parse_frontmatter_mapping(&note[yaml]).ok_or(NotChangeable::Unreadable)?,
        None => Mapping::new(),
    };
    let mut changes = Changes::of(before);
    change(&mut changes);
    apply(note, &changes.made, &Mapping::new())
}

/// The properties of a note and what is to be changed in them.
///
/// What is asked for is written down here, and not found out by comparing before and after: a value that was read is not all that the
/// author has written, so a comparison can miss a change.
pub struct Changes {
    now: Mapping,
    /// By name, each once.
    made: Vec<(String, Wanted)>,
}

impl Changes {
    pub fn of(properties: Mapping) -> Self {
        Self {
            now: properties,
            made: Vec::new(),
        }
    }

    /// As it is with the changes so far.
    pub fn get(&self, name: &str) -> Option<&Yaml> {
        self.now.get(self.key(name))
    }

    pub fn set(&mut self, name: &str, value: impl Into<Yaml>) {
        let value = value.into();
        self.now.insert(self.key(name), value.clone());
        self.make(name, Wanted::Is(value));
    }

    pub fn remove(&mut self, name: &str) {
        self.now.shift_remove(self.key(name));
        self.make(name, Wanted::Gone);
    }

    /// Takes away the items of a list for which `goes` is true, and adds these at its end. All others stay as they are written, also if
    /// they say more than the values here. A single value counts as a list with one item. A list that gets empty goes away.
    pub fn change_items(&mut self, name: &str, goes: impl Fn(&Yaml) -> bool, new: Vec<Yaml>) {
        let (values, is_list) = match self.get(name).cloned() {
            None | Some(Yaml::Null) => (Vec::new(), true),
            Some(Yaml::Sequence(items)) => (items, true),
            Some(one) => (vec![one], false),
        };
        let made = self.made.iter().find(|(other, _)| other == name);
        let (items, was_list) = match made {
            None => ((0..values.len()).map(Item::Old).collect(), is_list),
            Some((_, Wanted::Items { items, was_list })) => (items.clone(), *was_list),
            Some(_) => (values.iter().cloned().map(Item::New).collect(), true),
        };
        let count = values.len();
        let mut all: Vec<_> = values.into_iter().zip(items).collect();
        all.retain(|(value, _)| !goes(value));
        if all.len() == count && new.is_empty() {
            return;
        }
        all.extend(
            new.into_iter()
                .map(|value| (value.clone(), Item::New(value))),
        );
        let (values, items): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        if values.is_empty() {
            self.now.shift_remove(self.key(name));
            self.make(name, Wanted::Emptied);
        } else if items.iter().all(|item| matches!(item, Item::New(_))) {
            self.set(name, values);
        } else {
            self.now.insert(self.key(name), values.into());
            self.make(name, Wanted::Items { items, was_list });
        }
    }

    /// The properties with the changes.
    pub fn into_properties(self) -> Mapping {
        self.now
    }

    fn make(&mut self, name: &str, wanted: Wanted) {
        self.made.retain(|(other, _)| other != name);
        self.made.push((name.to_string(), wanted));
    }

    /// Obsidian takes `1` for a name as well.
    fn key(&self, name: &str) -> Yaml {
        let mut known = self.now.keys();
        let known = known.find(|key| name_of(key).as_deref() == Some(name));
        known.cloned().unwrap_or_else(|| name.into())
    }
}

/// The note with `updated` set to this time, and `created` too if it is missing. None if it has no properties, or none that can be
/// changed safely.
pub(crate) fn with_dates(note: &str, time: &str) -> Option<String> {
    yaml_of(note)?;
    let changes = [
        ("created".to_string(), Wanted::AtLeast(time.into())),
        ("updated".to_string(), Wanted::OnItsLine(time.into())),
    ];
    apply(note, &changes, &Mapping::new()).ok()
}

/// Our reader of YAML takes `-0` for 0. Here it becomes -0 again, so that who sends back what we told changes nothing.
pub fn keep_negative_zeros(note: &str, properties: &mut Frontmatter) {
    let Some(yaml) = yaml_of(note).filter(|yaml| note[yaml.clone()].contains("-0")) else {
        return;
    };
    let top = &note[..note.len() - body_of(note).len()];
    let Ok(known) = Known::read(top, &yaml) else {
        return;
    };
    for (key, (_, value)) in known.values() {
        if let Some(told) = properties.fields.get_mut(key) {
            keep_negative_zero(value, told, note);
        }
    }
}

fn keep_negative_zero(found: Value, told: &mut Yaml, note: &str) {
    match (found.data(), told) {
        (Data::Number(number), Yaml::Number(told)) => {
            if number == 0.0 && number.is_sign_negative() {
                *told = Number::from(-0.0);
            }
        }
        (Data::List(found), Yaml::Sequence(told)) => {
            for (found, told) in found.zip(told) {
                keep_negative_zero(found, told, note);
            }
        }
        (Data::Mapping(found), Yaml::Mapping(told)) => {
            // By their names, as the two have them in another order.
            let mut found: HashMap<_, _> = found
                .map(|(key, value)| (Name::found(key, note), value))
                .collect();
            for (key, told) in told.iter_mut() {
                if let Some(found) = Name::told(key).and_then(|name| found.remove(&name)) {
                    keep_negative_zero(found, told, note);
                }
            }
        }
        _ => {}
    }
}

/// The name of an entry, so that both parsers have the same for it. `1`, `1.0` and `0x1` are the same number, but not the text `"1"`.
#[derive(PartialEq, Eq, Hash)]
enum Name {
    Text(String),
    /// The bits of an `f64`.
    Number(u64),
}

impl Name {
    fn found(key: Value, note: &str) -> Self {
        let written = note.get(key.span()).unwrap_or_default();
        let text = key.text().unwrap_or_default();
        // Our own reader says what of it is a number.
        let read = serde_yaml::from_str::<Yaml>(written).ok();
        read.filter(Yaml::is_number)
            .and_then(|number| Self::told(&number))
            .unwrap_or_else(|| Self::Text(text.to_string()))
    }

    fn told(key: &Yaml) -> Option<Self> {
        match key {
            Yaml::Number(number) => Some(Self::Number(number.as_f64()?.to_bits())),
            Yaml::Null => Some(Self::Text(String::new())),
            key => name_of(key).map(Self::Text),
        }
    }
}

/// A new note with these properties. The lines of the properties end like those of the text.
pub fn note_with(properties: &Mapping, body: &str) -> Result<String, serde_yaml::Error> {
    let end = line_ending(body).unwrap_or("\n");
    let yaml = match properties.is_empty() {
        true => String::new(),
        false => serde_yaml::to_string(properties)?.replace('\n', end),
    };
    Ok(format!("---{end}{yaml}---{end}{body}"))
}

/// The note with this text at its end, on a line of its own. The text gets the line endings of the note.
pub fn append_text(note: &str, text: &str) -> String {
    let own = line_ending(note);
    let text = match own {
        Some("\r\n") => text.replace("\r\n", "\n").replace('\n', "\r\n"),
        Some("\n") => text.replace("\r\n", "\n"),
        _ => text.to_string(),
    };
    let end = own.or(line_ending(&text)).unwrap_or("\n");
    let separator = if ends_with_line(note) { "" } else { end };
    format!("{note}{separator}{text}")
}

/// Whether what is added to this text starts on a new line.
pub fn ends_with_line(text: &str) -> bool {
    text.trim_start_matches(BOM).is_empty() || text.ends_with(['\n', '\r'])
}

/// How the last line that has an end ends. None if there is no such line. A CR alone is never written, as other programs and our
/// own reading of properties do not take it for the end of a line. So it does not count here.
pub fn line_ending(text: &str) -> Option<&'static str> {
    text.rfind('\n').map(|last| ending_at(text, last))
}

const BOM: char = '\u{feff}';

/// What has to be true of a property.
enum Wanted {
    Gone,
    /// It is gone, as its list has no items any more. The comments that are on lines of their own in it stay.
    Emptied,
    Is(Yaml),
    /// A list with these items. `was_list` is false if it was a single value, which is its first item now.
    Items {
        items: Vec<Item>,
        was_list: bool,
    },
    /// It is there. If it is not, it gets this value.
    AtLeast(Yaml),
    /// It is this one, but one that has more than one line, or is more than a value, is not replaced.
    OnItsLine(Yaml),
}

/// How new values are written. The first is what people write. The second is understood by every parser.
#[derive(Clone, Copy)]
pub(crate) enum Style {
    Yaml,
    Json,
}

/// Whether a list is changed where it is, or written as a whole.
#[derive(Clone, Copy, PartialEq)]
enum Lists {
    InPlace,
    /// In place, but a text below `|+` or `>+` is written anew if it was the last item or is it now, see `new_ends`.
    NewEnd,
    Whole,
}

fn apply(
    note: &str,
    changes: &[(String, Wanted)],
    told: &Mapping,
) -> Result<String, NotChangeable> {
    if changes.is_empty() {
        return Ok(note.to_string());
    }
    let with = |lists, style| apply_with(note, changes, told, lists, style);
    with(Lists::InPlace, Style::Yaml)
        .or_else(|_| with(Lists::InPlace, Style::Json))
        .or_else(|_| with(Lists::NewEnd, Style::Yaml))
        .or_else(|_| with(Lists::Whole, Style::Yaml))
        .or_else(|_| with(Lists::Whole, Style::Json))
}

fn apply_with(
    note: &str,
    all: &[(String, Wanted)],
    told: &Mapping,
    lists: Lists,
    style: Style,
) -> Result<String, NotChangeable> {
    let Some(yaml) = yaml_of(note) else {
        return add_all(note, all, style);
    };
    let body = note.len() - body_of(note).len();
    let before = Known::read(&note[..body], &yaml)?;
    let places = before.places(note, &yaml)?;

    let mut splices: Vec<(Range<usize>, String)> = Vec::new();
    let mut added = String::new();
    let end = line_ending(&note[..yaml.end]).unwrap_or("\n");
    let new_items: Vec<_> = all
        .iter()
        .map(
            |(key, wanted)| match (places.of.get(key.as_str()), wanted) {
                (Some(place), Wanted::Is(Yaml::Sequence(new))) => {
                    place.items(note, new, told.get(key.as_str()))
                }
                _ => None,
            },
        )
        .collect();
    let changes: Vec<_> = all
        .iter()
        .zip(&new_items)
        .map(|((key, wanted), items)| (key.as_str(), items.as_ref().unwrap_or(wanted)))
        .collect();
    let going = places.comments_that_go(note, &changes);
    for (&(key, wanted), (_, asked)) in changes.iter().zip(all) {
        let place = places.of.get(key);
        match (place, wanted) {
            (None, Wanted::Gone | Wanted::Emptied) | (Some(_), Wanted::AtLeast(_)) => {}
            (Some(place), Wanted::Is(value)) if place.is(value, note) => {}
            (None, Wanted::Is(value) | Wanted::AtLeast(value) | Wanted::OnItsLine(value)) => {
                added.push_str(places.indent);
                added.push_str(&line_of(key, value, style, end, places.indent)?);
            }
            (Some(place), Wanted::Gone) => {
                splices.push((place.lines(note, key, places.indent)?, String::new()));
            }
            (Some(place), Wanted::Emptied) => {
                let comments = place.own_comments(note, key, places.indent)?;
                splices.push((place.lines(note, key, places.indent)?, comments));
            }
            (Some(place), Wanted::Is(value)) => {
                splices.push(place.replace(note, key, value, style, places.indent, false)?);
            }
            (None, Wanted::Items { .. }) => return Err(NotChangeable::NoPlace(key.to_string())),
            (Some(place), Wanted::Items { items, was_list }) => {
                let asked = match asked {
                    Wanted::Is(Yaml::Sequence(asked)) => Some(&asked[..]),
                    _ => None,
                };
                let whole = match lists {
                    Lists::InPlace => None,
                    Lists::NewEnd => Some(place.new_ends(note, key, items, *was_list)?),
                    Lists::Whole => Some(place.whole_list(note, key, items, *was_list, asked)?),
                };
                let items = whole.as_deref().unwrap_or(items);
                let how = (lists, style);
                splices.push(place.change_items(
                    note,
                    key,
                    items,
                    *was_list,
                    how,
                    places.indent,
                )?);
            }
            (Some(place), Wanted::OnItsLine(value)) => {
                splices.push(place.replace(note, key, value, style, places.indent, true)?);
            }
        }
    }
    splices.sort_by_key(|(range, _)| range.start);
    splices.push((yaml.end..yaml.end, added));

    let mut changed = String::with_capacity(note.len() + 64);
    let mut at = 0;
    for (range, text) in splices {
        let kept = note.get(at..range.start).ok_or(NotChangeable::Unreadable)?;
        changed.push_str(kept);
        changed.push_str(&text);
        at = range.end;
    }
    changed.push_str(&note[at..]);
    let old = Before {
        note,
        yaml,
        known: before,
        going,
    };
    check(old, &changed, note.len() - body, &changes)?;
    Ok(changed)
}

/// For a note without properties.
fn add_all(
    note: &str,
    changes: &[(String, Wanted)],
    style: Style,
) -> Result<String, NotChangeable> {
    let text = note.trim_start_matches(BOM);
    // For Obsidian it can have some all the same, as with a space behind a fence. They must not become text.
    if text.starts_with("---") {
        let found = notesmith_ofm::parse(note).and_then(|it| metadata::extract(&it, "", &NoFiles));
        if !found.is_ok_and(|found| found.frontmatter.is_none()) {
            return Err(NotChangeable::Unreadable);
        }
    }
    let end = line_ending(note).unwrap_or("\n");
    let mut lines = String::new();
    for (key, wanted) in changes {
        if let Wanted::Is(value) = wanted {
            lines.push_str(&line_of(key, value, style, end, "")?);
        }
    }
    if lines.is_empty() {
        return Ok(note.to_string());
    }
    let marks = &note[..note.len() - text.len()];
    let changed = format!("{marks}---{end}{lines}---{end}{text}");
    let start = marks.len();
    let old = Before {
        note,
        yaml: start..start,
        known: Known { properties: None },
        going: Going::default(),
    };
    let changes: Vec<_> = changes.iter().map(|(key, it)| (key.as_str(), it)).collect();
    check(old, &changed, text.len(), &changes)?;
    Ok(changed)
}

/// The note before a change.
struct Before<'n> {
    note: &'n str,
    yaml: Range<usize>,
    known: Known<'n>,
    /// The comments that are meant to go.
    going: Going,
}

/// Reads the result again: the text is the same, of the properties only the changed ones are different, and no comment got lost, or has come
/// to say more or less. Every change comes through here before anything is written. So what the code above does wrong is refused.
fn check(
    before: Before,
    changed: &str,
    body: usize,
    changes: &[(&str, &Wanted)],
) -> Result<(), NotChangeable> {
    let first = changes.first().map(|(key, _)| key.to_string());
    let error = NotChangeable::NoPlace(first.unwrap_or_default());
    let Some(yaml) = yaml_of(changed).filter(|_| body_of(changed).len() == body) else {
        return Err(error);
    };
    let after = Known::read(&changed[..changed.len() - body], &yaml);
    let after = after.map_err(|_| error.clone())?;
    let note = before.note;
    let comments_before = before.known.comments(note, &before.yaml);
    let both = comments_before.zip(after.comments(changed, &yaml));
    let has_comments = both.is_some_and(|(old, new)| has_all(note, &old, before.going, &new));
    if !has_comments || note[note.len() - body..] != changed[changed.len() - body..] {
        return Err(error);
    }
    let (mut before, mut after) = (before.known.values(), after.values());
    for &(key, wanted) in changes {
        let (old, new) = (before.remove(key), after.remove(key));
        let is_right = match (wanted, old, new) {
            (Wanted::Gone | Wanted::Emptied, _, None) => true,
            (Wanted::AtLeast(_), Some((_, old)), Some((_, new))) => is_same(old, new),
            (Wanted::Items { items, was_list }, Some((_, old)), Some((_, new))) => {
                has_items(new, items, old, *was_list, changed)
            }
            (
                Wanted::Is(value) | Wanted::AtLeast(value) | Wanted::OnItsLine(value),
                _,
                Some((name, new)),
            ) => is(name.end, new, value, changed),
            _ => false,
        };
        if !is_right {
            return Err(NotChangeable::NoPlace(key.to_string()));
        }
    }
    // Whole lines. Empty lines below belong to nobody.
    let written = |note: &str, name: &Range<usize>, value: Value| {
        let all = line_start(note, name.start)..value.span().end.max(name.end);
        note.get(to_line_end(note, all, note.len()))
            .map(str::to_string)
    };
    let stays = |(key, (old_name, old)): (&&str, &(Range<usize>, Value))| {
        after.get(key).is_some_and(|(name, new)| {
            is_same(*old, *new) && written(note, old_name, *old) == written(changed, name, *new)
        })
    };
    match before.len() == after.len() && before.iter().all(stays) {
        true => Ok(()),
        false => Err(error),
    }
}

/// Whether the list has these items, of which some are those of `old`.
fn has_items(new: Value, items: &[Item], old: Value, was_list: bool, note: &str) -> bool {
    let Data::List(list) = new.data() else {
        return false;
    };
    let old: Vec<_> = match old.data() {
        Data::List(old) if was_list => old.collect(),
        _ => vec![old],
    };
    let mut items = items.iter();
    list.len() == items.len()
        && items_of(list, new.span().start)
            .zip(&mut items)
            .all(|((start, new), item)| match item {
                Item::Old(at) => old.get(*at).is_some_and(|old| is_same(*old, new)),
                Item::New(value) => is(start, new, value, note),
            })
}

/// What the properties of a note say. None if there are only comments and empty lines.
struct Known<'n> {
    properties: Option<Properties<'n>>,
}

impl<'n> Known<'n> {
    /// `top` is the note up to the end of its properties, so that a long text below takes no time.
    fn read(top: &'n str, yaml: &Range<usize>) -> Result<Self, NotChangeable> {
        if top[yaml.clone()]
            .split(['\n', '\r'])
            .all(is_blank_or_comment)
        {
            return Ok(Self { properties: None });
        }
        let tree = notesmith_ofm::parse(top).map_err(|_| NotChangeable::Unreadable)?;
        let found =
            metadata::extract(&tree, "", &NoFiles).map_err(|_| NotChangeable::Unreadable)?;
        let found = found.frontmatter.ok_or(NotChangeable::Unreadable)?;
        // The parser can see the end of the properties elsewhere. Then the places would be those of something else.
        let rest = top.get(found.position.end.byte as usize..);
        if !rest.is_some_and(|rest| rest.trim().is_empty()) {
            return Err(NotChangeable::Unreadable);
        }
        match found.properties {
            Ok(properties) => Ok(Self {
                properties: Some(properties),
            }),
            Err(_) => Err(NotChangeable::Unreadable),
        }
    }

    /// By name, each with the place of its name.
    fn values(&self) -> HashMap<&str, (Range<usize>, Value<'_>)> {
        let all = self.properties.iter().flat_map(|all| all.iter());
        all.map(|(key, value)| {
            let name = key.text().unwrap_or_default();
            (name, (key.span(), value))
        })
        .collect()
    }

    /// `note` is the one that was read, and `yaml` the place of its properties.
    fn comments<'t>(&'t self, note: &'t str, yaml: &Range<usize>) -> Option<Vec<Comment<'t>>> {
        let all = self.properties.iter().flat_map(|all| all.iter());
        comments(note, yaml.clone(), all)
    }

    fn places<'t>(
        &self,
        note: &'t str,
        yaml: &Range<usize>,
    ) -> Result<Places<'_, 't>, NotChangeable> {
        let mut places = Places {
            of: HashMap::new(),
            indent: "",
        };
        let Some(properties) = &self.properties else {
            return Ok(places);
        };
        for (key, value) in properties.iter() {
            let place = Place {
                key: key.span(),
                value,
            };
            places.of.insert(key.text().unwrap_or_default(), place);
        }
        let first = places.of.values().map(|place| place.key.start).min();
        // Before the first name there are only comments, unless all of them are in `{…}` or it is written in some other rare way.
        let above = first.and_then(|first| note.get(yaml.start..first));
        let above = above.ok_or(NotChangeable::Unreadable)?;
        let line = above.rfind(['\n', '\r']).map_or(0, |at| at + 1);
        let (above, indent) = above.split_at(line);
        let is_indent = indent.bytes().all(|byte| byte == b' ');
        if !is_indent || !above.split(['\n', '\r']).all(is_blank_or_comment) {
            return Err(NotChangeable::Unreadable);
        }
        places.indent = indent;
        Ok(places)
    }
}

struct Places<'p, 't> {
    of: HashMap<&'p str, Place<'p>>,
    /// What each name has before it.
    indent: &'t str,
}

impl Places<'_, '_> {
    /// Which comments go with these changes. That only depends on what is asked for: a comment on the line of an item, or behind a single
    /// value, goes with it, and one on a line of its own stays if it is not in a value that goes.
    fn comments_that_go(&self, note: &str, changes: &[(&str, &Wanted)]) -> Going {
        let mut going = Going::default();
        for (key, wanted) in changes {
            let Some(place) = self.of.get(key) else {
                continue;
            };
            let value = place.value.span();
            let all = place.key.start..value.end.max(place.key.end);
            let items = place.places_of_items(note);
            let mut without = |stays: &dyn Fn(usize) -> bool| {
                if let Some(items) = &items {
                    going.with_items(note, &value, items, stays);
                }
            };
            match (wanted, place.value.data()) {
                (Wanted::AtLeast(_) | Wanted::OnItsLine(_), _) => {}
                (Wanted::Gone, _) => going.with_lines(note, all),
                (Wanted::Emptied, _) => {
                    without(&|_| false);
                    going.behind(note, all);
                }
                (Wanted::Is(new), _) if place.is(new, note) => {}
                (Wanted::Is(_), Data::List(_)) => without(&|_| false),
                // Of entries, nobody knows here which of them stay.
                (Wanted::Is(Yaml::Mapping(_) | Yaml::Tagged(_)), _) => {}
                (Wanted::Is(_), Data::Mapping(_)) => going.within(value),
                (Wanted::Is(_), _) => {}
                (Wanted::Items { items, was_list }, data) => {
                    let stay = items.iter().filter_map(|item| match item {
                        Item::Old(at) => Some(*at),
                        Item::New(_) => None,
                    });
                    let stay: HashSet<_> = stay.collect();
                    if *was_list {
                        without(&|at| stay.contains(&at));
                    } else if stay.is_empty() && !matches!(data, Data::Null) {
                        going.behind(note, value);
                    }
                }
            }
        }
        going
    }
}

struct Place<'p> {
    key: Range<usize>,
    value: Value<'p>,
}

impl Place<'_> {
    fn is(&self, wanted: &Yaml, note: &str) -> bool {
        is(self.key.end, self.value, wanted, note)
    }

    /// The items of a new list, with those of the old one that are the same. None if the value is this list already.
    fn items(&self, note: &str, new: &[Yaml], told: Option<&Yaml>) -> Option<Wanted> {
        if self.is(&new.to_vec().into(), note) {
            return None;
        }
        let was_list = matches!(self.value.data(), Data::List(_));
        let old = match self.value.data() {
            Data::Null => Vec::new(),
            _ => self.old_items(note, was_list),
        };
        let told = match told {
            Some(Yaml::Sequence(told)) if was_list => told,
            Some(told) if !was_list => std::slice::from_ref(told),
            _ => &[],
        };
        let is_old = |at: usize, new: &Yaml| {
            let (start, value) = old[at];
            is(start, value, new, note)
        };
        let keys = old.iter();
        let items = same_items(
            new,
            Matching {
                told,
                keys: keys
                    .map(|(start, it)| found_key(*start, *it, note))
                    .collect(),
                key_of: wanted_key,
                is: is_old,
            },
        );
        Some(Wanted::Items { items, was_list })
    }

    /// The items, each with the place where the one before it ends.
    fn old_items(&self, note: &str, was_list: bool) -> Vec<(usize, Value<'_>)> {
        match self.value.data() {
            Data::List(old) if was_list => {
                let mut start = self.value.span().start;
                if note[start..].starts_with('*') {
                    // The items are elsewhere.
                    let first = old.clone().next().map_or(0, |first| first.span().start);
                    start = note[..first].rfind(['\n', '[']).unwrap_or(0);
                }
                items_of(old, start).collect()
            }
            _ => vec![(self.key.end, self.value)],
        }
    }

    /// The places of the items. None if the value is no list here, or is an alias.
    fn places_of_items(&self, note: &str) -> Option<Vec<Range<usize>>> {
        let span = self.value.span();
        match self.value.data() {
            Data::List(old) if !note[span.start..].starts_with('*') => {
                Some(old.map(|value| value.span()).collect())
            }
            _ => None,
        }
    }

    fn change_items(
        &self,
        note: &str,
        key: &str,
        items: &[Item],
        was_list: bool,
        (lists, style): (Lists, Style),
        indent: &str,
    ) -> Result<(Range<usize>, String), NotChangeable> {
        let error = || NotChangeable::NoPlace(key.to_string());
        let start = self.after_colon(note, key, indent)?;
        let end = self.end(note, start);
        let span = self.value.span();
        self.has_clear_comments(note, start)?;
        let written = &note[start..end];
        if was_list {
            let old = self.places_of_items(note).filter(|_| lists != Lists::Whole);
            if let Some(old) = old.filter(|old| !old.is_empty() || has_comment(written)) {
                // Who sets a list does not ask for its tag.
                let above = without_tag(&note[start..span.start]);
                let changed = with_items(note, &above, span, &old, items, style, indent);
                let (end, text) = changed.ok_or_else(error)?;
                return Ok((start..end, text));
            }
            // All of it is written, so no comment may be in it.
            let all = match note[span.start..].starts_with('-') {
                true => start..self.lines(note, key, indent)?.end,
                false => start..end,
            };
            let has_old = items.iter().any(|item| matches!(item, Item::Old(_)));
            if has_old || has_comment(&note[all]) {
                return Err(error());
            }
        }
        let value = match span.is_empty() {
            true => start..end,
            false => skip(note, start).min(end)..end,
        };
        // Between its anchor and the value.
        if note.get(value.start..span.start).is_some_and(has_comment) {
            return Err(error());
        }
        let single = Single {
            start,
            value,
            has_comment: !was_list && !matches!(self.value.data(), Data::Null),
        };
        single.with(note, items, style, indent).ok_or_else(error)
    }

    /// The comments in the value that are on lines of their own.
    fn own_comments(&self, note: &str, key: &str, indent: &str) -> Result<String, NotChangeable> {
        let start = self.after_colon(note, key, indent)?;
        let span = self.value.span();
        let error = || NotChangeable::NoPlace(key.to_string());
        self.has_clear_comments(note, start)?;
        let mut comments = String::new();
        if !span.is_empty() {
            // Not that on the line of the name. The last line is that of the value.
            let mut lines = note[start..span.start].split_inclusive('\n').skip(1);
            for line in lines.by_ref().filter(|line| line.ends_with('\n')) {
                if line.trim_start().starts_with('#') {
                    comments.push_str(line);
                } else if has_comment(line) {
                    return Err(error());
                }
            }
        }
        if let Some(old) = self.places_of_items(note) {
            let own = own_comments(note, &span, &old);
            comments.push_str(&own.ok_or_else(error)?);
        }
        Ok(comments)
    }

    /// For some programs a CR alone ends a comment, and for others it does not. So nobody can say what is a comment then.
    fn has_clear_comments(&self, note: &str, start: usize) -> Result<(), NotChangeable> {
        let rest = &note[self.end(note, start)..];
        let line = rest.split_inclusive('\n').next().unwrap_or_default();
        let all = &note[start..note.len() - rest.len() + line.len()];
        match has_comment(all) && all.replace("\r\n", "").contains('\r') {
            true => Err(NotChangeable::Unreadable),
            false => Ok(()),
        }
    }

    /// A text below `|+` or `>+` is read with fewer empty lines at the end of the properties. So it is another text at any other place, and
    /// is written in another way there.
    fn new_ends(
        &self,
        note: &str,
        key: &str,
        items: &[Item],
        was_list: bool,
    ) -> Result<Vec<Item>, NotChangeable> {
        let old = self.old_items(note, was_list);
        let is_end = |(to, item): (usize, &Item)| match item {
            Item::Old(at) => {
                let written = old.get(*at).and_then(|(_, value)| note.get(value.span()));
                let first = written.unwrap_or_default().split('\n').next();
                // A comment on its first line would get lost.
                let is_below = first.is_some_and(|it| {
                    it.starts_with(['|', '>']) && it.contains('+') && !it.contains('#')
                });
                is_below && (at + 1 == old.len() || to + 1 == items.len())
            }
            Item::New(_) => false,
        };
        let mut items = items.to_vec();
        for to in 0..items.len() {
            if is_end((to, &items[to])) {
                items[to] = self
                    .whole_list(note, key, &items[to..=to], was_list, None)?
                    .remove(0);
            }
        }
        Ok(items)
    }

    /// The items as values, which are `asked` for if that is known. If not, only plain texts are sure to be the same then.
    fn whole_list(
        &self,
        note: &str,
        key: &str,
        items: &[Item],
        was_list: bool,
        asked: Option<&[Yaml]>,
    ) -> Result<Vec<Item>, NotChangeable> {
        let old = self.old_items(note, was_list);
        let value = |(to, item): (usize, &Item)| match item {
            Item::New(value) => Some(Item::New(value.clone())),
            Item::Old(at) => {
                let (start, value) = *old.get(*at)?;
                let new = match asked {
                    Some(asked) => asked.get(to)?.clone(),
                    None => value.text()?.into(),
                };
                // Somebody can have been told less than it says. Then nobody asked for the value to be lost.
                is(start, value, &new, note).then_some(Item::New(new))
            }
        };
        let values: Option<Vec<_>> = items.iter().enumerate().map(value).collect();
        values.ok_or_else(|| NotChangeable::NoPlace(key.to_string()))
    }

    /// Where the value can start: behind the colon.
    fn after_colon(&self, note: &str, key: &str, indent: &str) -> Result<usize, NotChangeable> {
        let line = line_start(note, self.key.start);
        let rest = note[self.key.end..].trim_start_matches([' ', '\t']);
        if &note[line..self.key.start] != indent || !rest.starts_with(':') {
            return Err(NotChangeable::NoPlace(key.to_string()));
        }
        Ok(note.len() - rest.len() + 1)
    }

    /// Where the value ends. Empty lines below belong to nobody.
    fn end(&self, note: &str, start: usize) -> usize {
        let end = self.value.span().end.max(start);
        // Not of other kinds of spaces, which are a part of a text.
        let value = note[start..end].trim_end_matches([' ', '\t', '\n', '\r']);
        start + value.len()
    }

    /// Its lines, with the comment behind it, but without those above and below.
    fn lines(&self, note: &str, key: &str, indent: &str) -> Result<Range<usize>, NotChangeable> {
        let start = self.after_colon(note, key, indent)?;
        let end = self.end(note, start);
        let line_end = note[end..].find(['\n', '\r']).map_or(note.len(), |at| {
            let at = end + at;
            at + break_after(note, at).len()
        });
        Ok(line_start(note, self.key.start)..line_end)
    }

    fn replace(
        &self,
        note: &str,
        key: &str,
        new: &Yaml,
        style: Style,
        indent: &str,
        only_on_its_line: bool,
    ) -> Result<(Range<usize>, String), NotChangeable> {
        let error = || NotChangeable::NoPlace(key.to_string());
        let start = self.after_colon(note, key, indent)?;
        if let Some((range, before)) = self.on_one_line(note, start, only_on_its_line) {
            if has_comment(&note[start..range.start]) {
                self.has_clear_comments(note, start)?;
            }
            if !matches!(new, Yaml::Sequence(_) | Yaml::Mapping(_) | Yaml::Tagged(_)) {
                let old = &note[range.clone()];
                let value = short(new, old, style).ok_or_else(error)?;
                return Ok((range, format!("{before}{value}")));
            }
        }
        if only_on_its_line {
            return Err(error());
        }
        let line_end = note[start..].find('\n');
        let line_end = line_end.map_or("\n", |at| ending_at(note, start + at));
        let line = self.lines(note, key, indent)?;
        let has_comments = match self.value.data() {
            Data::List(_) => has_comment(&note[start..line.end]),
            _ => note
                .get(start..self.value.span().start)
                .is_some_and(has_comment),
        };
        if has_comments {
            return self.replace_with_comments(note, key, new, style, indent);
        }
        let value = value_of(new, style).ok_or_else(error)?;
        let value = value.replace('\n', &format!("{line_end}{indent}"));
        Ok((start..self.end(note, start), value))
    }

    /// A value that is no list, in place of one that has comments in it or above it. In a list, those on the lines of the items go with
    /// them. All others stay.
    fn replace_with_comments(
        &self,
        note: &str,
        key: &str,
        new: &Yaml,
        style: Style,
        indent: &str,
    ) -> Result<(Range<usize>, String), NotChangeable> {
        let error = || NotChangeable::NoPlace(key.to_string());
        let start = self.after_colon(note, key, indent)?;
        let line_end = note[start..].find('\n').ok_or_else(error)?;
        let line_end = ending_at(note, start + line_end);
        let own = self.own_comments(note, key, indent)?;

        let span = self.value.span();
        let line = |at: usize| note[at..].split(['\n', '\r']).next().unwrap_or_default();
        // Those on the line of the name, behind the `[` and behind the value. Only one of them has a place.
        let above = note[start..span.start].split(['\n', '\r']).next();
        let above = above.unwrap_or_default();
        let hash = above.find('#').unwrap_or(above.len());
        let anchor = above[..hash].trim_end_matches([' ', '\t']).len();
        let is_list = matches!(self.value.data(), Data::List(_));
        let mut comments = vec![&above[anchor..]];
        if is_list && note[span.start..].starts_with('[') {
            comments.push(line(span.start + 1));
        }
        if !is_list || !note[span.start..].starts_with('-') {
            comments.push(line(self.end(note, start)));
        }
        comments.retain(|comment| comment.trim_start().starts_with('#'));
        let comment = match comments[..] {
            [] => "",
            [one] => one,
            _ => return Err(error()),
        };

        let value = value_of(new, style).ok_or_else(error)?;
        let value = value.replace('\n', &format!("{line_end}{indent}"));
        let mut changed = match value.starts_with(line_end) {
            true => format!("{comment}{value}"),
            false => format!("{value}{comment}"),
        };
        changed.push_str(line_end);
        changed.push_str(&own);
        Ok((start..self.lines(note, key, indent)?.end, changed))
    }

    /// Where the value is, if it is only a text, a number or the like without an anchor or a tag, and all on one line. That can be the line
    /// of its name only, or also one below, with comments above it. Also what has to be before a new one.
    fn on_one_line(
        &self,
        note: &str,
        start: usize,
        only_on_its_line: bool,
    ) -> Option<(Range<usize>, &'static str)> {
        if matches!(self.value.data(), Data::List(_) | Data::Mapping(_)) {
            return None;
        }
        let span = self.value.span();
        if span.is_empty() {
            let rest = note[start..].split(['\n', '\r']).next().unwrap_or_default();
            let is_free = rest.is_empty() || rest.starts_with([' ', '\t']);
            return (is_free && is_blank_or_comment(rest)).then_some((start..start, " "));
        }
        let between = note.get(start..span.start)?;
        let old = &note[span.clone()];
        let is_simple = !between.is_empty()
            && match only_on_its_line {
                true => between.bytes().all(|byte| matches!(byte, b' ' | b'\t')),
                false => skip(note, start) == span.start,
            }
            && !old.contains(['\n', '\r'])
            && !old.starts_with(['*', '|', '>', '&', '!']);
        is_simple.then_some((span, ""))
    }
}

/// A value on one line, with the quotes of the old one.
fn short(new: &Yaml, old: &str, style: Style) -> Option<String> {
    let quoted = |text: &str| json(&text.into());
    if let Yaml::String(text) = new {
        if old.starts_with('\'') && matches!(style, Style::Yaml) && !text.contains(char::is_control)
        {
            return Some(format!("'{}'", text.replace('\'', "''")));
        }
        if old.starts_with('"') {
            return quoted(text);
        }
    }
    let value = value_of(new, style)?;
    match new {
        Yaml::String(text) if value.contains('\n') => quoted(text),
        _ => Some(value.trim_start().to_string()),
    }
}

/// The value as JSON, which is YAML too if the signs are escaped that YAML does not allow, or that end a line in it.
pub(crate) fn json(value: &Yaml) -> Option<String> {
    let text = serde_json::to_string(value).ok()?;
    let is_special = |it: char| matches!(it, '\u{7f}'..='\u{9f}' | '\u{2028}' | '\u{2029}' | BOM);
    let mut escaped = String::with_capacity(text.len());
    for it in text.chars() {
        match is_special(it) {
            true => escaped.push_str(&format!("\\u{:04x}", it as u32)),
            false => escaped.push(it),
        }
    }
    Some(escaped)
}

/// What is behind the colon, with `\n` between lines.
pub(crate) fn value_of(value: &Yaml, style: Style) -> Option<String> {
    if matches!(style, Style::Json) || ends_a_line(value) {
        return Some(format!(" {}", json(value)?));
    }
    let one = Mapping::from_iter([("k".into(), value.clone())]);
    let text = serde_yaml::to_string(&one).ok()?;
    Some(text.strip_prefix("k:")?.trim_end_matches('\n').to_string())
}

/// Whether a text in it has a line ending at its end. Below `|` that depends on what comes after it, so it is written in quotes.
pub(crate) fn ends_a_line(value: &Yaml) -> bool {
    match value {
        Yaml::String(text) => text.ends_with('\n'),
        Yaml::Sequence(items) => items.iter().any(ends_a_line),
        Yaml::Mapping(entries) => entries.values().any(ends_a_line),
        _ => false,
    }
}

/// The lines of a new property.
fn line_of(
    key: &str,
    value: &Yaml,
    style: Style,
    end: &str,
    indent: &str,
) -> Result<String, NotChangeable> {
    let name = match style {
        Style::Json => json(&key.into()),
        Style::Yaml => {
            let one = Mapping::from_iter([(key.into(), Yaml::Null)]);
            let text = serde_yaml::to_string(&one).ok();
            text.and_then(|text| text.strip_suffix(": null\n").map(str::to_string))
        }
    };
    let parts = name.zip(value_of(value, style));
    let (name, value) = parts.ok_or_else(|| NotChangeable::NoPlace(key.to_string()))?;
    let value = value.replace('\n', &format!("{end}{indent}"));
    Ok(format!("{name}:{value}{end}"))
}

/// The bytes between the fences.
fn yaml_of(note: &str) -> Option<Range<usize>> {
    extract_frontmatter(note.trim_start_matches(BOM)).0?;
    let top = &note[..note.len() - body_of(note).len()];
    let first = top.find(['\n', '\r'])?;
    let start = first + break_after(top, first).len();
    let last = top.trim_end_matches(['\n', '\r']);
    let end = line_start(top, last.len());
    (start <= end).then_some(start..end)
}

/// What is below the properties. A byte order mark at the start does not hide them from Obsidian.
fn body_of(note: &str) -> &str {
    extract_frontmatter(note.trim_start_matches(BOM)).1
}

pub(crate) fn is_blank_or_comment(line: &str) -> bool {
    let line = line.trim_start_matches([' ', '\t']);
    line.is_empty() || line.starts_with('#')
}

pub(crate) fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind(['\n', '\r']).map_or(0, |at| at + 1)
}

/// The line ending that starts here.
pub(crate) fn break_after(text: &str, at: usize) -> &'static str {
    match &text.as_bytes()[at..] {
        [b'\r', b'\n', ..] => "\r\n",
        [b'\r', ..] => "\r",
        _ => "\n",
    }
}

/// The kind of the line ending with this `\n`.
pub(crate) fn ending_at(text: &str, line_feed: usize) -> &'static str {
    match text[..line_feed].ends_with('\r') {
        true => "\r\n",
        false => "\n",
    }
}

/// Both read by the same parser. No value is deeper than that parser allows, so this can call itself.
fn is_same(one: Value, other: Value) -> bool {
    match (one.data(), other.data()) {
        (Data::Null, Data::Null) => true,
        (Data::Bool(one), Data::Bool(other)) => one == other,
        (Data::Number(one), Data::Number(other)) => one.to_bits() == other.to_bits(),
        (Data::Text(one), Data::Text(other)) => one == other,
        (Data::List(one), Data::List(other)) => {
            one.len() == other.len() && one.zip(other).all(|(one, other)| is_same(one, other))
        }
        (Data::Mapping(one), Data::Mapping(other)) => {
            one.len() == other.len()
                && one.zip(other).all(|((key, one), (other_key, other))| {
                    key.text() == other_key.text() && is_same(one, other)
                })
        }
        _ => false,
    }
}

/// The items, each with the place where the one before it ends.
fn items_of(list: List, start: usize) -> impl Iterator<Item = (usize, Value)> {
    list.scan(start, |end, value| {
        let start = std::mem::replace(end, value.span().end);
        Some((start, value))
    })
}

/// Whether the value has a tag, such as `!t`, or is an alias. `start` is where the name or the value before it ends. Only what is between
/// them is read, so that a long line is not read again for each value in it.
fn has_mark(note: &str, start: usize, value: &Range<usize>) -> bool {
    let (Some(before), Some(written)) = (note.get(start..value.start), note.get(value.clone()))
    else {
        return true;
    };
    has_tag(before) || written.starts_with('*')
}

/// Whether there is a tag between two values.
fn has_tag(between: &str) -> bool {
    let mut rest = between;
    loop {
        rest = rest.trim_start_matches(|it: char| !matches!(it, '#' | '&' | '!'));
        rest = match rest.chars().next() {
            None => return false,
            Some('!') => return true,
            Some('#') => rest.trim_start_matches(|it| !matches!(it, '\n' | '\r')),
            // An anchor can have a `!` in its name.
            _ => rest.trim_start_matches(|it: char| !it.is_whitespace()),
        };
    }
}

/// What is before a value, without the tag.
fn without_tag(above: &str) -> String {
    let mut at = 0;
    loop {
        at = skip(above, at);
        let mark = above[at..].split([' ', '\t', '\n', '\r']).next();
        match mark.filter(|mark| !mark.is_empty()) {
            None => return above.to_string(),
            Some(mark) if mark.starts_with('!') => {
                let before = above[..at].trim_end_matches([' ', '\t']);
                return format!("{before}{}", &above[at + mark.len()..]);
            }
            Some(mark) => at += mark.len(),
        }
    }
}

/// Whether there may be a comment in it.
fn has_comment(written: &str) -> bool {
    let mut marks = written.match_indices('#');
    marks.any(|(at, _)| at == 0 || !written[..at].ends_with(|it: char| !it.is_whitespace()))
}

/// What the value can be looked up by among others, see [`wanted_key`]. None if there is no other value for which `is` is true.
fn found_key(start: usize, found: Value, note: &str) -> Option<Key> {
    let span = found.span();
    if has_mark(note, start, &span) {
        return None;
    }
    match found.data() {
        Data::Null => Some(Key::of("~".to_string())),
        Data::Bool(value) => Some(Key::of(value.to_string())),
        Data::Number(_) => {
            let (exact, rounded) = number_key(&note[span])?;
            let short = number_key(&format!("{rounded:?}"));
            Some(Key {
                is_rounded: short.is_some_and(|(short, _)| short != exact),
                exact,
                rounded: format!("{rounded:?}"),
            })
        }
        Data::Text(text) => Some(Key::of(format!("{text:?}"))),
        Data::List(items) => Key::of_all(
            items_of(items, span.start)
                .map(|(start, it)| Some((String::new(), found_key(start, it, note)?))),
        ),
        Data::Mapping(entries) => Key::of_all(entries.map(|(key, value)| {
            let name = format!("{:?}:", key.text().unwrap_or_default());
            Some((name, found_key(key.span().end, value, note)?))
        })),
        _ => None,
    }
}

fn wanted_key(wanted: &Yaml) -> Option<Key> {
    match wanted {
        Yaml::Null => Some(Key::of("~".to_string())),
        Yaml::Bool(value) => Some(Key::of(value.to_string())),
        Yaml::Number(number) => {
            let (exact, rounded) = number_key(&number.to_string())?;
            Some(Key {
                exact,
                rounded: format!("{rounded:?}"),
                is_rounded: number.is_f64(),
            })
        }
        Yaml::String(text) => Some(Key::of(format!("{text:?}"))),
        Yaml::Sequence(items) => Key::of_all(
            items
                .iter()
                .map(|it| Some((String::new(), wanted_key(it)?))),
        ),
        Yaml::Mapping(entries) => Key::of_all(
            entries
                .iter()
                .map(|(key, value)| Some((format!("{:?}:", name_of(key)?), wanted_key(value)?))),
        ),
        Yaml::Tagged(_) => None,
    }
}

/// A text for exactly this number, and the nearest `f64`. None if it is written in a way that is never the same as another number.
fn number_key(written: &str) -> Option<(String, f64)> {
    let special = match written {
        ".nan" => Some(f64::NAN),
        ".inf" => Some(f64::INFINITY),
        "-.inf" => Some(f64::NEG_INFINITY),
        _ => None,
    };
    if let Some(number) = special {
        return Some((written.to_string(), number));
    }
    let Decimal {
        is_negative,
        digits,
        exponent,
    } = Decimal::read(written)?;
    let sign = if is_negative { "-" } else { "" };
    Some((format!("{sign}{digits}e{exponent}"), written.parse().ok()?))
}

/// Whether this value of the note is the wanted one. `start` is where the name or the value before it ends.
fn is(start: usize, found: Value, wanted: &Yaml, note: &str) -> bool {
    let span = found.span();
    // Obsidian does not look at a tag, but for others the value is not the same with it.
    if has_mark(note, start, &span) {
        return false;
    }
    let written = &note[span.clone()];
    match (found.data(), wanted) {
        (Data::Null, Yaml::Null) => true,
        (Data::Bool(found), Yaml::Bool(wanted)) => found == *wanted,
        (Data::Number(_), Yaml::Number(wanted)) => is_number(written, wanted),
        (Data::Text(found), Yaml::String(wanted)) => found == wanted,
        (Data::List(found), Yaml::Sequence(wanted)) => {
            found.len() == wanted.len()
                && items_of(found, span.start)
                    .zip(wanted)
                    .all(|((start, found), wanted)| is(start, found, wanted, note))
        }
        (Data::Mapping(found), Yaml::Mapping(wanted)) => {
            let names: Option<HashMap<_, _>> = wanted
                .iter()
                .map(|(key, value)| Some((name_of(key)?, value)))
                .collect();
            let Some(names) = names else { return false };
            let mut found: Vec<_> = found.collect();
            found.sort_by_key(|(key, _)| key.span().start);
            let mut end = span.start;
            found.len() == names.len()
                && found.into_iter().all(|(key, value)| {
                    let start = std::mem::replace(&mut end, value.span().end);
                    let wanted = names.get(key.text().unwrap_or_default());
                    !has_mark(note, start, &key.span())
                        && wanted.is_some_and(|wanted| is(key.span().end, value, wanted, note))
                })
        }
        _ => false,
    }
}

/// Whether they are the same number, however it is written: `1e3` is 1000 and `1.0` is 1, but -0 is not 0. A number that is written in
/// another way than a plain decimal one, such as `0x1F`, is never the same, so it is written anew.
///
/// A whole number is compared by all digits. An `f64` cannot say more than its few digits, and may come from somebody who has read the
/// note and sends back what was there. So a number that is read as this `f64` is the same, and keeps its other digits.
fn is_number(written: &str, wanted: &Number) -> bool {
    let text = wanted.to_string();
    // These have no digits.
    if matches!(text.as_str(), ".nan" | ".inf" | "-.inf") {
        return written == text;
    }
    let Some(decimal) = Decimal::read(written) else {
        return false;
    };
    match wanted.as_f64().filter(|_| wanted.is_f64()) {
        Some(wanted) => {
            let read = written.parse::<f64>();
            read.is_ok_and(|read| read.to_bits() == wanted.to_bits())
        }
        None => Some(decimal) == Decimal::read(&text),
    }
}

/// `digits` times ten to the power of `exponent`. There are no zeros around the digits, so that each number is written in one way only.
#[derive(PartialEq)]
struct Decimal {
    is_negative: bool,
    digits: String,
    exponent: i64,
}

impl Decimal {
    fn read(text: &str) -> Option<Self> {
        let is_negative = text.starts_with('-');
        let number = text.strip_prefix(['-', '+']).unwrap_or(text);
        let (number, exponent) = match number.split_once(['e', 'E']) {
            Some((number, exponent)) => (number, exponent.parse::<i64>().ok()?),
            None => (number, 0),
        };
        let (whole, part) = number.split_once('.').unwrap_or((number, ""));
        let digits = format!("{whole}{part}");
        // For some programs, a zero in front makes it a number with the base 8.
        let is_plain = !whole.starts_with('0') || whole == "0";
        if !is_plain || digits.is_empty() || !digits.bytes().all(|it| it.is_ascii_digit()) {
            return None;
        }
        let short = digits.trim_end_matches('0');
        let zeros = digits.len() - short.len();
        let exponent = exponent.checked_add(i64::try_from(zeros).ok()?)?;
        let exponent = exponent.checked_sub(i64::try_from(part.len()).ok()?)?;
        let digits = short.trim_start_matches('0').to_string();
        let exponent = if digits.is_empty() { 0 } else { exponent };
        Some(Self {
            is_negative,
            digits,
            exponent,
        })
    }
}

fn name_of(key: &Yaml) -> Option<String> {
    match key {
        Yaml::String(text) => Some(text.clone()),
        Yaml::Number(number) => Some(number.to_string()),
        Yaml::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The comments that may go with this change of `k`.
    fn going(old: &str, wanted: Wanted) -> Vec<String> {
        let note = format!("---\na: 1 # a\nk:{old}\n# end\n---\n");
        let yaml = yaml_of(&note).unwrap();
        let known = Known::read(&note, &yaml).unwrap();
        let places = known.places(&note, &yaml).unwrap();
        let mut going = places.comments_that_go(&note, &[("k", &wanted)]);
        going.sort();
        let all = known.comments(&note, &yaml).unwrap();
        let all = all.iter().filter(|it| going.has(&note, it));
        all.map(|it| it.text.to_string()).collect()
    }

    #[test]
    fn only_comments_of_what_goes_may_go() {
        let text = |text: &str| serde_yaml::from_str::<Yaml>(text).unwrap();
        let is = |it: &str| Wanted::Is(text(it));
        let with = |was_list, old: &[usize]| Wanted::Items {
            items: old
                .iter()
                .map(|at| Item::Old(*at))
                .chain([Item::New("n".into())])
                .collect(),
            was_list,
        };
        let block = " # K\n  # 1\n  - a # A\n  # 2\n  - # B\n    b: c # C\n    # in\n    d: e # E\n  # 3\n  - f # F";
        let flow = " [ # K\n  a, # A\n  # 1\n  b, {c: d, # D\n  # in\n  e: f} # F\n ] # L";
        let values = "\n  # 1\n  a: b # A\n  # 2\n  c: d # C";
        for (old, wanted, goes) in [
            (block, with(true, &[0, 1, 2]), &[][..]),
            (block, with(true, &[2, 0]), &["# B", "# C", "# in", "# E"]),
            (block, with(true, &[1]), &["# A", "# F"]),
            (block, is("x"), &["# A", "# B", "# C", "# in", "# E", "# F"]),
            (
                block,
                is("{x: 1}"),
                &["# A", "# B", "# C", "# in", "# E", "# F"],
            ),
            (
                block,
                Wanted::Emptied,
                &["# K", "# A", "# B", "# C", "# in", "# E", "# F"],
            ),
            (
                block,
                Wanted::Gone,
                &[
                    "# K", "# 1", "# A", "# 2", "# B", "# C", "# in", "# E", "# 3", "# F",
                ],
            ),
            (flow, with(true, &[1, 2]), &["# A"]),
            (flow, with(true, &[0, 2]), &[]),
            (flow, with(true, &[0, 1]), &["# D", "# in", "# F"]),
            (flow, is("x"), &["# A", "# D", "# in", "# F"]),
            (
                flow,
                Wanted::Emptied,
                &["# K", "# A", "# D", "# in", "# F", "# L"],
            ),
            (" [a, b] # L", with(true, &[]), &[]),
            (values, is("x"), &["# A"]),
            (values, is("{a: b}"), &[]),
            (values, with(false, &[]), &["# A", "# C"]),
            (values, with(false, &[0]), &[]),
            (" {a: b} # L", is("x"), &[]),
            (" # K\n  # 1\n  a # A", is("x"), &[]),
            (" # K\n  # 1\n  a # A", is("a"), &[]),
            (" # K\n  # 1\n  a # A", with(false, &[]), &["# A"]),
            (" # K\n  # 1\n  a # A", with(false, &[0]), &[]),
            (" # K\n  # 1\n  a # A", Wanted::Emptied, &["# K", "# A"]),
            (" # K\n  # 1\n  a # A", Wanted::AtLeast("x".into()), &[]),
            (" # K\n  # 1\n  a # A", Wanted::OnItsLine("x".into()), &[]),
            (" ~ # A", with(false, &[]), &[]),
            ("\n- a\r# own\n- b", with(true, &[1]), &[]),
            (" # K", with(false, &[]), &[]),
            (" | # K\n  # t", is("x"), &[]),
            (" a # A", Wanted::Gone, &["# A"]),
            (" [a # A\n  ]", is("[a]"), &[]),
            (" # K", Wanted::Gone, &["# K"]),
        ] {
            assert_eq!(going(old, wanted), goes, "{old:?}");
        }
    }

    /// Here the change is made by hand, so that it can be wrong.
    #[test]
    fn a_change_that_did_more_is_not_right() {
        let note = "---\na: 'b' # A\nk: old # K\nc: [1,  2]\n---\ntext\n";
        for (old, new, is_right) in [
            ("old", "new", true),
            ("old # K", "new # K", true),
            ("old", "other", false),
            ("# A\nk: old", "# A \nk: new", false),
            (
                "a: 'b' # A\nk: old # K\nc",
                " a: 'b' # A\n k: new # K\n c",
                false,
            ),
            ("# A\nk: old", "#  A\nk: new", false),
            ("old # K\nc: [1,  2]", "new # K\nc: [1,  2] ", false),
            ("old # K", "new", false),
            ("old # K", "new # K.", false),
            ("old # K", "new # K\n# K", false),
            ("'b' # A\nk: old", "b # A\nk: new", false),
            ("old # K\nc: [1,  2]", "new # K\nc: [1, 2]", false),
            ("old # K\nc: [1,  2]", "new # K", false),
            (
                "old # K\nc: [1,  2]\n---\ntext",
                "new # K\nc: [1,  2]\n---\nTEXT",
                false,
            ),
        ] {
            let yaml = yaml_of(note).unwrap();
            let before = Before {
                note,
                known: Known::read(&note[..note.len() - 5], &yaml).unwrap(),
                yaml,
                going: Going::default(),
            };
            let changed = note.replace(old, new);
            let wanted = Wanted::Is("new".into());
            let checked = check(before, &changed, 5, &[("k", &wanted)]);
            assert_eq!(checked.is_ok(), is_right, "{changed}");
        }
    }
}
