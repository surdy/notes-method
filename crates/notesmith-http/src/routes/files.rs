//! The pictures, sounds and films of a vault, for pages that show them.
//!
//! This is the only route that sends files as they are. A vault can come from anybody, and links in
//! it can lead anywhere, so [`may_be_sent`] looks at what was really opened.
//!
//! Other sites must not learn which files there are, and the access check cannot always tell their requests
//! from those of a program. So each address has a proof that only the daemon can make, and that only a page
//! which may read its answers can know: see [`file_address`].

use std::{
    ffi::OsStr,
    fs::{File, Metadata},
    io::{self, Read, Seek, SeekFrom},
    path::{Path as FilePath, PathBuf},
    sync::{Arc, LazyLock},
    time::{Duration, UNIX_EPOCH},
};

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Path, RawPathParams, RawQuery, Request, State, rejection::RawPathParamsRejection},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use futures::{Stream, StreamExt};
use notesmith_core::{VaultPath, is_reserved_folder};
use notesmith_ofm::html::{encoded, media_type};
use notesmith_ops::LocalOps;
use serde_json::json;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::{
    opened_file,
    routes::helpers::{internal_error, note_error, vault},
    server::{SharedAppState, vault_unavailable},
};

/// How many files may be open at once for all requests. A client can take its time to read, and a
/// daemon that may open no more files can do nothing at all.
const MOST_OPEN: usize = 128;
static OPEN: Semaphore = Semaphore::const_new(MOST_OPEN);
/// How long a request waits until one of them is closed.
const LONGEST_WAIT: Duration = Duration::from_secs(10);

/// As much of a file as is in memory for a request.
const PIECE: u64 = 128 * 1024;

const RESOURCE_POLICY: HeaderName = HeaderName::from_static("cross-origin-resource-policy");

/// Random, and another one after each start. Whoever knows it can make the proof for any file, so it goes
/// nowhere: not into an answer, a log or a file.
static SECRET: LazyLock<Arc<[u8; blake3::KEY_LEN]>> =
    LazyLock::new(LocalOps::new_preview_signing_key);

/// The address, without a host, from which a page loads the file at `path` of the vault, with a proof.
/// `path` is as on the disk. The address is the same until the daemon ends, and good for this file only.
pub fn file_address(vault: &str, path: &str) -> String {
    let (name, file, proof) = (encoded_name(vault), encoded(path), proof(vault, path));
    format!("/api/v/{name}/file/{file}?k={}", proof.to_hex())
}

fn proof(vault: &str, path: &str) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new_keyed(&SECRET);
    // With the length, so that no other pair gives the same bytes.
    hasher.update(&(vault.len() as u64).to_le_bytes());
    hasher.update(vault.as_bytes());
    hasher.update(path.as_bytes());
    hasher.finalize()
}

/// Whether the query has the proof for this file. Nothing is looked up for that.
fn is_proven(vault: &str, path: &str, query: Option<&str>) -> bool {
    let mut parts = query.unwrap_or_default().split('&');
    let given = parts.find_map(|part| part.strip_prefix("k="));
    let given = given.and_then(|given| blake3::Hash::from_hex(given).ok());
    // Hashes are compared in constant time.
    given.is_some_and(|given| given == proof(vault, path))
}

