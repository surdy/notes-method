//! What the properties of a note say is the same wherever somebody asks: the index, lists, queries, filing, the memory tools, the command line
//! and MCP. All of it runs against a daemon of its own.

use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Stdio},
};

use notesmith_config::{DaemonConfig, GlobalConfig, VaultConfig, VaultRegistration};
use serde_json::{Value, json};
use tempfile::TempDir;

mod common;

/// The properties, and which tags the note has by them.
const NOTES: [(&str, &[&str]); 18] = [
    ("tags: [work]", &["work"]),
    ("Tags: [work]", &["work"]),
    ("TAGS: work", &["work"]),
    ("tags: work", &["work"]),
    ("tags: ['#work', home]", &["home", "work"]),
    ("tags: ['2024', 'project x', work]", &["work"]),
    ("tags: ['2024', 'project x']", &[]),
    ("tags: 2024", &[]),
    ("tag: work", &[]),
    ("Tags: [work]\ntags: [example]", &["work"]),
    ("tags:\nTags: [work]", &[]),
    ("tags: example", &["example"]),
    ("Tags: [example]", &["example"]),
    ("tags: ['#Example', work]", &["Example", "work"]),
    // Only Obsidian can read this value.
    ("a: \"\\ud83d\"\ntags: [work]", &["work"]),
    ("a: \"\\ud83d\"\ntags: example", &["example"]),
    // These two start with a byte order mark, see `text`.
    ("Tags: work # mark", &["work"]),
    ("tags: '#example' # mark", &["example"]),
];

fn text(yaml: &str) -> String {
    let mark = if yaml.ends_with("# mark") {
        "\u{feff}"
    } else {
        ""
    };
    format!("{mark}---\ntype: fact\nscope: user\n{yaml}\nlast: |\n  text\n---\nCoffee claim.\n")
}

const RULES: &str = "version: 1\nrules:\n  - id: work\n    when: {tags_include: [work]}\n    then: {move_to: 'Work/{{ filename }}'}\n";

struct Running {
    folder: TempDir,
    bind: String,
    daemon: Child,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

fn path(number: usize) -> String {
    format!("facts/n{number:02}.md")
}

impl Running {
    async fn start() -> Self {
        let folder = TempDir::new().unwrap();
        let root = folder.path().join("vault");
        fs::create_dir_all(root.join(".notesmith")).unwrap();
        fs::create_dir_all(root.join("facts")).unwrap();
        let config = VaultConfig {
            name: "vault".to_string(),
            ..Default::default()
        };
        config.save_to(&root.join(".notesmith/vault.toml")).unwrap();
        fs::write(root.join(".notesmith/routing.yaml"), RULES).unwrap();
        for (number, (yaml, _)) in NOTES.iter().enumerate() {
            fs::write(root.join(path(number)), text(yaml)).unwrap();
        }
        let home = folder.path().to_path_buf();
        let (daemon, bind) = common::spawn_daemon_retrying(|bind| {
            let config = GlobalConfig {
                daemon: DaemonConfig {
                    bind: bind.to_string(),
                    auto_start: false,
                    ..Default::default()
                },
                default_vault: Some("vault".to_string()),
                vaults: BTreeMap::from([(
                    "vault".to_string(),
                    VaultRegistration { path: root.clone() },
                )]),
                agents: Default::default(),
                mcp: Default::default(),
            };
            config
                .save_to(&home.join("config-home/notesmith/config.toml"))
                .unwrap();
            common::notesmith(&home)
                .args(["daemon", "start", "--bind", bind])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        })
        .await;
        Self {
            folder,
            bind,
            daemon,
        }
    }

    fn home(&self) -> &Path {
        self.folder.path()
    }

    /// Whether it went well, and what it said.
    fn cli(&self, args: &[&str]) -> (bool, Value) {
        let mut command = common::notesmith(self.home());
        command.current_dir(self.home().join("vault"));
        let output = command.args(["--format", "json"]).args(args).output();
        let output = output.unwrap();
        let said = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
        (output.status.success(), said)
    }

