//! Prints what the library makes of notes, for `tools/ofm-compare`.
//!
//! Standard input has the notes, each after its length in bytes and a line ending. The answers are
//! given in the same way. The argument says what they are:
//!
//! - `tree`: `depth kind start end` for each node but the document, separated by commas, and for a reference
//!   the start of its definition, too
//! - `strict-on`, `strict-off`: the page
//! - `properties`: their values as JSON, but a mapping is `{"$mapping": [[key, value], …]}`, to show its order, and a
//!   number `{"$number": text}`. `null` if there are none, and then the note is only the YAML
//! - `sections`: `kind` and `line column offset` for the start and the end, separated by commas

use notesmith_ofm::html::{Options, write_parts};
use notesmith_ofm::properties::{Data, Value};
use notesmith_ofm::{Document, NoFiles, NodeId, metadata, parse};
use std::io::{Read, Write, stdin, stdout};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let what = std::env::args().nth(1).unwrap_or_default();
    let mut input = String::new();
    stdin().read_to_string(&mut input)?;
    let mut output = String::new();
    let mut rest = input.as_str();
    while let Some((length, after)) = rest.split_once('\n') {
        let length = length.parse()?;
        let source = after.get(..length).ok_or("a note is too short")?;
        let answer = match what.as_str() {
            "properties" => properties(source)?,
            _ => answer(&parse(source)?, &what)?,
        };
        output.push_str(&format!("{}\n{answer}", answer.len()));
        rest = after.get(length..).unwrap_or_default();
    }
    stdout().write_all(output.as_bytes())?;
    Ok(())
}

fn answer(note: &Document, what: &str) -> Result<String, Box<dyn std::error::Error>> {
    let parts: Vec<_> = match what {
        "tree" => note.walk().skip(1).map(|id| node(note, id)).collect(),
        "strict-on" | "strict-off" => {
            let strict_line_breaks = what == "strict-on";
            let options = Options {
                strict_line_breaks,
                ..Options::default()
            };
            let page = write_parts(note, "a.md", &options, 1, &NoFiles)?;
            let html = page.parts.first().map_or("", |it| &it.html);
            // Obsidian has no marks for the tasks.
            let mut pieces = html.split(" data-ns-mark=\"0000000000000001 ");
            let first = pieces.next().unwrap_or_default().to_string();
            let rest = pieces.filter_map(|it| Some(it.split_once('"')?.1));
            return Ok(first + &rest.collect::<String>());
        }
        "sections" => {
            let sections = metadata::extract(note, "a.md", &NoFiles)?.sections;
            let section = |it: &metadata::Section| {
                let points = [it.position.start, it.position.end];
                let [start, end] =
                    points.map(|it| format!("{} {} {}", it.line, it.column, it.offset));
                format!("{} {start} {end}", it.kind.name())
            };
            sections.iter().map(section).collect()
        }
        _ => return Err("say what to print".into()),
    };
    Ok(parts.join(","))
}

/// Of YAML without its fences.
fn properties(yaml: &str) -> Result<String, Box<dyn std::error::Error>> {
    let source = format!("---\n{yaml}\n---\n");
    let note = parse(&source)?;
    let frontmatter = metadata::extract(&note, "a.md", &NoFiles)?.frontmatter;
    let found = frontmatter.filter(|it| it.yaml == yaml);
    let properties = found.and_then(|it| it.properties.ok());
    Ok(properties.map_or("null".into(), |it| mapping(it.iter())))
}

fn mapping<'a>(entries: impl Iterator<Item = (Value<'a>, Value<'a>)>) -> String {
    let entry = |(key, value)| format!("[{},{}]", json(key), json(value));
    let entries: Vec<_> = entries.map(entry).collect();
    format!("{{\"$mapping\":[{}]}}", entries.join(","))
}

fn json(value: Value) -> String {
    match value.data() {
        Data::Bool(value) => value.to_string(),
        Data::Number(number) => format!("{{\"$number\":\"{number}\"}}"),
        Data::Text(text) => {
            let mut all = String::from('"');
            for character in text.chars() {
                match character {
                    '"' | '\\' => all.extend(['\\', character]),
                    '\0'..='\u{1f}' => all += &format!("\\u{:04x}", u32::from(character)),
                    _ => all.push(character),
                }
            }
            all + "\""
        }
        Data::List(items) => format!("[{}]", items.map(json).collect::<Vec<_>>().join(",")),
        Data::Mapping(entries) => mapping(entries),
        _ => "null".into(),
    }
}

fn node(note: &Document, id: NodeId) -> String {
    let depth = std::iter::successors(note.parent(id), |id| note.parent(*id)).count();
    let span = note.span(id);
    let kind = format!("{:?}", note.kind(id)).replace([' ', ','], "");
    let definition = note.definition(id).map(|id| note.span(id).start);
    let definition = definition.map_or(String::new(), |start| format!(" {start}"));
    format!("{depth} {kind} {} {}{definition}", span.start, span.end)
}
