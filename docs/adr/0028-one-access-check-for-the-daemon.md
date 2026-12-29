# ADR 0028 — One Access Check for the Daemon

## Status

Accepted (2026-12-24) by the maintainer. Supersedes
[ADR 0003](0003-origin-based-cors.md).

## Context

The daemon has no login. It listens on `127.0.0.1`, but every web page that the user opens
can send requests there. ADR 0003 let every page read, and checked `Origin` for writes in
an extractor, `WriteGuard`, that each handler had to ask for. Most handlers that came later
did not. `Host` was never checked, so a page whose own name leads to the daemon counted as
the daemon's own page.

## Decision

One middleware layer (`notesmith-http::access`) goes around the finished router. It holds
for reads and writes, for the frontend, MCP, the admin routes and error answers, and for
every route added later: the result is a `GuardedRouter`, which takes no more routes.
`WriteGuard` and the permissive CORS layer are gone.

1. **`Host`** must be `localhost`, an IP address, the host in `daemon.bind`, or listed in
   `daemon.allowed_hosts`. The port does not matter. IP addresses are safe: a browser sends
   one only when the page's own URL has it, so no other site can pretend to be there. This
   also keeps installs that are reached by address, as `deploy/` describes, working without
   a change. Exceptions are `0.0.0.0`, `[::]` and IPv4 addresses written as IPv6, which lead
   to the same machine but which browsers do not treat as loopback; they are allowed only as
   bind address.
2. **`Origin`**, when present, must be the address the request was sent to (the app that
   this daemon serves), the frontend embedded in the desktop shell
   (`notesmith-app://localhost`, `http(s)://notesmith-app.localhost`), or listed in
   `daemon.allowed_origins`. `null` is refused and cannot be listed.
3. **`Sec-Fetch-Site`** says how the browser itself sees page and daemon. No page can set it.
   - `same-origin` stands for a matching `Origin`, once `Host` has passed. Proxies often
     replace `Host` with their own target, or drop the port, and then the app's own
     `Origin` does not match. A rebound name is same-origin too, which is why `Host` comes
     first. The header must be there once, with exactly this value.
   - On a request without `Origin` (images, scripts, frames, links), any value but
     `same-origin` and `none` (the user typed the address) means that another site started it. Then only a link that opens `/app/` in a tab is
     answered. It also tells `http` from `https` pages of the same name.
   - Browsers leave the header out over plain HTTP to anything but loopback, and old ones
     always do. Then `Origin` has to match, except for `GET` below `/app/`: the files of
     the app are the same for everybody, and browsers send `Origin` with its scripts.
     Without them the app would be a blank page instead of showing the refusal.
4. On the same computer, a request with none of these headers comes from a program, not from a
   page, and is answered. So the CLI, MCP clients, jobs, hooks and health checks need nothing.
   From **other computers**, a request without `Origin` needs `X-Notesmith-Client-Version`,
   with any value. The address of the connection says where a request comes from. It is
   checked before the route. The header is not needed for `GET` and `HEAD` of the files of the
   app (`/app/`), of files with their proof, and of `/ping`, nor at the MCP endpoints with
   `Content-Type: application/json` or `Mcp-Session-Id`. The app reads its events with `fetch`,
   as `EventSource` sends no headers.
5. A refusal is a `403` with a message that names the setting, logged once per host or
   origin. An allowed origin gets CORS headers, also on a refusal of the host name. The app
   shows the message, and starts over when it is no longer refused.
6. Every answer has a content security policy. `frame-ancestors 'none'` keeps other sites from
   framing the app where browsers send no `Sec-Fetch-Site`. The app may run its own script
   only, and everything else, such as a rendered note, none at all when it is opened as a page.
7. The app uses `?apiBase=` only when it is embedded in the desktop shell or runs in the dev
   server. In the app of a daemon, a link could otherwise make it show the content of any
   server, with the rights of the app.
8. No `GET` route changes anything. A link opened from another program that redirects to the
   daemon arrives as `Sec-Fetch-Site: none`, like an address the user typed, and cannot be
   told from one. `GET …/periodic/{kind}/current` used to create a missing note; now only
   `POST` does.

Changes of both lists apply without a restart.

### Choices

- **Other ports of `localhost` are not allowed.** ADR 0003 allowed them. Another local web
  app is another origin, and may show content of others. The dev server is the only
  Notesmith page on another port; whoever uses it with a daemon lists it.
- **`tauri://localhost` is not allowed any more.** It is the origin of every Tauri app, and
  Notesmith loads no page from it.
- **The web clipper extension must be listed.** Its ID depends on the folder it is loaded
  from, and allowing every extension would allow too much.
- **Host names of hosted daemons must be listed.** Allowing any name for daemons that listen
  in the network would leave exactly those open. The daemon warns at start when no name is
  configured.
- **An entry that cannot match is ignored**, with an error in the log. That only refuses
  more, and a typing error does not stop the daemon.

## Consequences

- No tokens and no login. Everyone who can reach the port with a program can still do
  everything: this check is about web pages, not about users.
- Browser extensions with permission for the daemon's address can still read: the browser
  sends no `Origin` for their `GET` requests.
- Other sites can still cause some `GET` requests without seeing the answer: over plain HTTP
  in some cases, and through a redirect from outside the browser. So `GET` routes must stay
  free of effects.
- Behind a proxy without HTTPS that replaces `Host`, the app opens and reads, but its writes
  are refused until its origin is in `allowed_origins`, or the proxy passes `Host` on.
- A proxy that replaces `Host` hides foreign names from the daemon. It has to refuse them
  itself, or a page that rebinds its name to the proxy can read over plain HTTP.
- Everything a proxy serves under the same origin as Notesmith has the rights of the app.
- An allowed origin has all rights of the app.
