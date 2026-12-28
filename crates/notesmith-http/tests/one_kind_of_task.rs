//! The page of a note, the index, lists, SQL, `getNote`, agents and toggling agree about what is a task (#325).

use std::{collections::BTreeSet, fs, path::PathBuf, sync::Arc, time::Duration};

use notesmith_config::GlobalConfig;
use notesmith_http::{
    SharedAppState, StorageDirs, VaultWatcher, build_app_state, create_vault_state,
    serve_shared_with_listener, watch_vault,
};
use notesmith_ops::{LocalOps, Ops};
use notesmith_tasks::task_content_hash;
use reqwest::StatusCode;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::RwLock;

/// Every kind of box, and what looks like one. The properties have an end for Obsidian and none for the editor.
const NOTE: &str = "---\r\ntype: x\n---\n# A\n\n- [ ] plain [due:: 2026-01-02] 📅 2026-03-04\n  - [x] inner\n\n* [/] star\n\n+ [-] plus\r\n\n\
1. [ ] one\n10. [!] ten\n\n- [ ] code `a` [f:: g]\n-\t[ ]\ttab\n- [X] - [ ] two\n\n> - [ ] quote [[a:: b]]\n\n> [!todo] - [ ] title\n> 1. [ ] content\n\n\
text[^1]\n\n[^1]: - [ ] foot\n\n- [ ] twin\n- [ ] twin\n- [ ] in code\n\n```\n- [ ] in code\n```\n\n%%\n- [ ] hidden\n%%\n\n<div>\n- [ ] html\n</div>\n\n\
$$\n- [ ] maths\n$$\n\ntext\n    - [ ] goes on\n\n- [🎉] emoji\n\n\u{a0}- [ ] space\n\n- [ ] last";

