# imagebank

A local bank for generated images. Every image is stored once, by its
SHA-256. With it the bank keeps how the image was made (generator, model,
prompt, seed, every other parameter) and what people and agents think of it
(status, rating, tags, note), and journals every change. Images live in
projects and collections, so one bank serves every project.

Three doors open on the same library:

- a command line, with `--json` for scripts;
- an HTTP JSON API on an owner-only Unix socket (`imagebank serve`) for
  desktop tools;
- an MCP server on stdio (`imagebank mcp`) so agents can search, look at,
  add and review images.

## Install

```bash
cargo install --locked --path crates/imagebank
```

## Use

```bash
imagebank import ~/art/pixellab --project enderbot --dry-run
imagebank import ~/art/pixellab --project enderbot
imagebank search --project enderbot --status unreviewed --text dice
imagebank annotate 12 --status keep --rating 4 --tag casino
imagebank add hero.png --project enderbot --collection heroes \
    --generator pixellab --prompt "a knight" --seed 7
imagebank serve
```

The bank lives in `--data`, `IMAGEBANK_DATA`, or the user data directory
(`~/.local/share/imagebank` on Linux).

To give an agent the bank, register the MCP server, for Claude Code:

```bash
claude mcp add imagebank -- imagebank mcp
```

## Documentation

[docs/](docs/README.md) holds the architecture, the data model, the HTTP
API, the MCP tools, the command line, the import format and the decisions.

## Development

`./check.sh` runs fmt, clippy with warnings denied, the tests and the docs,
then its own greps. Clippy enforces the workspace lints: `unsafe_code` is
forbidden, and `unwrap_used`, `expect_used`, `panic` and `missing_docs` are
denied with `-D warnings` (unwrap, expect and panic are allowed in tests
only, through `clippy.toml`). `scripts/plain-comments.pl` rejects plain `//`
comments, skipping string, char and same-line block comment spans; a multi-line
string or block comment is not tracked. The greps reject `#[allow]` and
`#[expect]`, files over 500 lines, and en or em dashes in `.rs`, `.md`, `.toml`,
`.sh` and `.pl` files and in `.githooks`. Typed errors are held by review, not by a tool.

The gate is local: there is no hosted CI. Enable the pre-push hook once per
clone:

```sh
git config core.hooksPath .githooks
```

The hook runs `./check.sh`, then `cargo deny --locked check` and
`cargo machete`, and refuses the push if one of them fails. It needs
`cargo-deny` and `cargo-machete` on the `PATH`; it stops with a message naming
the first one that is missing. It honours `CARGO_TARGET_DIR` when set.

The hook runs on every push, branch deletions included. It is per clone, so
run the `git config` line in each clone. `git push --no-verify` skips it.
`check.sh` runs its build and tests under `systemd-run --user` to cap memory,
so a host without a user systemd session refuses every push.

## License

MIT
