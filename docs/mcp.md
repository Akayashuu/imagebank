# MCP server

`imagebank mcp` is a Model Context Protocol server over stdio. An agent's
client spawns it; it reads and writes the bank directly through the library,
so no `imagebank serve` needs to run.

```json
{
  "mcpServers": {
    "imagebank": {"command": "imagebank", "args": ["mcp"]}
  }
}
```

The actor of every write is `agent:` followed by the client's
`clientInfo.name` from its `initialize` call, normalized to a slug
(`Claude Code` becomes `agent:claude-code`), and `agent:unknown` when the
client sends no usable name.

## Tools

| Tool | Does |
|---|---|
| `bank_projects` | lists projects with their collections and entry counts |
| `bank_search` | finds entries; same filters as the HTTP search |
| `bank_get` | one entry with its generation and annotation; `view: true` also returns the image itself so the agent can look at it |
| `bank_add` | adds a local image file with its generation parameters and an optional first annotation |
| `bank_annotate` | changes status, rating, note, tags of one entry; one change moves at most 256 tags, an entry holds at most 1024 tags, and a note holds at most 64 KiB; over any of these the tool answers an error and writes nothing |
| `bank_history` | the journal of one entry |
| `bank_import` | imports a folder of generation batches ([import.md](import.md)) |

Results are JSON text content. `bank_get` with `view: true` adds an `image`
content item: the stored bytes in base64 with their MIME type, unchanged.

## Requests that fail

A message without an `id` is a notification and gets no reply. A message
whose `id` is `null` is an invalid request: it gets one reply with `id: null`
and error code `-32600`. A line that is not JSON gets `-32700`.

## Local paths

`bank_add` reads the image file at the path it is given, and `bank_import`
reads the folder it is given, with the privileges of the process that runs
`imagebank mcp`. The server cannot tell which paths an agent should reach, so
the client is trusted with every local file it can name.

`bank_import` resolves the folder it is given, because the caller named it, so
a link given as that folder is followed. It never follows a symbolic link found
under that folder. A link to a file, a link to a folder, and a batch folder that
is a link to another place are each listed in the report's `failures` with the
reason "a link is not followed", and nothing behind them is read or imported.

## Guidance for agents

The tool descriptions carry the rules an agent needs:

- Search before adding: `bank_search` with the prompt words and the seed
  tells whether the image is already there.
- Always pass the generation parameters to `bank_add`; an image without its
  prompt and seed cannot be made again.
- Prefer `maybe` over `reject` when unsure, and say why in the note.
- Never set `keep` on an image nobody has looked at: call `bank_get` with
  `view: true` first.
