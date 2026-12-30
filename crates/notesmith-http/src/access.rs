//! Which requests the daemon answers (ADR 0028).
//!
//! The daemon has no login, and every web page the user opens can send requests to it. One
//! layer around the whole router therefore looks at three headers that a page cannot set:
//!
//! - `Host`: the name the client used. A page whose own name is made to point at the daemon
//!   counts as "same origin" for the browser, so an unfamiliar name is refused. An IP address
//!   is always fine: a page gets there only when the daemon itself served it.
//! - `Origin`: the page that sent the request. It must be the app served by this daemon, the
//!   app embedded in the desktop shell, or listed in the configuration.
//! - `Sec-Fetch-Site`: whether the browser itself sees page and daemon as the same origin.
//!   It recognizes the app behind a proxy that replaces `Host`, and requests of other sites
//!   that carry no `Origin`, such as images, frames and links. Browsers send it to loopback
//!   and HTTPS addresses only.
//!
//! Command-line tools and local programs send neither `Origin` nor `Sec-Fetch-Site`. On this
//! computer nothing more is asked of them.
//!
//! Requests from other computers without an `Origin` need [`notesmith_config::CLIENT_HEADER`],
//! with any value. `may_go_without_origin` has the exceptions.

use std::{
    collections::HashSet,
    convert::Infallible,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

use arc_swap::ArcSwap;
use axum::{
    Json, Router,
    extract::{ConnectInfo, FromRequestParts, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use notesmith_config::DaemonConfig;
use tower::Service;
use tower_http::trace::TraceLayer;

use crate::page_policy;
use crate::server::SERVER_VERSION;

/// Origins of the frontend that the desktop shell embeds and uses with remote daemons. Some
/// webviews expose the custom protocol as a host below `localhost`.
const EMBEDDED_APP_ORIGINS: [&str; 3] = [
    "notesmith-app://localhost",
    "http://notesmith-app.localhost",
    "https://notesmith-app.localhost",
];

const CLIENT_HEADER: HeaderName = HeaderName::from_static(notesmith_config::CLIENT_HEADER);
const MCP_SESSION: HeaderName = HeaderName::from_static("mcp-session-id");

const SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");
const SEC_FETCH_MODE: HeaderName = HeaderName::from_static("sec-fetch-mode");
const SEC_FETCH_DEST: HeaderName = HeaderName::from_static("sec-fetch-dest");

/// A page can invent any number of host names, so the log stops at some point.
const MAX_LOGGED: usize = 100;
const MAX_SHOWN_CHARS: usize = 200;

/// A router behind the access check. It is not a [`Router`], so that nothing can be added to
/// it: a route added after the check would not be checked.
#[derive(Clone)]
pub struct GuardedRouter(Router);

impl GuardedRouter {
    pub fn new(routes: Router, policy: Arc<AccessPolicy>) -> Self {
        Self(
            // The check comes before the route.
            Router::new()
                .fallback_service(routes)
                .layer(middleware::from_fn_with_state(policy, guard))
                .layer(TraceLayer::new_for_http().make_span_with(span)),
        )
    }
}

/// For the log. Without the query, which can have what proves that a request may be answered.
fn span(request: &Request) -> tracing::Span {
    tracing::debug_span!("request", method = %request.method(), path = request.uri().path())
}

impl Service<Request> for GuardedRouter {
    type Response = Response;
    type Error = Infallible;
    type Future = <Router as Service<Request>>::Future;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        <Router as Service<Request>>::poll_ready(&mut self.0, context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        self.0.call(request)
    }
}

/// The host names and origins that may use the daemon.
#[derive(Debug)]
pub struct AccessPolicy {
    /// The host of the bind address: whoever set it means to use it.
    bind_host: Option<Host>,
    rules: ArcSwap<Rules>,
    /// Refusals that are in the log already.
    logged: Mutex<HashSet<String>>,
}

#[derive(Debug, PartialEq, Eq)]
struct Rules {
    hosts: Vec<Host>,
    origins: Vec<Origin>,
}

impl Default for AccessPolicy {
    fn default() -> Self {
        Self::new(&DaemonConfig::default())
    }
}

impl AccessPolicy {
    /// `config.bind` must be the address the daemon really binds.
    pub fn new(config: &DaemonConfig) -> Self {
        Self {
            bind_host: parse_authority(&config.bind).map(|(host, _)| host),
            rules: ArcSwap::from_pointee(Rules::from_config(config)),
            logged: Mutex::default(),
        }
    }

    /// Take over the lists of a changed configuration.
    pub fn reload(&self, config: &DaemonConfig) {
        let rules = Rules::from_config(config);
        if **self.rules.load() == rules {
            return;
        }
        self.rules.store(Arc::new(rules));
        self.logged.lock().expect("access log poisoned").clear();
        tracing::info!("applied the changed allowed_hosts and allowed_origins");
    }

    /// Whether other machines can reach the daemon while no host name is known for it.
    pub fn only_reachable_by_address(&self) -> bool {
        let Some(Host::Ip(bind)) = self.bind_host else {
            return false;
        };
        !bind.is_loopback() && self.rules.load().hosts.is_empty()
    }

    fn check(&self, request: &Request) -> Verdict {
        let headers = request.headers();
        let rules = self.rules.load();
        let host = self.check_host(request, &rules);

        let mut origins = headers.get_all(header::ORIGIN).iter();
        let Some(origin) = origins.next() else {
            return match host {
                Err(refusal) => Verdict::Refused(refusal, None),
                Ok(_) if started_by_other_site(request) => {
                    Verdict::Refused(Refusal::OtherSite(referring_site(headers)), None)
                }
                Ok(_) if !may_go_without_origin(request) => {
                    Verdict::Refused(Refusal::NoClientHeader, None)
                }
                Ok(_) => Verdict::Allowed(None),
            };
        };

        let refused =
            |refusal: fn(String) -> Refusal| Verdict::Refused(refusal(shown(origin)), None);
        if origins.next().is_some() {
            return refused(Refusal::OpaqueOrigin);
        }
        let Some(parsed) = origin.to_str().ok().and_then(Origin::parse) else {
            return refused(Refusal::OpaqueOrigin);
        };
        if rules.allows_origin(&parsed) {
            return match host {
                // The page may know why: it is allowed, only the name is not.
                Err(refusal) => Verdict::Refused(refusal, Some(origin.clone())),
                Ok(_) => Verdict::Allowed(Some(origin.clone())),
            };
        }
        let own_page = says_same_origin(headers)
            || (!names_other_site(headers)
                && request_authority(request).is_some_and(|a| parsed.is_served_at(&a)));
        match host {
            // Without a host nothing rules out a rebound name.
            Ok(Some(_)) if own_page || loads_app_file(request) => Verdict::Allowed(None),
            // The app opened under a name that is missing in the configuration.
            Err(refusal) if own_page => Verdict::Refused(refusal, None),
            _ => refused(Refusal::Origin),
        }
    }

    /// The address the request was sent to. A request without one cannot come from a browser.
    fn check_host(&self, request: &Request, rules: &Rules) -> Result<Option<Authority>, Refusal> {
        let hosts = request.headers().get_all(header::HOST);
        let uri = request
            .uri()
            .authority()
            .map(|authority| authority.as_str());
        if hosts.iter().next().is_none() && uri.is_none() {
            return Ok(None);
        }

        let refusal = || {
            let sent = hosts.iter().map(shown).chain(uri.map(shorten));
            Refusal::Host(sent.collect::<Vec<_>>().join(", "))
        };
        let authority = request_authority(request).ok_or_else(refusal)?;
        let host = &authority.0;
        let allowed = match host {
            Host::Ip(ip) => is_plain_address(ip),
            Host::Name(name) => name == "localhost",
        } || self.bind_host.as_ref() == Some(host)
            || rules.hosts.contains(host);
        if allowed {
            Ok(Some(authority))
        } else {
            Err(refusal())
        }
    }

    fn log_once(&self, refusal: &Refusal) {
        let mut logged = self.logged.lock().expect("access log poisoned");
        if logged.len() > MAX_LOGGED || !logged.insert(refusal.key()) {
            return;
        }
        if logged.len() > MAX_LOGGED {
            tracing::warn!("refused requests of many hosts and origins; no more are logged");
        } else {
            tracing::warn!("refused a request: {}", refusal.message());
        }
    }
}

impl Rules {
    fn from_config(config: &DaemonConfig) -> Self {
        let hosts = config.allowed_hosts.iter().filter_map(|entry| {
            let host = match parse_authority(entry.trim()) {
                Some((host, None)) => Some(host),
                _ => None,
            };
            if host.is_none() {
                tracing::error!(
                    "ignored {entry:?} in allowed_hosts: expected a host name without scheme and port, such as notes.example.com"
                );
            }
            host
        });
        let origins = config.allowed_origins.iter().filter_map(|entry| {
            let trimmed = entry.trim();
            let origin = Origin::parse(trimmed.strip_suffix('/').unwrap_or(trimmed));
            if origin.is_none() {
                tracing::error!(
                    "ignored {entry:?} in allowed_origins: expected scheme, host and port, such as http://localhost:5173"
                );
            }
            origin
        });
        Self {
            hosts: hosts.collect(),
            origins: origins.collect(),
        }
    }

    fn allows_origin(&self, origin: &Origin) -> bool {
        self.origins.contains(origin)
            || EMBEDDED_APP_ORIGINS
                .iter()
                .any(|own| Origin::parse(own).as_ref() == Some(origin))
    }
}

/// The header value is the origin of a page that is not served by the daemon and may read
/// the answer.
enum Verdict {
    Allowed(Option<HeaderValue>),
    Refused(Refusal, Option<HeaderValue>),
}

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Host(String),
    Origin(String),
    /// `null`, which any page can send, or no origin at all. It cannot be listed.
    OpaqueOrigin(String),
    OtherSite(String),
    /// From another computer.
    NoClientHeader,
}

impl Refusal {
    fn code(&self) -> &'static str {
        match self {
            Self::Host(_) => "host_not_allowed",
            Self::Origin(_) | Self::OpaqueOrigin(_) | Self::OtherSite(_) => "origin_not_allowed",
            Self::NoClientHeader => "client_header_missing",
        }
    }

    fn message(&self) -> String {
        const WHERE: &str = "in the [daemon] section of Notesmith's config.toml";
        match self {
            Self::Host(host) => format!(
                "This daemon does not know the host name '{host}'. To reach it under that name, add the name, without a port, to allowed_hosts {WHERE}."
            ),
            Self::Origin(origin) => format!(
                "Pages of the origin '{origin}' may not use this daemon. To allow them, add the origin to allowed_origins {WHERE}. An MCP client that sends an origin needs that too, and Notesmith itself only behind a proxy without HTTPS that replaces the Host header."
            ),
            Self::OpaqueOrigin(origin) => format!(
                "A page with the origin '{origin}' may not use this daemon, and allowed_origins {WHERE} cannot allow it, because any site can send that."
            ),
            Self::OtherSite(site) => format!(
                "Another site ({site}) may not embed or load this. Only Notesmith's own app, and scripts of the origins listed as allowed_origins {WHERE}, may use this daemon."
            ),
            Self::NoClientHeader => "Requests from other computers must have the header X-Notesmith-Client-Version, with any value. For curl, add: -H 'X-Notesmith-Client-Version: 1'. An older Notesmith app, command line or web clipper needs an update.".to_string(),
        }
    }

    fn key(&self) -> String {
        format!("{self:?}")
    }
}

/// Every request passes this, whatever its route.
async fn guard(State(policy): State<Arc<AccessPolicy>>, request: Request, next: Next) -> Response {
    let verdict = policy.check(&request);
    let (origin, preflight) = match &verdict {
        Verdict::Allowed(Some(origin)) | Verdict::Refused(_, Some(origin)) => {
            (Some(origin.clone()), preflight_response(&request))
        }
        _ => (None, None),
    };

    // A preflight changes nothing, and without an answer to it an allowed page would not see
    // why its request is refused.
    let mut response = match (preflight, verdict) {
        (Some(response), _) => response,
        (None, Verdict::Allowed(_)) => next.run(request).await,
        (None, Verdict::Refused(refusal, _)) => {
            policy.log_once(&refusal);
            let body = serde_json::json!({
                "error": refusal.code(),
                "message": refusal.message(),
            });
            let mut response = (StatusCode::FORBIDDEN, Json(body)).into_response();
            if matches!(refusal, Refusal::NoClientHeader) {
                // Without it, an older command line says that this is no daemon, and not what is
                // missing.
                let version = HeaderValue::from_static(env!("CARGO_PKG_VERSION"));
                response.headers_mut().insert(SERVER_VERSION, version);
            }
            response
        }
    };

    let headers = response.headers_mut();
    if let Some(origin) = origin {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("*"),
        );
    }
    headers.append(header::VARY, HeaderValue::from_static("origin"));
    // Browsers send no Sec-Fetch-Site to a plain HTTP address in the network, so other sites can
    // open a note there. This keeps it from running script, and the app out of their frames.
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(page_policy::INERT));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// Allow what the page asks for, when the request is a CORS preflight.
fn preflight_response(request: &Request) -> Option<Response> {
    let asked = request.headers();
    let method = asked.get(header::ACCESS_CONTROL_REQUEST_METHOD)?;
    if request.method() != Method::OPTIONS {
        return None;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_METHODS, method.clone());
    if let Some(names) = asked.get(header::ACCESS_CONTROL_REQUEST_HEADERS) {
        headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, names.clone());
    }
    Some(response)
}

