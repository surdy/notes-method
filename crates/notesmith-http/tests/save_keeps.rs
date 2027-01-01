//! Whoever saves a note, HTTP or an agent, changes what was asked for and the dates, and no other byte.

#[path = "../../notesmith-vault/tests/any_note/mod.rs"]
mod any_note;
#[path = "../../notesmith-vault/tests/any_value/mod.rs"]
mod any_value;

use any_note::{AnyNote, Dice};
use std::{fs, path::PathBuf, sync::Arc};

use notesmith_config::GlobalConfig;
use notesmith_http::{
    SharedAppState, StorageDirs, build_app_state, create_vault_state, serve_shared_with_listener,
};
use notesmith_ops::{LocalOps, Ops};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::RwLock;

/// `¤` is a date, and what is in `«»` is there only after the save. Each has one task to do.
const DATED: [&str; 9] = [
    "---\n# mine\nzebra: 'one'   # why\nupdated: ¤   # by hand\napple: [a,  b]\ncreated: \"2020-01-01\"\n---\n# A  \n\n- [ ] do it\n",
    "---\r\nupdated: '¤'\r\nlong: >-\r\n  x\r\n  y\r\n\r\n«created: ¤\r\n»---\r\nhard  \r\nbreak\r\n\r\n- [ ] do it\r\n\r\n\r\n",
    // Mixed endings, tabs, no end.
    "---\r\nupdated: \"¤\"\t\ncreated: 2020-01-01 10:00\r\n---\ntab\t\n\r\n- [ ] do it\n\n\u{a0} \nlast  ",
    "---\n---\n- [ ] do it",
    "---\n\n# only a comment\n«created: ¤\nupdated: ¤\n»---\n\n\n- [ ] do it\n\n```\ncode   \n\n```\n",
    "---\nupdated:«» # soon\ncreated:\n---\nupdated: x\n---\n- [ ] do it\n---\n",
    "\u{feff}---\na: 1\n«created: ¤\nupdated: ¤\n»---\n- [ ] do it\n",
    "---\na: &x 1\nb: *x\nl:\n- a\n-  b # c\nupdated: ¤\ncreated: [x]\n---\n- [ ] do it\n",
    "---\na: |-\n  updated: x\n\n«created: ¤\nupdated: ¤\n»---\n- [ ] do it\n\t\n",
];

/// Without properties, or with some in which no date can be set.
const UNDATED: [&str; 9] = [
    "# A  \r\n\r\n- [ ] do it\r\n\t\r\n\r\n",
    "- [ ] do it",
    "\u{feff}text\n- [ ] do it\n\n\n",
    "text\n---\nupdated: 1\n---\n\n- [ ] do it  \n",
    "---\na: [1\n---\n- [ ] do it  \n",
    "---\nupdated: 1\nupdated: 2\n---\n- [ ] do it  \n",
    "---\n{updated: 1}\n---\n- [ ] do it  \n",
    "---\nupdated:\n- 1\n---\n- [ ] do it  \n",
    "---\n? updated\n: 1\n---\n- [ ] do it  \n",
];

/// Before the save.
fn before(note: &str) -> String {
    let parts = note.split('«').enumerate().map(|(at, part)| match at {
        0 => part,
        _ => part.split_once('»').unwrap().1,
    });
    parts.collect::<String>().replace('¤', "2020-01-01 10:00")
}

fn after(note: &str, time: &str) -> String {
    let note = match note {
        "---\n---\n- [ ] do it" => "---\ncreated: ¤\nupdated: ¤\n---\n- [ ] do it",
        note => note,
    };
    let note = note.replace("updated:«»", "updated: ¤");
    note.replace(['«', '»'], "").replace('¤', time)
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()
}

fn hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