struct Server {
    root: PathBuf,
    url: String,
    state: SharedAppState,
    task: tokio::task::JoinHandle<()>,
    _dir: TempDir,
    _watcher: VaultWatcher,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn start(note: &str) -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join(".notesmith")).unwrap();
        fs::write(
            root.join(".notesmith/vault.toml"),
            "name = \"vault\"\n[task_statuses]\n\"!\" = { label = \"Own\", group = \"done\" }\n",
        )
        .unwrap();
        fs::write(root.join("n.md"), note).unwrap();
        let dirs = StorageDirs::under(&dir.path().join("storage"));
        let mut state = build_app_state(&GlobalConfig::default(), &dirs).unwrap();
        let vault = create_vault_state("vault", &root, &dirs).unwrap();
        state.vaults.insert("vault".to_string(), vault);
        state.global_config_path = dir.path().join("config.toml");
        let state = Arc::new(RwLock::new(state));
        let watcher = watch_vault(state.clone(), "vault".to_string())
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/v/vault", listener.local_addr().unwrap());
        let served = state.clone();
        let task = tokio::spawn(async move {
            serve_shared_with_listener(listener, served, false)
                .await
                .unwrap();
        });
        Self {
            root,
            url,
            state,
            task,
            _dir: dir,
            _watcher: watcher,
        }
    }

    async fn get(&self, path: &str) -> Value {
        let response = reqwest::get(format!("{}/{path}", self.url)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        response.json().await.unwrap()
    }

    fn text(&self) -> String {
        fs::read_to_string(self.root.join("n.md")).unwrap()
    }

    async fn sql(&self, sql: &str) -> Vec<Vec<String>> {
        let state = self.state.read().await;
        let conn = state.vaults["vault"].cache.connection();
        let mut statement = conn.prepare(sql).unwrap();
        let count = statement.column_count();
        let rows = statement.query_map([], |row| {
            (0..count)
                .map(|at| {
                    let value = row.get::<_, rusqlite::types::Value>(at)?;
                    Ok(match value {
                        rusqlite::types::Value::Integer(it) => it.to_string(),
                        rusqlite::types::Value::Text(it) => it,
                        other => format!("{other:?}"),
                    })
                })
                .collect()
        });
        rows.unwrap().map(Result::unwrap).collect()
    }

    async fn toggle(&self, hash: &str) -> StatusCode {
        let client = reqwest::Client::new();
        let request = client
            .post(format!("{}/tasks/toggle", self.url))
            .json(&json!({ "note_path": "n.md", "task_hash": hash, "status": "in_progress" }));
        request.send().await.unwrap().status()
    }

    /// What each of them says of the tasks: the hash of the line, the status and its group, and where it can be seen, the number
    /// of the line in the file.
    async fn all(&self) -> Vec<(&'static str, Vec<String>)> {
        let text = self.text();
        let field = |task: &Value, name: &str| task[name].as_str().unwrap().to_string();
        let row = |line: usize, hash: &str, status: &str, group: &str| {
            let all = lines(&text);
            let is_it = all
                .get(line - 1)
                .is_some_and(|it| hash == task_content_hash(it));
            // The index can be behind for a moment.
            let wrong = if is_it { "" } else { " (another line)" };
            format!("{line} [{status}] {group}{wrong}")
        };
        let page = self.get("page/n.md").await;
        let page = page["tasks"].as_array().unwrap().iter().map(|it| {
            let mark = usize::try_from(it["mark"].as_u64().unwrap()).unwrap();
            assert!(text[mark..].starts_with(&field(it, "status_char")));
            let line = text[..mark].matches('\n').count() + 1;
            row(
                line,
                &field(it, "hash"),
                &field(it, "status_char"),
                &field(it, "group"),
            )
        });
        let list = self.get("tasks").await;
        let list = list.as_array().unwrap().iter().map(|it| {
            let line = usize::try_from(it["line_number"].as_u64().unwrap()).unwrap();
            let [hash, status, group] =
                ["task_hash", "status_char", "status_group"].map(|name| field(it, name));
            row(line, &hash, &status, &group)
        });
        let note = self.get("notes/n.md").await;
        let body = field(&note, "body");
        let above = text[..text.len() - body.len()].matches('\n').count();
        let of_note = note["tasks"].as_array().unwrap().iter().map(|it| {
            // As the editor looks for them.
            let line = usize::try_from(it["position"]["line"].as_u64().unwrap()).unwrap();
            let hash = field(it, "content_hash");
            assert_eq!(hash, task_content_hash(lines(&body)[line - 1]));
            let at = usize::try_from(it["position"]["offset"].as_u64().unwrap()).unwrap();
            assert!(at == 0 || body[..at].ends_with('\n'), "{at}");
            row(
                line + above,
                &hash,
                &field(it, "status_char"),
                &field(it, "status_group"),
            )
        });
        let mut all = vec![
            ("the page", page.collect::<Vec<_>>()),
            ("the list", list.collect()),
            ("the note", of_note.collect()),
        ];
        let sql =
            "SELECT line_number, content_hash, status_char, status_group FROM tasks ORDER BY rowid";
        let index = self.sql(sql).await.into_iter();
        let index = index.map(|it| row(it[0].parse().unwrap(), &it[1], &it[2], &it[3]));
        all.push(("the index", index.collect()));
        let ops = {
            let state = self.state.read().await;
            let vault = &state.vaults["vault"];
            let ops = LocalOps::from_shared(
                "vault".to_string(),
                vault.root.clone(),
                vault.cache.clone(),
                vault.search_index.clone(),
                vault.template_engine.clone(),
                (**vault.vault_config.load()).clone(),
                vault.preview_signing_key.clone(),
            );
            ops.list_tasks(None, None).unwrap()
        };
        let mut ops: Vec<_> = ops
            .as_array()
            .unwrap()
            .iter()
            .map(|it| {
                (
                    it["line_number"].as_u64().unwrap(),
                    field(it, "status_char"),
                    field(it, "status_group"),
                )
            })
            .map(|(line, status, group)| (line, format!("{line} [{status}] {group}")))
            .collect();
        ops.sort_by_key(|(line, _)| *line);
        all.push(("an agent", ops.into_iter().map(|(_, it)| it).collect()));
        all
    }

    /// Waits until the index has followed the file.
    async fn agrees(&self) -> Vec<String> {
        let mut all = self.all().await;
        for _ in 0..100 {
            if all.iter().all(|(_, it)| *it == all[0].1) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            all = self.all().await;
        }
        for (who, tasks) in &all {
            assert_eq!(tasks, &all[0].1, "{who}");
        }
        all.swap_remove(0).1
    }
}

fn lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|it| it.trim_end_matches('\r'))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn all_of_notesmith_has_the_same_tasks() {
    let server = Server::start(NOTE).await;
    let tasks = server.agrees().await;
    assert_eq!(
        tasks,
        [
            "6 [ ] open",
            "7 [x] done",
            "9 [/] open",
            "11 [-] done",
            "13 [ ] open",
            "14 [!] done",
            "16 [ ] open",
            "17 [ ] open",
            "18 [X] done",
            "18 [ ] open",
            "20 [ ] open",
            "22 [ ] open",
            "23 [ ] open",
            "27 [ ] open",
            "29 [ ] open",
            "30 [ ] open",
            "31 [ ] open",
            "56 [ ] open",
        ]
    );

    let rows = server
        .sql("SELECT text, id, raw_markdown FROM tasks ORDER BY rowid")
        .await;
    let ids: BTreeSet<_> = rows.iter().map(|it| &it[1]).collect();
    assert_eq!(ids.len(), tasks.len());
    let of = |text: &str| -> Vec<&str> {
        let rows = rows.iter().filter(|it| it[0] == text);
        rows.map(|it| it[2].as_str()).collect()
    };
    assert_eq!(of("inner"), ["  - [x] inner"]);
    assert_eq!(of("quote [[a:: b]]"), ["> - [ ] quote [[a:: b]]"]);
    assert_eq!(of(""), ["- [X] "]);
    assert_eq!(of("two"), ["- [ ] two"]);
    assert_eq!(of("twin"), ["- [ ] twin"; 2]);
    let fields = "SELECT t.text, f.key, f.value FROM v_task_fields f JOIN v_tasks t ON t.id = f.task_id ORDER BY t.line_number";
    assert_eq!(
        server.sql(fields).await,
        [
            ["plain 📅 2026-03-04", "due", "2026-01-02"],
            ["code `a`", "f", "g"]
        ]
    );
}

