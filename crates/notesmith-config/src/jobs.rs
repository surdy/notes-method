//! Per-vault `[[jobs]]` configuration (ADR 0025 Decision 2).
//!
//! A job is a scheduled unit of work executed by the daemon's generic job
//! runner. This module only models the *config*; scheduling semantics live in
//! the daemon (`notesmith-http::jobs`).
//!
//! Parsing is deliberately lenient per entry: one malformed `[[jobs]]` table
//! must never fail the whole `vault.toml` parse (which would take out capture,
//! daily notes, git timers, … per ADR 0009). Bad entries are skipped with a
//! WARN, and saving the config writes them back at their place; the rest of the
//! config loads normally. Schedule *semantics* (e.g. `every` vs `at` mutual
//! exclusion) are validated by the runner, not here, so
//! an invalid schedule still round-trips through the config API and can be
//! surfaced/fixed by the user.
//!
//! A job is either `command`-kind (connector subprocess) or `agent`-kind
//! (headless `notesmith ai prompt` run with a named prompt, issue #282);
//! exactly one of `command`/`agent` must be set, which the runner's validator
//! enforces. `after` names other jobs that must have succeeded today before
//! this one runs (same-day ordering, also #282).

use serde::{Deserialize, Deserializer, Serialize};

/// Agent-kind job settings: `agent = { prompt = "daily-note", allow_writes = true }`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JobAgentConfig {
    /// Prompt name; the runner renders `.notesmith/prompts/<prompt>.md` (with
    /// its `context_queries`) and drives the headless agent with the result.
    pub prompt: String,
    /// Allow the headless agent to write to the vault. Defaults to false
    /// (read-only run) — mirroring `notesmith ai --allow-writes`.
    #[serde(default)]
    pub allow_writes: bool,
}

/// The `agent` field of a `[[jobs]]` entry, parsed leniently: a well-formed
/// table becomes [`JobAgentConfig`]; any other shape is preserved raw so the
/// entry still round-trips through the config API and the validator can
/// surface a `config_error` instead of silently dropping the job (ADR 0009).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum JobAgentField {
    Valid(JobAgentConfig),
    Malformed(serde_json::Value),
}

impl JobAgentField {
    /// The typed agent settings, when the field parsed cleanly.
    pub fn config(&self) -> Option<&JobAgentConfig> {
        match self {
            JobAgentField::Valid(config) => Some(config),
            JobAgentField::Malformed(_) => None,
        }
    }
}

/// One `[[jobs]]` entry in `vault.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct JobConfig {
    /// Unique (per vault) job name; the key for manual triggers, state, and
    /// `job.*` events.
    #[serde(default)]
    pub name: String,
    /// Whether the runner schedules this job. Re-read each tick, so toggling
    /// takes effect without a daemon restart.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Interval schedule (e.g. `"15m"`, `"1h"`). Mutually exclusive with `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<String>,
    /// Time-of-day schedule (`"HH:MM"`), with catch-up-on-wake. Mutually
    /// exclusive with `every`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// For `at` jobs: only fire Monday–Friday.
    #[serde(default)]
    pub weekdays_only: bool,
    /// Optional IANA timezone name (e.g. `"America/Vancouver"`) for `at`
    /// schedules. Defaults to daemon-local time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// Vault-relative path of the executable to run (command-kind jobs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Subprocess wall-clock budget (e.g. `"120s"`); the process is killed on
    /// expiry. Defaults to 120s in the runner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<String>,
    /// Agent-kind job settings (mutually exclusive with `command`). Parsed
    /// leniently — see [`JobAgentField`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<JobAgentField>,
    /// Same-day ordering: names of jobs that must have a successful run today
    /// before this one fires. Manual triggers bypass this gate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    /// Optional declared success predicate: a SELECT statement run against the
    /// vault index after the job finishes (job success criteria, ADR 0025
    /// amendment 2026-09-04). When set it is authoritative over the default
    /// write-attribution verdict — a non-empty / truthy result is success, an
    /// empty / false result is a failure, and a SQL error is a job-config
    /// failure. Applies to any job kind (agent or command). Parsed leniently as
    /// a plain string; the SELECT-only / read-only guard is enforced at
    /// evaluation time, not here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub success_when: Option<String>,
}

