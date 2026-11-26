# 0007. Requests must name the loopback server, and writes must name their client

Date: 2026-11-25. Status: accepted.

## Context

[ADR 0004](0004-loopback-without-authentication.md) binds loopback only and
has no authentication. A web page open in the owner's browser can still reach
`127.0.0.1`: a cross-origin form POST needs no preflight, and a DNS-rebinding
page can resolve its own host to `127.0.0.1` so the browser treats the answers
as same-origin. Either lets a page write to the bank or read it.

Amended by [ADR 0008](0008-owner-only-unix-socket.md): the server listens on a
Unix socket, so the `Host` header must be `localhost` with no port, and an
`Origin` header must be `http://localhost`. The rules below are otherwise
unchanged.

## Decision

Every request passes a guard before its route runs:

- the `Host` header must be `localhost`, else 421;
  more than one `Host` header answers 400 (RFC 9112 section 3.2), and an
  absolute-form request URI must name an allowed authority, else 421
  `misdirected`;
- an `Origin` header, when present, must be `http://localhost`, else 403
  `forbidden_origin`;
- a `Sec-Fetch-Site` header of `cross-site` or `same-site` answers 403
  `cross_site`; `same-origin` and `none` pass. Browsers send it on every
  request, so a page of another site cannot read the bank through a
  top-level or subresource request either;
- a write must carry a non-empty `X-Imagebank-Client` header, else 403
  `client_header_required`.

The client header is not a secret. A page in another origin cannot send it
without a CORS preflight, and the server never answers a preflight.

## Consequences

- Clients send the `Host` they connect to, which every HTTP client does, and
  the `X-Imagebank-Client` header on writes. The Herrscher plugin must send
  it; the server checks that it is present, not what it says.
- A local program can forge both headers. This guards against web pages, not
  against local processes, which ADR 0004 already trusts.
- A desktop client whose origin is not a loopback origin is refused. Letting
  it in needs its own ADR that names the origin.
