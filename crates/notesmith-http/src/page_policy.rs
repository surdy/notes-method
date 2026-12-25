//! What a browser may do with the answers of the daemon.
//!
//! Notes can hold any HTML, and everything here is on the origin that may read and change the
//! vaults. So only the app may run script, and only its own.

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use sha2::{Digest, Sha256};

/// For every answer that is not a file of the app. Opened as a page, a rendered note shows its
/// text, styles and pictures, and does nothing.
pub(crate) const INERT: &str = "sandbox; default-src 'none'; \
     img-src 'self' data: blob: http: https:; media-src 'self' data: blob: http: https:; \
     style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Larger than any page of the build.
const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;

/// Give the files of the app their policy. The inline scripts of a page are allowed by the
/// hash of what is sent, so a new build of the app cannot get out of step with it.
pub(crate) async fn set_app_policy(uri: Uri, response: Response) -> Response {
    let path = uri.path();
    if path != "/app" && !path.starts_with("/app/") {
        return response;
    }
    let is_page = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind.as_bytes().starts_with(b"text/html"));
    let (mut parts, mut body) = response.into_parts();
    let mut hashes = Vec::new();
    if is_page {
        let Ok(bytes) = axum::body::to_bytes(body, MAX_PAGE_BYTES).await else {
            tracing::error!("could not read the page of the app at {path}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        hashes = inline_script_hashes(&String::from_utf8_lossy(&bytes));
        body = Body::from(bytes);
    }
    let policy = HeaderValue::from_str(&app_policy(&hashes)).expect("a policy in ASCII");
    parts
        .headers
        .insert(header::CONTENT_SECURITY_POLICY, policy);
    Response::from_parts(parts, body)
}

/// `security.csp` in `tauri.conf.json` is the same for the app inside the desktop shell. `ipc:`
/// is how that shell answers a page, whoever served it.
fn app_policy(script_hashes: &[String]) -> String {
    let scripts: String = script_hashes.iter().map(|h| format!(" '{h}'")).collect();
    format!(
        "default-src 'self'; script-src 'self'{scripts}; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: blob: http: https:; media-src 'self' data: blob: http: https:; \
         font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; \
         frame-src https:; object-src 'none'; base-uri 'self'; form-action 'none'; \
         frame-ancestors 'none'"
    )
}

/// The scripts written in a page of our own build, as a policy names them.
fn inline_script_hashes(page: &str) -> Vec<String> {
    let mut hashes = Vec::new();
    let mut rest = page;
    while let Some(start) = rest.find("<script") {
        rest = &rest[start..];
        let Some((tag, after)) = rest.split_once('>') else {
            break;
        };
        let Some((script, after)) = after.split_once("</script") else {
            break;
        };
        if !tag.contains(" src=") {
            let hash = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(script));
            hashes.push(format!("sha256-{hash}"));
        }
        rest = after;
    }
    hashes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_only_what_is_written_in_the_page() {
        let page = r#"<head><script>alert('Hello, world.');</script>
            <script src="/app/x.js"></script></head><script type="module">1</script>"#;
        assert_eq!(
            inline_script_hashes(page),
            [
                // The example of the specification.
                "sha256-qznLcsROx4GACP2dm0UCKCzCG+HiZ1guq6ZZDob/Tng=",
                "sha256-a4ayc/80/OGda4BO/1o/V0etpOqiLx1JwB5S3beHW0s=",
            ]
        );
        assert_eq!(
            inline_script_hashes("<p>no script</p><script>open"),
            [""; 0]
        );
    }

    #[test]
    fn the_app_runs_no_script_but_its_own() {
        let policy = app_policy(&["sha256-x".to_string()]);
        assert!(policy.contains("script-src 'self' 'sha256-x';"), "{policy}");
        assert!(!policy.contains("unsafe-eval"), "{policy}");
        assert_eq!(policy.matches("'unsafe-inline'").count(), 1, "{policy}");
        for policy in [policy.as_str(), INERT] {
            assert!(!policy.contains("  "), "{policy}");
            assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
        }
    }
}
