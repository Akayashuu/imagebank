# imagebank documentation

imagebank stores images once, keeps everything known about how each one was
made, and lets people and agents find, view and judge them across projects.

| Document | Covers |
|---|---|
| [architecture.md](architecture.md) | context, containers, crates and the request paths |
| [data-model.md](data-model.md) | projects, collections, entries, generations, annotations, journal |
| [storage.md](storage.md) | the data directory, blobs, SQLite, concurrency, durability |
| [http-api.md](http-api.md) | the JSON API served by `imagebank serve` |
| [mcp.md](mcp.md) | the tools an agent calls through `imagebank mcp` |
| [cli.md](cli.md) | the command line, with `--json` for scripts and agents |
| [import.md](import.md) | importing generation folders with a `manifest.json` |
| [code.md](code.md) | the workspace, the kind of each crate, the quality chain |
| [adr/](adr/) | the decisions and why they were taken |

## Decisions

| ADR | Decision |
|---|---|
| [0001](adr/0001-standalone-rust-service.md) | a standalone Rust project, Herrscher talks to it through a plugin |
| [0002](adr/0002-content-addressed-blobs-and-sqlite.md) | blobs addressed by SHA-256, one SQLite index |
| [0003](adr/0003-three-doors-one-service.md) | HTTP, MCP and CLI all call the same library service |
| [0004](adr/0004-loopback-without-authentication.md) | superseded by 0008 |
| [0005](adr/0005-hand-written-mcp-transport.md) | the MCP server is a small hand-written JSON-RPC loop over stdio |
| [0006](adr/0006-every-change-is-journaled.md) | every annotation change is journaled with its actor |
| [0007](adr/0007-host-origin-and-client-header-checks.md) | requests must name the local server, and writes must name their client |
| [0008](adr/0008-owner-only-unix-socket.md) | the HTTP API listens on an owner-only Unix socket, not TCP |