/// Proof that a request came straight from a program on the computer of the daemon. A handler
/// that takes it answers no other request.
///
/// The peer alone does not show that: behind a proxy on this computer every request has a
/// loopback peer. The proxy gives itself away when it passes the name on that the client used,
/// or says for whom it asks. Headers can only take the permission away, never give it. A proxy
/// that does neither cannot be told from a local program.
#[derive(Debug)]
pub struct FromThisComputer(());

impl FromThisComputer {
    pub(crate) const ADD_REFUSAL: &str = "Vaults can only be added on the computer where the Notesmith daemon runs, and this request came from elsewhere or through a proxy. Add the vault with the app on that computer, or add a section [vaults.<name>] with the path of the folder to Notesmith's config.toml there. In a container only config.toml works. The daemon takes the change over without a restart.";

    pub(crate) const DELETE_REFUSAL: &str = "The files of a vault can only be deleted on the computer where the Notesmith daemon runs, and this request came from elsewhere or through a proxy. Remove the vault without its files, and delete the folder on that computer.";

    /// The answer to a request from elsewhere.
    pub(crate) fn refusal(message: &str) -> (StatusCode, Json<serde_json::Value>) {
        let body = serde_json::json!({ "error": "only_from_this_computer", "message": message });
        (StatusCode::FORBIDDEN, Json(body))
    }

