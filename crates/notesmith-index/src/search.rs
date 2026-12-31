use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context;
use notesmith_core::Note;
use serde::{Deserialize, Serialize};
use tantivy::{
    Index, IndexReader, IndexWriter, ReloadPolicy, TantivyError, Term,
    collector::TopDocs,
    directory::error::LockError,
    doc,
    query::{BooleanQuery, Occur, Query, QueryParser, TermQuery, TermSetQuery},
    schema::{
        Field, IndexRecordOption, STORED, STRING, Schema, SchemaBuilder, TEXT, TantivyDocument,
        Value,
    },
    snippet::{Snippet, SnippetGenerator},
};

use crate::indexer::extract_note_metadata;
use crate::stop::{IsWanted, check_not_stopping};
use crate::wait::{InUse, WaitBudget};

/// Others are done sooner, except for a reindex of a big vault.
const WAIT_FOR_NOTE: Duration = Duration::from_secs(10);
const INDEX_WRITER_MEMORY_BUDGET_BYTES: usize = 50_000_000;
const TITLE_BOOST: f32 = 2.0;

pub struct SearchIndex {
    path: PathBuf,
    index: Index,
    reader: IndexReader,
    schema: Schema,
    vault_name_field: Field,
    path_field: Field,
    title_field: Field,
    body_field: Field,
    note_type_field: Field,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub vault_name: String,
    pub path: String,
    pub title: String,
    pub note_type: String,
    pub score: f32,
    pub snippet: String,
    /// Where the marked text of the snippet is in the note. None if only the title has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit: Option<Hit>,
}

/// A place in a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    /// How many bytes the note has from there on. From the end, because the properties are not in the index.
    pub rest: usize,
    /// The text, as it stands there.
    pub text: String,
}

impl SearchIndex {
    pub fn open(index_dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(index_dir)?;
        let schema = build_schema();
        let directory = tantivy::directory::MmapDirectory::open(index_dir)?;
        let index = Index::open_or_create(directory, schema.clone())?;
        Self::from_index(index, schema, index_dir)
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        let schema = build_schema();
        let index = Index::create_in_ram(schema.clone());
        Self::from_index(index, schema, Path::new(":memory:"))
    }

    pub fn reindex(&self, vault_name: &str, notes: &[Note]) -> anyhow::Result<()> {
        self.reindex_except(vault_name, &[], notes)
    }

    /// Replaces all notes, except for those at `kept`, by `notes`.
    pub fn reindex_except(
        &self,
        vault_name: &str,
        kept: &[String],
        notes: &[Note],
    ) -> anyhow::Result<()> {
        self.reindex_with(
            self.wait_for_writer(Duration::ZERO)?,
            vault_name,
            kept,
            notes,
            &|| Ok(()),
        )
    }

    /// [`Self::reindex`] for an index that was just opened: it waits for another process
    /// that is writing to the index, instead of failing at once.
    pub fn first_reindex(
        &self,
        vault_name: &str,
        notes: &[Note],
        budget: &mut WaitBudget,
        is_wanted: IsWanted,
    ) -> anyhow::Result<()> {
        let writer = budget.spend(|timeout| self.wait_for_writer(timeout))?;
        self.reindex_with(writer, vault_name, &[], notes, is_wanted)
    }

    fn reindex_with(
        &self,
        writer: IndexWriter,
        vault_name: &str,
        kept: &[String],
        notes: &[Note],
        is_wanted: IsWanted,
    ) -> anyhow::Result<()> {
        let vault = Term::from_field_text(self.vault_name_field, vault_name);
        if kept.is_empty() {
            writer.delete_term(vault);
        } else {
            let kept = kept
                .iter()
                .map(|path| Term::from_field_text(self.path_field, path));
            let vault: Box<dyn Query> = Box::new(TermQuery::new(vault, IndexRecordOption::Basic));
            let kept: Box<dyn Query> = Box::new(TermSetQuery::new(kept));
            let others = BooleanQuery::new(vec![(Occur::Must, vault), (Occur::MustNot, kept)]);
            writer.delete_query(Box::new(others))?;
        }

        for note in notes {
            check_not_stopping()?;
            is_wanted()?;
            writer.add_document(self.document_for(vault_name, note))?;
        }

        self.commit(writer)
    }

