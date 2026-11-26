# Code

The workspace follows the VSK Rust book: typed errors with `thiserror`, no
`anyhow`, no `unsafe`, no `unwrap` outside tests, rustdoc as the only
comment, the full workspace lint set, files under 500 lines.

| Crate | Kind | Owns |
|---|---|---|
| `imagebank-core` | shared library | names, hashes, formats, the blob store, the SQLite index and its migrations, the `Bank` service, the import, the export |
| `imagebank-server` | daemon or network service (library) | the axum router, request parsing at the door, the exhaustive error to status mapping, the limits |
| `imagebank-mcp` | library | the JSON-RPC loop over stdio, the tool catalogue, the tool argument parsing |
| `imagebank` | command line tool and daemon | `clap` parsing, the output type, exit codes, `serve` and `mcp` start-up and graceful shutdown |

`imagebank-core` is synchronous: SQLite and file I/O are blocking. The
server calls it inside `spawn_blocking`; the MCP loop and the CLI call it
directly.

## Quality chain

`./check.sh` runs what the pre-push hook runs (`.githooks/pre-push`, enabled
with `git config core.hooksPath .githooks`). There is no hosted CI: the hook
is the only gate, by decision. The hook also runs `cargo deny --locked check`
and `cargo machete` after `./check.sh`:

1. `cargo fmt --all --check`
2. `cargo clippy --locked --workspace --all-targets -- -D warnings`
3. `cargo test --locked --workspace`
4. `RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps`
5. no file over 500 lines, no plain `//` comment (`scripts/plain-comments.pl`, which does not track multi-line strings or block comments), no `#[allow]`, no en or em dash

The hook runs on every push, branch deletions included, and is per clone.
`git push --no-verify` skips it. `check.sh` runs its build and tests under
`systemd-run --user` (the memory cap), so a host without a user systemd session
refuses the push.