struct Server {
    root: PathBuf,
    url: String,
    state: SharedAppState,
    task: tokio::task::JoinHandle<()>,
    _dir: TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn start() -> Self {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir_all(root.join(".notesmith")).unwrap();
        fs::write(root.join(".notesmith/vault.toml"), "name = \"vault\"\n").unwrap();
        fs::write(
            root.join(".notesmith/routing.yaml"),
            "version: 1\ndefaults:\n  on_exists: overwrite\nrules:\n  - id: file\n    when:\n      path: \"n.md\"\n    then:\n      move_to: \"Out/{{ filename }}\"\n      set_fields:\n        state: filed\n",
        )
        .unwrap();
        let dirs = StorageDirs::under(&dir.path().join("storage"));
        let mut state = build_app_state(&GlobalConfig::default(), &dirs).unwrap();
        let vault = create_vault_state("vault", &root, &dirs).unwrap();
        state.vaults.insert("vault".to_string(), vault);
        state.global_config_path = dir.path().join("config.toml");
        let state = Arc::new(RwLock::new(state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/v/vault", listener.local_addr().unwrap());
        let served = state.clone();
        let task = tokio::spawn(async move {
            let served = serve_shared_with_listener(listener, served, false);
            served.await.unwrap();
        });
        Self {
            root,
            url,
            state,
            task,
            _dir: dir,
        }
    }

    fn put(&self, text: &str) {
        fs::write(self.root.join("n.md"), text).unwrap();
    }

    fn text(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
    }

    async fn send(&self, method: Method, path: &str, body: &Value) -> (StatusCode, Value) {
        let request = reqwest::Client::new().request(method, format!("{}/{path}", self.url));
        let answer = request.json(body).send().await.unwrap();
        let status = answer.status();
        (status, answer.json().await.unwrap_or_default())
    }

    async fn ops(&self) -> LocalOps {
        let state = self.state.read().await;
        let vault = &state.vaults["vault"];
        LocalOps::from_shared(
            "vault".to_string(),
            vault.root.clone(),
            vault.cache.clone(),
            vault.search_index.clone(),
            vault.template_engine.clone(),
            (**vault.vault_config.load()).clone(),
            vault.preview_signing_key.clone(),
        )
    }

    /// Saves each note in one way. `wanted` says what is to become of the text with its dates.
    async fn check(
        &self,
        who: &str,
        save: impl AsyncFn(&Self, &str) -> Option<String>,
        wanted: impl Fn(&str) -> String,
    ) {
        for (note, has_dates) in DATED
            .iter()
            .map(|note| (note, true))
            .chain(UNDATED.iter().map(|note| (note, false)))
        {
            let old = before(note);
            self.put(&old);
            let times = [now(), {
                let said = save(self, &old).await;
                let found = self.text("n.md");
                if let Some(said) = said {
                    assert_eq!(said, hash(&found), "{who}: the hash of {old:?}");
                }
                now()
            }];
            let found = self.text("n.md");
            let of = |time: &String| match has_dates {
                true => wanted(&after(note, time)),
                false => wanted(&old),
            };
            let is_right = times.iter().any(|time| of(time) == found);
            assert!(
                is_right,
                "{who}\nfound  {found:?}\nwanted {:?}",
                of(&times[1])
            );
        }
    }
}

fn hash_in((status, body): (StatusCode, Value)) -> Option<String> {
    assert!(status.is_success(), "{status} {body}");
    Some(body["hash"].as_str().unwrap().to_string())
}

fn ending(text: &str) -> &'static str {
    let last = text.trim_end_matches(|it| it != '\n');
    if last.ends_with("\r\n") { "\r\n" } else { "\n" }
}

fn with_line_end(text: &str) -> String {
    let end = if text.ends_with('\n') {
        ""
    } else {
        ending(text)
    };
    format!("{text}{end}")
}

const DO_IT: &str = "- [ ] do it";

#[tokio::test]
async fn every_way_to_save_a_note_keeps_its_bytes() {
    let server = Server::start().await;
    let same = |text: &str| text.to_string();
    let done = |text: &str| text.replacen(DO_IT, "- [x] do it", 1);
    let added = |text: &str| {
        let text = with_line_end(text);
        let end = ending(&text);
        format!("{text}one  {end}{end}two")
    };

    let put = async |server: &Server, text: &str| {
        let body = json!({ "content": text, "expected_hash": hash(text) });
        hash_in(server.send(Method::PUT, "notes/n.md", &body).await)
    };
    server.check("PUT", put, same).await;

    let append = async |server: &Server, _: &str| {
        let body = json!({ "content": "one  \n\ntwo" });
        hash_in(server.send(Method::POST, "notes-append/n.md", &body).await)
    };
    server.check("append", append, added).await;

    let toggle = async |server: &Server, _: &str| {
        let line = notesmith_tasks::task_content_hash(DO_IT);
        let body = json!({ "note_path": "n.md", "task_hash": line, "status": "done" });
        hash_in(server.send(Method::POST, "tasks/toggle", &body).await)
    };
    let toggle_or_not = async |server: &Server, text: &str| {
        // Its line has spaces behind it, so that the hash is another one.
        match text.contains("- [ ] do it  ") {
            true => {
                let line = notesmith_tasks::task_content_hash("- [ ] do it  ");
                let body = json!({ "note_path": "n.md", "task_hash": line, "status": "done" });
                hash_in(server.send(Method::POST, "tasks/toggle", &body).await)
            }
            false => toggle(server, text).await,
        }
    };
    server
        .check("a task by its hash", toggle_or_not, done)
        .await;

    let click = async |server: &Server, text: &str| {
        let mark = text.find(DO_IT).unwrap() + "- [".len();
        let line = text[mark - 3..].split(['\r', '\n']).next().unwrap();
        let place = json!({
            "mark": mark,
            "hash": notesmith_tasks::task_content_hash(line),
            "alike": 1,
            "note_hash": hash(text),
        });
        let body = json!({ "note_path": "n.md", "task": place, "status": "done" });
        hash_in(server.send(Method::POST, "tasks/toggle", &body).await)
    };
    server.check("a click on a task", click, done).await;

    let nothing = async |server: &Server, _: &str| {
        let body = json!({ "frontmatter": {} });
        hash_in(server.send(Method::PATCH, "notes/n.md", &body).await)
    };
    server.put("---\na: [1\n---\n");
    let one = json!({ "frontmatter": { "a": 1 } });
    let refused = server.send(Method::PATCH, "notes/n.md", &one);
    assert_eq!(refused.await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let nothing_or_refused = async |server: &Server, text: &str| {
        let is_readable = !text.contains("a: [1\n") && !text.contains("updated: 1\nupdated: 2");
        if is_readable {
            nothing(server, text).await
        } else {
            None
        }
    };
    server
        .check("PATCH without a change", nothing_or_refused, same)
        .await;

    let ops = server.ops().await;
    let update = async |_: &Server, text: &str| {
        let answer = ops.update_note("n.md", text, Some(&hash(text))).unwrap();
        Some(answer["hash"].as_str().unwrap().to_string())
    };
    server.check("an agent's update", update, same).await;
    let append = async |_: &Server, _: &str| {
        ops.append_to_note("n.md", "one  \n\ntwo").unwrap();
        None
    };
    server.check("an agent's text", append, added).await;
    let tick = async |_: &Server, text: &str| {
        let line = text
            .split(['\r', '\n'])
            .find(|line| line.starts_with(DO_IT));
        let line = notesmith_tasks::task_content_hash(line.unwrap());
        ops.update_task_status("n.md", &line, "done").unwrap();
        None
    };
    server.check("an agent's task", tick, done).await;
}

#[tokio::test]
async fn a_new_task_gets_the_line_ending_of_its_note() {
    let server = Server::start().await;
    let add = async |server: &Server, _: &str| {
        let body = json!({ "note_path": "n.md", "description": "more" });
        hash_in(server.send(Method::POST, "tasks", &body).await)
    };
    let wanted = |text: &str| {
        let text = with_line_end(text);
        let end = ending(&text);
        format!("{text}- [ ] more{end}")
    };
    server.check("a new task", add, wanted).await;
}

#[tokio::test]
async fn properties_from_outside_change_only_their_own_lines() {
    let server = Server::start().await;
    let send = async |changes: Value| {
        let body = json!({ "frontmatter": changes });
        server.send(Method::PATCH, "notes/n.md", &body).await
    };
    let note = "---\r\n# mine\r\nz: 'one'   # why\r\ntags: [a,  b]\r\nlist:\r\n  - x\r\n\r\nupdated: 'long ago' # u\r\ncreated: x\r\n---\r\nb  \r\n\r\n";
    server.put(note);
    let answer =
        send(json!({ "z": "two", "list": ["x", "y"], "tags": ["a", "b"], "new": 1 })).await;
    let found = server.text("n.md");
    assert_eq!(hash_in(answer), Some(hash(&found)));
    let updated = found
        .split("updated: '")
        .nth(1)
        .unwrap()
        .split('\'')
        .next()
        .unwrap();
    let wanted = note
        .replace("'one'", "'two'")
        .replace("\r\n  - x\r\n", "\r\n  - x\r\n  - y\r\n")
        .replace("long ago", updated)
        .replace("created: x\r\n", "created: x\r\nnew: 1\r\n");
    assert_eq!(found, wanted);

    // A note without properties gets some, and the dates.
    server.put("b\r\n");
    assert!(send(json!({ "a": 1 })).await.0.is_success());
    let found = server.text("n.md");
    assert!(found.starts_with("---\r\na: 1\r\ncreated: "), "{found:?}");
    assert!(found.ends_with("\r\n---\r\nb\r\n"), "{found:?}");

    for note in [
        "---\na: 1\na: 2\n---\n",
        "---\n{a: 1}\n---\n",
        "---\na: &x 1\nb: *x\n---\n",
    ] {
        server.put(note);
        let (status, body) = send(json!({ "a": 3 })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"], "properties_not_changeable");
        let message = body["message"].as_str().unwrap();
        assert!(message.contains("nothing was saved"), "{message}");
        assert_eq!(server.text("n.md"), note);

        let body = json!({ "paths": ["n.md"] });
        let state = "---\nstate: &x 1\nb: *x\n---\n";
        server.put(if note.contains('&') { state } else { note });
        let (status, body) = server.send(Method::POST, "route/apply", &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(!server.root.join("Out/n.md").exists());
    }
}

#[tokio::test]
async fn filing_a_note_changes_only_the_lines_of_its_rule() {
    let server = Server::start().await;
    let note = "---\r\nz: 1 # c\r\ntags: one, two\r\nstate:  'new'  # s\r\na: [b,  c]\r\nlast: |\r\n  x\r\n---\r\nb  \r\n\r\n";
    server.put(note);
    let body = json!({ "paths": ["n.md"] });
    let (status, body) = server.send(Method::POST, "route/apply", &body).await;
    assert!(status.is_success(), "{body}");
    assert_eq!(server.text("Out/n.md"), note.replace("'new'", "'filed'"));

    let ops = server.ops().await;
    server.put(note);
    ops.archive_note("n.md").unwrap();
    let found = server.text("Out/n.md");
    let (top, rest) = found.split_once("archived: true\r\narchived-at: ").unwrap();
    let whole = note.replace("'new'", "'filed'");
    assert_eq!(
        whole,
        format!("{top}{}", rest.split_once("\r\n").unwrap().1)
    );
}

#[tokio::test]
async fn if_one_note_cannot_be_filed_none_is() {
    let server = Server::start().await;
    fs::write(
        server.root.join(".notesmith/routing.yaml"),
        "version: 1\nrules:\n  - id: file\n    when:\n      path: \"*.md\"\n    then:\n      move_to: \"Out/{{ filename }}\"\n      set_fields:\n        state: filed\n",
    )
    .unwrap();
    let note = "---\nstate: new\n---\n";
    server.put(note);
    for (other, status) in [
        ("text", StatusCode::UNPROCESSABLE_ENTITY),
        (
            "---\nstate: &x 1\nb: *x\n---\n",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        ("---\nstate: [\n---\n", StatusCode::UNPROCESSABLE_ENTITY),
        (note, StatusCode::CONFLICT),
    ] {
        fs::write(server.root.join("o.md"), other).unwrap();
        if status == StatusCode::CONFLICT {
            fs::create_dir_all(server.root.join("Out")).unwrap();
            fs::write(server.root.join("Out/o.md"), "mine").unwrap();
        }
        let body = json!({ "paths": ["n.md", "o.md"] });
        let answer = server.send(Method::POST, "route/apply", &body).await;
        assert_eq!(answer.0, status, "{other:?} {}", answer.1);
        assert_eq!(server.text("n.md"), note);
        assert_eq!(server.text("o.md"), other);
        assert!(!server.root.join("Out/n.md").exists());
    }

    // Two for one place, and one that is named twice.
    fs::remove_dir_all(server.root.join("Out")).unwrap();
    fs::create_dir_all(server.root.join("In")).unwrap();
    fs::write(server.root.join("In/n.md"), note).unwrap();
    let body = json!({ "paths": ["n.md", "In/n.md"] });
    let answer = server.send(Method::POST, "route/apply", &body).await;
    assert_eq!(answer.0, StatusCode::CONFLICT, "{}", answer.1);
    assert_eq!(server.text("n.md"), note);
    let body = json!({ "paths": ["n.md", "o.md", "n.md"] });
    let (status, answer) = server.send(Method::POST, "route/apply", &body).await;
    assert!(status.is_success(), "{answer}");
    assert_eq!(answer["routed"], 2);
}

#[cfg(unix)]
#[tokio::test]
async fn two_notes_of_a_request_never_get_the_same_place() {
    let server = Server::start().await;
    let rule = |mode: &str| {
        format!(
            "  - id: {mode}\n    on_exists: {mode}\n    when:\n      mode: {mode}\n    then:\n      move_to: \"{{{{ to }}}}\"\n"
        )
    };
    let rules = ["skip", "rename", "overwrite"].map(rule).concat();
    let rules = format!("version: 1\nrules:\n{rules}");
    fs::write(server.root.join(".notesmith/routing.yaml"), rules).unwrap();
    let path = |name: &str| server.root.join(name);
    std::os::unix::fs::symlink("Out", path("link")).unwrap();

    // `Out/old.md` is there. Without places the request is refused.
    type Note<'a> = (&'a str, &'a str, &'a str);
    let cases: &[([Note; 2], Option<[&str; 2]>)] = &[
        (
            [
                ("a.md", "rename", "Out/old.md"),
                ("b.md", "skip", "Out/old (1).md"),
            ],
            None,
        ),
        (
            [
                ("a.md", "rename", "Out/old.md"),
                ("b.md", "overwrite", "Out/old (1).md"),
            ],
            None,
        ),
        (
            [
                ("a.md", "rename", "Out/old.md"),
                ("b.md", "rename", "Out/old (1).md"),
            ],
            Some(["Out/old (1).md", "Out/old (1) (1).md"]),
        ),
        (
            [
                ("a.md", "rename", "Out/old.md"),
                ("b.md", "rename", "link/old.md"),
            ],
            Some(["Out/old (1).md", "link/old (2).md"]),
        ),
        (
            [("a.md", "skip", "Out/n.md"), ("b.md", "skip", "Out/./n.md")],
            None,
        ),
        (
            [("a.md", "skip", "new/n.md"), ("b.md", "skip", "new/./n.md")],
            None,
        ),
        (
            [
                ("a.md", "skip", "Out/n.md"),
                ("b.md", "overwrite", "link/n.md"),
            ],
            None,
        ),
        (
            [
                ("a.md", "overwrite", "Out/n.md"),
                ("b.md", "overwrite", "Out/n.md"),
            ],
            None,
        ),
        (
            [
                ("a.md", "overwrite", "Out/old.md"),
                ("b.md", "overwrite", "link//old.md"),
            ],
            None,
        ),
        (
            [
                ("a.md", "overwrite", "Out/old.md"),
                ("b.md", "rename", "Out/old.md"),
            ],
            Some(["Out/old.md", "Out/old (1).md"]),
        ),
        // The place of one that is filed later, before, or stays.
        (
            [("a.md", "overwrite", "b.md"), ("b.md", "skip", "Out/n.md")],
            None,
        ),
        (
            [("a.md", "rename", "b.md"), ("b.md", "skip", "Out/n.md")],
            Some(["b (1).md", "Out/n.md"]),
        ),
        (
            [("b.md", "skip", "Out/n.md"), ("a.md", "skip", "b.md")],
            Some(["Out/n.md", "b.md"]),
        ),
        (
            [("a.md", "skip", "a.md"), ("b.md", "overwrite", "a.md")],
            None,
        ),
        (
            [("a.md", "overwrite", "b.md"), ("b.md", "skip", "b.md")],
            None,
        ),
        // One in the other.
        (
            [
                ("a.md", "skip", "Out/n.md"),
                ("b.md", "rename", "Out/n.md/b.md"),
            ],
            None,
        ),
        (
            [
                ("a.md", "skip", "Out/n.md"),
                ("b.md", "skip", "Out/n.md/b.md"),
            ],
            None,
        ),
        (
            [
                ("a.md", "skip", "Out/n.md/b.md"),
                ("b.md", "skip", "Out/n.md"),
            ],
            None,
        ),
        (
            [("a.md", "skip", "Out/a.md"), ("b.md", "skip", "a.md/b.md")],
            None,
        ),
    ];
    for (notes, places) in cases {
        for folder in ["Out", "new"] {
            let _ = fs::remove_dir_all(path(folder));
        }
        for name in ["a.md", "b.md", "b (1).md"] {
            let _ = fs::remove_file(path(name));
        }
        fs::create_dir(path("Out")).unwrap();
        fs::write(path("Out/old.md"), "old").unwrap();
        let text = |(name, mode, to): &Note| format!("---\nmode: {mode}\nto: {to}\n---\n{name}");
        for note in notes {
            fs::write(path(note.0), text(note)).unwrap();
        }
        let body = json!({ "paths": notes.map(|it| it.0) });
        let (status, answer) = server.send(Method::POST, "route/apply", &body).await;
        let found = places.unwrap_or(notes.map(|it| it.0));
        assert_eq!(status.is_success(), places.is_some(), "{notes:?}: {answer}");
        assert!(!status.is_server_error(), "{notes:?}: {answer}");
        for (note, place) in notes.iter().zip(found) {
            assert_eq!(server.text(place), text(note), "{notes:?}");
        }
        if places.is_none() {
            assert_eq!(server.text("Out/old.md"), "old", "{notes:?}");
            assert_eq!(fs::read_dir(path("Out")).unwrap().count(), 1, "{notes:?}");
        } else {
            assert_eq!(answer["routed"], 2);
            assert_eq!(answer["results"][1]["to"], found[1]);
        }
    }

    // One note by two names.
    fs::write(path("c.md"), "---\nmode: skip\nto: Out/c.md\n---\n").unwrap();
    let body = json!({ "paths": ["c.md", "./c.md"] });
    let (status, answer) = server.send(Method::POST, "route/apply", &body).await;
    assert!(status.is_success(), "{answer}");
    assert_eq!(answer["routed"], 1);
}

/// What the move itself would refuse.
#[cfg(unix)]
#[tokio::test]
async fn if_one_note_may_not_be_changed_or_moved_none_is_filed() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let server = Server::start().await;
    fs::write(
        server.root.join(".notesmith/routing.yaml"),
        "version: 1\nrules:\n  - id: file\n    when:\n      field_exists: to\n    then:\n      move_to: \"{{ to }}/{{ filename }}\"\n",
    )
    .unwrap();
    let note = |to: &str| format!("---\nto: {to}\n---\n");
    let path = |name: &str| server.root.join(name);
    let allow = |name: &str, mode| {
        fs::set_permissions(path(name), fs::Permissions::from_mode(mode)).unwrap();
    };
    for folder in ["closed", "here"] {
        fs::create_dir(path(folder)).unwrap();
    }
    let outside = TempDir::new().unwrap();
    symlink(outside.path(), path("link")).unwrap();
    symlink(outside.path().join("gone"), path("dead")).unwrap();
    fs::write(path("file"), "").unwrap();
    for (name, to) in [
        ("read-only.md", "Out"),
        ("closed/n.md", "Out"),
        ("into-closed.md", "closed"),
        ("into-new-in-closed.md", "closed/a/b"),
        ("onto-file.md", "file"),
        ("out.md", "link"),
        ("onto-dead.md", "dead"),
        ("up.md", "'..'"),
    ] {
        fs::write(path(name), note(to)).unwrap();
    }
    allow("read-only.md", 0o444);
    allow("closed", 0o555);
    let is_root = fs::write(path("closed/x"), "").is_ok();
    for (name, wanted) in [
        ("read-only.md", StatusCode::FORBIDDEN),
        ("closed/n.md", StatusCode::FORBIDDEN),
        ("into-closed.md", StatusCode::FORBIDDEN),
        ("into-new-in-closed.md", StatusCode::FORBIDDEN),
        ("onto-file.md", StatusCode::BAD_REQUEST),
        ("up.md", StatusCode::BAD_REQUEST),
        ("onto-dead.md", StatusCode::BAD_REQUEST),
    ] {
        if is_root && name.contains("closed") {
            continue;
        }
        fs::write(path("first.md"), note("Out")).unwrap();
        let body = json!({ "paths": ["first.md", name] });
        let (status, answer) = server.send(Method::POST, "route/apply", &body).await;
        assert_eq!(status, wanted, "{name}: {answer}");
        assert_eq!(server.text("first.md"), note("Out"), "{name}");
        assert!(!path("Out").exists(), "{name}");
    }
    allow("closed", 0o755);

    // A link to a folder is how notes are kept elsewhere.
    let body = json!({ "paths": ["first.md", "out.md"] });
    let (status, answer) = server.send(Method::POST, "route/apply", &body).await;
    assert!(status.is_success(), "{answer}");
    assert_eq!(server.text("Out/first.md"), note("Out"));
    assert!(outside.path().join("out.md").exists());
}

#[tokio::test]
async fn who_changes_the_tags_changes_those_that_count() {
    let server = Server::start().await;
    let own = "Tags: [a, b]\nx: 1\ntags: [a, c]\n";
    for (asked, wanted) in [
        (
            json!({ "tags": ["a", "c"] }),
            "Tags: [a, c]\nx: 1\ntags: [a, c]\n",
        ),
        (json!({ "TAGS": ["d"] }), "Tags: [d]\nx: 1\ntags: [a, c]\n"),
        (json!({ "tags": ["a", "b"] }), own),
        (
            json!({ "Tags": ["a", "b"], "x": 1, "tags": ["a", "c"] }),
            own,
        ),
        (
            json!({ "Tags": ["a", "b"], "tags": ["d"] }),
            "Tags: [a, b]\nx: 1\ntags: [d]\n",
        ),
        // Only the tags are looked up like this.
        (
            json!({ "X": 2 }),
            "Tags: [a, b]\nx: 1\ntags: [a, c]\nX: 2\n",
        ),
    ] {
        server.put(&format!("---\n{own}---\n"));
        let body = json!({ "frontmatter": asked });
        hash_in(server.send(Method::PATCH, "notes/n.md", &body).await);
        let found = server.text("n.md");
        assert!(
            found.starts_with(&format!("---\n{wanted}created: ")),
            "{asked}: {found}"
        );
    }
}

#[tokio::test]
async fn tags_keep_the_name_that_the_note_has() {
    let server = Server::start().await;
    for (note, wanted) in [
        ("Tags: [a]\nb: 1\n", "Tags: [c]\nb: 1\n"),
        ("b: 1\ntags: a\n", "b: 1\ntags:\n- c\n"),
        ("b: 1\n", "b: 1\ntags:\n- c\n"),
    ] {
        server.put(&format!("---\n{note}---\n"));
        let body = json!({ "frontmatter": { "tags": ["c"] } });
        hash_in(server.send(Method::PATCH, "notes/n.md", &body).await);
        let found = server.text("n.md");
        assert!(
            found.starts_with(&format!("---\n{wanted}created: ")),
            "{found}"
        );
    }
}

#[tokio::test]
async fn a_new_note_has_its_text_byte_for_byte() {
    let server = Server::start().await;
    for (at, text) in ["", "a", "a  \n\n\n", "a  \r\n\tb\t", "---\n", "a\rb", "a\r"]
        .iter()
        .enumerate()
    {
        let end = ending(text);
        let is_right = |found: &str| {
            let top = format!("---{end}k: 1{end}created: ");
            found.starts_with(&top) && found.ends_with(&format!("{end}---{end}{text}"))
        };
        let title = format!("http{at}");
        let body =
            json!({ "title": title, "folder": "", "content": text, "frontmatter": { "k": 1 } });
        let hash_of_it = hash_in(server.send(Method::POST, "notes", &body).await);
        let found = server.text(&format!("{title}.md"));
        assert!(is_right(&found), "{found:?}");
        assert_eq!(hash_of_it, Some(hash(&found)));

        let title = format!("ops{at}");
        let properties = json!({ "k": 1 });
        let ops = server.ops().await;
        ops.create_note(&title, Some(text), Some(""), properties.as_object())
            .unwrap();
        let found = server.text(&format!("{title}.md"));
        assert!(is_right(&found), "{found:?}");
    }
}

#[tokio::test]
async fn a_note_can_be_read_byte_for_byte() {
    let server = Server::start().await;
    for note in DATED.iter().chain(&UNDATED) {
        server.put(&before(note));
        let (status, body) = server.send(Method::GET, "notes/n.md", &Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        let part = |name: &str| body[name].as_str().unwrap().to_string();
        assert_eq!(part("before_body") + &part("body"), before(note));
    }
}

#[tokio::test]
async fn whatever_a_note_has_filing_and_archiving_change_only_their_lines() {
    let server = Server::start().await;
    let ops = server.ops().await;
    let mut dice = Dice(0xf11e);
    let mut done = 0;
    for round in 0..600 {
        let note = AnyNote::new(&mut dice, &["state:  'new'  # s\n"], "");
        let filed = |text: String| text.replacen("'new'", "'filed'", 1);
        server.put(&note.text());
        let is_archived = round % 2 == 0;
        let is_done = if is_archived {
            ops.archive_note("n.md").is_ok()
        } else {
            let body = json!({ "paths": ["n.md"] });
            let (status, _) = server.send(Method::POST, "route/apply", &body).await;
            status.is_success()
        };
        if !is_done {
            assert!(note.has_mark(), "{:?}", note.text());
            assert_eq!(server.text("n.md"), note.text());
            continue;
        }
        let found = server.text("Out/n.md");
        let wanted = if is_archived {
            let day = found.split("archived-at: ").nth(1).unwrap();
            let day = day.split(['\r', '\n']).next().unwrap();
            filed(note.with(&["archived: true", &format!("archived-at: {day}")]))
        } else {
            filed(note.text())
        };
        assert_eq!(found, wanted);
        done += 1;
    }
    assert!(done > 400, "{done}");
}

#[tokio::test]
async fn who_is_told_that_a_value_was_set_finds_it() {
    let server = Server::start().await;
    for &(old, said) in any_value::OLD {
        for new in any_value::NEW {
            let note = format!("---\n{}---\nb", any_value::properties("k", old));
            server.put(&note);
            let body = format!("{{\"frontmatter\":{{\"k\":{new}}}}}");
            let body = serde_json::from_str(&body).unwrap();
            let (_, told) = server.send(Method::GET, "notes/n.md", &Value::Null).await;
            let is_told = told["frontmatter"]
                .get("k")
                .map(Value::to_string)
                .as_deref()
                == Some(new);
            let (status, _) = server.send(Method::PATCH, "notes/n.md", &body).await;
            let found = server.text("n.md");
            if !status.is_success() {
                assert!(any_value::may_be_refused((old, said)), "{old:?} to {new}");
                assert_eq!(found, note);
            } else if is_told {
                assert_eq!(any_value::lines(&found, "k"), format!("k:{old}"));
            } else if old.contains("!t ") && new.contains(r#""topic""#) && new.starts_with('[') {
                // The item comes back as it was told, without its tag, and so stays as it is written.
                let kept = old.trim_matches([' ', '[', ']']);
                assert!(any_value::lines(&found, "k").contains(kept), "{found}");
                let (_, told) = server.send(Method::GET, "notes/n.md", &Value::Null).await;
                assert_eq!(told["frontmatter"]["k"].to_string(), *new);
            } else {
                any_value::assert_is(&found, "k", (old, said), new);
            }
        }
        // Filing, by HTTP and by an agent.
        for is_agent in [false, true] {
            let note = format!("---\n{}---\nb", any_value::properties("state", old));
            server.put(&note);
            let is_done = if is_agent {
                server.ops().await.archive_note("n.md").is_ok()
            } else {
                let body = json!({ "paths": ["n.md"] });
                let (status, _) = server.send(Method::POST, "route/apply", &body).await;
                status.is_success()
            };
            if is_done {
                let found = server.text("Out/n.md");
                any_value::assert_is(&found, "state", (old, said), r#""filed""#);
            } else {
                assert!(any_value::may_be_refused((old, said)), "{old:?}");
                assert_eq!(server.text("n.md"), note);
            }
        }
    }
}

/// JSON cannot say all that a note says, and that must not cost its author anything.
#[tokio::test]
async fn who_sends_back_the_properties_that_they_read_changes_only_the_dates() {
    let server = Server::start().await;
    let old_time = "2020-01-01 10:00";
    let table = any_value::OLD.iter().map(|(old, _)| {
        let own = any_value::properties("k", old);
        let note = |time| format!("---\ncreated: x\nupdated: {time}\n{own}---\nb");
        (note(old_time), note("¤"))
    });
    let dated = DATED.iter().map(|note| (before(note), after(note, "¤")));
    let undated = UNDATED.iter().map(|note| (before(note), before(note)));
    let mut dice = Dice(0x6e7);
    let any = (0..300).map(|_| AnyNote::new(&mut dice, &[], ""));
    let any = any.map(|note| (note.text(), note.saved("¤")));
    let mut read = 0;
    for (note, saved) in table.chain(dated).chain(undated).chain(any) {
        server.put(&note);
        let (_, told) = server.send(Method::GET, "notes/n.md", &Value::Null).await;
        let told = match &told["frontmatter"] {
            Value::Null => json!({}),
            properties => properties.clone(),
        };
        read += usize::from(told != json!({}));
        let start = now();
        let body = json!({ "frontmatter": told });
        let (status, answer) = server.send(Method::PATCH, "notes/n.md", &body).await;
        assert!(status.is_success(), "{note:?}: {answer}");
        let found = server.text("n.md");
        let is_right = [start, now()]
            .iter()
            .any(|time| found == saved.replace('¤', time));
        assert!(is_right, "{note:?}\n{found:?}\n{body}");
    }
    assert!(read > 200, "{read}");
}

/// Otherwise 0 would be asked for by who sends it back, and it could not be told from who wants 0.
#[tokio::test]
async fn a_negative_zero_is_told_and_can_become_zero() {
    let server = Server::start().await;
    for (old, told, new) in [
        ("-0", "-0.0", "0"),
        ("-0", "-0.0", "0.0"),
        ("[1, -0, 0]", "[1,-0.0,0]", "[1,0,0]"),
        (
            "{a: {b: -0}, c: 0}",
            r#"{"a":{"b":-0.0},"c":0}"#,
            r#"{"a":{"b":0},"c":0}"#,
        ),
        ("'-0'", r#""-0""#, "0"),
        // The names have another order in the note than in the parser.
        (
            "{z: 7, 2: -0}",
            r#"{"2":-0.0,"z":7}"#,
            r#"{"2":0,"z":-0.0}"#,
        ),
        (
            "{z: 7, 2: -0}",
            r#"{"2":-0.0,"z":7}"#,
            r#"{"2":-0.0,"z":-0.0}"#,
        ),
        (
            "[{z: 7, 2: -0, 1.5: 0}]",
            r#"[{"1.5":0,"2":-0.0,"z":7}]"#,
            r#"[{"1.5":-0.0,"2":0,"z":7}]"#,
        ),
    ] {
        let note = format!("---\nk: {old}\n---\nb");
        server.put(&note);
        let (_, read) = server.send(Method::GET, "notes/n.md", &Value::Null).await;
        assert_eq!(read["frontmatter"]["k"].to_string(), told);
        let new: Value = serde_json::from_str(new).unwrap();
        let body = json!({ "frontmatter": { "k": new } });
        hash_in(server.send(Method::PATCH, "notes/n.md", &body).await);
        let (_, read) = server.send(Method::GET, "notes/n.md", &Value::Null).await;
        // A whole number is told as one, as it is for Obsidian.
        let whole = |text: &str| text.replace("0.0", "0");
        let new = new.to_string();
        let new: Vec<_> = new.split("-0.0").map(whole).collect();
        let new = new.join("-0.0");
        assert_eq!(read["frontmatter"]["k"].to_string(), new);
    }
}

/// The name of an entry can stand elsewhere in the note.
#[tokio::test]
async fn a_negative_zero_behind_an_alias_is_told_and_can_become_zero() {
    let server = Server::start().await;
    let note =
        |zero: &str| format!("---\nroot: &root 2\nk: {{*root : {zero}, z: 7}}\ncreated: x\n---\nb");
    server.put(&note("-0"));
    let read = async || {
        let (_, read) = server.send(Method::GET, "notes/n.md", &Value::Null).await;
        read["frontmatter"]["k"].to_string()
    };
    assert_eq!(read().await, r#"{"2":-0.0,"z":7}"#);

    let told = json!({ "frontmatter": { "k": { "2": -0.0, "z": 7 } } });
    hash_in(server.send(Method::PATCH, "notes/n.md", &told).await);
    let wanted = note("-0").replace("---\nb", "updated: ");
    assert!(server.text("n.md").starts_with(&wanted));

    let zero = json!({ "frontmatter": { "k": { "2": 0, "z": 7 } } });
    hash_in(server.send(Method::PATCH, "notes/n.md", &zero).await);
    assert_eq!(read().await, r#"{"2":0,"z":7}"#);
    let found = server.text("n.md");
    assert!(!found.contains("-0,"), "{found}");
    assert!(found.contains("root: &root 2\n"), "{found}");
}

/// One odd value does not hide the others, and what is told of it can come back.
#[tokio::test]
async fn a_value_with_a_tag_of_yaml_is_told() {
    let server = Server::start().await;
    let note = "---\nk: !t x\nl: [!t y, 'z']\nm: 1\ncreated: x\n---\nb";
    server.put(note);
    let (_, read) = server.send(Method::GET, "notes/n.md", &Value::Null).await;
    let told = &read["frontmatter"];
    assert_eq!(
        (&told["m"], &told["l"][1]),
        (&json!(1), &json!("z")),
        "{read}"
    );
    let body = json!({ "frontmatter": told });
    hash_in(server.send(Method::PATCH, "notes/n.md", &body).await);
    let found = server.text("n.md");
    let wanted = note.replace("---\nb", "updated: ");
    assert!(found.starts_with(&wanted), "{found}");

    let mut items = told["l"].as_array().unwrap().clone();
    items.push("new".into());
    let body = json!({ "frontmatter": { "l": items } });
    hash_in(server.send(Method::PATCH, "notes/n.md", &body).await);
    let found = server.text("n.md");
    assert!(found.contains("\nl: [!t y, 'z', new]\n"), "{found}");
}

#[tokio::test]
async fn who_changes_one_item_of_a_list_keeps_the_others() {
    let server = Server::start().await;
    let odd = "'q', 1.0, 0x10, .inf, {a: -0}, 2024-01-01";
    let note = format!("---\nk: [old, {odd}] # c\ncreated: x\n---\nb");
    server.put(&note);
    let (_, read) = server.send(Method::GET, "notes/n.md", &Value::Null).await;
    let mut items = read["frontmatter"]["k"].as_array().unwrap().clone();
    items.push("new".into());
    items.remove(0);
    let body = json!({ "frontmatter": { "k": items } });
    hash_in(server.send(Method::PATCH, "notes/n.md", &body).await);
    let found = server.text("n.md");
    let wanted = format!("---\nk: [{odd}, new] # c\ncreated: x\nupdated: ");
    assert!(found.starts_with(&wanted), "{found}");
}

#[tokio::test]
async fn whatever_a_template_has_the_new_note_has_it_too() {
    let server = Server::start().await;
    fs::create_dir_all(server.root.join(".notesmith/templates")).unwrap();
    let mut dice = Dice(0x7e47);
    for _ in 0..300 {
        let note = AnyNote::new(&mut dice, &[], "");
        let head = "---\nname: t\noutput_path: made.md\n---\n";
        let file = server.root.join(".notesmith/templates/t.md");
        fs::write(file, head.to_string() + &note.text()).unwrap();
        let before = now();
        let body = json!({ "prompts": {} });
        let answer = server.send(Method::POST, "templates/t/instantiate", &body);
        let (status, body) = answer.await;
        assert!(status.is_success(), "{body}");
        let found = server.text("made.md");
        let is_right = [before, now()].iter().any(|time| found == note.saved(time));
        assert!(is_right, "{:?}\n{found:?}", note.text());
        fs::remove_file(server.root.join("made.md")).unwrap();
    }
}

#[tokio::test]
async fn a_large_number_is_changed_and_a_new_note_can_be_read() {
    let server = Server::start().await;
    server.put("---\na: 9007199254740992\n---\nbody");
    let body = json!({ "frontmatter": { "a": 9007199254740993u64 } });
    hash_in(server.send(Method::PATCH, "notes/n.md", &body).await);
    let found = server.text("n.md");
    assert!(found.starts_with("---\na: 9007199254740993\n"), "{found}");

    let body = json!({ "title": "cr", "folder": "", "content": "a\rb", "frontmatter": { "k": 1 } });
    hash_in(server.send(Method::POST, "notes", &body).await);
    let read = server.send(Method::GET, "notes/cr.md", &Value::Null).await;
    assert_eq!(read.1["body"], "a\rb");
    assert_eq!(read.1["frontmatter"]["k"], 1);
    let body = json!({ "frontmatter": { "k": 2 } });
    hash_in(server.send(Method::PATCH, "notes/cr.md", &body).await);
}
