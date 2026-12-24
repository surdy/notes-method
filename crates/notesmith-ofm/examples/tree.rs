//! Prints the trees of notes, for `tools/ofm-compare`. Standard input has the notes, each after its
//! length in bytes and a line ending. Each gives a line of `depth kind start end`, separated by
//! commas, without the document.

use notesmith_ofm::{Document, NodeId, parse};
use std::io::{Read, Write, stdin, stdout};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    stdin().read_to_string(&mut input)?;
    let mut output = String::new();
    let mut rest = input.as_str();
    while let Some((length, after)) = rest.split_once('\n') {
        let length = length.parse()?;
        let source = after.get(..length).ok_or("a note is too short")?;
        let note = parse(source)?;
        let nodes: Vec<_> = note.walk().skip(1).map(|id| node(&note, id)).collect();
        output.push_str(&nodes.join(","));
        output.push('\n');
        rest = after.get(length..).unwrap_or_default();
    }
    stdout().write_all(output.as_bytes())?;
    Ok(())
}

fn node(note: &Document, id: NodeId) -> String {
    let depth = std::iter::successors(note.parent(id), |id| note.parent(*id)).count();
    let span = note.span(id);
    format!("{depth} {:?} {} {}", note.kind(id), span.start, span.end)
}
