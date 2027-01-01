//! notesmith-routing: YAML-driven routing rules, destination resolver, and archive workflow

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use globset::Glob;
use minijinja::Environment;
use notesmith_core::{NotesmithError, VaultEngine, VaultPath, WriteResult};
use notesmith_vault::{Changes, Properties};
use serde::{Deserialize, Deserializer, Serialize};
use serde_yaml::{Mapping, Value};

// ── Types ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RoutingConfig {
    pub version: u32,
    pub defaults: Defaults,
    pub rules: Vec<RoutingRule>,
}

#[derive(Debug, Deserialize)]
struct RawRoutingConfig {
    version: u32,
    #[serde(default)]
    defaults: Option<Defaults>,
    #[serde(default)]
    default_on_exists: Option<OnExists>,
    rules: Vec<RoutingRule>,
}

impl<'de> Deserialize<'de> for RoutingConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawRoutingConfig::deserialize(deserializer)?;
        let defaults = raw.defaults.unwrap_or_else(|| Defaults {
            on_exists: raw.default_on_exists.unwrap_or_else(default_on_exists),
        });
        Ok(Self {
            version: raw.version,
            defaults,
            rules: raw.rules,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Defaults {
    #[serde(default = "default_on_exists")]
    pub on_exists: OnExists,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            on_exists: default_on_exists(),
        }
    }
}

