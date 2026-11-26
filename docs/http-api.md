# HTTP API

`imagebank serve` listens on the Unix socket `imagebank.sock` in the bank
directory (`--socket` names another path). The directory is made private to
the account that runs the server, and the socket accepts that account only.
When the bank directory is open to other accounts, `serve` sets it to mode 0700
and logs one line on stderr saying so; it does not change it otherwise.
There is no TCP port and no authentication
([ADR 0008](adr/0008-owner-only-unix-socket.md)).

```sh
curl --unix-socket "$DATA/imagebank.sock" http://localhost/v1/health
```

Every response body is JSON except `GET /v1/images/{hash}`. Errors are
`{"error": {"code": "<code>", "message": "<text>"}}` with the status below.

| Status | `code` | When |
|---|---|---|
| 400 | `invalid` | a field, a query parameter or the body does not parse, a rating is not a whole number, an annotation change adds and removes more than 256 tags, would leave the entry with more than 1024 tags, or sends a note over 64 KiB, or the request has more than one `Host` header |
| 403 | `forbidden_origin` | an `Origin` header that is not `http://localhost` |
| 403 | `cross_site` | a `Sec-Fetch-Site` header of `cross-site` or `same-site`, which browsers send for a request started by another site |
| 403 | `client_header_required` | a write without a non-empty `X-Imagebank-Client` header |
| 404 | `not_found` | no such project, collection, entry or image |
| 408 | (no JSON body) | the request took longer than 60 s, usually a write waiting behind `imagebank gc`; the write may still commit, see below |
| 409 | `conflict` | the name is already taken in that collection |
| 413 | `too_large` | the body is over 40 MiB or the image over 32 MiB |
| 415 | `unsupported_image` | the bytes are not PNG, WebP, GIF or JPEG, the image has no width or no height, or its container is malformed, cut short or followed by extra bytes |
| 421 | `misdirected` | a `Host` header that is not `localhost`, or an absolute-form request URI whose authority is not `localhost` |
| 503 | `busy` | the index stayed locked by another writer for five seconds |
| 500 | `internal` | anything else; the cause is in the server log only |

The actor of a write is the `X-Imagebank-Actor` header, `api` when absent.

A request that takes longer than 60 seconds answers 408 without a JSON body.
The timeout covers every request. The server does not cancel a write: it may
still commit. A client that retries the same upload must expect 409
`conflict` for the same name, and should treat that 409 as success after it
checks that the entry exists in the collection. The lock that makes a write
wait is described in [storage](storage.md).

## Who may call

Every request is checked before its route runs
([ADR 0007](adr/0007-host-origin-and-client-header-checks.md)):

- `Host` must be `localhost`. Any other host answers 421 `misdirected` and
  reads nothing.
- A request that carries more than one `Host` header answers 400 `invalid`,
  as RFC 9112 section 3.2 requires, and reads nothing.
- A request whose URI is in absolute form, such as
  `http://evil.example/v1/entries`, names its own authority. That authority
  must be `localhost`, else the request answers 421 `misdirected` even when
  its `Host` header is allowed.
- An `Origin` header, which browsers send, must be `http://localhost`. Any
  other origin answers 403 `forbidden_origin`.
- A `Sec-Fetch-Site` header of `cross-site` or `same-site` answers 403
  `cross_site`, for reads and writes alike. `same-origin` and `none`, which
  is what curl and the desktop client send, are served.
- A write (any method but `GET` or `HEAD`) must carry a non-empty
  `X-Imagebank-Client` header naming the client, for example `herrscher`.
  Without it the answer is 403 `client_header_required`. A web page in
  another origin cannot send it without a preflight, and the server answers
  no preflight.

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
| `min_rating` | 0 to 5; any other text answers 400 `invalid` |
| `generator` | exact generator name |
| `seed` | exact seed |
| `text` | case-insensitive substring of the name, prompt, negative or note |
| `limit` | 1 to 500, default 100 |
| `offset` | default 0 |

Entries come newest first. A `project` or a `collection` that does not exist
answers 404 `not_found`, not an empty page.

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
