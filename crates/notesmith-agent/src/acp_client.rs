//! ACP client-side capability handlers: scoped filesystem and terminal proxies
//! for the break-glass local-I/O mode (ADR 0012, Decisions 7–8).
//!
//! When the embedded agent is granted local I/O (the opt-in break-glass
//! setting, off by default), Notesmith answers the agent's `fs/*` and
//! `terminal/*` requests itself rather than leaving them unadvertised. Every
//! path is **scoped to the vault directory** and writes/terminals are refused
//! in read-only sessions, so enabling local I/O never escapes the active vault
//! or defeats the read-only scope. A file is only replaced if the agent has read
//! all of it and nobody changed it since. The settings folders of Notesmith,
//! Obsidian and git are out of reach for `fs/*`, but not for the commands that
//! run in a terminal. When local I/O is off, every handler reports
//! "method not found" — defense in depth behind the unadvertised capabilities.
//!
//! Per ADR 0009 every handler is tolerant: malformed params yield a JSON-RPC
//! error response, never a panic.

use std::collections::HashMap;
use std::io::{self, ErrorKind, Read};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use agent_client_protocol::Error;
use agent_client_protocol::schema::{
    CreateTerminalRequest, CreateTerminalResponse, KillTerminalRequest, KillTerminalResponse,
    ReadTextFileRequest, ReadTextFileResponse, ReleaseTerminalRequest, ReleaseTerminalResponse,
    TerminalExitStatus, TerminalId, TerminalOutputRequest, TerminalOutputResponse,
    WaitForTerminalExitRequest, WriteTextFileRequest, WriteTextFileResponse,
};
use notesmith_core::is_reserved_folder;
use notesmith_vault::change_file;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{Mutex, Notify};
use tokio::task::JoinHandle;

/// JSON-RPC error code: the method does not exist / is not available.
const METHOD_NOT_FOUND: i32 = -32601;
/// JSON-RPC error code: invalid method parameter(s).
const INVALID_PARAMS: i32 = -32602;
/// JSON-RPC error code: internal error.
const INTERNAL_ERROR: i32 = -32603;

/// Default cap on retained terminal output (1 MiB) when the agent does not set
/// `outputByteLimit`.
const DEFAULT_OUTPUT_LIMIT: usize = 1024 * 1024;

/// How long the exit of a command is held back for output that is still on its
/// way. Normally the pipes end with the command and none of this is used up. It
/// only runs out when a process the command left in the background keeps them
/// open.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

fn method_not_found(method: &str) -> Error {
    Error::new(METHOD_NOT_FOUND, format!("method not available: {method}"))
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(INVALID_PARAMS, message)
}

fn internal(message: impl Into<String>) -> Error {
    Error::new(INTERNAL_ERROR, message)
}

/// Handles inbound filesystem/terminal requests an agent makes back to the
/// client, scoped to the vault directory. Shared (behind an `Arc`) across the
/// connection's typed request handlers.
pub(crate) struct LocalIoHandler {
    local_io: bool,
    read_only: bool,
    cwd: PathBuf,
    terminals: Mutex<HashMap<String, Terminal>>,
    next_terminal: AtomicU64,
    /// The files that the agent has read or written in this session.
    known: std::sync::Mutex<HashMap<PathBuf, KnownFile>>,
    /// [`OUTPUT_GRACE`], except in tests.
    output_grace: Duration,
}

impl LocalIoHandler {
    /// Build a handler for a session rooted at `cwd` (the active vault's
    /// absolute directory). `local_io` enables the `fs/*` and `terminal/*`
    /// proxies; `read_only` refuses writes and terminals.
    pub(crate) fn new(local_io: bool, read_only: bool, cwd: PathBuf) -> Self {
        Self {
            local_io,
            read_only,
            cwd,
            terminals: Mutex::new(HashMap::new()),
            next_terminal: AtomicU64::new(1),
            known: std::sync::Mutex::default(),
            output_grace: OUTPUT_GRACE,
        }
    }

    /// Guard: local I/O must be enabled or the method is reported as not found.
    fn require_local_io(&self, method: &str) -> Result<(), Error> {
        if self.local_io {
            Ok(())
        } else {
            Err(method_not_found(method))
        }
    }

    /// Guard: the session must be read-write or the action is refused.
    fn require_writable(&self, what: &str) -> Result<(), Error> {
        if self.read_only {
            Err(internal(format!("session is read-only: {what} refused")))
        } else {
            Ok(())
        }
    }

    pub(crate) fn fs_read(&self, req: &ReadTextFileRequest) -> Result<ReadTextFileResponse, Error> {
        self.require_local_io("fs/read_text_file")?;
        let path = self.resolve_within_vault(&req.path)?;
        let content = self.read_resolved(&path)?;
        self.learn(path, &content, req.line, req.limit);
        let sliced = slice_lines(&content, req.line, req.limit);
        Ok(ReadTextFileResponse::new(sliced))
    }

