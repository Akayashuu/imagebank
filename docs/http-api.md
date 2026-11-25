# HTTP API

`imagebank serve` listens on `127.0.0.1:7420` by default (`--listen`). It
binds loopback addresses only and has no authentication
([ADR 0004](adr/0004-loopback-without-authentication.md)).

Every response body is JSON except `GET /v1/images/{hash}`. Errors are
`{"error": {"code": "<code>", "message": "<text>"}}` with the status below.

| Status | `code` | When |
|---|---|---|
| 400 | `invalid` | a field, a query parameter or the body does not parse |
| 404 | `not_found` | no such project, collection, entry or image |
| 409 | `conflict` | the name is already taken in that collection |
| 413 | `too_large` | the body is over 40 MiB or the image over 32 MiB |
| 415 | `unsupported_image` | the bytes are not PNG, WebP, GIF or JPEG |
| 503 | `busy` | the index stayed locked by another writer for five seconds |
| 500 | `internal` | anything else; the cause is in the server log only |

The actor of a write is the `X-Imagebank-Actor` header, `api` when absent.

## Health

`GET /v1/health` answers `{"status": "ok", "version": "0.1.0"}`.

## Projects and collections

| Method and path | Body or query | Answer |
|---|---|---|
| `GET /v1/projects` | | `[Project]` with entry counts |
| `POST /v1/projects` | `{"name", "description"?}` | `Project`, 201; 200 when it exists |
| `GET /v1/projects/{project}/collections` | | `[Collection]` with entry counts |

## Entries

| Method and path | Body or query | Answer |
|---|---|---|
| `GET /v1/entries` | query below | `{"entries": [Entry], "total": n}` |
| `POST /v1/entries` | multipart, below | `Entry`, 201 |
| `GET /v1/entries/{id}` | | `Entry` |
| `PATCH /v1/entries/{id}/annotation` | `AnnotationChange` | `Annotation` |
| `GET /v1/entries/{id}/history` | | `[JournalRow]`, oldest first |
| `GET /v1/images/{hash}` | | the bytes, with the image's content type |

### Search query

All parameters are optional and combine with AND.

| Parameter | Meaning |
|---|---|
| `project` | project name |
| `collection` | collection name, needs `project` |
| `status` | `unreviewed`, `keep`, `maybe` or `reject`; repeatable for OR |
| `tag` | an entry must carry every `tag` given |
| `min_rating` | 0 to 5 |
| `generator` | exact generator name |
| `seed` | exact seed |
| `text` | case-insensitive substring of the name, prompt, negative or note |
| `limit` | 1 to 500, default 100 |
| `offset` | default 0 |

Entries come newest first.

### Adding an entry

`multipart/form-data` with two parts:

- `image`: the bytes.
- `entry`: a JSON object.

```json
{
  "project": "enderbot",
  "collection": "2026-11-21-octopus-pet",
  "name": "casino_a",
  "source_path": "out/casino_a.png",
  "generation": {
    "generator": "pixellab",
    "model": "generate_image_new",
    "prompt": "cute chibi purple dice creature pet",
    "negative": "text, background",
    "seed": 11,
    "size": 256,
    "options": {"grid": 2, "kept": "images[0]"}
  },
  "annotation": {"status": "maybe", "tags_add": ["casino"]}
}
```

`generation` and `annotation` are optional. The project and the collection
are created when missing. `name` defaults to the `image` part's file stem.

## Shapes

```json
{
  "id": 42,
  "project": "enderbot",
  "collection": "2026-11-21-octopus-pet",
  "name": "casino_a",
  "origin": "uploaded",
  "source_path": "out/casino_a.png",
  "created_at": "2026-11-25T14:03:11.204Z",
  "image": {"hash": "3f9a…", "format": "png", "width": 256, "height": 256, "bytes": 18211},
  "generation": {"generator": "pixellab", "model": "…", "prompt": "…", "negative": "…", "seed": 11, "size": 256, "options": {}},
  "annotation": {"status": "maybe", "rating": 0, "note": "", "tags": ["casino"], "updated_at": "…"}
}
```

`AnnotationChange` names only what moves:

```json
{"status": "keep", "rating": 4, "note": "best silhouette", "tags_add": ["hero"], "tags_remove": ["casino"]}
```

`JournalRow` is `{"at", "actor", "field", "before", "after"}`.

The image of an entry is served at `/v1/images/{image.hash}`.
