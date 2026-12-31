//! Changes single properties of a note and leaves every other byte as it is.
//!
//! The author's comments, order, quotes and line endings belong to the author. So the YAML is never written anew: the places of the
//! properties come from the parser, only those that change are replaced, and the result is read again. If anything else would
//! change with it, as with an anchor that another property uses, nothing is changed at all.

use notesmith_core::Frontmatter;
use notesmith_ofm::NoFiles;
use notesmith_ofm::metadata;
use notesmith_ofm::properties::{Data, Properties, Value};
use serde_yaml::{Mapping, Number, Value as Yaml};
use std::collections::HashMap;
use std::ops::Range;

use crate::frontmatter::extract_frontmatter;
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
/// New ones go to the end of the properties. A note without properties gets some if there is a new one. `tags` is also the property
/// `Tags` of a note, as for everybody who reads them.
pub fn set_properties(note: &str, properties: &Mapping) -> Result<String, NotChangeable> {
    let changes = properties.iter().map(|(key, value)| {
        let name = name_of(key).ok_or_else(|| NotChangeable::NoPlace(String::new()))?;
        Ok((own_name(note, name), Wanted::Is(value.clone())))
    });
    apply(note, &changes.collect::<Result<Vec<_>, _>>()?)
}

/// As the note writes it.
fn own_name(note: &str, name: String) -> String {
    if name != "tags" {
        return name;
    }
    let known = crate::Properties::of_note(note).names;
    let mut known = known
        .into_iter()
        .filter(|it| it.eq_ignore_ascii_case(&name));
    known.next().unwrap_or(name)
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
    apply(note, &changes.made)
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

    /// In the order of the note.
    pub fn names(&self) -> impl Iterator<Item = String> {
        self.now.keys().filter_map(name_of)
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
    apply(note, &changes).ok()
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
    for (key, value) in known.values() {
        if let Some(told) = properties.fields.get_mut(key) {
            keep_negative_zero(value, told);
        }
    }
}

fn keep_negative_zero(found: Value, told: &mut Yaml) {
    match (found.data(), told) {
        (Data::Number(number), Yaml::Number(told)) => {
            if number == 0.0 && number.is_sign_negative() {
                *told = Number::from(-0.0);
            }
        }
        (Data::List(found), Yaml::Sequence(told)) => {
            for (found, told) in found.zip(told) {
                keep_negative_zero(found, told);
            }
        }
        (Data::Mapping(found), Yaml::Mapping(told)) => {
            for ((_, found), (_, told)) in found.zip(told.iter_mut()) {
                keep_negative_zero(found, told);
            }
        }
        _ => {}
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
    Is(Yaml),
    /// It is there. If it is not, it gets this value.
    AtLeast(Yaml),
    /// It is this one, but one that has more than one line, or is more than a value, is not replaced.
    OnItsLine(Yaml),
}

/// How new values are written. The first is what people write. The second is understood by every parser.
#[derive(Clone, Copy)]
enum Style {
    Yaml,
    Json,
}

fn apply(note: &str, changes: &[(String, Wanted)]) -> Result<String, NotChangeable> {
    if changes.is_empty() {
        return Ok(note.to_string());
    }
    apply_with(note, changes, Style::Yaml).or_else(|_| apply_with(note, changes, Style::Json))
}

fn apply_with(
    note: &str,
    changes: &[(String, Wanted)],
    style: Style,
) -> Result<String, NotChangeable> {
    let Some(yaml) = yaml_of(note) else {
        return add_all(note, changes, style);
    };
    let body = note.len() - body_of(note).len();
    let before = Known::read(&note[..body], &yaml)?;
    let places = before.places(note, &yaml)?;

    let mut splices: Vec<(Range<usize>, String)> = Vec::new();
    let mut added = String::new();
    let end = line_ending(&note[..yaml.end]).unwrap_or("\n");
    for (key, wanted) in changes {
        let place = places.of.get(key.as_str());
        match (place, wanted) {
            (None, Wanted::Gone) | (Some(_), Wanted::AtLeast(_)) => {}
            (Some(place), Wanted::Is(value)) if is(place.value, value, note) => {}
            (None, Wanted::Is(value) | Wanted::AtLeast(value) | Wanted::OnItsLine(value)) => {
                added.push_str(places.indent);
                added.push_str(&line_of(key, value, style, end, places.indent)?);
            }
            (Some(place), Wanted::Gone) => {
                splices.push((place.lines(note, key, places.indent)?, String::new()));
            }
            (Some(place), Wanted::Is(value)) => {
                splices.push(place.replace(note, key, value, style, places.indent, false)?);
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
    check(&before, &changed, note.len() - body, changes)?;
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
    let nothing = Known { properties: None };
    check(&nothing, &changed, text.len(), changes)?;
    Ok(changed)
}

/// Reads the result again: the text is the same, and of the properties only the changed ones are different.
fn check(
    before: &Known,
    changed: &str,
    body: usize,
    changes: &[(String, Wanted)],
) -> Result<(), NotChangeable> {
    let first = changes.first().map(|(key, _)| key.clone());
    let error = NotChangeable::NoPlace(first.unwrap_or_default());
    let Some(yaml) = yaml_of(changed).filter(|_| body_of(changed).len() == body) else {
        return Err(error);
    };
    let after = Known::read(&changed[..changed.len() - body], &yaml);
    let after = after.map_err(|_| error.clone())?;
    let (mut before, mut after) = (before.values(), after.values());
    for (key, wanted) in changes {
        let (old, new) = (before.remove(key.as_str()), after.remove(key.as_str()));
        let is_right = match (wanted, old, new) {
            (Wanted::Gone, _, None) => true,
            (Wanted::AtLeast(_), Some(old), Some(new)) => is_same(old, new),
            (
                Wanted::Is(value) | Wanted::AtLeast(value) | Wanted::OnItsLine(value),
                _,
                Some(new),
            ) => is(new, value, changed),
            _ => false,
        };
        if !is_right {
            return Err(NotChangeable::NoPlace(key.clone()));
        }
    }
    let stays = |(key, old): (&&str, &Value)| after.get(key).is_some_and(|new| is_same(*old, *new));
    match before.len() == after.len() && before.iter().all(stays) {
        true => Ok(()),
        false => Err(error),
    }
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

    fn values(&self) -> HashMap<&str, Value<'_>> {
        let all = self.properties.iter().flat_map(|all| all.iter());
        all.map(|(key, value)| (key.text().unwrap_or_default(), value))
            .collect()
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

struct Place<'p> {
    key: Range<usize>,
    value: Value<'p>,
}

impl Place<'_> {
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
        if let Some((range, before)) = self.on_its_line(note, start) {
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
        let value = value_of(new, style).ok_or_else(error)?;
        let value = value.replace('\n', &format!("{line_end}{indent}"));
        Ok((start..self.end(note, start), value))
    }

    /// Where the value is, if it is only a text, a number or the like without an anchor or a tag, and all on the line of its name.
    /// Also what has to be before a new one.
    fn on_its_line(&self, note: &str, start: usize) -> Option<(Range<usize>, &'static str)> {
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
            && between.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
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
fn json(value: &Yaml) -> Option<String> {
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
fn value_of(value: &Yaml, style: Style) -> Option<String> {
    if matches!(style, Style::Json) || ends_a_line(value) {
        return Some(format!(" {}", json(value)?));
    }
    let one = Mapping::from_iter([("k".into(), value.clone())]);
    let text = serde_yaml::to_string(&one).ok()?;
    Some(text.strip_prefix("k:")?.trim_end_matches('\n').to_string())
}

/// Whether a text in it has a line ending at its end. Below `|` that depends on what comes after it, so it is written in quotes.
fn ends_a_line(value: &Yaml) -> bool {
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

fn is_blank_or_comment(line: &str) -> bool {
    let line = line.trim_start_matches([' ', '\t']);
    line.is_empty() || line.starts_with('#')
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind(['\n', '\r']).map_or(0, |at| at + 1)
}

/// The line ending that starts here.
fn break_after(text: &str, at: usize) -> &'static str {
    match &text.as_bytes()[at..] {
        [b'\r', b'\n', ..] => "\r\n",
        [b'\r', ..] => "\r",
        _ => "\n",
    }
}

/// The kind of the line ending with this `\n`.
fn ending_at(text: &str, line_feed: usize) -> &'static str {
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

/// Whether the value behind this text has a tag, such as `!t`. An anchor can be between them.
fn has_tag(before: &str) -> bool {
    let line = &before[line_start(before, before.len())..];
    let mut words = line.split_whitespace().rev();
    let word = words.find(|word| !word.starts_with('&'));
    let word = word.unwrap_or_default().trim_start_matches(['[', '{']);
    // With one of these it is the end of a text or of another value.
    word.starts_with('!') && !word.contains(['\'', '"', ',', ']', '}'])
}

/// Whether this value of the note is the wanted one.
fn is(found: Value, wanted: &Yaml, note: &str) -> bool {
    let written = note.get(found.span()).unwrap_or_default();
    // Obsidian does not look at a tag, but for others the value is not the same with it.
    if has_tag(&note[..found.span().start.min(note.len())]) {
        return false;
    }
    match (found.data(), wanted) {
        (Data::Null, Yaml::Null) => true,
        (Data::Bool(found), Yaml::Bool(wanted)) => found == *wanted,
        (Data::Number(_), Yaml::Number(wanted)) => is_number(written, wanted),
        (Data::Text(found), Yaml::String(wanted)) => found == wanted,
        (Data::List(found), Yaml::Sequence(wanted)) => {
            found.len() == wanted.len() && found.zip(wanted).all(|(found, it)| is(found, it, note))
        }
        (Data::Mapping(mut found), Yaml::Mapping(wanted)) => {
            let names: Option<HashMap<_, _>> = wanted
                .iter()
                .map(|(key, value)| Some((name_of(key)?, value)))
                .collect();
            let Some(names) = names else { return false };
            found.len() == names.len()
                && found.all(|(key, value)| {
                    let wanted = names.get(key.text().unwrap_or_default());
                    wanted.is_some_and(|wanted| is(value, wanted, note))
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