    pub(crate) fn check(parts: &Parts) -> Option<Self> {
        let ConnectInfo(peer) = parts.extensions.get::<ConnectInfo<SocketAddr>>()?;
        // An IPv6 socket shows IPv4 peers as `::ffff:127.0.0.1`.
        let local_peer = peer.ip().to_canonical().is_loopback();
        let local_host = match authority(&parts.uri, &parts.headers)?.0 {
            Host::Ip(ip) => ip.is_loopback(),
            Host::Name(name) => name == "localhost",
        };
        let forwarded = parts.headers.keys().any(added_by_proxy);
        (local_peer && local_host && !forwarded).then_some(Self(()))
    }

    #[cfg(test)]
    pub(crate) fn assumed() -> Self {
        Self(())
    }
}

impl<S: Sync> FromRequestParts<S> for FromThisComputer {
    type Rejection = (StatusCode, Json<serde_json::Value>);

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Self::check(parts).ok_or_else(|| Self::refusal(Self::ADD_REFUSAL))
    }
}

/// Whether proxies send this header to say for whom they ask.
fn added_by_proxy(header: &HeaderName) -> bool {
    let name = header.as_str();
    const NAMES: [&str; 7] = [
        "forwarded",
        "via",
        "x-real-ip",
        "x-client-ip",
        "cf-connecting-ip",
        "true-client-ip",
        "fly-client-ip",
    ];
    NAMES.contains(&name)
        || ["x-forwarded", "x-original-", "x-envoy-", "tailscale-"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Host {
    Ip(IpAddr),
    Name(String),
}

type Authority = (Host, Option<u16>);

#[derive(Debug, PartialEq, Eq)]
struct Origin {
    scheme: String,
    host: Host,
    /// `None` when it is the default port of the scheme.
    port: Option<u16>,
}

impl Origin {
    fn parse(origin: &str) -> Option<Self> {
        let (scheme, authority) = origin.split_once("://")?;
        let mut chars = scheme.chars();
        if !chars.next()?.is_ascii_alphabetic()
            || !chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            return None;
        }
        let scheme = scheme.to_ascii_lowercase();
        let (host, port) = parse_authority(authority)?;
        let port = port.filter(|port| Some(*port) != default_port(&scheme));
        Some(Self { scheme, host, port })
    }

    /// Whether the page came from the address the request goes to. The scheme does not
    /// matter: behind a proxy that ends TLS the daemon cannot know it.
    fn is_served_at(&self, (host, port): &Authority) -> bool {
        let default = default_port(&self.scheme);
        default.is_some() && self.host == *host && self.port == port.filter(|p| Some(*p) != default)
    }
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}

/// Parse `host` or `host:port`, and nothing else.
fn parse_authority(authority: &str) -> Option<Authority> {
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (address, rest) = rest.split_once(']')?;
        let host = Host::Ip(address.parse::<Ipv6Addr>().ok()?.into());
        match rest {
            "" => (host, None),
            _ => (host, Some(rest.strip_prefix(':')?)),
        }
    } else {
        let (name, port) = match authority.split_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (authority, None),
        };
        // `localhost.` is the same name, written in full.
        let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
        let host = match name.parse::<Ipv4Addr>() {
            Ok(address) => Host::Ip(address.into()),
            Err(_) => Host::Name(name),
        };
        if let Host::Name(name) = &host
            && (name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
        {
            return None;
        }
        (host, port)
    };
    let port = match port {
        // `parse` would accept a sign.
        Some(port) if port.bytes().all(|b| b.is_ascii_digit()) => Some(port.parse().ok()?),
        Some(_) => return None,
        None => None,
    };
    Some((host, port))
}

/// Browsers do not count `0.0.0.0`, `[::]` and `[::ffff:127.0.0.1]` as loopback, and so leave
/// out `Sec-Fetch-Site`, although they lead to this machine.
fn is_plain_address(ip: &IpAddr) -> bool {
    let mapped = matches!(ip, IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some());
    !ip.is_unspecified() && !mapped
}

/// The one address in `Host` and the request line, or `None` when there are several.
fn request_authority(request: &Request) -> Option<Authority> {
    authority(request.uri(), request.headers())
}

fn authority(uri: &Uri, headers: &HeaderMap) -> Option<Authority> {
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = match hosts.next() {
        Some(host) => Some(parse_authority(host.to_str().ok()?)?),
        None => None,
    };
    if hosts.next().is_some() {
        return None;
    }
    let Some(uri) = uri.authority() else {
        return host;
    };
    let uri = parse_authority(uri.as_str())?;
    match host {
        Some(host) if host != uri => None,
        _ => Some(uri),
    }
}

/// Whether a request without an `Origin` may be answered. `Host` and `Sec-Fetch-Site` were fine.
fn may_go_without_origin(request: &Request) -> bool {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>();
    // Every connection has an address. Without one, the request was made in this process.
    peer.is_none_or(|ConnectInfo(peer)| is_this_computer(peer.ip()))
        || request.headers().contains_key(CLIENT_HEADER)
        || needs_no_client_header(request)
        || has_what_mcp_clients_send(request)
}

