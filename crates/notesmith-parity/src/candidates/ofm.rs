//! Our own parser, `notesmith-ofm`. Nothing but these comparisons uses it yet.

use super::{Candidate, Renderer};
use crate::corpus::{Document, Vault};
use crate::json::{Json, Text};
use crate::metadata::{FRONTMATTER_ORDER, Fields, keys_in_order};
use crate::parts::{Part, Parts};
use anyhow::{Context, anyhow, bail};
use notesmith_ofm::html::{self, Options};
use notesmith_ofm::metadata::{self, Named, Point, Position};
use notesmith_ofm::properties::{Data, Mapping, Value};
use notesmith_ofm::{Files, Resolver, parse};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

pub struct Ofm;

impl Candidate for Ofm {
    fn name(&self) -> &'static str {
        "ofm"
    }

    fn open<'a>(&'a self, vault: &'a Vault) -> Box<dyn Renderer + 'a> {
        let files = vault.files.iter().chain(vault.made.keys());
        // What is no text cannot be embedded.
        let of_file = |note: &'a Document| {
            let text = std::str::from_utf8(note.file.as_ref().ok()?).ok()?;
            Some((note.path.as_str(), text))
        };
        let made = vault.made.iter();
        let made = made.map(|(path, text)| (path.as_str(), text.as_str()));
        let documents = vault.documents.iter().filter_map(of_file);
        let files = Files::new(files.map(String::as_str));
        let mut texts: HashMap<_, _> = documents
            .chain(made)
            .map(|(path, text)| (Cow::Borrowed(path), text))
            .collect();
        // The resolver gives a path in Unicode's form C, which that of the file need not have.
        let others: Vec<_> = texts
            .iter()
            .filter(|(path, _)| !path.is_ascii())
            .filter_map(|(path, text)| Some((files.file("", &format!("/{path}"))?, *text)))
            .collect();
        for (path, text) in others {
            texts.entry(Cow::Owned(path)).or_insert(text);
        }
        Box::new(Open { files, texts })
    }
}

struct Open<'a> {
    files: Files,
    texts: HashMap<Cow<'a, str>, &'a str>,
}

/// The addresses are those of Obsidian: the time of the file is after the `?`. All files of the captures have this one.
impl Resolver for Open<'_> {
    fn file(&self, note: &str, link: &str) -> Option<String> {
        self.files.file(note, link)
    }

    fn address(&self, file: &str) -> Option<String> {
        let path = html::encoded(file);
        Some(format!("app://vault-id/vault/{path}?946684800000"))
    }

    fn text(&self, file: &str, _most: usize) -> Option<Cow<'_, str>> {
        self.texts.get(file).copied().map(Cow::Borrowed)
    }
}

