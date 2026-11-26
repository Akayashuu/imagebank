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

`./check.sh all` runs the quality chain below, and each step is also a named
subcommand (`fmt`, `clippy`, `test`, `doc`, `rules`, `deny`, `machete`).
`.github/workflows/ci.yml` runs one job per subcommand on every pull request
and on every push to `main`. The pre-push hook (`.githooks/pre-push`, enabled
with `git config core.hooksPath .githooks`) runs `./check.sh all` locally.

1. `cargo fmt --all --check`
2. `cargo clippy --locked --workspace --all-targets -- -D warnings`
3. `cargo test --locked --workspace`
4. `RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps`
5. no file over 500 lines, no plain `//` comment (`scripts/plain-comments.pl`, which does not track multi-line strings or block comments), no `#[allow]`, no en or em dash
6. `cargo deny --locked check`
7. `cargo machete`

The hook runs on every push, branch deletions included, and is per clone.
`git push --no-verify` skips it. The cargo checks run under `systemd-run --user`
with a 6 GB memory cap. If the cap cannot be set up, `check.sh` exits instead of
running uncapped; the README names the two opt-outs.