fn default_enabled() -> bool {
    true
}

/// An entry of `[[jobs]]` that is wrong, as the file has it. It never becomes JSON, which has no
/// `nan`: without its wrong value, the job would run.
#[derive(Debug, Clone, PartialEq)]
pub struct SkippedJob {
    entry: toml::Value,
    /// The names of the good jobs before and after it, as their order counts.
    before: Vec<String>,
    after: Vec<String>,
}

impl SkippedJob {
    /// Its place among `jobs`, which may have changed since.
    fn place(&self, jobs: &[JobConfig]) -> usize {
        // A name on both sides says nothing.
        let is_in = |names: &[String], others: &[String], job: &JobConfig| {
            names.contains(&job.name) && !others.contains(&job.name)
        };
        let last_before = jobs
            .iter()
            .rposition(|job| is_in(&self.before, &self.after, job));
        let first_after = jobs
            .iter()
            .position(|job| is_in(&self.after, &self.before, job));
        let least = last_before.map_or(0, |index| index + 1);
        let most = first_after.unwrap_or(jobs.len());
        self.before.len().min(most).max(least)
    }
}

/// An entry of `[[jobs]]` to be written.
#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum PersistedJob<'a> {
    Valid(&'a JobConfig),
    Skipped(&'a toml::Value),
}

/// All entries in the order that they had.
pub(crate) fn jobs_to_write<'a>(
    jobs: &'a [JobConfig],
    skipped: &'a [SkippedJob],
) -> Vec<PersistedJob<'a>> {
    let mut entries = Vec::new();
    let mut written = 0;
    for job in skipped {
        let place = job.place(jobs).max(written);
        entries.extend(jobs[written..place].iter().map(PersistedJob::Valid));
        entries.push(PersistedJob::Skipped(&job.entry));
        written = place;
    }
    entries.extend(jobs[written..].iter().map(PersistedJob::Valid));
    entries
}

/// The `[[jobs]]` of a file.
#[derive(Debug, Default)]
pub(crate) struct JobEntries {
    pub(crate) jobs: Vec<JobConfig>,
    pub(crate) skipped: Vec<SkippedJob>,
}

/// An entry before it is looked at.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum RawJob {
    Toml(toml::Value),
    /// From a client, with something that TOML does not have, as a null.
    Json(serde_json::Value),
}

impl RawJob {
    fn read(&self) -> Result<JobConfig, String> {
        let from_json = |entry: &serde_json::Value| {
            JobConfig::deserialize(entry).map_err(|error| error.to_string())
        };
        let entry = match self {
            Self::Toml(entry) => entry,
            Self::Json(entry) => return from_json(entry),
        };
        let as_json = from_json(&serde_json::to_value(entry).map_err(|error| error.to_string())?)?;
        let job = JobConfig::deserialize(entry.clone()).map_err(|error| error.to_string())?;
        // As TOML a time counts as text, and as JSON `nan` is nothing. Saving would write what it
        // was taken for, and another job would run from then on.
        if job != as_json {
            return Err("a date, nan or inf where none can be".to_string());
        }
        // A wrong `agent` is kept as JSON.
        if let Some(JobAgentField::Malformed(_)) = job.agent
            && !entry.get("agent").is_some_and(is_like_json)
        {
            return Err("a date, nan or inf in the settings of the agent".to_string());
        }
        Ok(job)
    }
}

/// Whether the value stays as it is when it becomes JSON and TOML again.
fn is_like_json(value: &toml::Value) -> bool {
    match value {
        toml::Value::Datetime(_) => false,
        toml::Value::Float(value) => value.is_finite(),
        toml::Value::Array(values) => values.iter().all(is_like_json),
        toml::Value::Table(entries) => entries.values().all(is_like_json),
        toml::Value::String(_) | toml::Value::Integer(_) | toml::Value::Boolean(_) => true,
    }
}