// A note that is refused is an error, with which all of its cases fail. It is never an empty page.
impl Renderer for Open<'_> {
    /// Nothing asks for it, as there are always parts. If something did, its cases would fail.
    fn html(&self, _: &Document, _strict_line_breaks: bool) -> anyhow::Result<String> {
        bail!("the page is only there in parts")
    }

    fn parts(
        &self,
        document: &Document,
        strict_line_breaks: bool,
    ) -> anyhow::Result<Option<Parts>> {
        // The daemon draws another one for each page.
        const KEY: u64 = 0x0123_4567_89ab_cdef;
        let options = Options {
            strict_line_breaks,
            ..Options::default()
        };
        let note = parse(text(document)?)?;
        let page = html::write_parts(&note, &document.path, &options, KEY, self)?;
        let parts = page.parts.into_iter().map(|part| Part {
            frame: part.frame,
            html: part.html,
        });
        Ok(Some(Parts {
            key: format!("{KEY:016x}"),
            parts: parts.collect(),
        }))
    }

    fn metadata(&self, document: &Document) -> anyhow::Result<Fields> {
        let text = text(document)?;
        let note = parse(text)?;
        let metadata = metadata::extract(&note, &document.path, self)?;
        let long = long_characters(text);
        let position = |it: Position| position(it, &long);
        // The last id of a block counts, and the last block with an id.
        let ids = metadata.block_ids.iter();
        let ids: HashMap<_, _> = ids.map(|it| (it.block, it.id)).collect();
        let with_id = |block, fields: Json| {
            let Json::Object(mut fields) = fields else {
                return fields;
            };
            fields.extend(ids.get(&block).map(|id| ("id".into(), Json::text(id))));
            Json::Object(fields)
        };
        let sections = metadata.sections.iter().enumerate().map(|(at, section)| {
            let fields = Json::object([
                ("type", Json::text(section.kind.name())),
                ("position", position(section.position)),
            ]);
            with_id(Named::Section(at), fields)
        });
        let headings = metadata.headings.iter().map(|heading| {
            Json::object([
                ("heading", Json::text(heading.heading)),
                ("level", Json::integer(heading.level.into())),
                ("position", position(heading.position)),
            ])
        });
        let items = metadata.list_items.iter().enumerate().map(|(at, item)| {
            let mut fields = vec![
                ("position".into(), position(item.position)),
                ("parent".into(), Json::integer(item.parent.into())),
            ];
            let task = item.task.map(|it| Json::text(it.encode_utf8(&mut [0; 4])));
            fields.extend(task.map(|it| ("task".into(), it)));
            let fields = Json::Object(fields);
            with_id(Named::Item(at), fields)
        });
        let blocks: BTreeMap<_, _> = metadata
            .block_ids
            .iter()
            .map(|block| {
                let fields = [
                    ("id", Json::text(block.id)),
                    ("position", position(block.position)),
                ];
                (
                    block.id.to_ascii_lowercase().as_str().into(),
                    Json::object(fields),
                )
            })
            .collect();
        let link = |link: &metadata::Link| {
            Json::object([
                ("link", Json::text(&*link.link)),
                ("original", original(link, text, &long)),
                ("displayText", Json::text(&*link.shown)),
                ("position", position(link.position)),
            ])
        };
        let links = metadata.links.iter().map(link);
        let embeds = metadata.embeds.iter().map(link);
        let tags = metadata.tags.iter().map(|tag| {
            Json::object([
                ("tag", Json::text(tag.tag)),
                ("position", position(tag.position)),
            ])
        });
        let references = metadata.reference_links.iter().map(|definition| {
            Json::object([
                ("id", Json::text(&*definition.id)),
                ("link", Json::text(&*definition.link)),
                ("position", position(definition.position)),
            ])
        });
        let footnote = |footnote: &metadata::Footnote| {
            Json::object([
                ("id", Json::text(&*footnote.id)),
                ("position", position(footnote.position)),
            ])
        };
        let footnotes = metadata.footnotes.iter().map(footnote);
        let footnote_references = metadata.footnote_references.iter().map(footnote);
        let frontmatter = metadata.frontmatter.as_ref();
        let properties = frontmatter.and_then(|it| Some((it, it.properties.as_ref().ok()?)));
        let names = metadata.frontmatter_links.iter().map(|link| {
            Json::object([
                ("key", Json::text(&link.key)),
                ("link", Json::text(&link.link)),
                ("original", Json::text(&link.original)),
                ("displayText", Json::text(&link.shown)),
            ])
        });
        let names = names.collect();
        let values = properties.map(|(_, properties)| mapping(properties.iter()));
        Ok(Fields::from([
            // Obsidian has a list for all notes with properties.
            (
                "frontmatterLinks".into(),
                properties.map(|_| Json::List(names)),
            ),
            (
                "frontmatterPosition".into(),
                properties.map(|(frontmatter, _)| position(frontmatter.position)),
            ),
            (FRONTMATTER_ORDER.into(), values.as_ref().map(keys_in_order)),
            ("frontmatter".into(), values),
            ("sections".into(), list(sections.collect())),
            ("headings".into(), list(headings.collect())),
            ("listItems".into(), list(items.collect())),
            ("links".into(), list(links.collect())),
            ("embeds".into(), list(embeds.collect())),
            ("tags".into(), list(tags.collect())),
            (
                "blocks".into(),
                (!blocks.is_empty()).then_some(Json::Object(blocks.into_iter().collect())),
            ),
            ("referenceLinks".into(), list(references.collect())),
            ("footnotes".into(), list(footnotes.collect())),
            ("footnoteRefs".into(), list(footnote_references.collect())),
            ("resolvedLinks".into(), counts(&metadata.resolved_links)),
            ("unresolvedLinks".into(), counts(&metadata.unresolved_links)),
        ]))
    }
}

