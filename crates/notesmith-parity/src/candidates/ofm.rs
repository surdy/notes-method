//! Our own parser, `notesmith-ofm`. Nothing but these comparisons uses it yet.

use super::{Candidate, Renderer};
use crate::corpus::{Document, Vault};
use crate::json::Json;
use crate::metadata::Fields;
use anyhow::{Context, anyhow};
use notesmith_ofm::html::{self, Options};
use notesmith_ofm::metadata::{self, Position};
use notesmith_ofm::{NoFiles, parse};

pub struct Ofm;

impl Candidate for Ofm {
    fn name(&self) -> &'static str {
        "ofm"
    }

    fn open<'a>(&'a self, _vault: &'a Vault) -> Box<dyn Renderer + 'a> {
        Box::new(Ofm)
    }
}

// A note that is refused is an error, with which all of its cases fail. It is never an empty page.
impl Renderer for Ofm {
    fn html(&self, document: &Document, strict_line_breaks: bool) -> anyhow::Result<String> {
        let options = Options {
            strict_line_breaks,
            ..Options::default()
        };
        Ok(html::write(&parse(text(document)?)?, &options, &NoFiles)?)
    }

    fn metadata(&self, document: &Document) -> anyhow::Result<Fields> {
        let note = parse(text(document)?)?;
        let sections = metadata::extract(&note, &NoFiles)?.sections;
        let sections = sections.iter().map(|section| {
            Json::object([
                ("type", Json::text(section.kind.name())),
                ("position", position(section.position)),
            ])
        });
        let sections: Vec<_> = sections.collect();
        // Obsidian leaves out a list that has nothing in it.
        let sections = (!sections.is_empty()).then_some(Json::List(sections));
        Ok(Fields::from([("sections".into(), sections)]))
    }
}

fn text(document: &Document) -> anyhow::Result<&str> {
    let file = document.file.as_ref().map_err(|error| anyhow!("{error}"))?;
    std::str::from_utf8(file).context("the parser does not read files that are not UTF-8")
}

fn position(position: Position) -> Json {
    Json::object([
        ("start", Json::integer(position.start.byte.into())),
        ("end", Json::integer(position.end.byte.into())),
    ])
}

// Here and not in tests/, which is on the judge's side.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::Page;
    use crate::report::{self, Outcome};
    use std::collections::{BTreeMap, BTreeSet};

    /// A note for which Obsidian has this page twice, and a cache with nothing in it.
    fn vault(note: &[u8], html: &str) -> Vault {
        let page = || {
            Ok(Page {
                html: html.into(),
                vault_id: None,
                mermaid: Vec::new(),
            })
        };
        let document = Document {
            path: "a.md".into(),
            file: Ok(note.into()),
            pages: [page(), page()],
            metadata: Ok(r#"{"cache": {}, "resolvedLinks": {}}"#.into()),
        };
        Vault {
            name: "v".into(),
            by_feature: false,
            documents: vec![document],
            files: vec!["a.md".into()],
            made: BTreeMap::new(),
            rejected: Vec::new(),
            drift: Vec::new(),
        }
    }

    #[test]
    fn has_the_sections_of_a_note_that_has_any() {
        let sections = |note: &str| {
            let vault = vault(note.as_bytes(), "");
            let fields = Ofm.open(&vault).metadata(&vault.documents[0]).unwrap();
            assert_eq!(fields.len(), 1);
            fields["sections"].as_ref().map(ToString::to_string)
        };
        assert_eq!(
            sections("\u{feff}é\n\n~~~\n").as_deref(),
            Some(
                r#"[{type: "paragraph", position: {start: 3, end: 5}}, {type: "code", position: {start: 7, end: 11}}]"#
            )
        );
        assert_eq!(sections("\n \n"), None);
    }

    #[test]
    fn the_setting_for_line_breaks_is_passed_on() {
        let vault = vault(b"a\nb", "");
        let page = |strict| Ofm.open(&vault).html(&vault.documents[0], strict).unwrap();
        assert_eq!(page(true), "<p dir=\"auto\">a\nb</p>");
        assert_eq!(page(false), "<p dir=\"auto\">a<br>\nb</p>");
    }

    /// Even if Obsidian has nothing either, which an empty answer would match.
    #[test]
    fn all_cases_of_a_note_that_is_refused_fail() {
        let too_many_lines = "\n".repeat((4 << 20) + 1);
        for (note, reason) in [
            (too_many_lines.as_bytes(), "too many lines"),
            (b"\xff", "not UTF-8"),
        ] {
            let results = report::run(&[vault(note, "")], &Ofm);
            let kinds: BTreeSet<_> = results.cases.iter().map(|case| &*case.kind).collect();
            let expected = [
                "html/strict-off",
                "html/strict-on",
                "metadata/resolvedLinks",
            ];
            assert_eq!(kinds, BTreeSet::from(expected));
            for case in &results.cases {
                assert!(!case.passes(), "{}", case.id);
                let Outcome::Extra(difference) = &case.outcome else {
                    panic!("{} is {:?}", case.id, case.outcome);
                };
                assert!(difference.candidate.contains(reason), "{difference:?}");
            }
        }
        // The same with a note that is empty.
        let results = report::run(&[vault(b"\n", "")], &Ofm);
        assert!(results.cases.iter().all(|case| case.passes()));
    }
}
