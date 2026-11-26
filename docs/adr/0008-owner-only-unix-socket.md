# 0008. The HTTP API listens on an owner-only Unix socket, not TCP

Date: 2026-11-26. Status: accepted. Supersedes [ADR 0004](0004-loopback-without-authentication.md).

## Context

[ADR 0004](0004-loopback-without-authentication.md) bound the API to a loopback
TCP port. A loopback port is reachable by every account on the machine, so
another user of a shared workstation could read and write the bank without
any file permission. [ADR 0007](0007-host-origin-and-client-header-checks.md)
guards against web pages through the browser, but nothing stops another local
account from connecting to a TCP port.

## Decision

`imagebank serve` listens on the Unix socket `imagebank.sock` in the bank
directory, by default; `--socket` names another path.

- The bank directory is made private (mode 0700) before the socket is
  created, when the socket sits in it.
- The socket file is mode 0600.
- Every accepted connection is checked with its peer credentials
  (`SO_PEERCRED`): a peer whose uid is not the server's own uid is dropped
  before any HTTP byte is read.
- A socket left by an earlier run is replaced only when it is a socket owned
  by this account and nothing accepts connections on it. A regular file, a
  socket of another account, or a socket still in use is refused and kept.
- The socket file is removed when the server stops.
- The TCP listener is removed. Clients send `Host: localhost` and, from a
  browser, `Origin: http://localhost`; no port is involved.

The request guard of [ADR 0007](0007-host-origin-and-client-header-checks.md)
stays in place. A browser cannot reach a Unix socket, so its checks are now a
second layer.

## Consequences

- Only the account that runs the server, and root, can reach the API. Other
  accounts are refused at the connection.
- Any process running as that account can still read and write the bank.
  There is still no authentication; remote access, when wanted, needs its own
  ADR.
- Clients connect to the socket, for example
  `curl --unix-socket <data>/imagebank.sock http://localhost/v1/health`. A
  client that connects to a TCP port breaks: the Herrscher plugin, which uses
  `127.0.0.1:7420` today, must be updated before it can talk to the server.
