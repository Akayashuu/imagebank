# 0005. The MCP server is a small hand-written JSON-RPC loop over stdio

Date: 2026-11-25. Status: accepted.

## Context

The bank needs `initialize`, `tools/list`, `tools/call` and `ping` over
stdio, nothing else. The Rust SDKs pull an async runtime and derive macros
whose generated code fights the workspace lints.

## Decision

`imagebank-mcp` implements the stdio transport itself: one JSON-RPC message
per line, typed requests parsed at the door, a fixed tool catalogue with
JSON Schemas written as data.

## Consequences

- About three hundred lines we own, synchronous, tested without a runtime.
- New protocol features (resources, prompts) are added by hand when needed.
