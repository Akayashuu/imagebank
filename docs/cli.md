# Command line

```text
imagebank [--data <dir>] [--json] [--actor <name>] <command>
```

`--json` prints the same typed values as JSON on stdout, one document per
command, for scripts and agents. Diagnostics go to stderr. In the text
output, control characters in free text and paths (escape sequences, tabs,
line breaks) are written as `\u{..}` escapes, so a name cannot drive the
terminal. `--actor` defaults to `owner`.

| Command | Does |
|---|---|
| `projects` | lists projects with entry counts |
| `collections <project>` | lists the collections of a project |
| `add <file> --project <p> --collection <c> [--name] [--generator --prompt --negative --seed --size --model --options <json>] [--status --rating --tag… --note \| --note-if-empty]` | adds an image |
| `search [--project --collection --status… --tag… --min-rating --generator --seed --text --limit --offset --after <cursor>]` | finds entries |
| `show <id>` | one entry in full |
| `annotate <id> [--status --rating --note \| --note-if-empty --tag… --untag…]` | changes the annotation; `--note-if-empty` writes the note only when the entry holds none |
| `history <id>` | the journal of an entry: when, who, through which door (`cli`, `http`, `mcp`, `-` when not recorded), the field and its change |
| `import <dir> --project <p> [--generator <name>] [--dry-run]` | imports generation batches |
| `export <project> <collection> <dir>` | writes the collection as `manifest.json` plus `sources/` |
| `gc` | removes unreferenced blobs and leftover `.tmp` files |
| `serve [--socket <path>]` | runs the HTTP API on `imagebank.sock` in the bank directory; when that directory is not already owner-only (0700), sets it to 0700 and logs one line on stderr saying so |
| `mcp` | runs the MCP server on stdio; `--allow-root <DIR>`, repeatable, names a folder that `bank_add` and `bank_import` may read from, none by default |

`search` ends with `n of total entries` on a first page and `n entries` on a
page read with `--after`, which does not count the matches again. It prints a
`next<TAB><cursor>` line after the entries when another entry follows the page.
Pass that cursor to `--after` to read the following page. A malformed cursor
exits 65.

`add --options-file` reads its JSON from a file, or from stdin when given `-`,
and reads at most 1 MiB: a longer one exits 65 before it is parsed.

`export` refuses, before it writes anything, a target that names no folder of
its own: `.`, `..`, a path ending in `/.` or `/..`, and the filesystem root.
Such a target cannot be replaced by the rename that publishes the export, so
the command exits 65 and names the path. Give the new directory's own name, for
example `imagebank export <project> <collection> ./exported`.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | done |
| 2 | the command line is wrong |
| 65 | an input does not parse or breaks a rule (bad name, bad JSON, not an image, more than 256 tags in one change, an entry that would hold more than 1024 tags, or a note over 64 KiB) |
| 66 | a file or an entry does not exist |
| 69 | the index stayed locked by another writer |
| 73 | the name is already taken |
| 74 | reading or writing a file failed |
| 78 | the data directory cannot be found or opened, the socket path cannot be used, or an `--allow-root` is not a usable folder |