fn mapping(entries: Mapping) -> Json {
    let entry = |(key, value): (Value, _)| (key.text().unwrap_or_default().into(), json(value));
    Json::Object(entries.map(entry).collect())
}

fn json(value: Value) -> Json {
    match value.data() {
        Data::Bool(value) => Json::Bool(value),
        Data::Number(number) => Json::float(number),
        Data::Text(text) => Json::text(text),
        Data::List(items) => Json::List(items.map(json).collect()),
        Data::Mapping(entries) => mapping(entries),
        _ => Json::Null,
    }
}

/// Obsidian leaves out a list that has nothing in it.
fn list(items: Vec<Json>) -> Option<Json> {
    (!items.is_empty()).then_some(Json::List(items))
}

fn counts(counts: &[(String, u32)]) -> Option<Json> {
    let counts = counts
        .iter()
        .map(|(path, count)| (path.as_str().into(), Json::integer((*count).into())));
    Some(Json::Object(counts.collect()))
}

fn text(document: &Document) -> anyhow::Result<&str> {
    let file = document.file.as_ref().map_err(|error| anyhow!("{error}"))?;
    std::str::from_utf8(file).context("the parser does not read files that are not UTF-8")
}

/// The characters of two UTF-16 units: the byte and the unit at which each starts.
fn long_characters(text: &str) -> HashMap<u32, u32> {
    let mut long = HashMap::new();
    // A byte order mark at the start does not count.
    let mut unit = if text.starts_with('\u{feff}') { -1 } else { 0 };
    for (byte, character) in text.char_indices() {
        if character.len_utf16() == 2 {
            let place = u32::try_from(byte).ok().zip(u32::try_from(unit).ok());
            long.extend(place);
        }
        unit += character.len_utf16() as i64;
    }
    long
}

/// Whether it is behind the first unit of such a character.
fn is_within(point: Point, long: &HashMap<u32, u32>) -> bool {
    let start = long.get(&point.byte);
    start.is_some_and(|unit| point.offset > *unit)
}

/// What Obsidian finds at its places. The parser has a whole character where that starts with half of one, and none where it ends so.
fn original(link: &metadata::Link, text: &str, long: &HashMap<u32, u32>) -> Json {
    let Position { start, end } = link.position;
    if !is_within(start, long) && !is_within(end, long) {
        return Json::text(link.original);
    }
    let skipped = usize::from(is_within(start, long));
    let rest = text.get(end.byte as usize..).unwrap_or_default();
    let rest = rest.encode_utf16().take(usize::from(is_within(end, long)));
    let units = link.original.encode_utf16().skip(skipped).chain(rest);
    Json::Text(Text::from_utf16(&units.collect::<Vec<_>>()))
}

/// In bytes, as the judge has those of Obsidian. But no byte is in the middle of a character, where Obsidian has some places in a
/// comment, and such a position stays as Obsidian writes it.
fn position(position: Position, long: &HashMap<u32, u32>) -> Json {
    let is_whole = !is_within(position.start, long) && !is_within(position.end, long);
    let point = |point: Point| {
        if is_whole {
            return Json::integer(point.byte.into());
        }
        Json::object([
            ("line", Json::integer(point.line.into())),
            ("col", Json::integer(point.column.into())),
            ("offset", Json::integer(point.offset.into())),
        ])
    };
    Json::object([
        ("start", point(position.start)),
        ("end", point(position.end)),
    ])
}

