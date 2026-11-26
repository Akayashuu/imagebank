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

`./check.sh` takes one check by name, or `all` (the default):

- `fmt`: `cargo fmt --all --check`;
- `clippy`: clippy on every target, warnings denied;
- `test`: the workspace tests;
- `doc`: rustdoc with warnings denied;
- `rules`: the repo rules, below;
- `deny`: `cargo deny --locked check`;
- `machete`: `cargo machete`.

Clippy enforces the workspace lints: `unsafe_code` is forbidden, and
`unwrap_used`, `expect_used`, `panic` and `missing_docs` are denied with
`-D warnings` (unwrap, expect and panic are allowed in tests only, through
`clippy.toml`). The `rules` check runs `scripts/plain-comments.pl`, which
rejects plain `//` comments, skipping string, char and same-line block comment
spans; a multi-line string or block comment is not tracked. It also rejects
`#[allow]` and `#[expect]`, files over 500 lines, and en or em dashes in any
file of the repository (YAML, Markdown, TOML, shell and the rest). The dash
check reads every file as bytes, so a file that is not valid UTF-8 fails it, and
so does a grep that cannot run. Each grep rule fails closed: a grep error is a
failure, never a clean result. The list of image types is closed: png, jpg,
jpeg, webp, gif, avif and ico. A file with one of these extensions is skipped
only when its first bytes match that format. Any other binary format fails the
gate until the list and its magic bytes are extended, and an empty image file
fails too. Typed errors are held by review, not by a tool.

The cargo checks run under `systemd-run --user` with a 6 GB memory cap
(`MemoryMax=6G`, `MemorySwapMax=0`). If the cap cannot be set up, `check.sh`
exits with an error instead of running uncapped. There are two opt-outs, and
both run uncapped with a warning. `IMAGEBANK_UNCAPPED=1` is the only value that
runs uncapped on any machine: any other set value, `0`, `yes` or empty included,
stops with an error. `GITHUB_ACTIONS=true` lets a GitHub runner run uncapped
when no cap can be set up; it is meant for the runner only, not for a developer
machine.

## CI

`.github/workflows/ci.yml` runs on every pull request and on every push to
`main`, on GitHub-hosted `ubuntu-24.04` runners. Each job calls named checks of
`check.sh`: `fmt` and `rules` share a job, `deny` and `machete` share one job
(`cargo deny` and `cargo machete` installed by pinned version), and `clippy`,
`test` and `doc` each have their own, so they run in parallel. The toolchain
comes from `rust-toolchain.toml`. The workflow has read-only permissions and no
secrets, and every third-party action is pinned to a commit SHA. Dependabot
proposes the SHA bumps weekly, and each bump is checked by hand. Pushes to
`main` are never cancelled; a newer pull request run cancels the older one.

## Pre-push hook

The hook is a local gate on the same checks. Enable it once per clone:

```sh
git config core.hooksPath .githooks
```

It needs `cargo-deny` and `cargo-machete` on the `PATH`, stops with a message
naming the first one that is missing, then runs `./check.sh all` and refuses
the push if it fails. It honours `CARGO_TARGET_DIR` when set. It runs on every
push, branch deletions included, and it is per clone, so run the `git config`
line in each clone. `git push --no-verify` skips it.

## License

MIT