/// Whether a connection from this address counts as one from the same computer. The address of
/// this computer in the network does not.
fn is_this_computer(peer: IpAddr) -> bool {
    // An IPv6 socket shows IPv4 peers as `::ffff:127.0.0.1`.
    peer.to_canonical().is_loopback()
}

/// For what a browser loads by itself, and for what says no more than that there is a daemon.
fn needs_no_client_header(request: &Request) -> bool {
    let is_read = matches!(*request.method(), Method::GET | Method::HEAD);
    // The files of the app are the same for everybody.
    is_read
        && (is_app_path(request)
            || request.uri().path() == "/ping"
            || is_file_path(request.uri().path()))
}

/// `/api/v/{vault}/file/{path}`, which has a proof in its query.
fn is_file_path(path: &str) -> bool {
    let vault_and_rest = path.strip_prefix("/api/v/").and_then(|p| p.split_once('/'));
    vault_and_rest.is_some_and(|(_, rest)| rest.starts_with("file/"))
}

/// MCP clients cannot always be told to send a header. At their addresses, a `POST` with JSON or
/// the id of a session is enough.
fn has_what_mcp_clients_send(request: &Request) -> bool {
    let path = request.uri().path();
    if !path.starts_with("/mcp/") && !path.starts_with("/mcp-ro/") {
        return false;
    }
    let headers = request.headers();
    let mut types = headers.get_all(header::CONTENT_TYPE).iter();
    let content_type = types.next().and_then(|value| value.to_str().ok());
    let essence = content_type.and_then(|value| value.split(';').next());
    let is_json = essence.is_some_and(|it| it.trim().eq_ignore_ascii_case("application/json"));
    headers.contains_key(MCP_SESSION)
        || request.method() == Method::POST && is_json && types.next().is_none()
}

/// Whether the browser says that something other than the app, or the user, started this.
fn names_other_site(headers: &HeaderMap) -> bool {
    headers
        .get_all(SEC_FETCH_SITE)
        .iter()
        .any(|site| site != "same-origin" && site != "none")
}

/// Whether the browser vouches that the page came from the address it sends this to, whatever
/// a proxy made of `Host`. Pages cannot set the header. A page that rebinds its own name is
/// same-origin too, so `Host` has to pass as well.
fn says_same_origin(headers: &HeaderMap) -> bool {
    let mut sites = headers.get_all(SEC_FETCH_SITE).iter();
    sites.next().is_some_and(|site| site == "same-origin") && sites.next().is_none()
}

/// Browsers send `Origin` with module scripts and fonts. Without `Sec-Fetch-Site` the app
/// behind a proxy that replaces `Host` looks like another page. Its files are the same for
/// everybody, and with them it can at least show what is refused.
fn loads_app_file(request: &Request) -> bool {
    request.method() == Method::GET
        && is_app_path(request)
        && !request.headers().contains_key(SEC_FETCH_SITE)
}

fn is_app_path(request: &Request) -> bool {
    let path = request.uri().path();
    path == "/app" || path.starts_with("/app/")
}

/// Other sites may only link to the app: its files are the same for everybody, and opening
/// them changes nothing.
fn started_by_other_site(request: &Request) -> bool {
    let headers = request.headers();
    let is = |name: HeaderName, value: &str| headers.get(name).is_some_and(|found| found == value);
    let opens_app = request.method() == Method::GET
        && is_app_path(request)
        && is(SEC_FETCH_MODE, "navigate")
        && is(SEC_FETCH_DEST, "document");
    names_other_site(headers) && !opens_app
}

/// The site in `Referer`, for the log. The page can leave it out.
fn referring_site(headers: &HeaderMap) -> String {
    let referrer = headers.get(header::REFERER).and_then(|r| r.to_str().ok());
    let site = referrer.and_then(|url| {
        let (scheme, rest) = url.split_once("://")?;
        let authority = rest.split(['/', '?', '#']).next()?;
        Some(shorten(&format!("{scheme}://{authority}")))
    });
    site.unwrap_or_else(|| "unknown".to_string())
}

fn shown(value: &HeaderValue) -> String {
    shorten(&String::from_utf8_lossy(value.as_bytes()))
}

/// Text of a client, fit for a line of the log.
fn shorten(text: &str) -> String {
    text.chars()
        .take(MAX_SHOWN_CHARS)
        .flat_map(char::escape_debug)
        .collect()
}

#[cfg(test)]
mod tests {
    use axum::body::Body;

    use super::*;

    fn is_local(peer: Option<&str>, headers: &[(&str, &str)]) -> bool {
        let mut request = Request::builder().uri("/api/app/vaults");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let (mut parts, _) = request.body(Body::empty()).unwrap().into_parts();
        if let Some(peer) = peer {
            let peer: SocketAddr = peer.parse().unwrap();
            parts.extensions.insert(ConnectInfo(peer));
        }
        FromThisComputer::check(&parts).is_some()
    }

    #[test]
    fn only_loopback_peers_are_on_this_computer() {
        let host = [("host", "127.0.0.1:27183")];
        for peer in [
            "127.0.0.1:5000",
            "127.8.9.1:5000",
            "[::1]:5000",
            "[::ffff:127.0.0.1]:5000",
        ] {
            assert!(is_local(Some(peer), &host), "{peer}");
        }
        for peer in [
            "192.168.1.5:5000",
            "100.64.0.7:5000",
            "10.88.0.1:5000",
            "0.0.0.0:5000",
            "[::]:5000",
            "[fe80::1]:5000",
            "[fd7a:115c:a1e0::1]:5000",
            "[::ffff:192.168.1.5]:5000",
        ] {
            assert!(!is_local(Some(peer), &host), "{peer}");
        }
        assert!(!is_local(None, &host), "unknown peer");
    }

    #[test]
    fn a_request_through_a_proxy_is_not_from_this_computer() {
        let peer = Some("127.0.0.1:5000");
        for host in ["localhost", "LOCALHOST.:27183", "127.0.0.1", "[::1]:27183"] {
            assert!(is_local(peer, &[("host", host)]), "{host}");
        }
        for host in [
            "notes.example.com",
            "server:27183",
            "localhost.example.com",
            "192.168.1.5:27183",
            "0.0.0.0:27183",
            "[::]:27183",
            "127.0.0.1@example.com",
            "",
        ] {
            assert!(!is_local(peer, &[("host", host)]), "{host}");
        }
        assert!(!is_local(peer, &[]), "no host");
        let two = [("host", "localhost"), ("host", "notes.example.com")];
        assert!(!is_local(peer, &two), "two hosts");

        for header in [
            "Forwarded",
            "Via",
            "X-Forwarded-For",
            "X-Forwarded-Host",
            "X-Forwarded-Proto",
            "X-Real-IP",
            "X-Client-IP",
            "X-Original-Forwarded-For",
            "X-Original-Host",
            "X-Envoy-External-Address",
            "CF-Connecting-IP",
            "True-Client-IP",
            "Fly-Client-IP",
            "Tailscale-User-Login",
        ] {
            // Not even when it names this computer.
            for value in ["127.0.0.1", ""] {
                let headers = [("host", "localhost"), (header, value)];
                assert!(!is_local(peer, &headers), "{header}: {value:?}");
            }
        }
    }