// Here and not in tests/, which is on the judge's side.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::Page;
    use crate::report::{self, Outcome};
    use std::collections::BTreeSet;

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
    fn has_the_headings_of_a_note_that_has_any() {
        let headings = |note: &str| {
            let vault = vault(note.as_bytes(), "");
            let fields = Ofm.open(&vault).metadata(&vault.documents[0]).unwrap();
            fields["headings"].as_ref().map(ToString::to_string)
        };
        assert_eq!(
            headings("é\n## *a* #\n").as_deref(),
            Some(r#"[{heading: "*a*", level: 2, position: {start: 3, end: 11}}]"#)
        );
        assert_eq!(headings("a\n"), None);
    }

    #[test]
    fn has_the_tags_of_a_note_that_has_any() {
        let tags = |note: &str| {
            let vault = vault(note.as_bytes(), "");
            let fields = Ofm.open(&vault).metadata(&vault.documents[0]).unwrap();
            fields["tags"].as_ref().map(ToString::to_string)
        };
        assert_eq!(
            tags("\u{feff}%%🙂🙂 #a\n%%").as_deref(),
            Some(r##"[{tag: "#a", position: {start: 14, end: 16}}]"##)
        );
        assert_eq!(
            tags("é #b\n").as_deref(),
            Some(r##"[{tag: "#b", position: {start: 3, end: 5}}]"##)
        );
        assert_eq!(tags("#1\n"), None);
    }

    /// Obsidian counts the marks of a comment wrongly, and then has a place in the middle of a character. By difference 14 these are the
    /// true ones, which are never there.
    #[test]
    fn has_true_places_beside_long_characters() {
        for (note, original, position) in [
            ("%%🙂 [[a]]", "[[a]]", "{start: 7, end: 12}"),
            (" %%[[a🙂]]", "[[a🙂]]", "{start: 3, end: 12}"),
            ("%%🙂[[a]]", "[[a]]", "{start: 6, end: 11}"),
        ] {
            let vault = vault(note.as_bytes(), "");
            let fields = Ofm.open(&vault).metadata(&vault.documents[0]).unwrap();
            let links = fields["links"].as_ref().unwrap().to_string();
            assert!(
                links.contains(&format!("{original:?}")),
                "{note:?}: {links}"
            );
            assert!(links.contains(position), "{note:?}: {links}");
        }
    }

    #[test]
    fn has_the_properties_of_a_note_that_has_any() {
        let properties = |note: &str| {
            let vault = vault(note.as_bytes(), "");
            let fields = Ofm.open(&vault).metadata(&vault.documents[0]).unwrap();
            let names = [
                "frontmatter",
                FRONTMATTER_ORDER,
                "frontmatterPosition",
                "frontmatterLinks",
            ];
            names.map(|name| fields[name].as_ref().map(ToString::to_string))
        };
        let note = "---\nb: [-0, ~, true]\n1: '[[c#d]]'\n---\n";
        let expected = [
            r#"{1: "[[c#d]]", b: [-0, null, true]}"#,
            r#"["1", "b"]"#,
            "{start: 0, end: 37}",
            r#"[{key: "1", link: "c#d", original: "[[c#d]]", displayText: "c > d"}]"#,
        ];
        assert_eq!(properties(note).map(Option::unwrap_or_default), expected);
        // Obsidian has a list also if there are no links.
        let [.., links] = properties("---\na: 1\n---\n");
        assert_eq!(links.as_deref(), Some("[]"));
        assert_eq!(properties("---\na: [\n---\n"), [const { None }; 4]);
        assert_eq!(properties("a: 1\n"), [const { None }; 4]);
    }

    #[test]
    fn has_the_ids_of_blocks_and_of_items() {
        let vault = vault(b"- a ^b\n\n^C\n\nd ^c\n", "");
        let fields = Ofm.open(&vault).metadata(&vault.documents[0]).unwrap();
        let ids = |field: &str| fields[field].as_ref().map(ToString::to_string).unwrap();
        // The last one with an id has it, and a list gives its own to no item.
        let list = r#"{type: "list", position: {start: 0, end: 6}, id: "C"}"#;
        let text = r#"{type: "paragraph", position: {start: 12, end: 16}, id: "c"}"#;
        assert_eq!(ids("sections"), format!("[{list}, {text}]"));
        assert_eq!(
            ids("listItems"),
            r#"[{position: {start: 0, end: 6}, parent: -1, id: "b"}]"#
        );
        let blocks = [
            r#"b: {id: "b", position: {start: 0, end: 6}}"#,
            r#"c: {id: "c", position: {start: 12, end: 16}}"#,
        ];
        assert_eq!(ids("blocks"), format!("{{{}}}", blocks.join(", ")));
    }

    #[test]
    fn has_the_items_of_lists() {
        let items = |note: &str| {
            let vault = vault(note.as_bytes(), "");
            let fields = Ofm.open(&vault).metadata(&vault.documents[0]).unwrap();
            fields["listItems"].as_ref().map(ToString::to_string)
        };
        assert_eq!(
            items("é\n\n- a\n").as_deref(),
            Some(r#"[{position: {start: 4, end: 7}, parent: -2}]"#)
        );
        assert_eq!(items("a\n"), None);
    }

    /// As the app gets it, and with the same line breaks as the page in one text.
    #[test]
    fn gives_the_page_in_parts() {
        let mut vault = vault(b"- [ ] c\nd ![[b.zip]]", "");
        vault.files.push("b.zip".into());
        let renderer = Ofm.open(&vault);
        for (strict, line_break) in [(false, "c<br>\nd"), (true, "c\nd")] {
            let page = renderer
                .parts(&vault.documents[0], strict)
                .unwrap()
                .unwrap();
            let [first, card] = &page.parts[..] else {
                panic!("{}", page.parts.len());
            };
            assert!(first.html.contains(line_break), "{}", first.html);
            for mark in [
                "data-ns-mark=\"0123456789abcdef 3\"",
                "data-ns-part=\"0123456789abcdef 1\"",
            ] {
                assert!(first.html.contains(mark), "{}", first.html);
            }
            assert!(first.frame.is_empty() && card.html.is_empty());
            assert!(card.frame.contains("b.zip"), "{}", card.frame);
        }
    }

    #[test]
    fn links_lead_to_the_files_of_the_vault() {
        let mut vault = vault(b"[[b#c|d]] [[#e]] [[f]]", "");
        vault.files.push("x/B.md".into());
        vault.made.insert("f.md".into(), String::new());
        let fields = Ofm.open(&vault).metadata(&vault.documents[0]).unwrap();
        let shown = |name: &str| fields[name].as_ref().unwrap().to_string();
        assert_eq!(shown("resolvedLinks"), "{a.md: 1, f.md: 1, x/B.md: 1}");
        assert_eq!(shown("unresolvedLinks"), "{}");
        let links = shown("links");
        let first = r##"[{link: "b#c", original: "[[b#c|d]]", displayText: "d", position: {start: 0, end: 9}}, "##;
        assert!(links.starts_with(first), "{links}");
    }

    #[test]
    fn has_embeds_and_definitions_of_a_note_that_has_any() {
        let fields = |note: &str| {
            let vault = vault(note.as_bytes(), "");
            let fields = Ofm.open(&vault).metadata(&vault.documents[0]).unwrap();
            ["links", "embeds", "referenceLinks"]
                .map(|it| fields[it].as_ref().map(ToString::to_string))
        };
        let embed =
            r#"[{link: "c", original: "![b](c)", displayText: "b", position: {start: 0, end: 7}}]"#;
        let definition = r#"[{id: "D", link: "e:f", position: {start: 9, end: 17}}]"#;
        assert_eq!(
            fields("![b](c)\n\n[D]: e:f\n"),
            [None, Some(embed.to_string()), Some(definition.to_string())]
        );
        assert_eq!(fields("a\n"), [None, None, None]);
    }

    #[test]
    fn the_setting_for_line_breaks_is_passed_on() {
        let vault = vault(b"a\nb", "");
        let page = |strict| {
            let page = Ofm.open(&vault).parts(&vault.documents[0], strict);
            let parts = page.unwrap().unwrap().parts.into_iter();
            parts
                .map(|part| (part.frame, part.html))
                .collect::<Vec<_>>()
        };
        let only = |html: &str| vec![(String::new(), html.to_string())];
        assert_eq!(page(true), only("<p dir=\"auto\">a\nb</p>"));
        assert_eq!(page(false), only("<p dir=\"auto\">a<br>\nb</p>"));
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