/// As `encodeURIComponent` does it in the app.
fn encoded_name(name: &str) -> String {
    let mut encoded = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Stands before everything else that a request for a file goes through, and lets it pass only with its
/// proof. Nothing about an answer without one may depend on what there is, not even on the vault.
pub(crate) async fn need_proof(
    params: Result<RawPathParams, RawPathParamsRejection>,
    RawQuery(query): RawQuery,
    request: Request,
    next: Next,
) -> Response {
    let params = params.ok();
    let param = |wanted: &str| {
        let mut params = params.iter().flatten();
        params.find_map(|(name, value)| (name == wanted).then_some(value))
    };
    let is_proven = match (param("vault"), param("path")) {
        (Some(vault), Some(path)) => is_proven(vault, path, query.as_deref()),
        _ => false,
    };
    let mut response = if is_proven {
        next.run(request).await
    } else {
        not_proven()
    };
    let headers = response.headers_mut();
    // The access check cannot tell a picture on a page of another site from one in the app. With this
    // the browser does not show it there, nor say how large it is.
    headers.insert(RESOURCE_POLICY, HeaderValue::from_static("same-origin"));
    // A picture that is opened alone must not tell anybody its address.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// `GET /api/v/{vault}/file/{path}?k={proof}`, behind [`need_proof`].
pub async fn get_file(
    State(state): State<SharedAppState>,
    Path((vault_name, path)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    match find_file(state, &vault_name, path).await {
        Ok(found) => found.answer(&method, &headers).await,
        Err(response) => response,
    }
}

/// A file that may be sent.
struct Found {
    file: File,
    metadata: Metadata,
    content_type: &'static str,
    permit: SemaphorePermit<'static>,
}

async fn find_file(
    state: SharedAppState,
    vault_name: &str,
    path: String,
) -> Result<Found, Response> {
    let (root, files) = {
        let state = state.read().await;
        let vault = vault(&state, vault_name).map_err(IntoResponse::into_response)?;
        (vault.root.clone(), vault.files.clone())
    };
    // This says only what is wrong with the text, not what is on the disk.
    let vault_path = VaultPath::new(path);
    let on_disk = vault_path.resolve_file(&root);
    let on_disk = on_disk.map_err(|error| note_error(error).into_response())?;
    let path = vault_path.as_str();
    let content_type = media_type(path).ok_or_else(not_found)?;
    let list = files.list(&root).await;
    let list = list.map_err(|error| vault_unavailable(error.to_string()).into_response())?;
    if !list.contains(path) {
        return Err(not_found());
    }
    open(root, on_disk, content_type, &OPEN, LONGEST_WAIT).await
}

async fn open(
    root: PathBuf,
    path: PathBuf,
    content_type: &'static str,
    most_open: &'static Semaphore,
    longest_wait: Duration,
) -> Result<Found, Response> {
    let permit = tokio::time::timeout(longest_wait, most_open.acquire()).await;
    let Ok(Ok(permit)) = permit else {
        return Err(busy());
    };
    let opening = tokio::task::spawn_blocking(move || {
        // The permit goes along: it is in use for as long as a drive hangs, whoever waits for it.
        let opened = opened_file::open(&root, path.parent()?, path.file_name()?);
        let opened = opened
            .inspect_err(|error| tracing::debug!("a file of a vault was not opened: {error}"))
            .ok()?;
        let metadata = opened.file.metadata().ok()?;
        let may_be_sent =
            metadata.is_file() && may_be_sent(&opened.root, &opened.folder, &opened.path);
        may_be_sent.then_some(Found {
            file: opened.file,
            metadata,
            content_type,
            permit,
        })
    });
    opening.await.ok().flatten().ok_or_else(not_found)
}

/// Whether the file that was opened may be seen, by its real path and not by the one that was
/// asked for.
///
/// - Its real name has an allowed ending, not only the name of a link to it.
/// - In the vault, nothing below the vault is hidden or belongs to Notesmith, Obsidian or git.
/// - Outside of it, the user has made a link to this one file. The file must not be hidden, nor lie
///   in a folder of these three. Other hidden folders on the way there are fine. It has to be a link
///   in the vault itself: one in a linked folder is not the user's.
///
/// All three are real paths: of the vault, of the folder in which the file was opened, and of the file.
pub(crate) fn may_be_sent(root: &FilePath, folder: &FilePath, file: &FilePath) -> bool {
    let is_shown = |name: &OsStr| {
        let name = name.to_string_lossy();
        !name.starts_with('.') && !is_reserved_folder(&name)
    };
    let is_shown_in_vault = |path: &FilePath| {
        let below = path.strip_prefix(root);
        below.is_ok_and(|below| below.iter().all(is_shown))
    };
    let Some(name) = file.file_name() else {
        return false;
    };
    if media_type(&name.to_string_lossy()).is_none() || !is_shown_in_vault(folder) {
        return false;
    }
    if file.starts_with(root) {
        return is_shown_in_vault(file);
    }
    let mut names = file.iter();
    is_shown(name) && !names.any(|name| is_reserved_folder(&name.to_string_lossy()))
}

fn not_proven() -> Response {
    let body = json!({ "error": "file_address_not_valid", "message": "This is not an address that the daemon gave out since its start. Load the page with the file again." });
    // A browser could keep it, and show the file no more.
    let headers = [(header::CACHE_CONTROL, "no-store")];
    (StatusCode::FORBIDDEN, headers, Json(body)).into_response()
}

/// The same for everything that is not sent, so that the answer does not tell what there is.
fn not_found() -> Response {
    let body = json!({ "error": "file_not_found", "message": "There is no picture, sound or film with this path in the vault." });
    (StatusCode::NOT_FOUND, Json(body)).into_response()
}

fn busy() -> Response {
    let body = json!({ "error": "too_many_files", "message": "Too many files are being read. Try again later." });
    let headers = [(header::RETRY_AFTER, "5")];
    (StatusCode::SERVICE_UNAVAILABLE, headers, Json(body)).into_response()
}

impl Found {
    async fn answer(self, method: &Method, headers: &HeaderMap) -> Response {
        let length = self.metadata.len();
        let tag = entity_tag(&self.metadata);
        let mut response = Response::new(Body::empty());
        let answer = response.headers_mut();
        answer.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        answer.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        if let Some(tag) = &tag {
            answer.insert(header::ETAG, tag.clone());
        }
        if tag.as_ref().is_some_and(|tag| has_it(headers, tag)) {
            *response.status_mut() = StatusCode::NOT_MODIFIED;
            return response;
        }

        let asked = if method == Method::GET {
            asked_range(headers, length, tag.as_ref())
        } else {
            Asked::All
        };
        let (start, count) = match asked {
            Asked::All => (0, length),
            Asked::Part { start, end } => {
                *response.status_mut() = StatusCode::PARTIAL_CONTENT;
                let range = format!("bytes {start}-{end}/{length}");
                response
                    .headers_mut()
                    .insert(header::CONTENT_RANGE, ascii(&range));
                (start, end - start + 1)
            }
            Asked::Nothing => {
                *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
                let range = format!("bytes */{length}");
                response
                    .headers_mut()
                    .insert(header::CONTENT_RANGE, ascii(&range));
                return response;
            }
        };
        let answer = response.headers_mut();
        answer.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(self.content_type),
        );
        answer.insert(header::CONTENT_LENGTH, HeaderValue::from(count));
        if method != Method::GET || count == 0 {
            return response;
        }
        let reading = Reading {
            file: self.file,
            start: Some(start),
            left: count,
            _permit: self.permit,
        };
        // Before the answer, so that it goes out together with the first piece. Alone, the end of a
        // small picture would wait some 40 ms until the client has confirmed the headers.
        let (first, rest) = match read(reading).await {
            Ok(read) => read,
            Err(error) => {
                tracing::warn!("a file of a vault cannot be read: {error}");
                return internal_error("the file cannot be read").into_response();
            }
        };
        *response.body_mut() = if rest.left == 0 {
            Body::from(first)
        } else {
            let first = futures::stream::iter([Ok(first)]);
            Body::from_stream(first.chain(pieces(rest)))
        };
        response
    }
}

struct Reading {
    file: File,
    /// Where to begin, until that is done.
    start: Option<u64>,
    /// Counted when the file was opened. So a file that grows all the time has an end, too.
    left: u64,
    _permit: SemaphorePermit<'static>,
}

impl Reading {
    fn piece(&mut self) -> io::Result<Bytes> {
        if let Some(start) = self.start.take() {
            self.file.seek(SeekFrom::Start(start))?;
        }
        let wanted = self.left.min(PIECE);
        let mut piece = Vec::with_capacity(wanted as usize);
        (&mut self.file).take(wanted).read_to_end(&mut piece)?;
        if (piece.len() as u64) < wanted {
            // The length was promised, so the client must see that this is not all.
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= wanted;
        Ok(piece.into())
    }
}

/// The next piece. File and permit go along, so that both are kept until a slow drive has answered.
async fn read(mut reading: Reading) -> io::Result<(Bytes, Reading)> {
    let read = tokio::task::spawn_blocking(move || Ok((reading.piece()?, reading)));
    read.await.map_err(io::Error::other)?
}

/// Reads a piece when the client has taken the one before. After an error nothing follows.
fn pieces(reading: Reading) -> impl Stream<Item = io::Result<Bytes>> {
    futures::stream::try_unfold(reading, |reading| async move {
        if reading.left == 0 {
            return Ok(None);
        }
        read(reading).await.map(Some)
    })
}

fn ascii(text: &str) -> HeaderValue {
    HeaderValue::from_str(text).expect("digits and letters")
}

/// From size and time. None if the drive knows no time.
fn entity_tag(metadata: &Metadata) -> Option<HeaderValue> {
    let changed = metadata.modified().ok()?;
    let time = match changed.duration_since(UNIX_EPOCH) {
        Ok(after) => format!("{:x}", after.as_nanos()),
        Err(before) => format!("-{:x}", before.duration().as_nanos()),
    };
    Some(ascii(&format!("\"{:x}.{time}\"", metadata.len())))
}

/// Whether the client says that it has this version (`If-None-Match`).
fn has_it(headers: &HeaderMap, tag: &HeaderValue) -> bool {
    let kept = headers.get_all(header::IF_NONE_MATCH).iter();
    let mut tags = kept.flat_map(|tags| tags.as_bytes().split(|byte| *byte == b','));
    tags.any(|kept| {
        let kept = kept.trim_ascii();
        kept == b"*" || kept.strip_prefix(b"W/").unwrap_or(kept) == tag.as_bytes()
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Asked {
    All,
    /// With its last byte.
    Part {
        start: u64,
        end: u64,
    },
    /// Only what is behind the end.
    Nothing,
}

/// The part that `Range` asks for. As the standard allows, a header that makes no sense, and one for
/// several parts, count as if there were none. So nobody can ask for a thousand parts that overlap.
fn asked_range(headers: &HeaderMap, length: u64, tag: Option<&HeaderValue>) -> Asked {
    let mut ranges = headers.get_all(header::RANGE).iter();
    let (Some(range), None) = (ranges.next(), ranges.next()) else {
        return Asked::All;
    };
    // The client has a part of this version and wants the rest, or all of another version.
    let mut versions = headers.get_all(header::IF_RANGE).iter();
    if versions.any(|version| Some(version) != tag) {
        return Asked::All;
    }
    let range = range.to_str().ok().and_then(|range| {
        let (unit, range) = range.split_once('=')?;
        let (first, last) = range.split_once('-')?;
        let is_bytes = unit.trim().eq_ignore_ascii_case("bytes");
        is_bytes.then_some((first.trim(), last.trim()))
    });
    let (start, end) = match range {
        // The last so many bytes.
        Some(("", count)) => match number(count) {
            Some(0) => return Asked::Nothing,
            Some(count) => (length.saturating_sub(count), u64::MAX),
            None => return Asked::All,
        },
        Some((first, "")) => match number(first) {
            Some(first) => (first, u64::MAX),
            None => return Asked::All,
        },
        Some((first, last)) => match (number(first), number(last)) {
            (Some(first), Some(last)) if first <= last => (first, last),
            _ => return Asked::All,
        },
        None => return Asked::All,
    };
    if start >= length {
        return Asked::Nothing;
    }
    let end = end.min(length - 1);
    Asked::Part { start, end }
}

/// Digits only. A number that is too large is as good as the largest one.
fn number(digits: &str) -> Option<u64> {
    let is_number = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    is_number.then(|| digits.parse().unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_with_an_ending_has_a_type() {
        for path in [
            "png", ".png", "a/.png", "a.png/b", "a.png ", "a.png.", "a.png.md", "a.pngx", "a.", "",
            "a.html", "a.pdf", "a.png\0", "a.png:x",
        ] {
            assert_eq!(media_type(path), None, "{path:?}");
        }
        assert_eq!(media_type("a/..png"), Some("image/png"));
        assert_eq!(media_type("a.md.PnG"), Some("image/png"));
    }

    #[cfg(unix)]
    #[test]
    fn what_was_opened_decides() {
        let may = |root: &str, folder: &str, file: &str| {
            may_be_sent(
                FilePath::new(root),
                FilePath::new(folder),
                FilePath::new(file),
            )
        };
        for file in [
            "/v/a.png",
            "/v/b/c/a.PNG",
            "/x/a.png",
            // Outside, the user named the whole way.
            "/x/.local/share/a.png",
            // Only looks like the vault.
            "/vv/a.png",
        ] {
            assert!(may("/v", "/v", file), "{file}");
        }
        for file in [
            "/v/.a.png",
            "/v/.h/a.png",
            "/v/b/.h/c/a.png",
            "/v/.git/a.png",
            "/v/.Git/a.png",
            "/v/b/.obsidian./a.png",
            "/v/\u{200C}.git/a.png",
            "/v/a.txt",
            "/v/a.png (deleted)",
            "/x/.a.png",
            "/x/a",
            "/x/.git/a.png",
            "/x/.obsidian/b/a.png",
            "/x/.NOTESMITH/a.png",
            "/",
        ] {
            assert!(!may("/v", "/v", file), "{file}");
        }
        // A vault in a hidden folder is one like any other.
        assert!(may("/h/.local/v", "/h/.local/v/b", "/h/.local/v/b/a.png"));
        assert!(!may("/h/.local/v", "/h/.local/v", "/h/.local/v/.b/a.png"));
        // The folder with the file or link is not in the vault, or hidden in it.
        for folder in ["/x", "/v/.h", "/v/b/.git", "/vv", "/"] {
            assert!(!may("/v", folder, "/x/a.png"), "{folder}");
            assert!(!may("/v", folder, "/v/a.png"), "{folder}");
        }
    }

    fn asked(ranges: &[&str], length: u64) -> Asked {
        let mut headers = HeaderMap::new();
        for range in ranges {
            headers.append(header::RANGE, HeaderValue::from_str(range).unwrap());
        }
        asked_range(&headers, length, None)
    }

    #[test]
    fn ranges_with_odd_numbers() {
        let part = |start, end| Asked::Part { start, end };
        let most = u64::MAX.to_string();
        let too_much = "9".repeat(5000);
        for (range, answer) in [
            ("bytes=0-0", part(0, 0)),
            ("bytes=0-", part(0, 9)),
            ("bytes=9-9", part(9, 9)),
            ("bytes=3-100", part(3, 9)),
            ("BYTES = 3 - 4 ", part(3, 4)),
            ("bytes=007-0008", part(7, 8)),
            ("bytes=-1", part(9, 9)),
            ("bytes=-10", part(0, 9)),
            ("bytes=-11", part(0, 9)),
            (&format!("bytes=1-{most}"), part(1, 9)),
            (&format!("bytes=1-{too_much}"), part(1, 9)),
            (&format!("bytes=-{too_much}"), part(0, 9)),
            ("bytes=10-", Asked::Nothing),
            ("bytes=10-20", Asked::Nothing),
            ("bytes=-0", Asked::Nothing),
            (&format!("bytes={most}-"), Asked::Nothing),
            (&format!("bytes={too_much}-{too_much}"), Asked::Nothing),
            ("bytes=4-3", Asked::All),
            ("bytes=-", Asked::All),
            ("bytes=", Asked::All),
            ("bytes", Asked::All),
            ("", Asked::All),
            ("bytes=a-b", Asked::All),
            ("bytes=+1-2", Asked::All),
            ("bytes=1--2", Asked::All),
            ("bytes=--1", Asked::All),
            ("bytes=0x1-2", Asked::All),
            ("bytes=1.0-2", Asked::All),
            ("bits=0-1", Asked::All),
            ("bytes=0-1,3-4", Asked::All),
            ("bytes=0-,0-,0-", Asked::All),
        ] {
            assert_eq!(asked(&[range], 10), answer, "{range:.40}");
        }
        assert_eq!(asked(&["bytes=0-1", "bytes=0-1"], 10), Asked::All);
        assert_eq!(asked(&[], 10), Asked::All);
        for range in ["bytes=0-", "bytes=0-0", "bytes=-1"] {
            assert_eq!(asked(&[range], 0), Asked::Nothing, "{range}");
        }
        assert_eq!(
            asked(&["bytes=0-"], u64::MAX),
            Asked::Part {
                start: 0,
                end: u64::MAX - 1
            }
        );
    }

    async fn open_one(
        root: &FilePath,
        name: &str,
        most_open: &'static Semaphore,
    ) -> Result<Found, StatusCode> {
        let wait = Duration::from_millis(100);
        let found = open(
            root.to_path_buf(),
            root.join(name),
            "image/png",
            most_open,
            wait,
        );
        found.await.map_err(|response| response.status())
    }

    #[tokio::test]
    async fn only_so_many_files_are_open_at_once() {
        static TWO: Semaphore = Semaphore::const_new(2);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.png"), vec![0; 3 * PIECE as usize]).unwrap();
        std::fs::write(dir.path().join("small.png"), "picture").unwrap();
        let open = || open_one(dir.path(), "a.png", &TWO);

        let first = open().await.ok().unwrap();
        let answer = open().await.ok().unwrap();
        let answer = answer.answer(&Method::GET, &HeaderMap::new()).await;
        assert_eq!(open().await.err(), Some(StatusCode::SERVICE_UNAVAILABLE));
        drop(first);
        let third = open().await.ok().unwrap();
        assert_eq!(open().await.err(), Some(StatusCode::SERVICE_UNAVAILABLE));
        // Sent to its end, or not wanted any more.
        axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .unwrap();
        let fourth = open().await.ok().unwrap();
        let fourth = fourth.answer(&Method::GET, &HeaderMap::new()).await;
        drop((third, fourth));
        assert_eq!(TWO.available_permits(), 2);
        // Nobody can keep a small one open.
        let small = open_one(dir.path(), "small.png", &TWO).await.ok().unwrap();
        let _small = small.answer(&Method::GET, &HeaderMap::new()).await;
        assert_eq!(TWO.available_permits(), 2);
        // What is refused gives it back, too.
        for _ in 0..5 {
            let refused = open_one(dir.path(), "b.png", &TWO).await;
            assert_eq!(refused.err(), Some(StatusCode::NOT_FOUND));
        }
        assert_eq!(TWO.available_permits(), 2);
    }

    #[tokio::test]
    async fn a_file_that_grows_ends_and_one_that_shrinks_fails() {
        use std::io::Write;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, vec![b'a'; PIECE as usize + 10]).unwrap();
        let open = async || {
            let found = open_one(dir.path(), "a.png", &OPEN).await.ok().unwrap();
            found
                .answer(&Method::GET, &HeaderMap::new())
                .await
                .into_body()
        };

        let grows = open().await;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(&vec![b'b'; 10 * PIECE as usize]).unwrap();
        let sent = axum::body::to_bytes(grows, usize::MAX).await.unwrap();
        assert_eq!(sent, vec![b'a'; PIECE as usize + 10]);

        let shrinks = open().await;
        file.set_len(PIECE + 1).unwrap();
        assert!(axum::body::to_bytes(shrinks, usize::MAX).await.is_err());
    }

    /// The path of an open file is what all of this rests on.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_that_is_swapped_after_the_opening_changes_nothing() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("a.png"), "picture").unwrap();
        std::fs::write(root.join(".secret.png"), "SECRET!").unwrap();
        let found = open_one(root, "a.png", &OPEN).await.ok().unwrap();
        std::fs::remove_file(root.join("a.png")).unwrap();
        symlink(".secret.png", root.join("a.png")).unwrap();
        let answer = found.answer(&Method::GET, &HeaderMap::new()).await;
        let sent = axum::body::to_bytes(answer.into_body(), 100).await.unwrap();
        assert_eq!(sent, "picture");
        let refused = open_one(root, "a.png", &OPEN).await;
        assert_eq!(refused.err(), Some(StatusCode::NOT_FOUND));
    }
}
