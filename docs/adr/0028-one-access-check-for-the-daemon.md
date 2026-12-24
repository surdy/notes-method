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
every route added later. `WriteGuard` and the permissive CORS layer are gone.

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
3. **`Sec-Fetch-Site`** covers requests without `Origin`: images, scripts, frames, links. If
   another site started the request, only a link that opens `/app/` in a tab is answered.
   It also tells `http` from `https` pages of the same name behind a proxy.
4. A request with none of these headers comes from a program, not from a page, and is
   answered. So the CLI, MCP clients, jobs, hooks and health checks need nothing.
5. A refusal is a `403` with a message that names the setting, logged once per host or
   origin. An allowed origin gets CORS headers, also on a refusal of the host name, so that
   the embedded app can show the message.
6. `frame-ancestors 'self'` on every answer keeps other sites from framing the app where
   browsers send no `Sec-Fetch-Site`.
7. The app uses `?apiBase=` only when it is embedded in the desktop shell or runs in the dev
   server. In the app of a daemon, a link could otherwise make it show the content of any
   server, with the rights of the app.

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
- Over plain HTTP to an address in the network, browsers send no `Sec-Fetch-Site`. Another
  site can then still cause `GET` requests there, without seeing the answer. The one `GET`
  route that writes, `periodic/{kind}/current`, can so create a periodic note.
- An allowed origin has all rights of the app.