fn default_on_exists() -> OnExists {
    OnExists::Skip
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OnExists {
    Skip,
    Overwrite,
    Rename,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RoutingRule {
    pub id: String,
    #[serde(default)]
    pub auto: bool,
    pub when: Predicate,
    pub then: RoutingAction,
    #[serde(default)]
    pub on_exists: Option<OnExists>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub enum Predicate {
    All(Vec<Predicate>),
    Any(Vec<Predicate>),
    Not(Box<Predicate>),
    FieldEquals { key: String, value: String },
    FieldExists(String),
    TagsInclude(Vec<String>),
    TagsExclude(Vec<String>),
    PathGlob(String),
}

impl<'de> Deserialize<'de> for Predicate {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        parse_predicate_value(&value).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct RoutingAction {
    #[serde(default)]
    pub move_to: Option<String>,
    #[serde(default)]
    pub set_fields: BTreeMap<String, String>,
    #[serde(default)]
    pub remove_fields: Vec<String>,
    #[serde(default)]
    pub add_tags: Vec<String>,
    #[serde(default)]
    pub remove_tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RouteMatch {
    pub rule_id: String,
    pub destination: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RouteLogEntry {
    pub note_path: String,
    pub rule_id: Option<String>,
    pub from_path: String,
    pub to_path: String,
    pub mutations_json: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RouteResult {
    pub from: String,
    pub to: String,
    pub rule_id: String,
    pub route_log: RouteLogEntry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteContext {
    pub path: String,
    pub fields: HashMap<String, String>,
    pub tags: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum RoutingError {
    #[error("routing config not found at {path}")]
    ConfigNotFound { path: PathBuf },
    #[error("invalid routing config: {reason}")]
    InvalidConfig { reason: String },
    #[error("no matching rule for {path}")]
    NoMatch { path: String },
    #[error("destination already exists: {path}")]
    DestinationExists { path: String },
    #[error("note has no frontmatter: {path}")]
    NoFrontmatter { path: String },
    #[error("invalid frontmatter for {path}: {reason}")]
    InvalidFrontmatter { path: String, reason: String },
    #[error(
        "{reason}, so {path} was not filed. Change its properties in the text of the note first"
    )]
    PropertiesNotChangeable {
        path: String,
        reason: notesmith_vault::NotChangeable,
    },
    #[error("note already archived: {path}")]
    AlreadyArchived { path: String },
    #[error("the note was saved again each time it was to be filed, so it was not: {path}")]
    SavedMeanwhile { path: String },
    #[error("render error: {0}")]
    RenderError(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("vault error: {0}")]
    VaultError(String),
    /// The note or its folder is not there, its path was refused, or it is read-only.
    #[error(transparent)]
    Note(notesmith_core::NotesmithError),
}

impl From<notesmith_core::NotesmithError> for RoutingError {
    fn from(error: notesmith_core::NotesmithError) -> Self {
        match error {
            notesmith_core::NotesmithError::NoteNotFound { .. }
            | notesmith_core::NotesmithError::FolderGone { .. }
            | notesmith_core::NotesmithError::ReadOnly { .. }
            | notesmith_core::NotesmithError::NotReadable { .. }
            | notesmith_core::NotesmithError::FolderReadOnly { .. }
            | notesmith_core::NotesmithError::OldNoteLeft { .. }
            | notesmith_core::NotesmithError::InvalidPath { .. } => Self::Note(error),
            other => Self::VaultError(other.to_string()),
        }
    }
}

#[derive(Debug, Clone)]
struct ParsedNote {
    is_archived: bool,
    context: NoteContext,
}

#[derive(Debug, Clone)]
struct RoutePlan {
    rule_id: String,
    destination: String,
    updated_content: String,
    on_exists: OnExists,
    route_log: RouteLogEntry,
}

/// How often to file a note that is saved again each time.
const MAX_TRIES: usize = 5;

// ── Engine ────────────────────────────────────────────────────────────────────

pub struct RoutingEngine {
    config: RoutingConfig,
}

impl RoutingEngine {
    pub fn load(vault_root: &Path) -> Result<Self, RoutingError> {
        let config_path = vault_root.join(".notesmith").join("routing.yaml");
        if !config_path.exists() {
            return Err(RoutingError::ConfigNotFound { path: config_path });
        }
        let content = std::fs::read_to_string(&config_path)?;
        let config: RoutingConfig =
            serde_yaml::from_str(&content).map_err(|e| RoutingError::InvalidConfig {
                reason: e.to_string(),
            })?;
        Ok(Self { config })
    }

    pub fn from_config(config: RoutingConfig) -> Self {
        Self { config }
    }

    /// Preview where a note would be routed without moving it.
    pub fn preview(&self, note_path: &str, content: &str) -> Result<RouteMatch, RoutingError> {
        let plan = self.plan_route(note_path, content, false)?;
        Ok(RouteMatch {
            rule_id: plan.rule_id,
            destination: plan.destination,
        })
    }

    /// Route a single note: read → match → mutate → write → move.
    /// Routing is filing — the note stays active. Use [`Self::apply_archive`]
    /// for archive semantics.
    pub fn apply(
        &self,
        vault_root: &Path,
        note_path: &str,
        engine: &dyn notesmith_core::VaultEngine,
    ) -> Result<RouteResult, RoutingError> {
        self.apply_inner(vault_root, note_path, engine, false)
    }

    /// [`Self::apply`] for several notes. All of them get their places first, as the vault is then, and if one cannot be filed, none is.
    /// Two never get the same place, also not with `overwrite`. After that only what cannot be known before stops it half way, such as a
    /// full disk or somebody who saves a note meanwhile. `filed` is called after each note.
    pub fn apply_all(
        &self,
        vault_root: &Path,
        paths: &[String],
        engine: &dyn notesmith_core::VaultEngine,
        mut filed: impl FnMut(&RouteResult),
    ) -> Result<Vec<RouteResult>, RoutingError> {
        let mut results = Vec::new();
        for filing in self.plan_all(vault_root, paths, engine)? {
            let to = VaultPath::new(filing.to.clone()).resolve_for_writing(vault_root)?;
            // The plan knows them already, unless the disk takes two names for the same that differ in it.
            let is_of_another = |it: &RouteResult| {
                let other = VaultPath::new(it.to.clone()).resolve_for_writing(vault_root);
                other.is_ok_and(|other| notesmith_vault::same_entry(&other, &to))
            };
            if results.iter().any(is_of_another) {
                return Err(RoutingError::DestinationExists { path: filing.to });
            }
            let result = self.apply_planned(vault_root, &filing, engine)?;
            filed(&result);
            results.push(result);
        }
        Ok(results)
    }

    fn plan_all(
        &self,
        vault_root: &Path,
        paths: &[String],
        engine: &dyn notesmith_core::VaultEngine,
    ) -> Result<Vec<Filing>, RoutingError> {
        let place = |path: &str| notesmith_vault::real_place(vault_root, &VaultPath::new(path));
        let mut sources = HashSet::new();
        let mut notes = Vec::new();
        for path in paths {
            let from = place(path)?;
            // One that is named twice is filed once.
            if sources.insert(from.clone()) {
                notes.push((path, from));
            }
        }
        let mut places = Places::default();
        let mut filings = Vec::new();
        for (path, from) in notes {
            let vault_path = VaultPath::new(path.clone());
            let content = engine.read(vault_root, &vault_path)?;
            let plan = self.plan_route(path, &content, false)?;
            let is_free = |to: &str| -> Result<bool, RoutingError> {
                let place = place(to)?;
                Ok(!places.is_taken(&place)
                    && (places.left.contains(&place) || !file_exists(vault_root, to)?))
            };
            let taken = |path: &str| RoutingError::DestinationExists {
                path: path.to_string(),
            };
            let wanted = plan.destination;
            // Another number would not help.
            if places.is_below_a_note(&place(&wanted)?) {
                return Err(taken(&wanted));
            }
            let to = if wanted == *path || is_free(&wanted)? {
                wanted.clone()
            } else {
                match plan.on_exists {
                    OnExists::Skip => return Err(taken(&wanted)),
                    OnExists::Rename => next_free_destination(&wanted, is_free)?,
                    OnExists::Overwrite => {
                        let at = place(&wanted)?;
                        // Nor one that is filed only later.
                        let is_of_another = at != from && sources.contains(&at);
                        if is_of_another {
                            return Err(taken(&wanted));
                        }
                        wanted.clone()
                    }
                }
            };
            let at = place(&to)?;
            // However it was chosen.
            if places.is_taken(&at) {
                return Err(taken(&to));
            }
            let hash = blake3::hash(content.as_bytes()).to_hex();
            let replace = plan.on_exists == OnExists::Overwrite;
            // With another text by now it is read again when it is filed.
            notesmith_vault::check_move(
                vault_root,
                &vault_path,
                &VaultPath::new(to.clone()),
                hash.as_str(),
                replace,
            )?;
            places.move_note(from, at);
            filings.push(Filing {
                path: path.clone(),
                wanted,
                to,
            });
        }
        Ok(filings)
    }

    /// Files a note where the plan says, and nowhere else.
    fn apply_planned(
        &self,
        vault_root: &Path,
        filing: &Filing,
        engine: &dyn notesmith_core::VaultEngine,
    ) -> Result<RouteResult, RoutingError> {
        let from = VaultPath::new(filing.path.clone());
        for _ in 0..MAX_TRIES {
            let content = engine.read(vault_root, &from)?;
            let hash = blake3::hash(content.as_bytes()).to_hex();
            let plan = self.plan_route(&filing.path, &content, false)?;
            // With this text it belongs elsewhere.
            if plan.destination != filing.wanted {
                break;
            }
            let on_exists = match plan.on_exists {
                OnExists::Overwrite => OnExists::Overwrite,
                _ => OnExists::Skip,
            };
            let saved = save_at_destination(
                vault_root,
                &from,
                hash.as_str(),
                &plan.updated_content,
                filing.to.clone(),
                &on_exists,
                engine,
            )?;
            if let Some(to) = saved {
                return Ok(plan.result(&filing.path, to));
            }
        }
        Err(RoutingError::SavedMeanwhile {
            path: filing.path.clone(),
        })
    }

    /// Route a single note and stamp it `archived: true` / `archived-at`.
    pub fn apply_archive(
        &self,
        vault_root: &Path,
        note_path: &str,
        engine: &dyn notesmith_core::VaultEngine,
    ) -> Result<RouteResult, RoutingError> {
        self.apply_inner(vault_root, note_path, engine, true)
    }

    fn apply_inner(
        &self,
        vault_root: &Path,
        note_path: &str,
        engine: &dyn notesmith_core::VaultEngine,
        stamp_archived: bool,
    ) -> Result<RouteResult, RoutingError> {
        let vault_path = notesmith_core::VaultPath::new(note_path.to_string());

        // Somebody may save the note meanwhile. Their text may belong elsewhere, so it gets a
        // plan of its own. The changes of the rule are never saved before the move: read again,
        // such a text could match no rule, or count as archived already.
        for _ in 0..MAX_TRIES {
            let content = engine.read(vault_root, &vault_path)?;
            let hash = blake3::hash(content.as_bytes()).to_hex();
            let plan = self.plan_route(note_path, &content, stamp_archived)?;
            let destination =
                resolve_destination(vault_root, note_path, &plan.destination, &plan.on_exists)?;
            let Some(destination) = save_at_destination(
                vault_root,
                &vault_path,
                hash.as_str(),
                &plan.updated_content,
                destination,
                &plan.on_exists,
                engine,
            )?
            else {
                continue;
            };

            return Ok(plan.result(note_path, destination));
        }
        Err(RoutingError::SavedMeanwhile {
            path: note_path.to_string(),
        })
    }

    fn plan_route(
        &self,
        note_path: &str,
        content: &str,
        stamp_archived: bool,
    ) -> Result<RoutePlan, RoutingError> {
        let parsed = parse_note(note_path, content)?;
        if parsed.is_archived {
            return Err(RoutingError::AlreadyArchived {
                path: note_path.to_string(),
            });
        }

        for rule in &self.config.rules {
            if evaluate(&rule.when, &parsed.context) {
                let archived_at = stamp_archived
                    .then(|| chrono::Local::now().format("%Y-%m-%d %H:%M").to_string());
                let updated_content = notesmith_vault::change_properties(content, |properties| {
                    apply_action_mutations(properties, &rule.then);
                    if let Some(time) = &archived_at {
                        stamp_archived_fields(properties, time);
                    }
                })
                .map_err(|reason| RoutingError::PropertiesNotChangeable {
                    path: note_path.to_string(),
                    reason,
                })?;
                // The destination says what the note has with the changes.
                let destination = match &rule.then.move_to {
                    Some(template) => {
                        let filed = Properties::of_note(&updated_content);
                        render_destination(template, &note_context(note_path, filed), note_path)?
                    }
                    None => note_path.to_string(),
                };
                let route_log = build_route_log(note_path, &destination, &rule.id, &rule.then);

                return Ok(RoutePlan {
                    rule_id: rule.id.clone(),
                    destination,
                    updated_content,
                    on_exists: rule
                        .on_exists
                        .clone()
                        .unwrap_or_else(|| self.config.defaults.on_exists.clone()),
                    route_log,
                });
            }
        }

        Err(RoutingError::NoMatch {
            path: note_path.to_string(),
        })
    }
}

impl RoutePlan {
    /// Once the note is filed at `to`.
    fn result(self, from: &str, to: String) -> RouteResult {
        let route_log = RouteLogEntry {
            to_path: to.clone(),
            note_path: to.clone(),
            ..self.route_log
        };
        RouteResult {
            from: from.to_string(),
            to,
            rule_id: self.rule_id,
            route_log,
        }
    }
}

/// Where a note of a request goes.
struct Filing {
    path: String,
    /// What the rule says.
    wanted: String,
    /// The same, or with a number.
    to: String,
}

/// The [real places](notesmith_vault::real_place) of a vault that change with the notes filed so far.
#[derive(Default)]
struct Places {
    left: HashSet<PathBuf>,
    taken: HashSet<PathBuf>,
    /// Those that the taken ones are in.
    folders: HashSet<PathBuf>,
}

impl Places {
    /// Whether one of the notes will be here, or this is in a note or a folder of one.
    fn is_taken(&self, place: &Path) -> bool {
        self.folders.contains(place) || self.taken.contains(place) || self.is_below_a_note(place)
    }

    fn is_below_a_note(&self, place: &Path) -> bool {
        place.ancestors().skip(1).any(|it| self.taken.contains(it))
    }

    fn move_note(&mut self, from: PathBuf, to: PathBuf) {
        let folders = to.ancestors().skip(1).map(Path::to_path_buf);
        self.folders.extend(folders);
        self.left.insert(from);
        self.taken.insert(to);
    }
}

// ── Predicate parsing and evaluation ──────────────────────────────────────────

fn parse_predicate_value(value: &Value) -> Result<Predicate, String> {
    let Value::Mapping(mapping) = value else {
        return Err("predicates must be mappings".to_string());
    };
    parse_predicate_mapping(mapping)
}

fn parse_predicate_mapping(mapping: &Mapping) -> Result<Predicate, String> {
    if mapping.is_empty() {
        return Ok(Predicate::All(Vec::new()));
    }

    let mut predicates = Vec::new();
    for (raw_key, raw_value) in mapping {
        let key = yaml_key(raw_key).ok_or_else(|| "predicate keys must be strings".to_string())?;
        let predicate = match key.as_str() {
            "all" => Predicate::All(parse_predicate_list(raw_value)?),
            "any" => Predicate::Any(parse_predicate_list(raw_value)?),
            "not" => Predicate::Not(Box::new(parse_predicate_value(raw_value)?)),
            "field_exists" => Predicate::FieldExists(required_string(raw_value, "field_exists")?),
            "tags_include" => Predicate::TagsInclude(string_list(raw_value, "tags_include")?),
            "tags_exclude" => Predicate::TagsExclude(string_list(raw_value, "tags_exclude")?),
            "path" | "path_glob" => Predicate::PathGlob(required_string(raw_value, "path")?),
            _ if key.starts_with("field.") => Predicate::FieldEquals {
                key: key.trim_start_matches("field.").to_string(),
                value: required_string(raw_value, &key)?,
            },
            _ => Predicate::FieldEquals {
                key,
                value: required_string(raw_value, "field")?,
            },
        };
        predicates.push(predicate);
    }

    if predicates.len() == 1 {
        Ok(predicates
            .into_iter()
            .next()
            .unwrap_or(Predicate::All(Vec::new())))
    } else {
        Ok(Predicate::All(predicates))
    }
}

fn parse_predicate_list(value: &Value) -> Result<Vec<Predicate>, String> {
    let Value::Sequence(items) = value else {
        return Err("predicate combinators require a sequence".to_string());
    };

    items.iter().map(parse_predicate_value).collect()
}

fn required_string(value: &Value, label: &str) -> Result<String, String> {
    scalar_to_string(value)
        .ok_or_else(|| format!("{label} must be a scalar string, number, or bool"))
}

fn string_list(value: &Value, label: &str) -> Result<Vec<String>, String> {
    match value {
        Value::Sequence(items) => items
            .iter()
            .map(|item| {
                scalar_to_string(item).ok_or_else(|| {
                    format!("{label} entries must be scalar strings, numbers, or bools")
                })
            })
            .collect(),
        _ => Ok(vec![required_string(value, label)?]),
    }
}

pub fn evaluate(predicate: &Predicate, ctx: &NoteContext) -> bool {
    match predicate {
        Predicate::All(predicates) => predicates.iter().all(|predicate| evaluate(predicate, ctx)),
        Predicate::Any(predicates) => predicates.iter().any(|predicate| evaluate(predicate, ctx)),
        Predicate::Not(predicate) => !evaluate(predicate, ctx),
        Predicate::FieldEquals { key, value } => ctx.fields.get(key).is_some_and(|actual| {
            if value == "*" {
                !actual.trim().is_empty()
            } else {
                actual == value
            }
        }),
        Predicate::FieldExists(key) => ctx.fields.contains_key(key),
        Predicate::TagsInclude(tags) => tags
            .iter()
            .all(|tag| ctx.tags.iter().any(|item| item == tag)),
        Predicate::TagsExclude(tags) => tags
            .iter()
            .all(|tag| ctx.tags.iter().all(|item| item != tag)),
        Predicate::PathGlob(pattern) => path_matches(pattern, &ctx.path),
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn parse_note(note_path: &str, content: &str) -> Result<ParsedNote, RoutingError> {
    let (Some(_), _) = notesmith_vault::extract_frontmatter(content) else {
        return Err(RoutingError::NoFrontmatter {
            path: note_path.to_string(),
        });
    };
    let mut properties = Properties::of_note(content);
    // None without a reason are empty ones.
    if let Some(reason) = properties.unknown.take() {
        return Err(RoutingError::InvalidFrontmatter {
            path: note_path.to_string(),
            reason,
        });
    }
    let archived = properties.frontmatter.as_ref();
    let archived = archived.and_then(|all| all.fields.get("archived"));
    Ok(ParsedNote {
        is_archived: matches!(archived, Some(Value::Bool(true))),
        context: note_context(note_path, properties),
    })
}

/// What rules and destinations ask. It is what the index says too.
fn note_context(note_path: &str, properties: Properties) -> NoteContext {
    let fields = properties.frontmatter.unwrap_or_default().fields;
    let fields = fields.into_iter().filter(|(key, _)| key != "tags");
    NoteContext {
        path: note_path.to_string(),
        fields: fields
            .map(|(key, value)| (key, first_scalar_value(&value)))
            .collect(),
        tags: properties.tags,
    }
}

fn apply_action_mutations(properties: &mut Changes, action: &RoutingAction) {
    for key in &action.remove_fields {
        properties.remove(key);
    }

    for (key, value) in &action.set_fields {
        properties.set(key, value.as_str());
    }

    // The first one counts, whether `tags` or `Tags`.
    let name = properties
        .names()
        .find(|it| it.eq_ignore_ascii_case("tags"));
    let name = name.unwrap_or_else(|| "tags".to_string());
    // What is no tag for us, such as an empty item, is still the author's and stays, and so does the text of all that the rule does not
    // name. `#one` is the tag `one`, as in the condition of a rule.
    let is = |item: &Value, tag: &String| {
        scalar_to_string(item).is_some_and(|text| {
            let name = text.trim();
            text == *tag || name.strip_prefix('#').unwrap_or(name) == tag
        })
    };
    let goes = |item: &Value| action.remove_tags.iter().any(|tag| is(item, tag));
    let old = match properties.get(&name) {
        None | Some(Value::Null) => &[][..],
        Some(Value::Sequence(items)) => items,
        Some(one) => std::slice::from_ref(one),
    };
    let mut new: Vec<Value> = Vec::new();
    for tag in &action.add_tags {
        let mut there = old.iter().filter(|item| !goes(item)).chain(&new);
        if !there.any(|item| is(item, tag)) {
            new.push(tag.as_str().into());
        }
    }
    properties.change_items(&name, goes, new);
}

fn stamp_archived_fields(properties: &mut Changes, time: &str) {
    properties.set("archived", true);
    properties.set("archived-at", time);
}

/// Slice a component out of an ISO `YYYY-MM-DD` date, rejecting anything else.
fn iso_date_component(
    value: &str,
    range: impl std::slice::SliceIndex<str, Output = str>,
) -> Result<String, minijinja::Error> {
    let is_iso_date = value.len() >= 10
        && value.is_char_boundary(10)
        && chrono::NaiveDate::parse_from_str(&value[..10], "%Y-%m-%d").is_ok();

    if !is_iso_date {
        return Err(minijinja::Error::new(
            minijinja::ErrorKind::InvalidOperation,
            format!("`{value}` is not an ISO date (YYYY-MM-DD)"),
        ));
    }

    Ok(value[..10].get(range).unwrap_or_default().to_string())
}

fn render_destination(
    template: &str,
    ctx: &NoteContext,
    note_path: &str,
) -> Result<String, RoutingError> {
    let mut env = Environment::new();
    env.add_filter("unwikilink", |val: String| -> String {
        val.trim_start_matches("[[")
            .trim_end_matches("]]")
            .to_string()
    });
    // Date components are only meaningful for an ISO `YYYY-MM-DD` value. A
    // malformed date must fail the render rather than slice out a nonsense path
    // segment (`Meetings/not-/-d/…`) or an empty one (ADR 0009).
    env.add_filter("year", |val: String| -> Result<String, minijinja::Error> {
        iso_date_component(&val, ..4)
    });
    env.add_filter("month", |val: String| -> Result<String, minijinja::Error> {
        iso_date_component(&val, 5..7)
    });
    env.add_filter("slug", slug);

    let filename = Path::new(note_path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();

    let field_object = serde_json::Value::Object(
        ctx.fields
            .iter()
            .map(|(key, value)| (key.clone(), serde_json::Value::String(value.clone())))
            .collect(),
    );
    let tags_value = serde_json::Value::Array(
        ctx.tags
            .iter()
            .map(|tag| serde_json::Value::String(tag.clone()))
            .collect(),
    );

    let mut template_context = serde_json::Map::new();
    template_context.insert("field".to_string(), field_object.clone());
    template_context.insert("fields".to_string(), field_object);
    template_context.insert("tags".to_string(), tags_value);
    template_context.insert(
        "filename".to_string(),
        serde_json::Value::String(filename.clone()),
    );
    template_context.insert(
        "path".to_string(),
        serde_json::Value::String(ctx.path.clone()),
    );

    for (key, value) in &ctx.fields {
        template_context.insert(key.clone(), serde_json::Value::String(value.clone()));
    }

    let rendered = env
        .render_str(template, template_context)
        .map_err(|e| RoutingError::RenderError(e.to_string()))?;

    if rendered.ends_with('/') {
        Ok(format!("{rendered}{filename}"))
    } else {
        Ok(rendered)
    }
}

fn slug(value: String) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn build_route_log(
    note_path: &str,
    destination: &str,
    rule_id: &str,
    action: &RoutingAction,
) -> RouteLogEntry {
    RouteLogEntry {
        note_path: destination.to_string(),
        rule_id: Some(rule_id.to_string()),
        from_path: note_path.to_string(),
        to_path: destination.to_string(),
        mutations_json: serde_json::json!({
            "set_fields": action.set_fields,
            "remove_fields": action.remove_fields,
            "add_tags": action.add_tags,
            "remove_tags": action.remove_tags,
        }),
    }
}

/// Save the new text of the note at the destination in place of the old one, and return where it
/// is, or `None` if somebody changed the text with `hash` meanwhile. What is in the way counts at
/// the moment of the move, not only when the destination was chosen.
fn save_at_destination(
    vault_root: &Path,
    from: &VaultPath,
    hash: &str,
    content: &str,
    destination: String,
    on_exists: &OnExists,
    engine: &dyn VaultEngine,
) -> Result<Option<String>, RoutingError> {
    let mut to = VaultPath::new(destination.clone());
    let replace = matches!(on_exists, OnExists::Overwrite);
    loop {
        let saved = if to == *from {
            engine.write(vault_root, from, Some(hash), content)
        } else {
            engine.move_changed(vault_root, from, &to, hash, content, replace)
        };
        match saved {
            Ok(WriteResult::Written { .. }) => return Ok(Some(to.to_string())),
            Ok(WriteResult::Conflict { .. }) => return Ok(None),
            Err(NotesmithError::AlreadyExists { .. }) if *on_exists == OnExists::Rename => {
                to = VaultPath::new(next_available_destination(vault_root, &destination)?);
            }
            Err(NotesmithError::AlreadyExists { path }) => {
                return Err(RoutingError::DestinationExists {
                    path: path.to_string(),
                });
            }
            Err(error) => return Err(error.into()),
        }
    }
}

/// Whether a file is in the way of a move to `path`. Fails when a note must not go there, so
/// that a refused move leaves the note as it was.
fn file_exists(vault_root: &Path, path: &str) -> Result<bool, RoutingError> {
    let path = VaultPath::new(path).resolve_for_writing(vault_root)?;
    Ok(path.symlink_metadata().is_ok())
}

fn resolve_destination(
    vault_root: &Path,
    source_path: &str,
    destination: &str,
    on_exists: &OnExists,
) -> Result<String, RoutingError> {
    if destination == source_path || !file_exists(vault_root, destination)? {
        return Ok(destination.to_string());
    }

    match on_exists {
        OnExists::Skip => Err(RoutingError::DestinationExists {
            path: destination.to_string(),
        }),
        OnExists::Overwrite => Ok(destination.to_string()),
        OnExists::Rename => next_available_destination(vault_root, destination),
    }
}

fn next_available_destination(
    vault_root: &Path,
    destination: &str,
) -> Result<String, RoutingError> {
    next_free_destination(destination, |path| Ok(!file_exists(vault_root, path)?))
}

/// The highest number that a name gets. The search for a free one has to end.
const MAX_NUMBER: usize = 100_000;

/// The same name with the first number that is free.
fn next_free_destination(
    destination: &str,
    is_free: impl Fn(&str) -> Result<bool, RoutingError>,
) -> Result<String, RoutingError> {
    let destination_path = Path::new(destination);
    let stem = destination_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| RoutingError::RenderError("destination filename is missing".to_string()))?;
    let extension = destination_path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| format!(".{extension}"))
        .unwrap_or_default();
    let parent = destination_path.parent().unwrap_or_else(|| Path::new(""));

    for index in 1..=MAX_NUMBER {
        let candidate_name = format!("{stem} ({index}){extension}");
        let candidate = if parent.as_os_str().is_empty() {
            PathBuf::from(&candidate_name)
        } else {
            parent.join(&candidate_name)
        };
        let candidate_string = candidate.to_string_lossy().replace('\\', "/");
        if is_free(&candidate_string)? {
            return Ok(candidate_string);
        }
    }

    Err(RoutingError::RenderError(
        "could not find a collision-free destination".to_string(),
    ))
}

fn first_scalar_value(value: &Value) -> String {
    match value {
        Value::Sequence(items) => items.iter().find_map(scalar_to_string).unwrap_or_default(),
        _ => scalar_to_string(value).unwrap_or_default(),
    }
}

fn scalar_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Number(number) => Some(number.to_string()),
        Value::Null => Some(String::new()),
        _ => None,
    }
}

fn yaml_key(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        _ => None,
    }
}

fn path_matches(pattern: &str, path: &str) -> bool {
    match Glob::new(pattern) {
        Ok(glob) => glob.compile_matcher().is_match(path),
        Err(_) => false,
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "../../notesmith-vault/tests/any_value/mod.rs"]
mod any_value;

#[cfg(test)]
mod tests {
    use super::*;

    fn make_config(rules: Vec<RoutingRule>) -> RoutingConfig {
        RoutingConfig {
            version: 1,
            defaults: Defaults {
                on_exists: OnExists::Skip,
            },
            rules,
        }
    }

    fn make_rule(id: &str, when: &[(&str, &str)], move_to: &str) -> RoutingRule {
        let predicates = when
            .iter()
            .map(|(key, value)| Predicate::FieldEquals {
                key: (*key).to_string(),
                value: (*value).to_string(),
            })
            .collect::<Vec<_>>();

        RoutingRule {
            id: id.to_string(),
            auto: false,
            when: Predicate::All(predicates),
            then: RoutingAction {
                move_to: Some(move_to.to_string()),
                ..RoutingAction::default()
            },
            on_exists: None,
        }
    }

    fn context(path: &str, fields: &[(&str, &str)], tags: &[&str]) -> NoteContext {
        NoteContext {
            path: path.to_string(),
            fields: fields
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
            tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
        }
    }

    fn mapping_from_yaml(yaml: &str) -> Mapping {
        notesmith_vault::parse_frontmatter_mapping(yaml).unwrap_or_default()
    }

    #[test]
    fn parses_new_dsl_config_with_nested_predicates() {
        let config: RoutingConfig = serde_yaml::from_str(
            r#"
version: 1
defaults:
  on_exists: rename
rules:
  - id: route-meeting
    auto: true
    when:
      all:
        - tags_include: [meeting]
        - any:
            - field.customer: "*"
            - field.account: "*"
        - not:
            tags_exclude: [inbox]
    then:
      move_to: "Customers/{{ field.customer }}/{{ filename }}"
      set_fields:
        status: filed
      remove_fields: [temp_notes]
      add_tags: [archived]
      remove_tags: [inbox]
"#,
        )
        .unwrap();

        assert_eq!(config.defaults.on_exists, OnExists::Rename);
        assert!(config.rules[0].auto);
        assert_eq!(
            config.rules[0].when,
            Predicate::All(vec![
                Predicate::TagsInclude(vec!["meeting".to_string()]),
                Predicate::Any(vec![
                    Predicate::FieldEquals {
                        key: "customer".to_string(),
                        value: "*".to_string(),
                    },
                    Predicate::FieldEquals {
                        key: "account".to_string(),
                        value: "*".to_string(),
                    },
                ]),
                Predicate::Not(Box::new(Predicate::TagsExclude(vec!["inbox".to_string()]))),
            ])
        );
    }

    #[test]
    fn parses_legacy_flat_when_as_implicit_all() {
        let config: RoutingConfig = serde_yaml::from_str(
            r#"
version: 1
default_on_exists: skip
rules:
  - id: external-meeting
    when:
      type: meeting
      customer: "*"
    then:
      move_to: "Customers/{{ customer }}/{{ filename }}"
"#,
        )
        .unwrap();

        assert_eq!(config.defaults.on_exists, OnExists::Skip);
        assert_eq!(
            config.rules[0].when,
            Predicate::All(vec![
                Predicate::FieldEquals {
                    key: "type".to_string(),
                    value: "meeting".to_string(),
                },
                Predicate::FieldEquals {
                    key: "customer".to_string(),
                    value: "*".to_string(),
                },
            ])
        );
    }

    #[test]
    fn evaluates_boolean_combinators_and_tags() {
        let predicate = Predicate::All(vec![
            Predicate::TagsInclude(vec!["meeting".to_string()]),
            Predicate::Any(vec![
                Predicate::FieldEquals {
                    key: "meeting_type".to_string(),
                    value: "external".to_string(),
                },
                Predicate::FieldEquals {
                    key: "priority".to_string(),
                    value: "high".to_string(),
                },
            ]),
            Predicate::Not(Box::new(Predicate::TagsInclude(vec![
                "archived".to_string(),
            ]))),
        ]);

        assert!(evaluate(
            &predicate,
            &context(
                "Inbox/meeting.md",
                &[("meeting_type", "external")],
                &["meeting", "inbox"],
            ),
        ));
        assert!(!evaluate(
            &predicate,
            &context(
                "Inbox/meeting.md",
                &[("meeting_type", "internal")],
                &["meeting", "archived"],
            ),
        ));
    }

    #[test]
    fn evaluates_field_exists_and_path_glob() {
        let predicate = Predicate::All(vec![
            Predicate::PathGlob("Inbox/**".to_string()),
            Predicate::FieldExists("customer".to_string()),
            Predicate::TagsExclude(vec!["archived".to_string()]),
        ]);

        assert!(evaluate(
            &predicate,
            &context("Inbox/idea.md", &[("customer", "")], &["inbox"]),
        ));
        assert!(!evaluate(
            &predicate,
            &context("General/idea.md", &[("customer", "Acme")], &["inbox"]),
        ));
    }

    #[test]
    fn renders_destination_with_field_namespace_tags_and_filename() {
        let result = render_destination(
            "Customers/{{ field.customer | unwikilink }}/{{ tags[0] }}/{{ filename }}",
            &context(
                "Inbox/Meeting with Acme.md",
                &[("customer", "[[Acme Corp]]")],
                &["meeting", "inbox"],
            ),
            "Inbox/Meeting with Acme.md",
        )
        .unwrap();

        assert_eq!(result, "Customers/Acme Corp/meeting/Meeting with Acme.md");
    }

    #[test]
    fn applies_field_and_tag_mutations_to_frontmatter() {
        let mut properties = Changes::of(mapping_from_yaml(
            r#"
customer: "[[Acme Corp]]"
temp_notes: scratch
tags: [meeting, inbox]
"#,
        ));
        let action = RoutingAction {
            set_fields: BTreeMap::from([("status".to_string(), "filed".to_string())]),
            remove_fields: vec!["temp_notes".to_string()],
            add_tags: vec!["archived".to_string()],
            remove_tags: vec!["inbox".to_string()],
            ..RoutingAction::default()
        };

        apply_action_mutations(&mut properties, &action);

        assert_eq!(
            properties.get("status"),
            Some(&Value::String("filed".to_string()))
        );
        assert!(properties.get("temp_notes").is_none());
        assert_eq!(
            properties.get("tags"),
            Some(&Value::Sequence(vec![
                Value::String("meeting".to_string()),
                Value::String("archived".to_string()),
            ]))
        );
    }

    #[test]
    fn a_rule_changes_only_the_tags_that_it_names() {
        let rule = |add: &[&str], remove: &[&str]| {
            let tags = |all: &[&str]| all.iter().map(|tag| tag.to_string()).collect();
            RoutingEngine::from_config(make_config(vec![RoutingRule {
                id: "tags".to_string(),
                auto: false,
                on_exists: None,
                when: Predicate::All(Vec::new()),
                then: RoutingAction {
                    add_tags: tags(add),
                    remove_tags: tags(remove),
                    ..RoutingAction::default()
                },
            }]))
        };
        for &(old, said) in super::any_value::OLD {
            let own = super::any_value::properties("tags", old);
            let note = format!("---\n{own}---\nb");
            for (add, remove) in [
                (&["new"][..], &[][..]),
                (&["topic", "123"], &[]),
                (&[], &["topic"]),
                (&["new"], &["123", "fact"]),
                (&[], &["other"]),
            ] {
                let plan = rule(add, remove).plan_route("n.md", &note, false);
                let Ok(plan) = plan else {
                    assert!(super::any_value::may_be_refused((old, said)), "{old:?}");
                    continue;
                };
                let before = match super::any_value::value(&note, "tags") {
                    Value::Null => Vec::new(),
                    Value::Sequence(items) => items,
                    one => vec![one],
                };
                let is = |item: &Value, tag: &&str| match item {
                    Value::String(text) => text.trim() == *tag,
                    Value::Number(number) => number.to_string() == **tag,
                    _ => false,
                };
                let mut wanted = before.clone();
                wanted.retain(|item| !remove.iter().any(|tag| is(item, tag)));
                for tag in add {
                    if !wanted.iter().any(|item| is(item, tag)) {
                        wanted.push((*tag).into());
                    }
                }
                let changed = plan.updated_content;
                if wanted == before {
                    assert_eq!(changed, note);
                } else if wanted.is_empty() {
                    assert_eq!(changed, "---\nw: &w x\nz: 1 # z\n---\nb");
                } else {
                    let found = super::any_value::value(&changed, "tags");
                    assert_eq!(found, Value::Sequence(wanted), "{old:?} {add:?} {remove:?}");
                }
            }
        }
    }

    /// The destination has to be the same as for a note that had these properties before.
    #[test]
    fn a_destination_says_what_the_note_has_when_it_is_filed() {
        let rule = RoutingRule {
            id: "changed".to_string(),
            auto: false,
            on_exists: None,
            when: Predicate::TagsInclude(vec!["old".to_string()]),
            then: RoutingAction {
                move_to: Some(
                    "{{ tags | join('-') }}/{{ kind }}{{ gone }}/{{ filename }}".to_string(),
                ),
                set_fields: BTreeMap::from([("kind".to_string(), "after".to_string())]),
                remove_fields: vec!["gone".to_string()],
                add_tags: vec!["new".to_string()],
                remove_tags: vec!["old".to_string()],
            },
        };
        let engine = RoutingEngine::from_config(make_config(vec![rule]));
        for (tags, destination, wanted) in [
            ("tags: [old]", "new/after/n.md", "tags: [new]"),
            ("tags: old", "new/after/n.md", "tags:\n- new"),
            ("tags: ['#old', a]", "a-new/after/n.md", "tags: [a, new]"),
            ("Tags: [a, old]", "a-new/after/n.md", "Tags: [a, new]"),
            // These are no tags, but stay.
            (
                "tags: ['2024', x y, old]",
                "new/after/n.md",
                "tags: ['2024', x y, new]",
            ),
        ] {
            let note = format!("---\nkind: before\ngone: 1\n{tags}\n---\ntext");
            let plan = engine.plan_route("n.md", &note, false).unwrap();
            assert_eq!(plan.destination, destination, "{tags}");
            let changed = format!("---\nkind: after\n{wanted}\n---\ntext");
            assert_eq!(plan.updated_content, changed);
        }
    }

    #[test]
    fn each_filed_note_is_told_at_once() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = ["a.md", "b.md"].map(String::from);
        for path in &paths {
            std::fs::write(tmp.path().join(path), "---\ntype: note\n---\n").unwrap();
        }
        let mut told = Vec::new();
        let filed = |result: &RouteResult| {
            assert!(tmp.path().join(&result.to).exists());
            told.push(result.to.clone());
        };
        let engine = notesmith_vault::NativeVaultEngine;
        let results = filing().apply_all(tmp.path(), &paths, &engine, filed);
        let results: Vec<_> = results.unwrap().into_iter().map(|it| it.to).collect();
        assert_eq!(results, ["General/a.md", "General/b.md"]);
        assert_eq!(told, results);
    }

    #[test]
    fn the_search_for_a_free_name_ends() {
        let result = next_free_destination("n.md", |_| Ok(false));
        assert!(matches!(result, Err(RoutingError::RenderError(_))));
    }

    /// What the others of the request get rests on the plan.
    #[test]
    fn a_note_that_belongs_elsewhere_by_now_is_not_filed() {
        let tmp = tempfile::tempdir().unwrap();
        let config = "version: 1\nrules:\n  - id: file\n    when:\n      path: \"*.md\"\n    then:\n      move_to: \"{{ to }}/n.md\"\n";
        let engine = RoutingEngine::from_config(serde_yaml::from_str(config).unwrap());
        let note = |to: &str, text: &str| {
            let note = format!("---\nto: {to}\n---\n{text}");
            std::fs::write(tmp.path().join("n.md"), &note).unwrap();
            note
        };
        note("A", "old");
        let files = notesmith_vault::NativeVaultEngine;
        let plan = engine.plan_all(tmp.path(), &["n.md".to_string()], &files);
        let [filing] = &plan.unwrap()[..] else {
            panic!("one note has one place");
        };
        let new = note("B", "new");
        let result = engine.apply_planned(tmp.path(), filing, &files);
        assert!(matches!(result, Err(RoutingError::SavedMeanwhile { .. })));
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("n.md")).unwrap(),
            new
        );
        // Another text alone is no reason.
        let new = note("A", "new");
        engine.apply_planned(tmp.path(), filing, &files).unwrap();
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("A/n.md")).unwrap(),
            new
        );
    }

    /// The bytes count here: another value can be read as the same.
    #[test]
    fn tags_that_a_rule_does_not_name_keep_their_bytes() {
        let tags = |all: &[&str]| all.iter().map(|tag| tag.to_string()).collect();
        let changed = |note: &str, add: &[&str], remove: &[&str]| {
            let routing = RoutingEngine::from_config(make_config(vec![RoutingRule {
                id: "tags".to_string(),
                auto: false,
                on_exists: None,
                when: Predicate::All(Vec::new()),
                then: RoutingAction {
                    add_tags: tags(add),
                    remove_tags: tags(remove),
                    ..RoutingAction::default()
                },
            }]));
            let plan = routing.plan_route("n.md", note, false);
            plan.unwrap().updated_content
        };
        for item in [
            "{a: -0}",
            "-0",
            "1.0",
            "1e3",
            "0x10",
            ".inf",
            "2024-01-01",
            "!t x",
            "'q'",
            "~",
        ] {
            for end in ["\n", "\r\n"] {
                let note =
                    |tags: &str| format!("---\ntags:{tags}\nz: 1\n---\nb").replace('\n', end);
                let brackets = note(&format!(" [old, {item}] # c"));
                let wanted = note(&format!(" [old, {item}, new] # c"));
                assert_eq!(changed(&brackets, &["new", "old", "new"], &[]), wanted);
                let wanted = note(&format!(" [{item}, old] # c"));
                assert_eq!(changed(&brackets, &["old"], &["old"]), wanted);
                let wanted = note(&format!(" [{item}] # c"));
                assert_eq!(changed(&brackets, &[], &["old"]), wanted);
                let lines = note(&format!("\n  - old\n  - {item} # c"));
                let wanted = note(&format!("\n  - {item} # c\n  - new"));
                assert_eq!(changed(&lines, &["new"], &["old"]), wanted);
                assert_eq!(changed(&lines, &["old"], &["other"]), lines);
            }
        }
    }

    #[test]
    fn preview_matches_new_dsl_rule() {
        let routing = RoutingEngine::from_config(make_config(vec![RoutingRule {
            id: "route-meeting".to_string(),
            auto: false,
            when: Predicate::All(vec![
                Predicate::TagsInclude(vec!["meeting".to_string()]),
                Predicate::FieldEquals {
                    key: "customer".to_string(),
                    value: "*".to_string(),
                },
                Predicate::FieldEquals {
                    key: "meeting_type".to_string(),
                    value: "external".to_string(),
                },
            ]),
            then: RoutingAction {
                move_to: Some(
                    "Customers/{{ field.customer | unwikilink }}/Meetings/{{ filename }}"
                        .to_string(),
                ),
                set_fields: BTreeMap::from([("status".to_string(), "filed".to_string())]),
                remove_fields: vec!["temp_notes".to_string()],
                add_tags: vec!["archived".to_string()],
                remove_tags: vec!["inbox".to_string()],
            },
            on_exists: None,
        }]));
        let content = "---\ncustomer: \"[[Acme Corp]]\"\nmeeting_type: external\ntags: [meeting, inbox]\ntemp_notes: scratch\n---\n# Meeting\n";

        let route_match = routing
            .preview("Inbox/Meeting with Acme.md", content)
            .unwrap();

        assert_eq!(route_match.rule_id, "route-meeting");
        assert_eq!(
            route_match.destination,
            "Customers/Acme Corp/Meetings/Meeting with Acme.md"
        );
    }

    #[test]
    fn apply_moves_note_and_persists_mutations_and_route_log() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("Inbox")).unwrap();
        std::fs::write(
            root.join("Inbox/Meeting with Acme.md"),
            "---\ncustomer: \"[[Acme Corp]]\"\nmeeting_type: external\ntags: [meeting, inbox]\ntemp_notes: scratch\n---\n# Meeting\n",
        )
        .unwrap();

        let routing = RoutingEngine::from_config(make_config(vec![RoutingRule {
            id: "route-meeting".to_string(),
            auto: false,
            when: Predicate::All(vec![
                Predicate::PathGlob("Inbox/**".to_string()),
                Predicate::TagsInclude(vec!["meeting".to_string()]),
                Predicate::FieldEquals {
                    key: "customer".to_string(),
                    value: "*".to_string(),
                },
                Predicate::FieldEquals {
                    key: "meeting_type".to_string(),
                    value: "external".to_string(),
                },
            ]),
            then: RoutingAction {
                move_to: Some(
                    "Customers/{{ field.customer | unwikilink }}/Meetings/{{ filename }}"
                        .to_string(),
                ),
                set_fields: BTreeMap::from([("status".to_string(), "filed".to_string())]),
                remove_fields: vec!["temp_notes".to_string()],
                add_tags: vec!["archived".to_string()],
                remove_tags: vec!["inbox".to_string()],
            },
            on_exists: None,
        }]));

        let engine = notesmith_vault::NativeVaultEngine;
        let result = routing
            .apply(root, "Inbox/Meeting with Acme.md", &engine)
            .unwrap();

        assert_eq!(result.from, "Inbox/Meeting with Acme.md");
        assert_eq!(
            result.to,
            "Customers/Acme Corp/Meetings/Meeting with Acme.md"
        );
        assert_eq!(result.rule_id, "route-meeting");
        assert_eq!(
            result.route_log.mutations_json,
            serde_json::json!({
                "set_fields": {"status": "filed"},
                "remove_fields": ["temp_notes"],
                "add_tags": ["archived"],
                "remove_tags": ["inbox"],
            })
        );

        let content =
            std::fs::read_to_string(root.join("Customers/Acme Corp/Meetings/Meeting with Acme.md"))
                .unwrap();
        assert!(content.contains("status: filed"));
        assert!(!content.contains("temp_notes"));
        assert!(content.contains("tags: [meeting, archived]\n"));
        // Routing is filing, not archiving: a routed note stays active.
        assert!(!content.contains("archived: true"));
        assert!(!content.contains("archived-at:"));
        assert!(content.contains("# Meeting"));
    }

    #[test]
    fn apply_archive_stamps_archived_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("Inbox")).unwrap();
        std::fs::write(
            root.join("Inbox/old-note.md"),
            "---\ntype: note\n---\n# Old\n",
        )
        .unwrap();

        let routing = RoutingEngine::from_config(make_config(vec![RoutingRule {
            id: "archive-note".to_string(),
            auto: false,
            when: Predicate::PathGlob("Inbox/**".to_string()),
            then: RoutingAction {
                move_to: Some("Archive/{{ filename }}".to_string()),
                ..Default::default()
            },
            on_exists: None,
        }]));

        let engine = notesmith_vault::NativeVaultEngine;
        let result = routing
            .apply_archive(root, "Inbox/old-note.md", &engine)
            .unwrap();

        assert_eq!(result.to, "Archive/old-note.md");
        let content = std::fs::read_to_string(root.join("Archive/old-note.md")).unwrap();
        assert!(content.contains("archived: true"));
        assert!(content.contains("archived-at:"));
    }

    #[test]
    fn apply_renames_destination_when_conflict_policy_is_rename() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("Inbox")).unwrap();
        std::fs::create_dir_all(root.join("General")).unwrap();
        std::fs::write(root.join("Inbox/idea.md"), "---\ntype: note\n---\n# Idea\n").unwrap();
        std::fs::write(root.join("General/idea.md"), "existing").unwrap();

        let routing = RoutingEngine::from_config(RoutingConfig {
            version: 1,
            defaults: Defaults {
                on_exists: OnExists::Rename,
            },
            rules: vec![make_rule("note-general", &[("type", "note")], "General/")],
        });

        let engine = notesmith_vault::NativeVaultEngine;
        let result = routing.apply(root, "Inbox/idea.md", &engine).unwrap();

        assert_eq!(result.to, "General/idea (1).md");
        assert!(root.join("General/idea (1).md").exists());
        assert!(root.join("General/idea.md").exists());
    }

    /// Something else happens just before a note is written, moved or deleted.
    struct Meanwhile<F>(F);

    impl<F> VaultEngine for Meanwhile<F>
    where
        F: Fn(&Path, &VaultPath) + Send + Sync,
    {
        fn scan(&self, root: &Path) -> Result<Vec<notesmith_core::Note>, NotesmithError> {
            notesmith_vault::NativeVaultEngine.scan(root)
        }
        fn read(&self, root: &Path, path: &VaultPath) -> Result<String, NotesmithError> {
            notesmith_vault::NativeVaultEngine.read(root, path)
        }
        fn write(
            &self,
            root: &Path,
            path: &VaultPath,
            expected_hash: Option<&str>,
            content: &str,
        ) -> Result<notesmith_core::WriteResult, NotesmithError> {
            (self.0)(root, path);
            notesmith_vault::NativeVaultEngine.write(root, path, expected_hash, content)
        }
        fn delete(&self, root: &Path, path: &VaultPath) -> Result<(), NotesmithError> {
            (self.0)(root, path);
            notesmith_vault::NativeVaultEngine.delete(root, path)
        }
        fn move_path(
            &self,
            root: &Path,
            from: &VaultPath,
            to: &VaultPath,
        ) -> Result<(), NotesmithError> {
            (self.0)(root, to);
            notesmith_vault::NativeVaultEngine.move_path(root, from, to)
        }
        fn move_changed(
            &self,
            root: &Path,
            from: &VaultPath,
            to: &VaultPath,
            expected_hash: &str,
            content: &str,
            replace: bool,
        ) -> Result<WriteResult, NotesmithError> {
            (self.0)(root, to);
            notesmith_vault::NativeVaultEngine.move_changed(
                root,
                from,
                to,
                expected_hash,
                content,
                replace,
            )
        }
    }

    fn take_destination(root: &Path, to: &VaultPath) {
        if to.as_str() == "General/idea.md" && !root.join("General").exists() {
            std::fs::create_dir(root.join("General")).unwrap();
            std::fs::write(root.join("General/idea.md"), "other").unwrap();
        }
    }

    /// Notes go to General, meetings to Meetings, and both get the tag `filed`.
    fn filing() -> RoutingEngine {
        let rules = [("note", "General/"), ("meeting", "Meetings/")].map(|(kind, folder)| {
            let mut rule = make_rule(kind, &[("type", kind)], folder);
            rule.then.add_tags = vec!["filed".to_string()];
            rule
        });
        RoutingEngine::from_config(make_config(rules.into()))
    }

    #[test]
    fn a_note_that_is_saved_each_time_is_not_filed() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let tmp = tempfile::tempdir().unwrap();
        let note = tmp.path().join("idea.md");
        let saves = AtomicUsize::new(0);
        let save = |_: &Path, _: &VaultPath| {
            let number = saves.fetch_add(1, Ordering::Relaxed);
            std::fs::write(&note, format!("---\ntype: note\n---\nsave {number}\n")).unwrap();
        };
        save(tmp.path(), &"idea.md".into());
        let engine = Meanwhile(save);
        for archive in [false, true] {
            let result = if archive {
                filing().apply_archive(tmp.path(), "idea.md", &engine)
            } else {
                filing().apply(tmp.path(), "idea.md", &engine)
            };
            let is_told =
                matches!(&result, Err(RoutingError::SavedMeanwhile { path }) if path == "idea.md");
            assert!(is_told, "{result:?}");
            let last = saves.load(Ordering::Relaxed) - 1;
            assert_eq!(
                std::fs::read_to_string(&note).unwrap(),
                format!("---\ntype: note\n---\nsave {last}\n")
            );
        }
    }

    fn overwriting() -> RoutingEngine {
        let mut routing = filing();
        routing.config.defaults.on_exists = OnExists::Overwrite;
        routing
    }

    /// A second request files the same note before each single step of the first one.
    #[test]
    fn a_note_filed_twice_at_once_is_not_lost() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        for step in 0..5 {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            std::fs::create_dir(root.join("General")).unwrap();
            std::fs::write(root.join("General/idea.md"), "in the way").unwrap();
            std::fs::write(root.join("idea.md"), "---\ntype: note\n---\nmine\n").unwrap();
            let steps = AtomicUsize::new(0);
            let second = || {
                if steps.fetch_add(1, Ordering::Relaxed) == step {
                    let engine = notesmith_vault::NativeVaultEngine;
                    overwriting().apply(root, "idea.md", &engine).unwrap();
                }
            };
            let engine = Meanwhile(|_: &Path, _: &VaultPath| second());
            let first = overwriting().apply(root, "idea.md", &engine);
            if steps.load(Ordering::Relaxed) > step {
                let is_gone = matches!(
                    first,
                    Err(RoutingError::Note(NotesmithError::NoteNotFound { .. }))
                );
                assert!(is_gone, "{first:?}");
            } else {
                assert!(step > 0, "there is a move");
                first.unwrap();
            }
            let filed = std::fs::read_to_string(root.join("General/idea.md")).unwrap();
            assert!(filed.contains("mine"), "before step {step}: {filed}");
            assert!(!root.join("idea.md").exists());
        }
    }

    #[test]
    fn a_text_saved_before_the_move_is_not_filed_by_the_old_plan() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        const THEIRS: &str = "---\ntype: meeting\n---\ntheirs\n";
        for always in [false, true] {
            for routing in [filing(), overwriting()] {
                let tmp = tempfile::tempdir().unwrap();
                let note = tmp.path().join("idea.md");
                std::fs::write(&note, "---\ntype: note\n---\nold\n").unwrap();
                let moves = AtomicUsize::new(0);
                let engine = Meanwhile(|_: &Path, _: &VaultPath| {
                    if moves.fetch_add(1, Ordering::Relaxed) == 0 || always {
                        let count = moves.load(Ordering::Relaxed);
                        std::fs::write(&note, format!("{THEIRS}{count}\n")).unwrap();
                    }
                });
                let result = routing.apply(tmp.path(), "idea.md", &engine);
                assert!(!tmp.path().join("General/idea.md").exists());
                if always {
                    assert!(matches!(result, Err(RoutingError::SavedMeanwhile { .. })));
                    assert_eq!(moves.load(Ordering::Relaxed), MAX_TRIES);
                    let left = std::fs::read_to_string(&note).unwrap();
                    assert_eq!(left, format!("{THEIRS}{MAX_TRIES}\n"));
                } else {
                    let result = result.unwrap();
                    assert_eq!(result.to, "Meetings/idea.md");
                    assert_eq!(result.route_log.rule_id.as_deref(), Some("meeting"));
                    let filed = std::fs::read_to_string(tmp.path().join(result.to)).unwrap();
                    assert!(
                        filed.contains("theirs") && filed.contains("filed"),
                        "{filed}"
                    );
                    assert!(!note.exists());
                }
            }
        }
    }

    /// The note cannot leave a folder that is closed.
    #[cfg(unix)]
    #[test]
    fn a_failed_move_leaves_the_note_in_the_way() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        for folder in ["In", "General"] {
            std::fs::create_dir(tmp.path().join(folder)).unwrap();
        }
        std::fs::write(
            tmp.path().join("In/idea.md"),
            "---\ntype: note\n---\nmine\n",
        )
        .unwrap();
        std::fs::write(tmp.path().join("General/idea.md"), "in the way").unwrap();
        let allow = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(tmp.path().join("In"), mode).unwrap();
        };
        let engine = Meanwhile(|_: &Path, _: &VaultPath| allow(0o555));
        let result = overwriting().apply(tmp.path(), "In/idea.md", &engine);
        let is_root = std::fs::write(tmp.path().join("In/probe"), "").is_ok();
        allow(0o755);
        if !is_root {
            result.unwrap_err();
            let there = std::fs::read_to_string(tmp.path().join("General/idea.md")).unwrap();
            assert_eq!(there, "in the way");
            let left = std::fs::read_to_string(tmp.path().join("In/idea.md")).unwrap();
            assert_eq!(left, "---\ntype: note\n---\nmine\n", "not changed either");
        }
    }

    /// An editor or an append adds a line to what it finds, just before a step of the rule.
    /// The rule here no longer matches a note that it has changed.
    #[test]
    fn a_line_added_meanwhile_is_filed_with_the_note() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut rule = make_rule("inbox", &[], "Filed/");
        rule.when = Predicate::TagsInclude(vec!["inbox".to_string()]);
        rule.then.remove_tags = vec!["inbox".to_string()];
        rule.then.add_tags = vec!["filed".to_string()];
        let routing = RoutingEngine::from_config(make_config(vec![rule]));
        for archive in [false, true] {
            for step in 0..3 {
                let tmp = tempfile::tempdir().unwrap();
                let note = tmp.path().join("idea.md");
                std::fs::write(&note, "---\ntags: [inbox]\n---\nmine\n").unwrap();
                let steps = AtomicUsize::new(0);
                let engine = Meanwhile(|_: &Path, _: &VaultPath| {
                    if steps.fetch_add(1, Ordering::Relaxed) == step {
                        let text = std::fs::read_to_string(&note).unwrap();
                        std::fs::write(&note, format!("{text}added\n")).unwrap();
                    }
                });
                let result = if archive {
                    routing.apply_archive(tmp.path(), "idea.md", &engine)
                } else {
                    routing.apply(tmp.path(), "idea.md", &engine)
                };
                assert_eq!(result.unwrap().to, "Filed/idea.md");
                assert!(!note.exists());
                let filed = std::fs::read_to_string(tmp.path().join("Filed/idea.md")).unwrap();
                assert!(
                    filed.contains("mine") && filed.contains("tags: [filed]"),
                    "{filed}"
                );
                assert!(!filed.contains("inbox"), "{filed}");
                assert_eq!(filed.contains("archived: true"), archive);
                let was_added = steps.load(Ordering::Relaxed) > step;
                assert_eq!(filed.contains("added"), was_added, "{filed}");
                assert!(was_added || step > 0);
            }
        }
    }

    #[test]
    fn a_folder_in_the_way_is_not_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        const NOTE: &str = "---\ntype: note\n---\nmine\n";
        std::fs::write(tmp.path().join("idea.md"), NOTE).unwrap();
        std::fs::create_dir_all(tmp.path().join("General/idea.md")).unwrap();
        let engine = notesmith_vault::NativeVaultEngine;
        overwriting()
            .apply(tmp.path(), "idea.md", &engine)
            .unwrap_err();
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("idea.md")).unwrap(),
            NOTE
        );
    }

    #[test]
    fn a_failed_move_does_not_bring_back_a_text_that_was_replaced() {
        for deleted in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let note = tmp.path().join("idea.md");
            std::fs::write(&note, "---\ntype: note\n---\nold\n").unwrap();
            let engine = Meanwhile(|root: &Path, to: &VaultPath| {
                if deleted {
                    std::fs::remove_file(&note).unwrap();
                } else {
                    std::fs::write(&note, "theirs").unwrap();
                    take_destination(root, to);
                }
            });
            filing().apply(tmp.path(), "idea.md", &engine).unwrap_err();
            let left = std::fs::read_to_string(&note).ok();
            assert_eq!(left.as_deref(), (!deleted).then_some("theirs"));
        }
    }

    #[test]
    fn a_destination_that_is_taken_meanwhile_counts_as_taken() {
        const NOTE: &str = "---\ntype: note\n---\n# Idea\n";
        let route = |on_exists| {
            let tmp = tempfile::tempdir().unwrap();
            std::fs::write(tmp.path().join("idea.md"), NOTE).unwrap();
            let mut rule = make_rule("general", &[("type", "note")], "General/");
            rule.then.add_tags = vec!["filed".to_string()];
            let routing = RoutingEngine::from_config(RoutingConfig {
                version: 1,
                defaults: Defaults { on_exists },
                rules: vec![rule],
            });
            let engine = Meanwhile(take_destination);
            let result = routing.apply(tmp.path(), "idea.md", &engine);
            let read = move |path| std::fs::read_to_string(tmp.path().join(path)).ok();
            (result, read)
        };

        let (result, read) = route(OnExists::Skip);
        assert!(matches!(
            result,
            Err(RoutingError::DestinationExists { .. })
        ));
        assert_eq!(read("idea.md").unwrap(), NOTE, "left as it was");
        assert_eq!(read("General/idea.md").unwrap(), "other");

        let (result, read) = route(OnExists::Rename);
        assert_eq!(result.unwrap().to, "General/idea (1).md");
        assert!(read("General/idea (1).md").unwrap().contains("# Idea"));
        assert_eq!(read("General/idea.md").unwrap(), "other");

        let (result, read) = route(OnExists::Overwrite);
        assert_eq!(result.unwrap().to, "General/idea.md");
        assert!(read("General/idea.md").unwrap().contains("# Idea"));
        assert_eq!(read("idea.md"), None);
    }

    #[test]
    fn preview_rejects_archived_notes() {
        let routing = RoutingEngine::from_config(make_config(vec![make_rule(
            "note-general",
            &[("type", "note")],
            "General/",
        )]));

        let result = routing.preview(
            "Inbox/test.md",
            "---\ntype: note\narchived: true\n---\nBody",
        );
        assert!(matches!(result, Err(RoutingError::AlreadyArchived { .. })));
    }

    #[test]
    fn preview_rejects_missing_frontmatter() {
        let routing = RoutingEngine::from_config(make_config(vec![]));
        let result = routing.preview("Inbox/test.md", "No frontmatter here");
        assert!(matches!(result, Err(RoutingError::NoFrontmatter { .. })));
    }

    #[test]
    fn preview_rejects_invalid_frontmatter_without_panicking() {
        let routing = RoutingEngine::from_config(make_config(vec![make_rule(
            "note-general",
            &[("type", "note")],
            "General/",
        )]));
        let result = routing.preview("Inbox/bad.md", "---\ntype: [note\n---\nBody\n");
        assert!(matches!(
            result,
            Err(RoutingError::InvalidFrontmatter { .. })
        ));
    }

    #[test]
    fn legacy_preview_still_matches_flat_field_rules() {
        let routing = RoutingEngine::from_config(make_config(vec![make_rule(
            "external-meeting",
            &[("type", "meeting"), ("meeting-kind", "external")],
            "Customers/{{ customer | unwikilink }}/External Meetings/",
        )]));
        let content = "---\ntype: meeting\nmeeting-kind: external\ncustomer: \"[[Acme Corp]]\"\n---\n# Meeting Notes\n";
        let route_match = routing
            .preview("Inbox/Meeting with Acme.md", content)
            .unwrap();

        assert_eq!(route_match.rule_id, "external-meeting");
        assert_eq!(
            route_match.destination,
            "Customers/Acme Corp/External Meetings/Meeting with Acme.md"
        );
    }
}
