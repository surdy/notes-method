//! Prints the blocks of notes, for `tools/ofm-compare`. Standard input has the notes, each after its
//! length in bytes and a line ending. Each gives a line of `kind start end`, separated by commas.

use notesmith_ofm::parse;
use std::io::{Read, Write, stdin, stdout};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    stdin().read_to_string(&mut input)?;
    let mut output = String::new();
    let mut rest = input.as_str();
    while let Some((length, after)) = rest.split_once('\n') {
        let length = length.parse()?;
        let source = after.get(..length).ok_or("a note is too short")?;
        let note = parse(source);
        let blocks: Vec<_> = note
            .children(note.root())
            .map(|id| {
                let span = note.span(id);
                format!("{:?} {} {}", note.kind(id), span.start, span.end)
            })
            .collect();
        output.push_str(&blocks.join(","));
        output.push('\n');
        rest = after.get(length..).unwrap_or_default();
    }
    stdout().write_all(output.as_bytes())?;
    Ok(())
}