    /// The content of the file at a path that [`Self::resolve_within_vault`] returned.
    fn read_resolved(&self, path: &Path) -> Result<String, Error> {
        let failed = |error| internal(format!("read failed: {error}"));
        let mut file = std::fs::File::open(path).map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                // Now the agent knows that it is gone, and may create a new one.
                self.known_files().remove(path);
            }
            failed(error)
        })?;
        // A folder can have become a link since the path was resolved.
        self.check_opened(&file, path)?;
        let mut content = String::new();
        file.read_to_string(&mut content).map_err(failed)?;
        Ok(content)
    }

    pub(crate) fn fs_write(
        &self,
        req: &WriteTextFileRequest,
    ) -> Result<WriteTextFileResponse, Error> {
        self.require_local_io("fs/write_text_file")?;
        self.require_writable("fs/write_text_file")?;
        let failed = |error| internal(format!("write failed: {error}"));
        let path = self.resolve_within_vault(&req.path)?;
        // The whole file is replaced, so the agent must know all that it takes away.
        let known = self
            .known_files()
            .get(&path)
            .map(|known| (known.hash, known.is_whole()));
        // Asked again under the lock, as a folder can become a link while the write waits for
        // it. What is left is the moment between this look and the rename right after it. Before
        // the lock, the new text can also be for a moment in a file of its own where the link
        // leads, and the folders for a new file can be made there.
        let moved = std::cell::Cell::new(None);
        let changed = change_file(&path, req.content.as_bytes(), |existing| {
            let real = real_path(&path).map_err(unresolved);
            if let Err(error) = real.and_then(|real| self.check_real(&real)) {
                moved.set(Some(error));
                return false;
            }
            match (existing, known) {
                (Some(existing), Some((hash, true))) => blake3::hash(existing) == hash,
                (None, None) => true,
                _ => false,
            }
        })
        .map_err(failed)?;
        if let Some(error) = moved.take() {
            return Err(error);
        }
        if !changed {
            return Err(internal(match known {
                None => {
                    "write refused: the file exists, and this session has not read it. Read it first"
                }
                Some((_, false)) => {
                    "write refused: this session has read only a part of the file. Read all of it first"
                }
                Some((_, true)) => {
                    "write refused: the file was changed, moved or deleted since this session read it. Read it again, and then make the change in the new text"
                }
            }));
        }
        // Where the case of letters does not matter, a new file can have another path now.
        let path = real_path(&path).unwrap_or(path);
        self.learn(path, &req.content, None, None);
        Ok(WriteTextFileResponse::new())
    }

    fn known_files(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, KnownFile>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The agent gets these lines of a file with this content.
    fn learn(&self, path: PathBuf, content: &str, line: Option<u32>, limit: Option<u32>) {
        let mut file = KnownFile::new(content);
        let mut files = self.known_files();
        if let Some(before) = files.remove(&path)
            && before.hash == file.hash
        {
            file = before;
        }
        let count = file.lines.len();
        file.lines[line_range(count, line, limit)].fill(true);
        files.insert(path, file);
    }

    pub(crate) async fn terminal_create(
        &self,
        req: &CreateTerminalRequest,
    ) -> Result<CreateTerminalResponse, Error> {
        self.require_local_io("terminal/create")?;
        self.require_writable("terminal/create")?;

        let cwd = match &req.cwd {
            Some(raw) => self.resolve_within_vault(raw)?,
            None => self.cwd.clone(),
        };
        let limit = req
            .output_byte_limit
            .map(|n| n as usize)
            .unwrap_or(DEFAULT_OUTPUT_LIMIT);

        let mut builder = Command::new(&req.command);
        builder
            .args(&req.args)
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for entry in &req.env {
            builder.env(&entry.name, &entry.value);
        }

        let mut child = builder
            .spawn()
            .map_err(|error| internal(format!("could not start command: {error}")))?;

        let output = Arc::new(Mutex::new(OutputBuffer::new(limit)));
        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            readers.push(spawn_reader(stdout, output.clone()));
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(spawn_reader(stderr, output.clone()));
        }

        let exit = Arc::new(Mutex::new(None::<ExitInfo>));
        let done = Arc::new(Notify::new());
        let child = Arc::new(Mutex::new(child));
        spawn_supervisor(
            child.clone(),
            readers,
            self.output_grace,
            exit.clone(),
            done.clone(),
        );

        let terminal_id = format!(
            "term-{}",
            self.next_terminal.fetch_add(1, Ordering::Relaxed)
        );
        self.terminals.lock().await.insert(
            terminal_id.clone(),
            Terminal {
                child,
                output,
                exit,
                done,
            },
        );
        Ok(CreateTerminalResponse::new(TerminalId::new(terminal_id)))
    }

    pub(crate) async fn terminal_output(
        &self,
        req: &TerminalOutputRequest,
    ) -> Result<TerminalOutputResponse, Error> {
        self.require_local_io("terminal/output")?;
        let terminals = self.terminals.lock().await;
        let terminal = terminals
            .get(req.terminal_id.0.as_ref())
            .ok_or_else(|| invalid("unknown terminalId"))?;
        // The exit first: once it is there, the output is complete. The other way
        // round, the rest of the output could arrive in between.
        let exit = terminal.exit.lock().await.clone();
        let (output, truncated) = terminal.output.lock().await.snapshot();
        let mut response = TerminalOutputResponse::new(output, truncated);
        if let Some(exit) = exit {
            response = response.exit_status(exit.to_exit_status());
        }
        Ok(response)
    }

    pub(crate) async fn terminal_kill(
        &self,
        req: &KillTerminalRequest,
    ) -> Result<KillTerminalResponse, Error> {
        self.require_local_io("terminal/kill")?;
        let terminals = self.terminals.lock().await;
        let terminal = terminals
            .get(req.terminal_id.0.as_ref())
            .ok_or_else(|| invalid("unknown terminalId"))?;
        let _ = terminal.child.lock().await.start_kill();
        Ok(KillTerminalResponse::new())
    }

    pub(crate) async fn terminal_release(
        &self,
        req: &ReleaseTerminalRequest,
    ) -> Result<ReleaseTerminalResponse, Error> {
        self.require_local_io("terminal/release")?;
        if let Some(terminal) = self
            .terminals
            .lock()
            .await
            .remove(req.terminal_id.0.as_ref())
        {
            let _ = terminal.child.lock().await.start_kill();
        }
        Ok(ReleaseTerminalResponse::new())
    }

    /// Resolve the shared exit/wake handles for a `terminal/wait_for_exit`
    /// request. The actual wait runs off the dispatch loop (the caller spawns a
    /// task that calls [`await_exit`] on these handles) so a long-running
    /// command never blocks the connection.
    pub(crate) async fn terminal_wait_handles(
        &self,
        req: &WaitForTerminalExitRequest,
    ) -> Result<(Arc<Mutex<Option<ExitInfo>>>, Arc<Notify>), Error> {
        self.require_local_io("terminal/wait_for_exit")?;
        let terminals = self.terminals.lock().await;
        let terminal = terminals
            .get(req.terminal_id.0.as_ref())
            .ok_or_else(|| invalid("unknown terminalId"))?;
        Ok((terminal.exit.clone(), terminal.done.clone()))
    }

    /// Resolve `raw` (absolute or relative to the vault) and guarantee it stays
    /// within the vault directory; symlink-free lexical normalization defends
    /// against `..` traversal even for paths that do not yet exist.
    ///
    /// The answer has no links in it, see [`real_path`]. Links may lead out of the
    /// vault, but neither they nor the path itself into a settings folder, as far as
    /// [`Self::check_real`] can tell.
    fn resolve_within_vault(&self, raw: &Path) -> Result<PathBuf, Error> {
        let joined = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            self.cwd.join(raw)
        };
        let normalized = normalize_lexical(&joined);
        let Ok(inside) = normalized.strip_prefix(&self.cwd) else {
            return Err(invalid("path escapes the vault directory"));
        };
        if has_settings_folder(inside) {
            return Err(in_settings_folder());
        }
        let real = real_path(&normalized).map_err(unresolved)?;
        self.check_real(&real)?;
        Ok(real)
    }

    /// Guard: a path without links does not lead to a settings folder.
    fn check_real(&self, real: &Path) -> Result<(), Error> {
        let root = real_path(&self.cwd).map_err(unresolved)?;
        // The vault itself may be in such a folder.
        let inside = real.strip_prefix(&root).unwrap_or(real);
        if has_settings_folder(inside) || self.is_in_linked_settings(real) {
            return Err(in_settings_folder());
        }
        match std::fs::metadata(real) {
            Ok(metadata) => self.check_other_names(&metadata),
            // There is no file yet, or reading it tells the error.
            Err(_) => Ok(()),
        }
    }

    /// [`Self::check_real`] for a file that was opened at `path`, whatever is there now.
    fn check_opened(&self, file: &std::fs::File, path: &Path) -> Result<(), Error> {
        let opened = file.metadata().map_err(unresolved)?;
        self.check_other_names(&opened)?;
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;

            let link = format!("/proc/self/fd/{}", file.as_raw_fd());
            if let Ok(real) = std::fs::read_link(link) {
                return self.check_real(&real);
            }
        }
        // The path must still lead to this file. A folder that is a link only for the moment of
        // the opening is not noticed here.
        let real = real_path(path).map_err(unresolved)?;
        self.check_real(&real)?;
        let now = std::fs::metadata(&real).map_err(unresolved)?;
        if is_same_file(&opened, &now) {
            Ok(())
        } else {
            Err(internal("the file was replaced meanwhile. Read it again"))
        }
    }

    /// Guard: the file is not also one of a settings folder, by a hard link.
    ///
    /// Most files have one name, and nothing is looked up for them. For the others this looks
    /// at the first levels of the settings folders right in the vault, where the settings,
    /// hooks and plugins are, but not at the data right in `.git`.
    #[cfg(unix)]
    fn check_other_names(&self, metadata: &std::fs::Metadata) -> Result<(), Error> {
        use std::fs::Metadata;
        use std::os::unix::fs::MetadataExt;

        const DEPTH: usize = 3;
        const DATA_OF_GIT: [&str; 4] = ["objects", "refs", "logs", "lfs"];

        /// Whether the file is at the path or below it. What was removed meanwhile does not
        /// count, but what cannot be looked at is an error.
        fn has(path: &Path, depth: usize, skip: &[&str], file: &Metadata) -> io::Result<bool> {
            let found = || {
                let metadata = std::fs::symlink_metadata(path)?;
                if !metadata.is_dir() {
                    return Ok(is_same_file(&metadata, file));
                }
                if depth == 0 {
                    return Ok(false);
                }
                for entry in std::fs::read_dir(path)? {
                    let entry = entry?;
                    if !skip.iter().any(|name| entry.file_name() == *name)
                        && has(&entry.path(), depth - 1, &[], file)?
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
            found().or_else(|error: io::Error| match error.kind() {
                ErrorKind::NotFound => Ok(false),
                _ => Err(error),
            })
        }

        if metadata.is_dir() || metadata.nlink() < 2 {
            return Ok(());
        }
        let unknown = |error| {
            internal(format!(
                "the file has several names, and whether one of them is in a settings folder \
                 cannot be seen: {error}"
            ))
        };
        for (name, folder) in self.settings_folders().map_err(unknown)? {
            let folder = match folder {
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                folder => folder.map_err(unknown)?,
            };
            let is_git = name.eq_ignore_ascii_case(".git");
            let skip: &[&str] = if is_git { &DATA_OF_GIT } else { &[] };
            if has(&folder, DEPTH, skip, metadata).map_err(unknown)? {
                return Err(in_settings_folder());
            }
        }
        Ok(())
    }

    #[cfg(not(unix))]
    fn check_other_names(&self, _: &std::fs::Metadata) -> Result<(), Error> {
        Ok(())
    }

    /// Whether `real` is in a settings folder that is a link to a folder with another name.
    /// Only for those right in the vault: to find the others, each access would have to go
    /// through all folders.
    fn is_in_linked_settings(&self, real: &Path) -> bool {
        let mut folders = self.settings_folders().into_iter().flatten();
        folders.any(|(_, folder)| folder.is_ok_and(|folder| real.starts_with(folder)))
    }

    /// The settings folders right in the vault: the name, and the path without links.
    fn settings_folders(&self) -> io::Result<Vec<(String, io::Result<PathBuf>)>> {
        let mut folders = Vec::new();
        for entry in std::fs::read_dir(&self.cwd)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_reserved_folder(&name) {
                folders.push((name, entry.path().canonicalize()));
            }
        }
        Ok(folders)
    }
}