    async fn get(&self, path: &str) -> Value {
        let url = format!("http://{}/api/v/vault/{path}", self.bind);
        reqwest::get(url).await.unwrap().json().await.unwrap()
    }
}

/// A program that speaks MCP, by lines on its input and output.
struct Mcp {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    last: u64,
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Mcp {
    fn start(running: &Running) -> Self {
        let mut command = common::notesmith(running.home());
        command.current_dir(running.home().join("vault"));
        command.args(["mcp", "start"]);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.stderr(Stdio::null()).spawn().unwrap();
        let mut mcp = Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            last: 0,
        };
        mcp.ask(
            "initialize",
            json!({
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" },
            }),
        );
        mcp.say(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        mcp
    }

    fn say(&mut self, message: &Value) {
        writeln!(self.input, "{message}").unwrap();
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.last += 1;
        self.say(&json!({ "jsonrpc": "2.0", "id": self.last, "method": method, "params": params }));
        loop {
            let mut line = String::new();
            assert!(self.output.read_line(&mut line).unwrap() > 0, "it ended");
            let answer: Value = serde_json::from_str(&line).unwrap();
            if answer["id"] == self.last {
                return answer;
            }
        }
    }

    /// What the tool says, or its error as a text.
    fn tool(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
        let answer = self.ask(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        let result = &answer["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        if answer.get("error").is_some() || result["isError"] == true {
            return Err(answer.to_string());
        }
        Ok(serde_json::from_str(text).unwrap_or_else(|_| panic!("{answer}")))
    }
}

/// The note of each path in a list.
fn by_path(list: &Value) -> BTreeMap<String, Value> {
    let list = list.as_array().unwrap_or_else(|| panic!("{list}"));
    let notes = list.iter();
    let notes = notes.map(|it| (it["path"].as_str().unwrap().to_string(), it.clone()));
    notes.collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_properties_of_a_note_are_the_same_for_all_who_ask() {
    let running = Running::start().await;
    let mut mcp = Mcp::start(&running);

    let notes = by_path(&running.get("notes").await);
    let facts = by_path(&mcp.tool("memory_list", json!({})).unwrap()["facts"]);
    let listed = mcp.tool("list_notes", json!({ "type": "fact" })).unwrap();
    let listed = by_path(&listed["results"]);
    let recalled = mcp.tool("memory_recall", json!({ "query": "coffee", "limit": 50 }));
    let recalled = recalled.unwrap().to_string();

    for (number, (yaml, tags)) in NOTES.iter().enumerate() {
        let path = path(number);
        let is_example = tags.iter().any(|it| it.eq_ignore_ascii_case("example"));

        let sql = format!("SELECT tag FROM tags WHERE note_path = '{path}' ORDER BY tag");
        let (_, rows) = running.cli(&["query", "sql", &sql]);
        let rows: Vec<_> = rows["rows"].as_array().unwrap().iter().collect();
        let found: Vec<_> = rows.iter().map(|it| it[0].as_str().unwrap()).collect();
        assert_eq!(found, *tags, "a query from the command line: {yaml:?}");
        let answer = mcp.tool("query_sql", json!({ "sql": sql })).unwrap();
        assert_eq!(answer["rows"], json!(rows), "a query by MCP: {yaml:?}");

        assert_eq!(notes[&path]["tags"], json!(tags), "the list: {yaml:?}");
        let has_tags = !tags.is_empty() || yaml.contains("tags:");
        for (list, name) in [(&notes, "the list"), (&listed, "the list by MCP")] {
            let found = list[&path]["frontmatter"].get("tags");
            let wanted = has_tags.then(|| json!(tags));
            assert_eq!(found, wanted.as_ref(), "{name}: {yaml:?}");
        }
        let note = running.get(&format!("notes/{path}")).await;
        assert_eq!(note["frontmatter"]["last"], "text\n", "{yaml:?}");
        // It is not there if there are none.
        let none = json!([]);
        let mut found = note.get("property_tags").unwrap_or(&none).clone();
        found
            .as_array_mut()
            .unwrap()
            .sort_by_key(|it| it.to_string());
        assert_eq!(found, json!(tags), "the note: {yaml:?}");

        // Filing needs to write the properties too, and what only Obsidian can read it cannot write.
        let (is_filed, answer) = running.cli(&["route", "preview", &path]);
        let is_work = tags.contains(&"work") && !yaml.contains("ud83d");
        assert_eq!(is_filed, is_work, "filing: {yaml:?}: {answer}");

        assert_eq!(
            facts.contains_key(&path),
            !is_example,
            "the list of facts: {yaml:?}"
        );
        assert_eq!(
            recalled.contains(&path),
            !is_example,
            "looking for facts: {yaml:?}"
        );
        if let Some(fact) = facts.get(&path) {
            let mut found = fact["tags"].clone();
            found
                .as_array_mut()
                .unwrap()
                .sort_by_key(|it| it.to_string());
            assert_eq!(found, json!(tags), "a fact: {yaml:?}");
        }
        let hash = mcp.tool("get_note", json!({ "path": path })).unwrap()["hash"].clone();
        let deleted = mcp.tool(
            "memory_delete",
            json!({ "path": path, "expected_hash": hash, "confirm_delete": true }),
        );
        let is_there = running.home().join("vault").join(&path).exists();
        assert_eq!(is_there, is_example, "deleting: {yaml:?}: {deleted:?}");
        if let Err(error) = deleted {
            assert!(error.contains("example facts"), "{yaml:?}: {error}");
        }
    }
}
