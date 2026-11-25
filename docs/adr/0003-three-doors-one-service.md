# 0003. HTTP, MCP and CLI all call the same library service

Date: 2026-11-25. Status: accepted.

## Context

People use a terminal, agents use MCP, Herrscher uses HTTP. Three code
paths that each validate and write would drift apart.

## Decision

`imagebank-core` exposes one `Bank` service whose methods are the use cases
(add, search, get, annotate, history, import, export, gc). Each door only
parses its input into the core's typed values, calls one method, and
renders the result.

## Consequences

- A rule (name syntax, rating bound, journaling) is written once.
- The MCP server and the CLI work without a running server; they open the
  index themselves.
