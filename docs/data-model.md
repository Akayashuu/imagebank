# Data model

```mermaid
erDiagram
    PROJECT ||--o{ COLLECTION : groups
    COLLECTION ||--o{ ENTRY : holds
    IMAGE ||--o{ ENTRY : "appears as"
    ENTRY ||--o| GENERATION : "made by"
    ENTRY ||--|| ANNOTATION : "judged by"
    ENTRY ||--o{ TAG : "tagged"
    ENTRY ||--o{ JOURNAL : "changed by"

    PROJECT {
        int id PK
        text name UK "slug: starts with a lowercase letter or digit, then lowercase letters, digits, -, _ or ."
        text description
        int created_at "unix ms"
    }
    COLLECTION {
        int id PK
        int project_id FK
        text name "slug, unique in its project"
        text purpose
        text metadata "JSON object, the batch manifest minus its jobs"
        int created_at
    }
    IMAGE {
        text hash PK "sha256, 64 hex"
        text format "png, webp, gif, jpeg"
        int width
        int height
        int bytes
        int created_at
    }
    ENTRY {
        int id PK
        int collection_id FK
        text image_hash FK
        text name "unique in its collection, defaults to the file stem"
        text origin "captured, uploaded, imported"
        text source_path "file name or relative path, never absolute"
        int created_at
    }
    GENERATION {
        int entry_id PK
        text generator "pixellab, …"
        text model
        text prompt
        text negative
        int seed
        int size
        text options "JSON object, every other parameter"
    }
    ANNOTATION {
        int entry_id PK
        text status "unreviewed, keep, maybe, reject"
        int rating "0 to 5, 0 means not rated"
        text note
        int updated_at
    }
    TAG {
        int entry_id PK
        text tag PK "lowercase slug"
    }
    JOURNAL {
        int id PK
        int entry_id FK
        int at "unix ms"
        text actor "owner, agent:declared:name, herrscher, …"
        text via "cli, http or mcp, null on older rows"
        text field "added, status, rating, note, tag"
        text before
        text after
    }
```

## Why an entry and an image

An **image** is bytes: the same PNG is one image wherever it appears. An
**entry** is an image placed in a collection under a name. The same sprite
can be the kept candidate of one batch and the source of an edit in another;
each placement has its own generation record and its own verdict. Deleting
an entry never deletes the image while another entry points to it.

## Source path

`source_path` records where an entry's file came from, and it is never an
absolute path of the machine. Each door writes its own form:

- CLI `add`: the path as typed when it is relative and plain, otherwise the
  file name.
- MCP `bank_add`: the path relative to the allowed folder that admits it, so
  `sub/casino_a.png` for a file under `sub/` of the root. A file outside
  every root is refused before it is read.
- HTTP upload: the `source_path` the client sends, kept when it is relative and
  plain, reduced to its file name otherwise.
- Import: the path relative to the imported folder.

A path is plain when every part is a name: a path with a `..` or `.` part, or
an absolute one, is reduced to its file name. Where a door drops the folder (an
absolute path, or a path with a `..` part, given to the CLI or to the HTTP
upload), only the file name is kept, so two different files can show the same
`source_path`. The MCP door never drops the folder: it refuses a path outside
its roots.

A trailing slash is dropped. A label with nothing left to name (`.`, `..`, `/`,
or an empty path) is not stored: the entry has no `source_path`, never an empty
one. A name that is not UTF-8 is converted lossily, each invalid byte becoming
U+FFFD.

## Names

Project and collection names are slugs: 1 to 64 characters, lowercase ASCII
letters, digits, `-`, `_` and `.`, starting with a letter or a digit. They
are what people and agents type, so they are stable and readable
(`enderbot`, `2026-11-21-octopus-pet`). Entry names are free text up to 200
characters without `/` or control characters, unique inside a collection.

## Generation

Only `generator` is required. `prompt`, `negative`, `seed`, `size` and
`model` are columns because people search on them. Everything else the
generator received or produced (grid, kept candidate, style flags,
post-processing, the job as written in a manifest) goes into `options`, a
JSON object kept verbatim, at most 16 KiB serialized and nested at most 8 levels
deep, the object itself included. Every add path (import,
the CLI `add`, `POST /v1/entries` and MCP) drops keys outside the allowlist at
every depth and redacts credential-shaped values. A plain-text password under an
allowed key such as `description` or `prompt` is still stored
([import.md](import.md)).

## Annotation

Every entry has exactly one annotation, created as `unreviewed`, rating 0,
no note, no tag. A change names the fields it moves; untouched fields stay.
A change may carry a note to write only when the entry holds none
(`note_if_empty`), decided inside the write; it cannot come with a `note`.
Tags are lowercase slugs, added and removed one by one so two agents tagging
the same entry do not overwrite each other. One change adds and removes at
most 256 tags together, and a note holds at most 64 KiB (65 536 bytes). A change
over either limit is refused as invalid input before anything is written: the
annotation stays as it was and no journal row is added.

## Journal

Every add and every annotation change writes one journal row per field that
moved, with the actor, the door and the value before and after
([ADR 0006](adr/0006-every-change-is-journaled.md)). The actor is a short
free label: `owner` from the CLI by default, `agent:declared:<name>` from MCP
(`<name>` is the client's self-declared name, a label and not a verified
identity, `agent:unknown` when it has none usable), the `X-Imagebank-Actor`
header over HTTP.
The door (`via`) is `cli`, `http` or `mcp`. The server sets it, never the client,
so it tells which way a change came in even when two clients use the same actor.
It is null on rows written before it was recorded.
Rows written before the `agent:declared:` prefix keep `agent:<name>`, so a
filter on the actor must match both forms.
An actor is at most 79 characters: the 15-character `agent:declared:` prefix
and a 64-character slug.