fn unresolved(error: std::io::Error) -> Error {
    internal(format!("cannot resolve the path: {error}"))
}

fn in_settings_folder() -> Error {
    invalid("agents have no access to the settings folders of Notesmith, Obsidian and git")
}

#[cfg(unix)]
fn is_same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
fn is_same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    (a.len(), a.modified().ok()) == (b.len(), b.modified().ok())
}

/// Whether the path leads into a folder of Notesmith, Obsidian or git, at any depth.
fn has_settings_folder(path: &Path) -> bool {
    path.components()
        .any(|component| is_reserved_folder(&component.as_os_str().to_string_lossy()))
}

/// Await a terminal's exit on its shared handles, off the connection's dispatch
/// loop. Polls with a short timeout fallback so a `notify_waiters` that fires
/// before this task starts waiting is never lost.
pub(crate) async fn await_exit(exit: Arc<Mutex<Option<ExitInfo>>>, done: Arc<Notify>) -> ExitInfo {
    loop {
        if let Some(exit) = exit.lock().await.clone() {
            return exit;
        }
        tokio::select! {
            _ = done.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(25)) => {}
        }
    }
}

/// A live terminal: its child process plus shared output/exit state.
struct Terminal {
    child: Arc<Mutex<tokio::process::Child>>,
    output: Arc<Mutex<OutputBuffer>>,
    exit: Arc<Mutex<Option<ExitInfo>>>,
    done: Arc<Notify>,
}

/// Captured terminal output with a byte cap; oldest bytes are dropped first.
struct OutputBuffer {
    bytes: Vec<u8>,
    limit: usize,
    truncated: bool,
}

impl OutputBuffer {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit: limit.max(1),
            truncated: false,
        }
    }

    fn push(&mut self, data: &[u8]) {
        self.bytes.extend_from_slice(data);
        if self.bytes.len() > self.limit {
            let drop = self.bytes.len() - self.limit;
            self.bytes.drain(..drop);
            self.truncated = true;
        }
    }

    fn snapshot(&self) -> (String, bool) {
        (
            String::from_utf8_lossy(&self.bytes).into_owned(),
            self.truncated,
        )
    }
}

