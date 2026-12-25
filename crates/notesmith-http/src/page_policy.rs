//! What a browser may do with the answers of the daemon.
//!
//! Notes can hold any HTML, and everything here is on the origin that may read and change the
//! vaults. So only the app may run script, and only its own.

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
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
pub(crate) async fn set_app_policy(mut request: Request, next: Next) -> Response {
    let path = request.uri().path().to_string();
    if path != "/app" && !path.starts_with("/app/") {
        return next.run(request).await;
    }
    if !path.starts_with("/app/_app/") {
        // The policy goes with the whole page. An answer such as "not modified" would come with
        // another one, and browsers may use that for the page they kept.
        for name in [
            header::IF_MODIFIED_SINCE,
            header::IF_NONE_MATCH,
            header::RANGE,
        ] {
            request.headers_mut().remove(name);
        }
    }
    let response = next.run(request).await;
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

    /// Written out, so that every change of a policy shows up here. Think about what a note could
    /// do with it.
    #[test]
    fn the_policies_are_these() {
        assert_eq!(
            app_policy(&["sha256-x".to_string()]),
            "default-src 'self'; script-src 'self' 'sha256-x'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: http: https:; media-src 'self' data: blob: http: https:; font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; frame-src https:; object-src 'none'; base-uri 'self'; form-action 'none'; frame-ancestors 'none'"
        );
        assert_eq!(
            INERT,
            "sandbox; default-src 'none'; img-src 'self' data: blob: http: https:; media-src 'self' data: blob: http: https:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
        );
    }

    #[test]
    fn the_embedded_app_has_the_same_policy() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../notesmith-tauri/tauri.conf.json")).unwrap();
        let embedded = config["app"]["security"]["csp"].as_object().unwrap();
        let served = app_policy(&[]);
        let served: std::collections::BTreeMap<_, _> = served
            .split("; ")
            .map(|directive| directive.split_once(' ').unwrap())
            .collect();
        assert_eq!(embedded.len(), served.len());
        for (name, sources) in embedded {
            assert_eq!(served[name.as_str()], sources, "{name}");
        }
    }
}
