# 0004. The HTTP API listens on loopback only and has no authentication yet

Date: 2026-11-25. Status: superseded by [ADR 0008](0008-owner-only-unix-socket.md).

## Context

The bank runs on the owner's workstation; its clients (the Herrscher
plugin, scripts) run there too. Authentication adds key management for no
present user.

## Decision

`imagebank serve` refuses to bind anything but a loopback address. There is
no token and no account.

## Consequences

- Any local process can read and write the bank, as it already can read the
  data directory.
- Remote access, when it is wanted, comes with a bearer token and its own
  ADR; the loopback check is the place that will relax.