    #[test]
    fn no_header_makes_a_remote_request_local() {
        for header in ["Forwarded", "X-Forwarded-For", "X-Real-IP", "Origin"] {
            let headers = [("host", "localhost:27183"), (header, "127.0.0.1")];
            assert!(!is_local(Some("192.168.1.5:5000"), &headers), "{header}");
        }
    }

    fn policy(bind: &str, hosts: &[&str], origins: &[&str]) -> AccessPolicy {
        let list = |entries: &[&str]| entries.iter().map(|entry| entry.to_string()).collect();
        AccessPolicy::new(&DaemonConfig {
            bind: bind.to_string(),
            allowed_hosts: list(hosts),
            allowed_origins: list(origins),
            ..Default::default()
        })
    }

    fn local() -> AccessPolicy {
        policy("127.0.0.1:27183", &[], &[])
    }

    fn request(method: &str, path: &str, headers: &[(&str, &str)]) -> Request {
        let mut request = Request::builder().method(method).uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.body(Body::empty()).unwrap()
    }

    const FAR: &str = "192.168.1.5:5000";
    const HOST_HEADER: (&str, &str) = ("host", "192.168.1.9:27183");

    fn from(peer: &str, method: &str, path: &str, headers: &[(&str, &str)]) -> &'static str {
        let mut request = request(method, path, headers);
        let peer: SocketAddr = peer.parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        outcome(&local(), &request)
    }

    const METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

    #[test]
    fn requests_from_other_computers_need_the_client_header() {
        for peer in [
            FAR,
            "10.88.0.1:5000",
            "[fe80::1]:5000",
            "[fd7a:115c:a1e0::1]:5000",
            "[::ffff:192.168.1.5]:5000",
            "0.0.0.0:5000",
            "[::]:5000",
        ] {
            for method in METHODS {
                for path in ["/api/status", "/api/v/work/notes", "/unknown", "/"] {
                    let bare = from(peer, method, path, &[HOST_HEADER]);
                    assert_eq!(bare, CLIENT, "{peer} {method} {path}");
                    // What Host and proxies say does not count.
                    for more in [
                        ("x-forwarded-for", "127.0.0.1"),
                        ("sec-fetch-site", "none"),
                        ("sec-fetch-site", "same-origin"),
                        ("content-type", "application/json"),
                        ("mcp-session-id", "a"),
                    ] {
                        let headers = [("host", "localhost:27183"), more];
                        let answer = from(peer, method, path, &headers);
                        assert_eq!(answer, CLIENT, "{peer} {method} {path} {more:?}");
                    }
                    for value in ["0.1.0", "1", ""] {
                        let headers = [HOST_HEADER, ("X-Notesmith-Client-Version", value)];
                        let answer = from(peer, method, path, &headers);
                        assert_eq!(answer, "ok", "{peer} {method} {path}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_same_computer_needs_no_header() {
        for peer in [
            "127.0.0.1:5000",
            "127.8.9.1:5000",
            "[::1]:5000",
            "[::ffff:127.0.0.1]:5000",
        ] {
            for method in METHODS {
                for host in ["localhost:27183", "127.0.0.1:27183", "192.168.1.9:27183"] {
                    let headers = [("host", host)];
                    let answer = from(peer, method, "/api/v/work/notes", &headers);
                    assert_eq!(answer, "ok", "{peer} {method} {host}");
                }
            }
        }
    }

    /// The header does not open what the other checks refuse, and an origin that passed them is
    /// as good as the header.
    #[test]
    fn the_client_header_does_not_replace_the_other_checks() {
        let client = ("x-notesmith-client-version", "1");
        let check = |headers: &[(&str, &str)]| from(FAR, "GET", "/api/status", headers);
        assert_eq!(check(&[("host", "foreign.example"), client]), HOST);
        let foreign = ("origin", "http://foreign.example");
        assert_eq!(check(&[HOST_HEADER, foreign, client]), ORIGIN);
        assert_eq!(check(&[HOST_HEADER, foreign]), ORIGIN);
        assert_eq!(check(&[HOST_HEADER, ("origin", "null"), client]), ORIGIN);
        let other_site = ("sec-fetch-site", "cross-site");
        assert_eq!(check(&[HOST_HEADER, other_site, client]), ORIGIN);
        for origin in ["http://192.168.1.9:27183", "notesmith-app://localhost"] {
            assert_eq!(check(&[HOST_HEADER, ("origin", origin)]), "ok", "{origin}");
        }
    }

    #[test]
    fn what_a_browser_loads_by_itself_needs_no_client_header() {
        for path in [
            "/ping",
            "/app",
            "/app/",
            "/app/settings",
            "/app/_app/immutable/a.js",
            "/api/v/work/file/a.png",
            "/api/v/work/file/b/a.png",
        ] {
            for method in METHODS {
                let expected = match method {
                    "GET" | "HEAD" => "ok",
                    _ => CLIENT,
                };
                let answer = from(FAR, method, path, &[HOST_HEADER]);
                assert_eq!(answer, expected, "{method} {path}");
            }
        }
        for path in [
            "/ping/",
            "/pings",
            "/application",
            "//app/",
            "/api/v/work/files",
            "/api/v/work/file",
            "/api/v/work/notes/file/a.md",
            "/api/v/file/notes",
            "/api/v/work/%66ile/a.png",
            "/api/v/work/events",
        ] {
            let answer = from(FAR, "GET", path, &[HOST_HEADER]);
            assert_eq!(answer, CLIENT, "{path}");
        }
    }

    #[test]
    fn mcp_clients_need_nothing_new() {
        for path in ["/mcp/work", "/mcp-ro/work"] {
            let check = |method, more: &[(&str, &str)]| {
                from(FAR, method, path, &[&[HOST_HEADER][..], more].concat())
            };
            for json in [
                "application/json",
                "Application/JSON",
                "application/json; charset=utf-8",
                "application/json;charset=utf-8",
                " application/json ; a=b",
            ] {
                assert_eq!(check("POST", &[("content-type", json)]), "ok", "{json}");
                assert_eq!(check("GET", &[("content-type", json)]), CLIENT, "{json}");
            }
            for other in [
                "text/plain",
                "application/x-www-form-urlencoded",
                "multipart/form-data; boundary=application/json",
                "text/plain; application/json",
                "text/plain;application/json",
                "text/plain, application/json",
                "application/json, text/plain",
                "application/jsonp",
                "application/json-rpc",
                "",
            ] {
                let answer = check("POST", &[("content-type", other)]);
                assert_eq!(answer, CLIENT, "{other}");
            }
            let two = ["text/plain", "application/json"].map(|value| ("content-type", value));
            assert_eq!(check("POST", &two), CLIENT);
            assert_eq!(check("POST", &[two[1], two[0]]), CLIENT);
            assert_eq!(check("POST", &[]), CLIENT);
            let accept = ("accept", "application/json, text/event-stream");
            assert_eq!(check("GET", &[accept]), CLIENT);
            for method in ["GET", "POST", "DELETE"] {
                assert_eq!(check(method, &[("mcp-session-id", "a")]), "ok", "{method}");
            }
        }
        let session = [HOST_HEADER, ("mcp-session-id", "a")];
        for path in ["/mcp", "/mcpx/work", "/api/v/mcp/notes"] {
            assert_eq!(from(FAR, "POST", path, &session), CLIENT, "{path}");
        }
    }

    #[tokio::test]
    async fn a_request_without_the_client_header_is_refused_before_the_route() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let handled = Arc::new(AtomicUsize::new(0));
        let count = handled.clone();
        let handler = move || {
            count.fetch_add(1, Ordering::Relaxed);
            async { "a" }
        };
        let routes = Router::new().route("/api/there", axum::routing::any(handler));
        let mut router = GuardedRouter::new(routes, Arc::new(local()));
        let mut answers = Vec::new();
        for path in ["/api/there", "/api/there?q=a", "/api/nothing"] {
            let mut asked = request("GET", path, &[HOST_HEADER]);
            let peer: SocketAddr = FAR.parse().unwrap();
            asked.extensions_mut().insert(ConnectInfo(peer));
            let (parts, body) = router.call(asked).await.unwrap().into_parts();
            let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            assert_eq!(parts.status, 403);
            assert!(!parts.headers.contains_key("access-control-allow-origin"));
            assert!(parts.headers.contains_key("x-notesmith-server-version"));
            answers.push((format!("{:?}", parts.headers), body));
        }
        for answer in &answers {
            assert_eq!(answer, &answers[0]);
        }
        assert_eq!(handled.load(Ordering::Relaxed), 0);
        let body: serde_json::Value = serde_json::from_slice(&answers[0].1).unwrap();
        assert_eq!(body["error"], CLIENT);
        let message = body["message"].as_str().unwrap();
        assert!(message.contains("X-Notesmith-Client-Version"), "{message}");
    }

    #[tokio::test]
    async fn only_an_allowed_origin_is_told_that_it_may_send_the_client_header() {
        let mut router = GuardedRouter::new(Router::new(), Arc::new(local()));
        for (origin, allowed) in [
            ("http://foreign.example", false),
            ("null", false),
            ("notesmith-app://localhost", true),
        ] {
            let mut asked = request(
                "OPTIONS",
                "/api/status",
                &[
                    HOST_HEADER,
                    ("origin", origin),
                    ("access-control-request-method", "GET"),
                    (
                        "access-control-request-headers",
                        "x-notesmith-client-version",
                    ),
                ],
            );
            let peer: SocketAddr = FAR.parse().unwrap();
            asked.extensions_mut().insert(ConnectInfo(peer));
            let answer = router.call(asked).await.unwrap();
            let headers = answer.headers();
            assert_eq!(answer.status(), if allowed { 204 } else { 403 }, "{origin}");
            let named = headers.contains_key("access-control-allow-headers");
            assert_eq!(named, allowed, "{origin}");
            let named = headers.contains_key("access-control-allow-origin");
            assert_eq!(named, allowed, "{origin}");
        }
    }

    /// `ok`, or the code of the refusal.
    fn outcome(policy: &AccessPolicy, request: &Request) -> &'static str {
        match policy.check(request) {
            Verdict::Allowed(_) => "ok",
            Verdict::Refused(refusal, _) => refusal.code(),
        }
    }

    /// Every case holds for reads and writes alike.
    fn assert_table(policy: &AccessPolicy, cases: &[(&[(&str, &str)], &str)]) {
        for (headers, expected) in cases {
            for method in ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"] {
                let request = request(method, "/api/v/work/notes", headers);
                assert_eq!(outcome(policy, &request), *expected, "{method} {headers:?}");
            }
        }
    }

    /// The query of a file can have its proof.
    #[tokio::test]
    async fn the_log_has_the_path_of_a_request_and_not_its_query() {
        #[derive(Clone, Default)]
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend(text);
                Ok(text.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        let _second = crate::test_log::second_listener();
        let _guard = tracing::subscriber::set_default(subscriber);
        let mut router = GuardedRouter::new(Router::new(), Arc::new(local()));
        let asked = request("GET", "/api/some/path?k=secret", &[]);
        // As another test can do it at any time: the first to be here is a thread that nobody listens to.
        let other = std::thread::spawn(|| drop(span(&request("GET", "/", &[]))));
        other.join().unwrap();
        router.call(asked).await.unwrap();
        let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(log.contains("/api/some/path"), "{log}");
        assert!(!log.contains("secret"), "{log}");
    }

    const HOST: &str = "host_not_allowed";
    const ORIGIN: &str = "origin_not_allowed";
    const CLIENT: &str = "client_header_missing";

    #[test]
    fn hosts_of_a_local_daemon() {
        let cases: &[(&[(&str, &str)], &str)] = &[
            (&[], "ok"),
            (&[("host", "127.0.0.1:27183")], "ok"),
            (&[("host", "127.0.0.1")], "ok"),
            (&[("host", "localhost:27183")], "ok"),
            (&[("host", "LocalHost:27183")], "ok"),
            (&[("host", "localhost.:27183")], "ok"),
            (&[("host", "[::1]:27183")], "ok"),
            // Forwarded ports and addresses in the network.
            (&[("host", "localhost:9000")], "ok"),
            (&[("host", "100.64.0.10:27183")], "ok"),
            (&[("host", "[fd7a::1]:27183")], "ok"),
            (&[("host", "foreign.example:27183")], HOST),
            (&[("host", "localhost.foreign.example")], HOST),
            (&[("host", "127.0.0.1.foreign.example")], HOST),
            (&[("host", "foreign.localhost:27183")], HOST),
            (&[("host", "2130706433")], HOST),
            (&[("host", "127.0.0.01")], HOST),
            (&[("host", "0.0.0.0:27183")], HOST),
            (&[("host", "[::]:27183")], HOST),
            (&[("host", "[::ffff:127.0.0.1]:27183")], HOST),
            (&[("host", "")], HOST),
            (&[("host", ":27183")], HOST),
            (&[("host", "127.0.0.1:")], HOST),
            (&[("host", "127.0.0.1:+80")], HOST),
            (&[("host", "127.0.0.1:27183:27183")], HOST),
            (&[("host", "user@127.0.0.1:27183")], HOST),
            (&[("host", "127.0.0.1/foreign.example")], HOST),
            (&[("host", "127.0.0.1, foreign.example")], HOST),
            (&[("host", "127.0.0.1"), ("host", "foreign.example")], HOST),
            (&[("host", "127.0.0.1"), ("host", "127.0.0.1")], HOST),
        ];
        assert_table(&local(), cases);
    }

    #[test]
    fn origins_of_a_local_daemon() {
        let at = |origin| [("host", "127.0.0.1:27183"), ("origin", origin)];
        for (origin, expected) in [
            ("http://127.0.0.1:27183", "ok"),
            ("HTTP://127.0.0.1:27183", "ok"),
            ("notesmith-app://localhost", "ok"),
            ("http://notesmith-app.localhost", "ok"),
            ("https://notesmith-app.localhost", "ok"),
            ("null", ORIGIN),
            ("", ORIGIN),
            ("http://foreign.example", ORIGIN),
            ("https://127.0.0.1.foreign.example", ORIGIN),
            // Another local web app is another origin, on whatever name.
            ("http://127.0.0.1", ORIGIN),
            ("http://127.0.0.1:5173", ORIGIN),
            ("http://localhost:5173", ORIGIN),
            ("http://localhost:27183", ORIGIN),
            ("http://notesmith-app.localhost:8000", ORIGIN),
            ("notesmith-app://foreign.example", ORIGIN),
            // The origin of every Tauri app, not only of this one.
            ("tauri://localhost", ORIGIN),
            ("file://", ORIGIN),
            ("http://127.0.0.1:27183/", ORIGIN),
            ("http://foreign.example@127.0.0.1:27183", ORIGIN),
            ("ftp://127.0.0.1:27183", ORIGIN),
            ("chrome-extension://abcdefghijklmnop", ORIGIN),
        ] {
            assert_table(&local(), &[(&at(origin), expected)]);
        }
        let repeated = [
            ("host", "127.0.0.1:27183"),
            ("origin", "http://127.0.0.1:27183"),
            ("origin", "http://foreign.example"),
        ];
        assert_table(&local(), &[(&repeated, ORIGIN)]);
    }

    /// A page of an unfamiliar name is refused, although page and request agree.
    #[test]
    fn a_foreign_name_for_this_daemon_is_refused() {
        let headers = [
            ("host", "foreign.example:27183"),
            ("origin", "http://foreign.example:27183"),
            ("sec-fetch-site", "same-origin"),
        ];
        assert_table(
            &local(),
            &[
                (&headers, HOST),
                (&headers[..1], HOST),
                (&headers[1..], ORIGIN),
            ],
        );
    }

    #[test]
    fn the_request_line_can_name_the_host() {
        let named = |uri, headers| outcome(&local(), &request("GET", uri, headers));
        assert_eq!(named("http://127.0.0.1:27183/ping", &[]), "ok");
        assert_eq!(named("http://foreign.example/ping", &[]), HOST);
        let host = [("host", "127.0.0.1:27183")];
        assert_eq!(named("http://127.0.0.1:27183/ping", &host), "ok");
        assert_eq!(named("http://foreign.example/ping", &host), HOST);
        // Both may be fine by themselves, but only one of them can be what the client used.
        let others = ["foreign.example", "localhost:27183", "127.0.0.1:9000"];
        let others = others.map(|other| [("host", other)]);
        for other in &others {
            let uri = "http://127.0.0.1:27183/ping";
            assert_eq!(named(uri, other), HOST, "{other:?}");
        }
    }

    #[test]
    fn requests_without_origin_that_another_site_started() {
        let fetch = |site, mode, dest| {
            [
                ("host", "127.0.0.1:27183"),
                ("sec-fetch-site", site),
                ("sec-fetch-mode", mode),
                ("sec-fetch-dest", dest),
            ]
        };
        let check = |method, path, headers: &[(&str, &str)]| {
            outcome(&local(), &request(method, path, headers))
        };
        for (site, expected) in [
            ("same-origin", "ok"),
            ("none", "ok"),
            ("same-site", ORIGIN),
            ("cross-site", ORIGIN),
            ("something-new", ORIGIN),
        ] {
            let image = fetch(site, "no-cors", "image");
            assert_eq!(check("GET", "/api/v/work/notes", &image), expected);
            assert_eq!(check("GET", "/app/logo.png", &image), expected);
            let frame = fetch(site, "navigate", "iframe");
            assert_eq!(check("GET", "/app/", &frame), expected);
            let link = fetch(site, "navigate", "document");
            assert_eq!(check("GET", "/api/status", &link), expected);
            assert_eq!(check("GET", "/application", &link), expected);
            assert_eq!(check("POST", "/app/", &link), expected);
            for mode in ["no-cors", "cors", "same-origin"] {
                let fetched = fetch(site, mode, "document");
                assert_eq!(check("GET", "/app/", &fetched), expected, "{mode}");
            }
            // A link to the app opens it.
            assert_eq!(check("GET", "/app", &link), "ok");
            assert_eq!(check("GET", "/app/settings", &link), "ok");
        }
    }

    /// nginx sends the address in `proxy_pass` as `Host`; other setups drop the port.
    #[test]
    fn the_app_behind_a_proxy_that_changes_the_host() {
        let policy = policy("127.0.0.1:27183", &["notes.example.com"], &[]);
        let headers = |host, site| {
            [
                ("host", host),
                ("origin", "https://notes.example.com:8443"),
                ("sec-fetch-site", site),
            ]
        };
        for host in ["127.0.0.1:27183", "notes.example.com"] {
            assert_table(
                &policy,
                &[
                    (&headers(host, "same-origin"), "ok"),
                    (&headers(host, "same-site"), ORIGIN),
                    (&headers(host, "cross-site"), ORIGIN),
                    (&headers(host, "none"), ORIGIN),
                    (&headers(host, "Same-Origin"), ORIGIN),
                    (&headers(host, "same-origin, same-origin"), ORIGIN),
                    (&headers(host, "same-origin")[..2], ORIGIN),
                ],
            );
        }
        let same = ("sec-fetch-site", "same-origin");
        let host = ("host", "127.0.0.1:27183");
        let page = ("origin", "https://notes.example.com");
        assert_table(
            &policy,
            &[
                (&[host, page, same, same], ORIGIN),
                (
                    &[host, page, same, ("sec-fetch-site", "cross-site")],
                    ORIGIN,
                ),
                (&[host, page, page, same], ORIGIN),
                (&[host, ("origin", "null"), same], ORIGIN),
                // What a rebound name looks like when the browser does send the header.
                (&[("host", "foreign.example"), page, same], HOST),
            ],
        );
    }

    #[test]
    fn without_sec_fetch_site_the_files_of_the_app_still_load() {
        let page = [
            ("host", "127.0.0.1:27183"),
            ("origin", "http://notes.example.com"),
        ];
        let check = |method, path, headers: &[(&str, &str)]| {
            outcome(&local(), &request(method, path, headers))
        };
        let script = "/app/_app/immutable/entry/start.js";
        assert_eq!(check("GET", script, &page), "ok");
        for path in ["/api/status", "/application", "/mcp/work", "/"] {
            assert_eq!(check("GET", path, &page), ORIGIN, "{path}");
        }
        for method in ["HEAD", "POST", "OPTIONS"] {
            assert_eq!(check(method, script, &page), ORIGIN, "{method}");
        }
        let foreign = [("host", "foreign.example"), page[1]];
        assert_eq!(check("GET", script, &foreign), ORIGIN);
        let null = [page[0], ("origin", "null")];
        assert_eq!(check("GET", script, &null), ORIGIN);
        for site in ["cross-site", "same-site"] {
            let headers = [page[0], page[1], ("sec-fetch-site", site)];
            assert_eq!(check("GET", script, &headers), ORIGIN);
        }
    }

    #[test]
    fn a_page_of_another_scheme_on_the_same_name_is_another_site() {
        let policy = policy("127.0.0.1:27183", &["notes.example.com"], &[]);
        let headers = |origin, site| {
            [
                ("host", "notes.example.com"),
                ("origin", origin),
                ("sec-fetch-site", site),
            ]
        };
        assert_table(
            &policy,
            &[
                (&headers("https://notes.example.com", "same-origin"), "ok"),
                (
                    &headers("https://notes.example.com:443", "same-origin"),
                    "ok",
                ),
                (&headers("http://notes.example.com", "cross-site"), ORIGIN),
                (
                    &headers("https://notes.example.com:8443", "same-site"),
                    ORIGIN,
                ),
            ],
        );
    }

    #[test]
    fn configured_hosts_and_origins() {
        let policy = policy(
            "0.0.0.0:27183",
            &["Notes.Example.com", "server."],
            &["http://localhost:5173", "https://proxy.example.com/"],
        );
        let cases: &[(&[(&str, &str)], &str)] = &[
            (&[("host", "notes.example.com")], "ok"),
            (&[("host", "NOTES.example.com.:8443")], "ok"),
            (&[("host", "server:27183")], "ok"),
            (&[("host", "sub.notes.example.com")], HOST),
            // The local command line uses the bind address as it is.
            (&[("host", "0.0.0.0:27183")], "ok"),
            (&[("host", "x"), ("origin", "http://localhost:5173")], HOST),
            (
                &[("host", "server"), ("origin", "http://localhost:5173")],
                "ok",
            ),
            (
                &[("host", "server"), ("origin", "http://localhost:5174")],
                ORIGIN,
            ),
            // A proxy that sends its own address as Host.
            (
                &[
                    ("host", "127.0.0.1:27183"),
                    ("origin", "https://proxy.example.com"),
                ],
                "ok",
            ),
        ];
        assert_table(&policy, cases);
    }

    #[test]
    fn a_name_in_the_bind_address_is_allowed() {
        let policy = policy("server.example:27183", &[], &[]);
        assert_table(&policy, &[(&[("host", "server.example:27183")], "ok")]);
        assert!(!policy.only_reachable_by_address());
    }

    #[test]
    fn entries_that_cannot_match_are_ignored() {
        let policy = policy(
            "127.0.0.1:27183",
            &["*", "http://a.example", "a.example:80", ""],
            &["*", "null", "a.example", "http://a.example/path", ""],
        );
        let rules = policy.rules.load();
        assert!(rules.hosts.is_empty(), "{rules:?}");
        assert!(rules.origins.is_empty(), "{rules:?}");
    }

    #[test]
    fn only_daemons_in_the_network_need_a_name() {
        assert!(!local().only_reachable_by_address());
        assert!(policy("0.0.0.0:27183", &[], &[]).only_reachable_by_address());
        assert!(policy("[::]:27183", &[], &[]).only_reachable_by_address());
        assert!(!policy("0.0.0.0:27183", &["server"], &[]).only_reachable_by_address());
    }

    #[test]
    fn a_changed_configuration_takes_effect() {
        let policy = local();
        let request = request("GET", "/ping", &[("host", "server:27183")]);
        assert_eq!(outcome(&policy, &request), HOST);
        policy.log_once(&Refusal::Host("server".to_string()));

        // The same lists again: nothing to log anew.
        policy.reload(&DaemonConfig::default());
        assert_eq!(policy.logged.lock().unwrap().len(), 1);

        policy.reload(&DaemonConfig {
            allowed_hosts: vec!["server".to_string()],
            ..Default::default()
        });
        assert_eq!(outcome(&policy, &request), "ok");
        assert!(policy.logged.lock().unwrap().is_empty());
    }

    #[test]
    fn a_refusal_is_logged_once_and_names_the_setting() {
        let policy = local();
        for _ in 0..3 {
            policy.log_once(&Refusal::Host("a.example".to_string()));
            policy.log_once(&Refusal::Origin("http://a.example".to_string()));
        }
        assert_eq!(policy.logged.lock().unwrap().len(), 2);
        for number in 0..1000 {
            policy.log_once(&Refusal::Host(format!("{number}.example")));
        }
        assert_eq!(policy.logged.lock().unwrap().len(), MAX_LOGGED + 1);

        let host = Refusal::Host("a.example".to_string()).message();
        assert!(host.contains("a.example") && host.contains("allowed_hosts"));
        let origin = Refusal::Origin("http://a.example".to_string()).message();
        assert!(origin.contains("http://a.example") && origin.contains("allowed_origins"));
    }

    #[test]
    fn text_of_a_client_stays_on_one_short_line() {
        let shown = shorten(&format!("a\n\u{1b}[31m{}", "b".repeat(5000)));
        assert!(!shown.contains(['\n', '\u{1b}']));
        assert!(shown.len() < 300);
    }
}