/// A process exit outcome in ACP's `{ exitCode, signal }` shape.
#[derive(Clone)]
pub(crate) struct ExitInfo {
    code: Option<i32>,
    signal: Option<String>,
}

impl ExitInfo {
    fn from_status(status: std::process::ExitStatus) -> Self {
        #[cfg(unix)]
        let signal = {
            use std::os::unix::process::ExitStatusExt;
            status.signal().map(|s| s.to_string())
        };
        #[cfg(not(unix))]
        let signal = None;
        Self {
            code: status.code(),
            signal,
        }
    }

    pub(crate) fn to_exit_status(&self) -> TerminalExitStatus {
        TerminalExitStatus::new()
            .exit_code(self.code.map(|code| code as u32))
            .signal(self.signal.clone())
    }
}

/// Drain a child pipe into the shared output buffer until EOF.
fn spawn_reader<R>(mut reader: R, output: Arc<Mutex<OutputBuffer>>) -> JoinHandle<()>
where
    R: AsyncReadExt + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => output.lock().await.push(&buf[..n]),
            }
        }
    })
}

/// Poll the child for exit (without holding the lock across an await), wait for
/// the `readers` to take in what it wrote, record its status, and wake any
/// `terminal/wait_for_exit` waiters. An agent reads the output once when it is
/// told of the exit, so output that came later would be lost to it.
fn spawn_supervisor(
    child: Arc<Mutex<tokio::process::Child>>,
    readers: Vec<JoinHandle<()>>,
    output_grace: Duration,
    exit: Arc<Mutex<Option<ExitInfo>>>,
    done: Arc<Notify>,
) {
    tokio::spawn(async move {
        loop {
            let status = child.lock().await.try_wait();
            match status {
                Ok(Some(status)) => {
                    let captured = async {
                        for reader in readers {
                            let _ = reader.await;
                        }
                    };
                    let _ = tokio::time::timeout(output_grace, captured).await;
                    *exit.lock().await = Some(ExitInfo::from_status(status));
                    done.notify_waiters();
                    break;
                }
                Ok(None) => tokio::time::sleep(Duration::from_millis(50)).await,
                Err(_) => {
                    done.notify_waiters();
                    break;
                }
            }
        }
    });
}

/// Lexically normalize a path (resolve `.`/`..` without touching the
/// filesystem) so traversal stays inside the vault even for paths that do not
/// yet exist.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The path without links, also for a file that is not there yet. Two spellings of a name that
/// lead to one file get the same path, where the case of letters does not matter.
fn real_path(path: &Path) -> std::io::Result<PathBuf> {
    match path.canonicalize() {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        result => return result,
    }
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => Ok(real_path(folder)?.join(name)),
        _ => Ok(path.to_path_buf()),
    }
}

/// What the agent knows of a file: which content it was, and which lines of it it has got.
struct KnownFile {
    hash: blake3::Hash,
    lines: Vec<bool>,
}

impl KnownFile {
    fn new(content: &str) -> Self {
        Self {
            hash: blake3::hash(content.as_bytes()),
            lines: vec![false; content.split_inclusive('\n').count()],
        }
    }

    fn is_whole(&self) -> bool {
        self.lines.iter().all(|known| *known)
    }
}

/// The lines that are asked for, of a file with so many of them.
fn line_range(count: usize, line: Option<u32>, limit: Option<u32>) -> Range<usize> {
    let start = (line.unwrap_or(1).max(1) as usize - 1).min(count);
    let end = limit.map_or(count, |limit| start.saturating_add(limit as usize));
    start..end.min(count)
}