    pub fn check_integrity(&self) -> anyhow::Result<bool> {
        match self.reader.reload() {
            Ok(()) => {
                let searcher = self.reader.searcher();
                let _ = searcher.segment_readers().len();
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }

    pub fn update_note(&self, vault_name: &str, note: &Note) -> anyhow::Result<()> {
        self.apply(vault_name, &[], std::slice::from_ref(note))
    }

    pub fn remove_note(&self, vault_name: &str, path: &str) -> anyhow::Result<()> {
        self.apply(vault_name, &[path.to_string()], &[])
    }

    /// Takes out the notes at `removed`, and indexes `changed` anew, all at once.
    pub fn apply(
        &self,
        vault_name: &str,
        removed: &[String],
        changed: &[Note],
    ) -> anyhow::Result<()> {
        let writer = self.wait_for_writer(WAIT_FOR_NOTE)?;
        let changed_paths = changed.iter().map(|note| note.path.as_str());
        for path in removed.iter().map(String::as_str).chain(changed_paths) {
            writer.delete_term(Term::from_field_text(self.path_field, path));
        }
        for note in changed {
            check_not_stopping()?;
            writer.add_document(self.document_for(vault_name, note))?;
        }
        self.commit(writer)
    }

    pub fn search(&self, query: &str, limit: usize) -> anyhow::Result<Vec<SearchResult>> {
        if limit == 0 || query.trim().is_empty() {
            return Ok(Vec::new());
        }

        let parsed_query = self.parse_query(query)?;
        self.search_with_query(&*parsed_query, limit)
    }

    pub fn search_in_paths(
        &self,
        query: &str,
        limit: usize,
        allowed_paths: &HashSet<String>,
    ) -> anyhow::Result<Vec<SearchResult>> {
        if limit == 0 || query.trim().is_empty() || allowed_paths.is_empty() {
            return Ok(Vec::new());
        }

        let parsed_query = self.parse_query(query)?;
        let path_terms = allowed_paths
            .iter()
            .map(|path| Term::from_field_text(self.path_field, path))
            .collect::<Vec<_>>();
        let filtered_query = BooleanQuery::new(vec![
            (Occur::Must, parsed_query),
            (Occur::Must, Box::new(TermSetQuery::new(path_terms))),
        ]);
        self.search_with_query(&filtered_query, limit)
    }

    fn from_index(index: Index, schema: Schema, path: &Path) -> anyhow::Result<Self> {
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()?;

        Ok(Self {
            path: path.to_path_buf(),
            index,
            reader,
            vault_name_field: schema
                .get_field("vault_name")
                .context("missing vault_name field")?,
            path_field: schema.get_field("path").context("missing path field")?,
            title_field: schema.get_field("title").context("missing title field")?,
            body_field: schema.get_field("body").context("missing body field")?,
            note_type_field: schema
                .get_field("note_type")
                .context("missing note_type field")?,
            schema,
        })
    }

    /// Commits, and waits for the segments that are merged after it. A writer that is dropped
    /// lets the next one start, but a merge that is about to end can still write its older list
    /// of segments over what the next one commits.
    fn commit(&self, mut writer: IndexWriter) -> anyhow::Result<()> {
        writer.commit()?;
        if let Err(error) = writer.wait_merging_threads() {
            tracing::warn!("segments of the full-text index were not merged: {error}");
        }
        self.reader.reload()?;
        Ok(())
    }

    fn wait_for_writer(&self, timeout: Duration) -> anyhow::Result<IndexWriter> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.index.writer(INDEX_WRITER_MEMORY_BUDGET_BYTES) {
                Err(TantivyError::LockFailure(LockError::LockBusy, _)) => {
                    if Instant::now() >= deadline {
                        return Err(InUse {
                            path: self.path.clone(),
                        }
                        .into());
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                result => return result.map_err(anyhow::Error::from),
            }
        }
    }

    fn parse_query(&self, query: &str) -> anyhow::Result<Box<dyn Query>> {
        let mut parser =
            QueryParser::for_index(&self.index, vec![self.title_field, self.body_field]);
        parser.set_field_boost(self.title_field, TITLE_BOOST);
        parser.parse_query(query).map_err(anyhow::Error::from)
    }

    fn search_with_query(
        &self,
        query: &dyn Query,
        limit: usize,
    ) -> anyhow::Result<Vec<SearchResult>> {
        let searcher = self.reader.searcher();
        let top_docs = searcher.search(query, &TopDocs::with_limit(limit))?;

        let mut body_snippets = SnippetGenerator::create(&searcher, query, self.body_field)?;
        body_snippets.set_max_num_chars(160);
        let mut title_snippets = SnippetGenerator::create(&searcher, query, self.title_field)?;
        title_snippets.set_max_num_chars(160);

        top_docs
            .into_iter()
            .map(|(score, doc_address)| {
                let document: TantivyDocument = searcher.doc(doc_address)?;
                let body = body_snippets.snippet_from_doc(&document);
                let hit = document
                    .get_first(self.body_field)
                    .and_then(|body| body.as_str())
                    .and_then(|text| hit(&body, text));
                let snippet = snippet_html(&body);
                let snippet = if snippet.is_empty() {
                    snippet_html(&title_snippets.snippet_from_doc(&document))
                } else {
                    snippet
                };

                Ok(SearchResult {
                    vault_name: stored_text(&document, self.vault_name_field),
                    path: stored_text(&document, self.path_field),
                    title: stored_text(&document, self.title_field),
                    note_type: stored_text(&document, self.note_type_field),
                    score,
                    snippet,
                    hit,
                })
            })
            .collect()
    }

    fn document_for(&self, vault_name: &str, note: &Note) -> TantivyDocument {
        let (note_type, title, _, _) = extract_note_metadata(note);
        doc!(
            self.vault_name_field => vault_name.to_string(),
            self.path_field => note.path.as_str().to_string(),
            self.title_field => title,
            self.body_field => note.body.clone(),
            self.note_type_field => note_type,
        )
    }

    #[allow(dead_code)]
    pub(crate) fn schema(&self) -> &Schema {
        &self.schema
    }
}

fn build_schema() -> Schema {
    let mut builder = SchemaBuilder::default();
    builder.add_text_field("vault_name", STRING | STORED);
    builder.add_text_field("path", STRING | STORED);
    builder.add_text_field("title", TEXT | STORED);
    builder.add_text_field("body", TEXT | STORED);
    builder.add_text_field("note_type", STRING | STORED);
    builder.build()
}

fn stored_text(document: &TantivyDocument, field: Field) -> String {
    document
        .get_first(field)
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string()
}

/// The first of its marked texts, with those that follow with only a space between.
fn hit(snippet: &Snippet, body: &str) -> Option<Hit> {
    let fragment = snippet.fragment();
    let mut ranges: Vec<_> = snippet.highlighted().to_vec();
    ranges.sort_by_key(|it| it.start);
    let mut ranges = ranges.into_iter();
    let mut found = ranges.next()?;
    for next in ranges {
        if next.start > found.end && fragment.get(found.end..next.start) != Some(" ") {
            break;
        }
        found.end = found.end.max(next.end);
    }
    let start = body.find(fragment)? + found.start;
    Some(Hit {
        rest: body.len() - start,
        text: fragment.get(found)?.to_string(),
    })
}

fn snippet_html(snippet: &Snippet) -> String {
    let html = snippet.to_html();
    if strip_html(&html).trim().is_empty() {
        String::new()
    } else {
        html
    }
}

fn strip_html(text: &str) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut inside_tag = false;

    for ch in text.chars() {
        match ch {
            '<' => inside_tag = true,
            '>' => inside_tag = false,
            _ if !inside_tag => stripped.push(ch),
            _ => {}
        }
    }

    stripped
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use notesmith_core::Note;

    use super::{Hit, SearchIndex};
    use crate::wait::{InUse, WaitBudget};

    #[test]
    fn a_result_says_where_its_text_is() {
        let index = SearchIndex::open_in_memory().unwrap();
        let long = "word ".repeat(200);
        let body = format!("{long}\n\n\u{e4} <big> Red   apple Red Apple, end\n");
        index.reindex("v", &[sample_note("a.md", &body)]).unwrap();
        for (query, text) in [
            ("apple", "apple"),
            ("red apple", "Red"),
            ("\"red apple\" big", "big"),
            ("end", "end"),
        ] {
            let results = index.search(query, 5).unwrap();
            let hit = results[0].hit.clone().unwrap();
            assert_eq!(hit.text, text, "{query}");
            assert!(body[body.len() - hit.rest..].starts_with(text), "{query}");
        }
        let body = "a red apple, red";
        index.reindex("v", &[sample_note("a.md", body)]).unwrap();
        let hit = index.search("apple red", 5).unwrap()[0].hit.clone();
        let text = "red apple".to_string();
        assert_eq!(hit, Some(Hit { rest: 14, text }));
    }

    #[test]
    fn check_integrity_reports_healthy_index() {
        let index = SearchIndex::open_in_memory().unwrap();
        index
            .reindex(
                "work",
                &[sample_note("Inbox/healthy.md", "healthy search index")],
            )
            .unwrap();

        assert!(index.check_integrity().unwrap());
    }

    #[test]
    fn the_first_reindex_waits_for_another_writer() {
        let dir = tempfile::tempdir().unwrap();
        let other = SearchIndex::open(dir.path()).unwrap();
        let index = SearchIndex::open(dir.path()).unwrap();
        let notes = [sample_note("Inbox/a.md", "some words")];
        let writer = other.wait_for_writer(Duration::ZERO).unwrap();

        assert!(index.reindex("work", &notes).is_err());
        let error = index
            .wait_for_writer(Duration::from_millis(50))
            .err()
            .expect("the other writer holds the lock");
        assert!(InUse::caused(&error), "{error}");

        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                drop(writer);
            });
            index
                .first_reindex("work", &notes, &mut WaitBudget::default(), &|| Ok(()))
                .unwrap();
        });
        assert_eq!(index.search("words", 10).unwrap().len(), 1);
    }

    #[test]
    fn a_single_update_waits_for_another_writer() {
        let dir = tempfile::tempdir().unwrap();
        let other = SearchIndex::open(dir.path()).unwrap();
        let index = SearchIndex::open(dir.path()).unwrap();
        let writer = other.wait_for_writer(Duration::ZERO).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                drop(writer);
            });
            index
                .update_note("work", &sample_note("a.md", "word"))
                .unwrap();
        });
        assert_eq!(index.search("word", 10).unwrap().len(), 1);
    }

    #[test]
    fn no_merge_is_left_behind_for_the_next_writer() {
        let dir = tempfile::tempdir().unwrap();
        let index = SearchIndex::open(dir.path()).unwrap();
        for number in 0..30 {
            index
                .update_note("work", &sample_note(&format!("{number}.md"), "word"))
                .unwrap();
            // As soon as there are eight, they are merged.
            assert!(index.index.searchable_segment_ids().unwrap().len() < 8);
        }
        assert_eq!(index.search("word", 100).unwrap().len(), 30);
    }

    fn sample_note(path: &str, body: &str) -> Note {
        Note {
            vault: notesmith_core::VaultName::new("work"),
            path: path.into(),
            frontmatter: None,
            raw_frontmatter: None,
            body: body.to_string(),
            tasks: Vec::new(),
            links: Vec::new(),
            inline_fields: Vec::new(),
            blocks: Vec::new(),
            hash: format!("hash-{path}"),
            text_tags: Vec::new(),
            tasks_unknown: None,
            links_unknown: None,
            properties_unknown: None,
            property_links: Vec::new(),
            property_tags: Vec::new(),
        }
    }
}