/// Whatever is a task and the only one with its line can be changed by its hash, and nothing else can.
#[tokio::test(flavor = "multi_thread")]
async fn each_line_is_toggled_if_it_has_one_task() {
    let server = Server::start(NOTE).await;
    let tasks = server.agrees().await;
    let has = |line: usize| {
        let line = format!("{line} ");
        tasks.iter().filter(|it| it.starts_with(&line)).count()
    };
    let mut changed = 0;
    for (index, line) in lines(NOTE).into_iter().enumerate() {
        if !line.contains("] ") && !line.contains("]\t") {
            continue;
        }
        fs::write(server.root.join("n.md"), NOTE).unwrap();
        let status = server.toggle(&task_content_hash(line)).await;
        let expected = match line {
            "- [ ] twin" | "- [X] - [ ] two" => StatusCode::CONFLICT,
            // The one in the code has the same line. The first one is the task.
            "- [ ] in code" => StatusCode::OK,
            _ if has(index + 1) == 1 => StatusCode::OK,
            _ => StatusCode::NOT_FOUND,
        };
        assert_eq!(status, expected, "{line}");
        let now = server.text();
        if status != StatusCode::OK {
            assert_eq!(now, NOTE);
            continue;
        }
        changed += 1;
        let at = now.find("# A").unwrap();
        let old = &NOTE[NOTE.find("# A").unwrap()..];
        // The first box in the line is the one, and the first of these lines. Saving adds an LF at the end.
        let from = old.find(line).unwrap();
        let mark = from + line.find("] ").or(line.find("]\t")).unwrap() - 1;
        let mark = if line.starts_with("> [!todo]") {
            from + line.find("[ ]").unwrap() + 1
        } else {
            mark
        };
        let mut expected = old.to_string();
        expected.replace_range(mark..=mark, "/");
        let normal = |text: &str| text.replace("\r\n", "\n").trim_end().to_string();
        assert_eq!(normal(&now[at..]), normal(&expected), "{line}");
    }
    assert_eq!(changed, 15);
    // The last one is still changed, and all follow.
    let tasks = server.agrees().await;
    assert!(tasks.last().unwrap().ends_with("[/] open"), "{tasks:?}");
}

/// The editor puts the hash of a task on the text of that line of the body. With a wrong number it would change another task.
#[tokio::test(flavor = "multi_thread")]
async fn a_note_counts_the_lines_of_its_tasks_from_its_body() {
    for (note, expected) in [
        ("- [ ] a\n- [ ] b\n", vec![(1, "a"), (2, "b")]),
        (
            "---\nc: d\ne: f\n---\n- [ ] a\n\n- [ ] b\n",
            vec![(1, "a"), (3, "b")],
        ),
        ("---\r\nc: d\r\n---\r\n\r\n- [ ] a\r\n", vec![(2, "a")]),
        // Obsidian ends the properties at the first `---`, also with a space behind it. The body begins below the second.
        (
            "---\nc: d\n--- \n- [ ] above\n---\n- [ ] a\n",
            vec![(1, "a")],
        ),
    ] {
        let server = Server::start(note).await;
        let answer = server.get("notes/n.md").await;
        let body = answer["body"].as_str().unwrap();
        let tasks: Vec<_> = answer["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|it| {
                let line = usize::try_from(it["position"]["line"].as_u64().unwrap()).unwrap();
                let hash = it["content_hash"].as_str().unwrap();
                assert_eq!(hash, task_content_hash(lines(body)[line - 1]));
                (line, it["content"].as_str().unwrap())
            })
            .collect();
        assert_eq!(tasks, expected, "{note:?}");
    }
}

/// Whoever asks hears why, and the status of the daemon names the note.
#[tokio::test(flavor = "multi_thread")]
async fn a_note_that_cannot_be_parsed_has_no_tasks_and_says_so() {
    let note = format!("- [ ] a\n{}", "\n".repeat((1 << 22) + 1));
    let server = Server::start(&note).await;
    assert_eq!(server.get("tasks").await, json!([]));
    let status = server.toggle(&task_content_hash("- [ ] a")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(server.text().len(), note.len());
    let state = server.state.read().await;
    let warnings = state.vaults["vault"].parse_warnings.snapshot().warnings;
    let stages: Vec<_> = warnings
        .iter()
        .map(|it| (it.path.as_str(), it.stage.as_str()))
        .collect();
    assert_eq!(stages, [("n.md", "tasks")]);
}