/// Return at most `limit` lines starting at 1-based `line` from `content`, with their ends as
/// they are in the file: an agent that has got all parts can write back the same text.
fn slice_lines(content: &str, line: Option<u32>, limit: Option<u32>) -> String {
    if line.is_none() && limit.is_none() {
        return content.to_string();
    }
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    lines[line_range(lines.len(), line, limit)].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn read_req(json: Value) -> ReadTextFileRequest {
        serde_json::from_value(json).expect("valid read request")
    }
    fn write_req(json: Value) -> WriteTextFileRequest {
        serde_json::from_value(json).expect("valid write request")
    }

    #[test]
    fn fs_read_returns_file_contents_within_vault() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("note.md"), "# Title\nbody\n").unwrap();
        let handler = LocalIoHandler::new(true, true, dir.path().to_path_buf());

        let response = handler
            .fs_read(&read_req(json!({ "sessionId": "s", "path": "note.md" })))
            .expect("read ok");
        assert_eq!(response.content, "# Title\nbody\n");
    }

    #[test]
    fn fs_read_honors_line_and_limit() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("n.md"), "a\nb\nc\nd\n").unwrap();
        let handler = LocalIoHandler::new(true, true, dir.path().to_path_buf());

        let response = handler
            .fs_read(&read_req(
                json!({ "sessionId": "s", "path": "n.md", "line": 2, "limit": 2 }),
            ))
            .expect("read ok");
        assert_eq!(response.content, "b\nc\n");
    }

    #[test]
    fn fs_read_rejects_paths_outside_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let handler = LocalIoHandler::new(true, true, dir.path().to_path_buf());

        let error = handler
            .fs_read(&read_req(
                json!({ "sessionId": "s", "path": "../escape.md" }),
            ))
            .expect_err("escape rejected");
        assert_eq!(error.code, INVALID_PARAMS.into());
        assert!(error.message.contains("escapes the vault"));
    }

    #[test]
    fn fs_read_reports_method_not_found_when_local_io_off() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("n.md"), "x").unwrap();
        let handler = LocalIoHandler::new(false, false, dir.path().to_path_buf());

        let error = handler
            .fs_read(&read_req(json!({ "sessionId": "s", "path": "n.md" })))
            .expect_err("disabled");
        assert_eq!(error.code, METHOD_NOT_FOUND.into());
    }

    #[test]
    fn fs_write_is_refused_in_read_only_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let handler = LocalIoHandler::new(true, true, dir.path().to_path_buf());

        let error = handler
            .fs_write(&write_req(
                json!({ "sessionId": "s", "path": "n.md", "content": "x" }),
            ))
            .expect_err("read-only refuses writes");
        assert_eq!(error.code, INTERNAL_ERROR.into());
        assert!(!dir.path().join("n.md").exists());
    }

    #[test]
    fn fs_write_persists_within_a_read_write_vault() {
        let dir = tempfile::tempdir().unwrap();
        let handler = LocalIoHandler::new(true, false, dir.path().to_path_buf());

        handler
            .fs_write(&write_req(
                json!({ "sessionId": "s", "path": "sub/n.md", "content": "hello" }),
            ))
            .expect("write ok");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("sub/n.md")).unwrap(),
            "hello"
        );
    }

    #[cfg(unix)]
    #[test]
    fn fs_write_replaces_the_file_and_keeps_what_belongs_to_it() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let handler = LocalIoHandler::new(true, false, dir.path().to_path_buf());
        let write = |path: &str, content: &str| {
            if dir.path().join(path).exists() {
                let json = json!({ "sessionId": "s", "path": path });
                handler.fs_read(&read_req(json)).expect("read ok");
            }
            let json = json!({ "sessionId": "s", "path": path, "content": content });
            handler.fs_write(&write_req(json)).expect("write ok");
        };
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;

        let script = dir.path().join("run.sh");
        std::fs::write(&script, "old").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o750)).unwrap();
        // Another name of the same file shows whether the file itself was changed.
        let same_file = elsewhere.path().join("same");
        std::fs::hard_link(&script, &same_file).unwrap();
        write("run.sh", "new");
        assert_eq!((read(&script).as_str(), mode(&script)), ("new", 0o750));
        assert_eq!(read(&same_file), "old", "not written in place");

        let link = dir.path().join("link.sh");
        std::os::unix::fs::symlink("run.sh", &link).unwrap();
        write("link.sh", "through the link");
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(read(&script), "through the link");

        write("new.md", "text");
        let usual = elsewhere.path().join("usual");
        std::fs::write(&usual, "").unwrap();
        assert_eq!(mode(&dir.path().join("new.md")), mode(&usual));
        let files = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(files, 3, "nothing else left");
    }

    /// Its folder would allow a replacement.
    #[test]
    fn fs_write_does_not_replace_a_file_that_is_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let handler = LocalIoHandler::new(true, false, dir.path().to_path_buf());
        let note = dir.path().join("n.md");
        std::fs::write(&note, "old").unwrap();
        let mut permissions = std::fs::metadata(&note).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&note, permissions).unwrap();
        let is_root = std::fs::OpenOptions::new().write(true).open(&note).is_ok();

        let json = json!({ "sessionId": "s", "path": "n.md" });
        handler.fs_read(&read_req(json)).expect("read ok");
        let json = json!({ "sessionId": "s", "path": "n.md", "content": "new" });
        let result = handler.fs_write(&write_req(json));
        if !is_root {
            result.expect_err("read-only");
            assert_eq!(std::fs::read_to_string(&note).unwrap(), "old");
        }
    }

    /// A session with local files in a vault, and what it does there.
    struct Files {
        dir: tempfile::TempDir,
        handler: LocalIoHandler,
    }

    impl Files {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let handler = LocalIoHandler::new(true, false, root);
            Self { dir, handler }
        }

        /// Not by the agent.
        fn save(&self, path: &str, content: &str) {
            std::fs::write(self.dir.path().join(path), content).unwrap();
        }

        fn saved(&self, path: &str) -> String {
            std::fs::read_to_string(self.dir.path().join(path)).unwrap()
        }

        fn read(&self, path: &str) -> Result<String, Error> {
            self.read_lines(path, None, None)
        }

        fn read_lines(
            &self,
            path: &str,
            line: Option<u32>,
            limit: Option<u32>,
        ) -> Result<String, Error> {
            let json = json!({ "sessionId": "s", "path": path, "line": line, "limit": limit });
            let response = self.handler.fs_read(&read_req(json));
            response.map(|response| response.content)
        }

        fn write(&self, path: &str, content: &str) -> Result<(), Error> {
            let json = json!({ "sessionId": "s", "path": path, "content": content });
            self.handler.fs_write(&write_req(json)).map(drop)
        }

        /// The write is refused with this reason, and leaves the file alone.
        fn refuses(&self, path: &str, reason: &str) {
            let before = std::fs::read(self.dir.path().join(path)).ok();
            let error = self.write(path, "of the agent").expect_err("refused");
            assert!(error.message.contains(reason), "{}", error.message);
            let after = std::fs::read(self.dir.path().join(path)).ok();
            assert_eq!(before, after);
        }
    }

    #[test]
    fn fs_write_does_not_undo_what_others_saved() {
        let files = Files::new();
        files.save("n.md", "old");
        files.refuses("n.md", "has not read it");
        assert_eq!(files.read("n.md").unwrap(), "old");
        files.save("n.md", "of the user");
        files.refuses("n.md", "Read it again");
        files.refuses("n.md", "Read it again");
        files.read("n.md").unwrap();
        files.write("n.md", "first").unwrap();
        // Its own text is known, also that of a new file.
        files.write("n.md", "second").unwrap();
        files.write("sub/new.md", "first").unwrap();
        files.write("sub/new.md", "second").unwrap();
        assert_eq!(files.saved("n.md"), "second");
        assert_eq!(files.saved("sub/new.md"), "second");
        files.save("n.md", "of the user");
        files.refuses("n.md", "Read it again");
        // Another session has read nothing.
        let other = LocalIoHandler::new(true, false, files.handler.cwd.clone());
        let json = json!({ "sessionId": "s", "path": "sub/new.md", "content": "x" });
        other.fs_write(&write_req(json)).expect_err("never read");
    }

    #[test]
    fn a_file_that_was_read_in_part_is_not_replaced() {
        let files = Files::new();
        files.save("n.md", "1\n2\n3\n4\n");
        assert_eq!(files.read_lines("n.md", None, Some(2)).unwrap(), "1\n2\n");
        files.refuses("n.md", "only a part");
        assert_eq!(files.read_lines("n.md", Some(4), None).unwrap(), "4\n");
        files.refuses("n.md", "only a part");
        assert_eq!(files.read_lines("n.md", Some(9), Some(9)).unwrap(), "");
        files.refuses("n.md", "only a part");
        assert_eq!(
            files.read_lines("n.md", Some(2), Some(2)).unwrap(),
            "2\n3\n"
        );
        files.write("n.md", "1\n2\n").unwrap();

        // Parts of two different texts are not the whole of one.
        files.save("n.md", "1\n2\n");
        files.read_lines("n.md", Some(1), Some(1)).unwrap();
        files.save("n.md", "one\n2\n");
        files.read_lines("n.md", Some(2), Some(1)).unwrap();
        files.refuses("n.md", "only a part");
        // A part of a text that is known as a whole changes nothing.
        files.read("n.md").unwrap();
        files.read_lines("n.md", Some(2), Some(1)).unwrap();
        files.write("n.md", "new").unwrap();
    }

    /// An agent puts the parts together, adds something, and writes the file.
    #[test]
    fn parts_of_a_file_are_the_text_as_it_is() {
        let files = Files::new();
        for text in [
            "# Title\n",
            "# Title",
            "a\r\nb\r\n",
            "a\r\nb",
            "\n\na\n\n",
            "a\rb\n",
            "",
        ] {
            files.save("n.md", text);
            assert_eq!(files.read_lines("n.md", None, Some(2000)).unwrap(), text);
            let parts: String = (1..6)
                .map(|line| files.read_lines("n.md", Some(line), Some(1)).unwrap())
                .collect();
            assert_eq!(parts, text);
            files.write("n.md", &format!("{parts}more")).unwrap();
            assert_eq!(files.saved("n.md"), format!("{text}more"));
        }
    }

    #[test]
    fn a_note_that_was_moved_is_not_written_at_either_place() {
        let files = Files::new();
        let move_note = |from: &str, to: &str| {
            std::fs::rename(files.dir.path().join(from), files.dir.path().join(to)).unwrap();
        };
        files.save("old.md", "text");
        files.read("old.md").unwrap();
        move_note("old.md", "new.md");
        files.refuses("old.md", "moved or deleted");
        files.refuses("new.md", "has not read it");
        files.read("new.md").unwrap();
        files.write("new.md", "changed").unwrap();
        // When the agent has seen that it is gone, it may create another one.
        files.read("old.md").expect_err("gone");
        files.write("old.md", "another").unwrap();
        // Another note at a known path is not the known one.
        files.save("third.md", "of the user");
        move_note("third.md", "old.md");
        files.refuses("old.md", "Read it again");
    }

    #[test]
    fn other_spellings_of_a_path_are_the_same_file() {
        let files = Files::new();
        files.save("Note.md", "text");
        files.read("x/../Note.md").unwrap();
        let absolute = files.handler.cwd.join("Note.md");
        files.write(absolute.to_str().unwrap(), "changed").unwrap();
        // One file or two, that depends on the system. What was not read is not replaced.
        if files.dir.path().join("note.md").exists() {
            files.write("note.md", "again").unwrap();
            assert_eq!(files.saved("Note.md"), "again");
        } else {
            files.save("note.md", "another");
            files.refuses("note.md", "has not read it");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_known_by_the_file_that_it_leads_to() {
        let files = Files::new();
        let link = files.dir.path().join("link.md");
        files.save("a.md", "a");
        files.save("b.md", "b");
        std::os::unix::fs::symlink("a.md", &link).unwrap();
        files.read("link.md").unwrap();
        files.write("a.md", "changed").unwrap();
        files.write("link.md", "again").unwrap();
        assert_eq!(files.saved("a.md"), "again");
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("b.md", &link).unwrap();
        files.refuses("link.md", "has not read it");
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("gone.md", &link).unwrap();
        files.write("link.md", "x").expect_err("leads nowhere");
        assert!(!files.dir.path().join("gone.md").exists());
    }

    impl Files {
        fn is_out_of_reach(&self, path: &str) {
            let file = self.dir.path().join(path);
            let before = std::fs::read(&file).ok();
            for result in [self.read(path).map(drop), self.write(path, "of the agent")] {
                let error = result.expect_err(path);
                assert!(
                    error.message.contains("settings folders"),
                    "{path}: {error}"
                );
            }
            assert_eq!(before, std::fs::read(&file).ok(), "{path}");
        }
    }

    #[test]
    fn settings_folders_are_out_of_reach() {
        let files = Files::new();
        for folder in [".notesmith", ".obsidian", ".git", "sub/.git/hooks", "notes"] {
            std::fs::create_dir_all(files.dir.path().join(folder)).unwrap();
        }
        files.save(".git/config", "of git");
        files.save("sub/.git/hooks/there", "of git");
        // The daemon saves these without the lock that notes have.
        files.save(".notesmith/sidebar.yaml", "of the user");
        files.save(".notesmith/vault.toml", "of the user");
        let absolute = files.handler.cwd.join(".git/config");
        for path in [
            ".git",
            ".git/config",
            ".git/new",
            ".git/new/new",
            ".notesmith/config.toml",
            ".notesmith/sidebar.yaml",
            ".notesmith/vault.toml",
            ".obsidian/app.json",
            "sub/.git/hooks/there",
            "sub/.git/hooks/new",
            // A folder that is not there yet, and a file with such a name.
            "notes/.git",
            "notes/.obsidian/app.json",
            "./notes/../.git/config",
            "notes/new/../../.git/config",
            ".GIT/config",
            ".Notesmith/config.toml",
            ".OBSIDIAN/app.json",
            ".git./config",
            ".g\u{200c}it/config",
            absolute.to_str().unwrap(),
        ] {
            files.is_out_of_reach(path);
        }
        for path in [
            ".gitignore",
            ".github/a.yml",
            "git/a",
            "notes/.git.md",
            ".git/../a",
        ] {
            files.write(path, "text").expect(path);
            assert_eq!(files.read(path).expect(path), "text");
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_do_not_lead_to_settings_folders() {
        use std::os::unix::fs::symlink;

        let files = Files::new();
        let elsewhere = tempfile::tempdir().unwrap();
        let elsewhere = elsewhere.path().canonicalize().unwrap();
        let root = files.dir.path();
        for folder in [
            root.join(".git/hooks"),
            root.join("sub"),
            elsewhere.join("other/.obsidian"),
            elsewhere.join("settings"),
            elsewhere.join("plain"),
        ] {
            std::fs::create_dir_all(folder).unwrap();
        }
        files.save(".git/config", "of git");
        std::fs::write(elsewhere.join("settings/config.toml"), "of notesmith").unwrap();
        // The settings folder itself is a link, to a folder with another name.
        symlink(elsewhere.join("settings"), root.join(".notesmith")).unwrap();
        std::fs::create_dir(elsewhere.join("nested")).unwrap();
        symlink(elsewhere.join("nested"), root.join("sub/.git")).unwrap();
        symlink(".git", root.join("folder")).unwrap();
        symlink("../folder", root.join("sub/twice")).unwrap();
        symlink(".git/config", root.join("file.md")).unwrap();
        symlink(".git/hooks", root.join("hooks")).unwrap();
        symlink(elsewhere.join("other"), root.join("other")).unwrap();
        symlink(elsewhere.join("other/.obsidian"), root.join("outside")).unwrap();
        symlink(elsewhere.join("settings"), root.join("settings")).unwrap();
        for path in [
            "folder/config",
            "folder/new",
            "folder/new/new",
            "sub/twice/config",
            "file.md",
            "hooks/new",
            "other/.obsidian/new",
            "outside/new",
            ".notesmith/config.toml",
            "settings/config.toml",
            "settings/new",
            "sub/.git/new",
        ] {
            files.is_out_of_reach(path);
        }
        // What is not there yet cannot be made through a link either.
        symlink(".git/later", root.join("later")).unwrap();
        files
            .write("later", "x")
            .expect_err("a link that leads nowhere");
        files
            .write("later/new", "x")
            .expect_err("a link that leads nowhere");
        assert!(!root.join(".git/later").exists());
        assert_eq!(
            std::fs::read_dir(root.join(".git/hooks")).unwrap().count(),
            0
        );

        symlink(elsewhere.join("plain"), root.join("plain")).unwrap();
        files.write("plain/n.md", "text").unwrap();
        assert_eq!(files.read("plain/n.md").unwrap(), "text");
    }

    /// What the docs say about links that nobody looks for: a settings folder further down can
    /// be a link, and another link can lead to the same place.
    #[cfg(unix)]
    #[test]
    fn a_link_beside_a_nested_settings_folder_is_followed() {
        use std::os::unix::fs::symlink;

        let files = Files::new();
        let elsewhere = tempfile::tempdir().unwrap();
        let root = files.dir.path();
        std::fs::create_dir(root.join("sub")).unwrap();
        symlink(elsewhere.path(), root.join("sub/.git")).unwrap();
        symlink(elsewhere.path(), root.join("ordinary")).unwrap();
        files.is_out_of_reach("sub/.git/new");
        files.write("ordinary/new", "text").unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_do_not_lead_to_settings() {
        let files = Files::new();
        let root = files.dir.path();
        for (n, setting) in [
            ".git/config",
            ".git/hooks/pre-commit",
            ".notesmith/vault.toml",
            ".obsidian/plugins/a/main.js",
            // Only right in `.git` do these names stand for data.
            ".obsidian/plugins/refs/main.js",
            ".notesmith/objects/config.toml",
            ".git/hooks/refs/hook",
        ]
        .iter()
        .enumerate()
        {
            std::fs::create_dir_all(root.join(setting).parent().unwrap()).unwrap();
            files.save(setting, "a setting");
            let name = format!("{n}.md");
            std::fs::hard_link(root.join(setting), root.join(&name)).unwrap();
            files.is_out_of_reach(&name);
        }
        // Backups and some programs that sync give notes more names too.
        files.save("n.md", "text");
        std::fs::hard_link(root.join("n.md"), root.join("copy.md")).unwrap();
        assert_eq!(files.read("copy.md").unwrap(), "text");
        files.write("copy.md", "new").unwrap();
    }

    /// Nobody can tell then whether the file is a setting.
    #[cfg(unix)]
    #[test]
    fn a_file_with_several_names_needs_settings_that_can_be_looked_at() {
        use std::os::unix::fs::PermissionsExt;

        let files = Files::new();
        let root = files.dir.path();
        std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
        files.save(".git/hooks/hook", "a setting");
        // Harmless: a link that leads nowhere.
        std::os::unix::fs::symlink("gone", root.join(".obsidian")).unwrap();
        files.save("n.md", "text");
        std::fs::hard_link(root.join("n.md"), root.join("copy.md")).unwrap();
        std::fs::hard_link(root.join(".git/hooks/hook"), root.join("hook.md")).unwrap();
        files.save("one.md", "text");
        assert_eq!(files.read("copy.md").unwrap(), "text");
        let set_mode = |folder: &str, mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(root.join(folder), mode).unwrap();
        };
        for folder in [".git", ".git/hooks"] {
            // It cannot be listed, or its files cannot be looked at.
            for mode in [0o300, 0o600] {
                set_mode(folder, mode);
                let closed = std::fs::read_dir(root.join(folder))
                    .and_then(|mut entries| entries.next().unwrap()?.metadata());
                let results = ["copy.md", "hook.md"].map(|name| files.read(name));
                let one = files.read("one.md");
                set_mode(folder, 0o700);
                if closed.is_ok() {
                    return; // An administrator can look at everything.
                }
                for result in results {
                    let error = result.expect_err("unknown");
                    assert!(error.message.contains("several names"), "{error}");
                }
                assert_eq!(one.unwrap(), "text");
            }
        }
        assert_eq!(files.read("copy.md").unwrap(), "text");
        // In a worktree of git, this is a file.
        std::fs::remove_dir_all(root.join(".git")).unwrap();
        files.save(".git", "gitdir: elsewhere");
        assert_eq!(files.read("copy.md").unwrap(), "text");
    }

    /// A folder becomes a link after the path was found to be allowed.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_becomes_a_link_leads_nowhere_else() {
        use std::os::unix::fs::symlink;

        let files = Files::new();
        let root = files.dir.path();
        for folder in [".git", "ordinary"] {
            std::fs::create_dir(root.join(folder)).unwrap();
        }
        files.save(".git/config", "of git");
        files.save("ordinary/config", "text");
        let path = files
            .handler
            .resolve_within_vault(Path::new("ordinary/config"));
        let path = path.unwrap();
        assert_eq!(files.handler.read_resolved(&path).unwrap(), "text");

        // The write waits for the folder. Its new text is there already.
        let folder = std::fs::File::open(root.join("ordinary")).unwrap();
        folder.lock().unwrap();
        std::thread::scope(|scope| {
            let write = scope.spawn(|| files.write("ordinary/new", "of the agent"));
            let temp = loop {
                let mut entries = std::fs::read_dir(root.join("ordinary")).unwrap().flatten();
                if let Some(entry) = entries.find(|entry| entry.file_name() != "config") {
                    let is_written = entry.metadata().is_ok_and(|data| data.len() > 0);
                    if is_written {
                        break entry.file_name();
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            };
            std::fs::rename(
                root.join("ordinary").join(&temp),
                root.join(".git").join(&temp),
            )
            .unwrap();
            std::fs::rename(root.join("ordinary"), root.join("before")).unwrap();
            symlink(".git", root.join("ordinary")).unwrap();
            folder.unlock().unwrap();
            let error = write.join().unwrap().expect_err("it leads to git");
            assert!(error.message.contains("settings folders"), "{error}");
        });
        assert!(!root.join(".git/new").exists());

        let error = files.handler.read_resolved(&path).expect_err("of git");
        assert!(error.message.contains("settings folders"), "{error}");
    }

    /// The vault can be reached through a link, and be in a folder with such a name.
    #[cfg(unix)]
    #[test]
    fn a_vault_may_be_in_a_folder_with_a_reserved_name() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join(".git/vault");
        std::fs::create_dir_all(vault.join(".git")).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&vault, &link).unwrap();
        for cwd in [vault, link] {
            let handler = LocalIoHandler::new(true, false, cwd);
            let write = |path: &str| {
                let json = json!({ "sessionId": "s", "path": path, "content": "x" });
                handler.fs_write(&write_req(json))
            };
            handler
                .fs_read(&read_req(json!({ "sessionId": "s", "path": "n.md" })))
                .expect_err("not there");
            let name = format!("{}.md", handler.cwd.file_name().unwrap().to_str().unwrap());
            write(&name).expect("an ordinary note");
            write(".git/new").expect_err("a settings folder");
        }
    }

    #[tokio::test]
    async fn a_command_does_not_start_in_a_settings_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let handler = LocalIoHandler::new(true, false, dir.path().to_path_buf());
        let json = json!({ "sessionId": "s", "command": "echo", "cwd": dir.path().join(".git") });
        let req: CreateTerminalRequest = serde_json::from_value(json).unwrap();
        let error = handler.terminal_create(&req).await.expect_err("refused");
        assert!(error.message.contains("settings folders"));
    }

    #[tokio::test]
    async fn terminal_is_refused_in_read_only_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let handler = LocalIoHandler::new(true, true, dir.path().to_path_buf());

        let req: CreateTerminalRequest =
            serde_json::from_value(json!({ "sessionId": "s", "command": "echo", "args": ["hi"] }))
                .unwrap();
        let error = handler.terminal_create(&req).await.expect_err("read-only");
        assert_eq!(error.code, INTERNAL_ERROR.into());
    }

    #[tokio::test]
    async fn terminal_runs_a_command_and_reports_output_and_exit() {
        let dir = tempfile::tempdir().unwrap();
        let handler = LocalIoHandler::new(true, false, dir.path().to_path_buf());

        let create: CreateTerminalRequest = serde_json::from_value(
            json!({ "sessionId": "s", "command": "echo", "args": ["hello"] }),
        )
        .unwrap();
        let created = handler.terminal_create(&create).await.expect("create ok");
        let id = created.terminal_id.0.to_string();

        let (exit, done) = handler
            .terminal_wait_handles(
                &serde_json::from_value(json!({ "sessionId": "s", "terminalId": id })).unwrap(),
            )
            .await
            .expect("wait handles");
        let exit = await_exit(exit, done).await;
        assert!(
            exit.to_exit_status().exit_code == Some(0) || exit.to_exit_status().signal.is_some()
        );

        let output = handler
            .terminal_output(
                &serde_json::from_value(json!({ "sessionId": "s", "terminalId": id })).unwrap(),
            )
            .await
            .expect("output ok");
        assert!(output.output.contains("hello"));
        assert!(output.exit_status.is_some());
    }

    fn terminal_id_params(id: &str) -> serde_json::Value {
        json!({ "sessionId": "s", "terminalId": id })
    }

    /// The process is gone, but its output has not reached the buffer yet: the
    /// test holds the buffer's lock, which stands for a reader that gets no CPU
    /// time. An agent that was told the command exited reads the output once.
    #[tokio::test]
    async fn exit_is_not_reported_before_the_output_is_captured() {
        let dir = tempfile::tempdir().unwrap();
        let mut handler = LocalIoHandler::new(true, false, dir.path().to_path_buf());
        handler.output_grace = Duration::from_secs(600);

        let create: CreateTerminalRequest = serde_json::from_value(
            json!({ "sessionId": "s", "command": "echo", "args": ["hello"] }),
        )
        .unwrap();
        // Nothing up to the lock gives up the only thread, so no reader ran yet.
        let created = handler.terminal_create(&create).await.expect("create ok");
        let id = created.terminal_id.0.to_string();
        let (child, output) = {
            let terminals = handler.terminals.lock().await;
            let terminal = &terminals[&id];
            (terminal.child.clone(), terminal.output.clone())
        };
        let unread = output.try_lock().expect("no reader has run");

        while child.lock().await.try_wait().unwrap().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let (exit, done) = handler
            .terminal_wait_handles(&serde_json::from_value(terminal_id_params(&id)).unwrap())
            .await
            .expect("wait handles");
        let early = tokio::time::timeout(
            Duration::from_millis(500),
            await_exit(exit.clone(), done.clone()),
        )
        .await;
        assert!(early.is_err(), "exit reported while output was outstanding");

        drop(unread);
        await_exit(exit, done).await;
        let response = handler
            .terminal_output(&serde_json::from_value(terminal_id_params(&id)).unwrap())
            .await
            .expect("output ok");
        assert_eq!(response.output, "hello\n");
        assert!(response.exit_status.is_some());
    }

    /// A process the command left in the background keeps the pipes open, so
    /// waiting for their end alone would never report the exit.
    #[cfg(unix)]
    #[tokio::test]
    async fn exit_is_reported_while_a_background_process_holds_the_pipes() {
        let dir = tempfile::tempdir().unwrap();
        let mut handler = LocalIoHandler::new(true, false, dir.path().to_path_buf());
        handler.output_grace = Duration::from_millis(50);

        let create: CreateTerminalRequest = serde_json::from_value(
            json!({ "sessionId": "s", "command": "sh", "args": ["-c", "sleep 120 & echo $!"] }),
        )
        .unwrap();
        let created = handler.terminal_create(&create).await.expect("create ok");
        let id = created.terminal_id.0.to_string();
        let (exit, done) = handler
            .terminal_wait_handles(&serde_json::from_value(terminal_id_params(&id)).unwrap())
            .await
            .expect("wait handles");
        let exit = tokio::time::timeout(Duration::from_secs(60), await_exit(exit, done))
            .await
            .expect("exit reported before the background process ends");
        assert_eq!(exit.to_exit_status().exit_code, Some(0));

        let output = handler.terminals.lock().await[&id].output.clone();
        let pid = loop {
            let (text, _) = output.lock().await.snapshot();
            if text.ends_with('\n') {
                break text.trim().to_string();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        let killed = std::process::Command::new("sh")
            .args(["-c", "kill \"$1\"", "sh", &pid])
            .status()
            .unwrap();
        assert!(killed.success());
    }
}
