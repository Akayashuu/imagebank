# Architecture

## Context

```mermaid
C4Context
    title imagebank, system context

    Person(owner, "Owner", "Generates images, reviews them, picks what ships")
    System_Ext(agent, "Coding agent", "Claude, Codex or any MCP client")
    System_Ext(herrscher, "Herrscher", "Session manager; its imagebank plugin captures PixelLab output and shows the bank in a GUI")
    System_Ext(generator, "Image generator", "PixelLab today, any generator tomorrow")
    System(bank, "imagebank", "Stores images once, with how they were made and what people think of them")

    Rel(owner, bank, "browses, tags, rates", "CLI")
    Rel(agent, bank, "searches, adds, annotates, views", "MCP over stdio")
    Rel(herrscher, bank, "captures, lists, shows", "HTTP JSON on a Unix socket")
    Rel(generator, herrscher, "returns images")
```

imagebank knows nothing about Herrscher, PixelLab or any agent. Generators
and their parameters are data: a `generator` name, a prompt, a seed, and a
JSON object for the rest. Herrscher integration lives in a separate Go plugin
that speaks the HTTP API ([ADR 0001](adr/0001-standalone-rust-service.md)).

## Containers

```mermaid
C4Container
    title imagebank, containers

    Person(owner, "Owner")
    System_Ext(agent, "MCP client")
    System_Ext(plugin, "Herrscher imagebank plugin")

    Container_Boundary(binary, "imagebank binary") {
        Container(cli, "CLI", "clap", "one command per use case, text or --json")
        Container(server, "HTTP server", "axum on tokio", "imagebank serve, owner-only Unix socket")
        Container(mcp, "MCP server", "JSON-RPC over stdio", "imagebank mcp")
        Container(core, "Bank service", "imagebank-core", "use cases, validation, journal")
    }
    ContainerDb(db, "Index", "SQLite, WAL", "projects, collections, entries, generations, annotations, journal")
    Container(blobs, "Blob store", "files", "blobs/ab/abcdef….png, one file per distinct image")

    Rel(owner, cli, "runs")
    Rel(agent, mcp, "spawns, calls tools")
    Rel(plugin, server, "HTTP")
    Rel(cli, core, "calls")
    Rel(server, core, "calls on the blocking pool")
    Rel(mcp, core, "calls")
    Rel(core, db, "reads, writes")
    Rel(core, blobs, "writes once, reads")
```

The three doors share one library service ([ADR 0003](adr/0003-three-doors-one-service.md)).
Several processes may run at once (a server, an MCP server per agent, a CLI
call): SQLite in WAL mode with a busy timeout serialises their writes, and
blobs are written to a temporary file then renamed, so a reader never sees a
partial image ([storage.md](storage.md)).

## Crates

```mermaid
flowchart LR
    bin["imagebank<br/>binary: CLI, serve, mcp"]
    server["imagebank-server<br/>HTTP routes"]
    mcp["imagebank-mcp<br/>MCP tools"]
    core["imagebank-core<br/>domain, storage, import"]
    bin --> server
    bin --> mcp
    bin --> core
    server --> core
    mcp --> core
```

Each crate's kind and rules are in [code.md](code.md).

## Adding an image

```mermaid
sequenceDiagram
    autonumber
    participant Door as CLI, HTTP or MCP
    participant Bank as Bank service
    participant Blobs as Blob store
    participant Db as SQLite

    Door->>Bank: add(NewEntry: bytes, project, collection, name, generation?, annotation?)
    Bank->>Bank: sniff format and size from the header, walk the container to its end, refuse anything that is not an image
    Bank->>Blobs: put(bytes)
    Blobs->>Blobs: sha256, create blobs/ab/.tmp<pid>-<counter> with O_EXCL, fsync, rename to <hash>.<ext>
    Blobs-->>Bank: ImageHash (already there: nothing written)
    Bank->>Db: BEGIN IMMEDIATE
    Bank->>Db: upsert image, ensure project and collection, insert entry
    Bank->>Db: insert generation, annotation, journal row "added"
    Bank->>Db: COMMIT
    Bank-->>Door: Entry with its id
```

A blob written by a transaction that then fails stays on disk unreferenced.
That is harmless: the next add of the same bytes reuses it, and
`imagebank gc` removes blobs no image row points to.

## Annotating

```mermaid
sequenceDiagram
    autonumber
    participant Door as CLI, HTTP or MCP
    participant Bank as Bank service
    participant Db as SQLite

    Door->>Bank: annotate(entry id, AnnotationChange, Actor)
    Bank->>Db: BEGIN IMMEDIATE
    Bank->>Db: read current annotation
    Bank->>Bank: apply the change, skip fields that do not move
    Bank->>Db: update annotation, one journal row per changed field (before, after, actor)
    Bank->>Db: COMMIT
    Bank-->>Door: the annotation after the change
```

## What is out of scope

- A web viewer. The GUI is Herrscher's plugin; the API is what it calls.
- Image editing, resizing, thumbnails. Clients render pixel art with
  nearest-neighbour scaling themselves.
- Remote access and accounts ([ADR 0008](adr/0008-owner-only-unix-socket.md)).