/// Lenient deserializer for the `[[jobs]]` array: each entry is first read as
/// a free-form value, then converted to [`JobConfig`]. Entries that fail
/// conversion (wrong types, etc.) are logged with a WARN and kept apart instead
/// of failing the whole `vault.toml` parse (ADR 0009).
pub(crate) fn deserialize_jobs_lenient<'de, D>(deserializer: D) -> Result<JobEntries, D::Error>
where
    D: Deserializer<'de>,
{
    let raw: Vec<RawJob> = Vec::deserialize(deserializer)?;
    Ok(convert_job_entries(raw))
}

/// Convert loosely-typed job entries into [`JobConfig`]s, skipping (with a
/// WARN) any entry that does not fit the schema. Pure and unit-testable.
pub(crate) fn convert_job_entries(raw: Vec<RawJob>) -> JobEntries {
    let mut entries = JobEntries::default();
    let names = |jobs: &[JobConfig]| jobs.iter().map(|job| job.name.clone()).collect::<Vec<_>>();
    for (index, value) in raw.into_iter().enumerate() {
        match value.read() {
            Ok(job) => entries.jobs.push(job),
            Err(error) => {
                tracing::warn!(
                    entry = index,
                    reason = %crate::error::without_values(&error),
                    "skipping malformed [[jobs]] entry in vault.toml"
                );
                // The file has only TOML.
                if let RawJob::Toml(entry) = value {
                    entries.skipped.push(SkippedJob {
                        entry,
                        before: names(&entries.jobs),
                        after: Vec::new(),
                    });
                }
            }
        }
    }
    for skipped in &mut entries.skipped {
        skipped.after = names(&entries.jobs[skipped.before.len()..]);
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn convert_keeps_valid_entries_and_drops_malformed_ones() {
        let entries = vec![
            json!({ "name": "calendar-sync", "every": "15m", "command": "sync.py" }),
            json!({ "name": "bad", "enabled": "yes-please" }),
            json!({ "name": "email-digest", "at": "07:30", "weekdays_only": true }),
        ];

        let entries = entries.into_iter().map(RawJob::Json).collect();
        let jobs = convert_job_entries(entries).jobs;

        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].name, "calendar-sync");
        assert_eq!(jobs[0].every.as_deref(), Some("15m"));
        assert_eq!(jobs[1].name, "email-digest");
        assert!(jobs[1].weekdays_only);
    }

    /// Every value that TOML has and JSON does not, in every setting that there is.
    #[test]
    fn a_value_that_json_does_not_have_changes_nothing_by_saving() {
        // With all fields, so that nobody forgets a new one here.
        let full = JobConfig {
            name: "bad".to_string(),
            enabled: true,
            every: Some("1h".to_string()),
            at: Some("07:30".to_string()),
            weekdays_only: true,
            timezone: Some("UTC".to_string()),
            command: Some("run.sh".to_string()),
            timeout: Some("1m".to_string()),
            agent: Some(JobAgentField::Valid(JobAgentConfig {
                prompt: "daily-note".to_string(),
                allow_writes: true,
            })),
            after: vec!["first".to_string()],
            success_when: Some("SELECT 1".to_string()),
        };
        let full = toml::Table::try_from(&full).unwrap();
        let agent = full["agent"].as_table().unwrap().clone();
        assert_eq!((full.len(), agent.len()), (11, 2));
        let values: toml::Table = toml::from_str(
            "all = [nan, -nan, inf, -inf, 2026-01-02, 07:30:00, 2026-01-02T07:30:00, \
             2026-01-02T07:30:00Z]",
        )
        .unwrap();
        let temp_dir = tempfile::tempdir().unwrap();
        let path = temp_dir.path().join("vault.toml");
        // Returns the jobs that are taken as good, and the second entry of the file.
        let save = |entry: Option<&toml::Table>| {
            if let Some(entry) = entry {
                let jobs = ["first", "", "last"].map(|name| match name {
                    "" => entry.clone(),
                    name => toml::Table::from_iter([("name".to_string(), name.into())]),
                });
                let jobs = jobs.map(toml::Value::Table).to_vec();
                let name = ("name".to_string(), "v".into());
                let file = toml::Table::from_iter([name, ("jobs".to_string(), jobs.into())]);
                std::fs::write(&path, file.to_string()).unwrap();
            }
            let config = crate::VaultConfig::load_from(&path).unwrap();
            config.save_to(&path).unwrap();
            let saved = std::fs::read_to_string(&path).unwrap();
            let saved: toml::Table = toml::from_str(&saved).unwrap();
            // As text, because `nan` is not equal to itself.
            (config.jobs, saved["jobs"][1].to_string())
        };
        let names = |jobs: &[JobConfig]| {
            let names = jobs.iter().map(|job| job.name.clone());
            names.collect::<Vec<_>>().join(" ")
        };
        assert_eq!(names(&save(Some(&full)).0), "first bad last");

        for value in values["all"].as_array().unwrap() {
            let list = toml::Value::Array(vec!["first".into(), value.clone()]);
            for value in [value, &list] {
                let with = |table: &toml::Table, key: &str| {
                    let mut table = table.clone();
                    table.insert(key.to_string(), value.clone());
                    table
                };
                let mut wrong: Vec<_> = full.keys().map(|key| with(&full, key)).collect();
                for key in agent.keys() {
                    for with_command in [true, false] {
                        let mut entry = full.clone();
                        entry.insert("agent".to_string(), with(&agent, key).into());
                        if !with_command {
                            entry.remove("command");
                        }
                        wrong.push(entry);
                    }
                }
                for entry in wrong {
                    let text = toml::Value::Table(entry.clone()).to_string();
                    for round in 0..3 {
                        let (jobs, saved) = save((round == 0).then_some(&entry));
                        assert_eq!(names(&jobs), "first last", "{text}");
                        assert_eq!(saved, text);
                    }
                }
                // Nobody knows these settings, so they do not matter, as ever.
                let mut in_agent = full.clone();
                in_agent.insert("agent".to_string(), with(&agent, "new").into());
                for entry in [with(&full, "new"), in_agent] {
                    for round in 0..3 {
                        let (jobs, _) = save((round == 0).then_some(&entry));
                        assert_eq!(names(&jobs), "first bad last");
                        assert_eq!(toml::Table::try_from(&jobs[1]).unwrap(), full);
                    }
                }
            }
        }
    }

    fn order(written: &[&str], jobs: &[&str]) -> String {
        let raw = written.iter().map(|name| {
            let mut entry = toml::Table::new();
            entry.insert("name".to_string(), (*name).into());
            if name.starts_with('!') {
                entry.insert("enabled".to_string(), f64::NAN.into());
            }
            RawJob::Toml(entry.into())
        });
        let skipped = convert_job_entries(raw.collect()).skipped;
        let jobs = jobs.iter().map(|name| JobConfig {
            name: name.to_string(),
            ..Default::default()
        });
        let jobs: Vec<_> = jobs.collect();
        let entries = jobs_to_write(&jobs, &skipped).into_iter();
        let names = entries.map(|entry| match entry {
            PersistedJob::Valid(job) => job.name.clone(),
            PersistedJob::Skipped(entry) => entry["name"].as_str().unwrap().to_string(),
        });
        names.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_skipped_job_keeps_its_place_among_the_others() {
        let written = ["!1", "a", "!2", "!3", "b", "c", "!4"];
        for (jobs, expected) in [
            (&["a", "b", "c"][..], "!1 a !2 !3 b c !4"),
            // Another one was taken out, renamed, added or moved.
            (&["b", "c"], "!1 !2 !3 b c !4"),
            (&["a", "c"], "!1 a !2 !3 c !4"),
            (&["x", "b", "c"], "!1 x !2 !3 b c !4"),
            (&["a", "x", "c"], "!1 a !2 !3 x c !4"),
            (&["a", "b", "c", "x"], "!1 a !2 !3 b c !4 x"),
            (&["x", "a", "b", "c"], "!1 x a !2 !3 b c !4"),
            (&["b", "a", "c"], "!1 b a !2 !3 c !4"),
            (&[], "!1 !2 !3 !4"),
        ] {
            assert_eq!(order(&written, jobs), expected, "{jobs:?}");
        }
        // Names are not always different.
        assert_eq!(order(&["a", "!1", "a"], &["a", "a"]), "a !1 a");
    }

    #[test]
    fn job_defaults_are_enabled_with_no_schedule() {
        let job: JobConfig = serde_json::from_value(json!({ "name": "x" })).unwrap();
        assert!(job.enabled);
        assert!(job.every.is_none());
        assert!(job.at.is_none());
        assert!(!job.weekdays_only);
        assert!(job.timezone.is_none());
        assert!(job.command.is_none());
        assert!(job.timeout.is_none());
        assert!(job.agent.is_none());
        assert!(job.after.is_empty());
    }

    #[test]
    fn agent_and_after_fields_parse_typed_and_round_trip() {
        let job: JobConfig = serde_json::from_value(json!({
            "name": "daily-briefing",
            "at": "07:30",
            "after": ["calendar-sync"],
            "agent": { "prompt": "daily-note", "allow_writes": true }
        }))
        .unwrap();

        assert_eq!(job.after, vec!["calendar-sync".to_string()]);
        let agent = job.agent.as_ref().unwrap().config().unwrap();
        assert_eq!(agent.prompt, "daily-note");
        assert!(agent.allow_writes);

        let back = serde_json::to_value(&job).unwrap();
        assert_eq!(back["agent"]["allow_writes"], json!(true));
        assert_eq!(back["after"], json!(["calendar-sync"]));
    }

    #[test]
    fn agent_allow_writes_defaults_to_false() {
        let job: JobConfig = serde_json::from_value(json!({
            "name": "daily-briefing",
            "agent": { "prompt": "daily-note" }
        }))
        .unwrap();
        let agent = job.agent.as_ref().unwrap().config().unwrap();
        assert_eq!(agent.prompt, "daily-note");
        assert!(!agent.allow_writes);
    }

    #[test]
    fn malformed_agent_field_is_preserved_not_dropped() {
        // Wrong shape (a bare string, a table missing `prompt`, a mistyped
        // flag): the entry must survive with the raw value preserved so the
        // validator can report it — never drop the whole job or crash.
        for bad in [
            json!("daily-note"),
            json!({ "allow_writes": true }),
            json!({ "prompt": 42 }),
            json!({ "prompt": "x", "allow_writes": "yes" }),
        ] {
            let job: JobConfig = serde_json::from_value(json!({
                "name": "daily-briefing",
                "agent": bad.clone()
            }))
            .unwrap_or_else(|e| panic!("agent shape {bad} must not fail the entry: {e}"));
            let agent = job.agent.as_ref().unwrap();
            assert_eq!(agent.config(), None, "shape {bad} must be Malformed");
            assert_eq!(agent, &JobAgentField::Malformed(bad.clone()));

            // Round-trips verbatim.
            let back = serde_json::to_value(&job).unwrap();
            assert_eq!(back["agent"], bad);
        }
    }

    #[test]
    fn success_when_parses_and_round_trips() {
        let job: JobConfig = serde_json::from_value(json!({
            "name": "daily-briefing",
            "at": "07:30",
            "agent": { "prompt": "daily-note", "allow_writes": true },
            "success_when": "SELECT 1 FROM v_notes WHERE path = 'daily/2026-09-03.md'"
        }))
        .unwrap();
        assert_eq!(
            job.success_when.as_deref(),
            Some("SELECT 1 FROM v_notes WHERE path = 'daily/2026-09-03.md'")
        );

        // Absent by default, and omitted from the serialized form when unset.
        let plain: JobConfig =
            serde_json::from_value(json!({ "name": "x", "every": "5m" })).unwrap();
        assert!(plain.success_when.is_none());
        let back = serde_json::to_value(&plain).unwrap();
        assert!(back.get("success_when").is_none());

        // Round-trips verbatim when set (stored as a plain string; the
        // SELECT-only guard is enforced at evaluation time, not here).
        let back = serde_json::to_value(&job).unwrap();
        assert_eq!(
            back["success_when"],
            json!("SELECT 1 FROM v_notes WHERE path = 'daily/2026-09-03.md'")
        );
    }

    #[test]
    fn unknown_fields_are_tolerated() {
        let job: JobConfig = serde_json::from_value(json!({
            "name": "future",
            "every": "5m",
            "brand_new_option": 42
        }))
        .unwrap();
        assert_eq!(job.name, "future");
    }
}
