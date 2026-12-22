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
| 400 | `invalid` | a field, a query parameter or the body does not parse, a rating is not a whole number, an annotation change adds and removes more than 256 tags, would leave the entry with more than 1024 tags, sends a note over 64 KiB, or sends both `note` and `note_if_empty`, or the request has more than one `Host` header |
| 403 | `forbidden_origin` | an `Origin` header that is not `http://localhost` |
| 403 | `cross_site` | a `Sec-Fetch-Site` header of `cross-site` or `same-site`, which browsers send for a request started by another site |
| 403 | `client_header_required` | a write without a non-empty `X-Imagebank-Client` header |
| 404 | `not_found` | no such project, collection, entry or image |
| 408 | `stalled`, or no JSON body | a body delivered under 80 KiB in a 5 second window after its 5 second grace (`stalled`), or a read ran past its 60 second limit, or an upload did not arrive within 60 seconds (no JSON body); nothing is stored |
| 409 | `conflict` | the name is already taken in that collection |
| 413 | `too_large` | the body is over 40 MiB or the image over 32 MiB |
| 415 | `unsupported_image` | the bytes are not PNG, WebP, GIF or JPEG, the image has no width or no height, or its container is malformed, cut short or followed by extra bytes |
| 421 | `misdirected` | a `Host` header that is not `localhost`, or an absolute-form request URI whose authority is not `localhost` |
| 503 | `busy` | the server already runs 4 writes and none freed a slot within 10 seconds, the request bodies in flight reach 128 MiB, the index stayed locked by another writer for five seconds, or a collection held the bank for 10 seconds |
| 500 | `internal` | anything else; the cause is in the server log only |

A body that does not fit names the field at fault when it is a field of this
API: ``the body does not fit the request at `annotation.tags_add[3]` ``. The
path stops before the first name the client chose, and the refused value is
never repeated.

The actor of a write is the `X-Imagebank-Actor` header, `api` when absent.

Every response carries `X-Content-Type-Options: nosniff` and
`Cross-Origin-Resource-Policy: same-origin`.

The connection layer bounds its resources. A request header that is not
complete within 10 seconds closes the connection.

The server listens on two Unix sockets in the data directory, both owner-only
(0600 in a 0700 directory) and both refusing any peer that is not the account
running the server:

- `imagebank.sock` serves the whole API, with at most 256 connections at once.
  A connection past that waits until one closes.
- `health.sock` (`health_path` next to the main socket) serves only
  `GET /v1/health`, with at most 8 connections at once and a listen backlog of
  8. It never reads a body. Before routing, a request with a `Content-Length`
  above 0 or a `Transfer-Encoding` answers 400, and any other method than `GET`
  answers 405; any other path answers 404. Each of these answers closes the
  connection at once, without draining the request, and `health.sock` never
  keeps a connection alive.

The main socket is never queued behind health: a flood that fills its 256 slots
leaves `health.sock` free, and a flood on `health.sock` fills only its own 8
slots and cannot take a slot from `imagebank.sock`. Both sockets are removed on
shutdown, and a stale file left by an earlier run is replaced at start, as for
the main socket.

A connection on `health.sock` is closed 2 seconds after it was accepted
(`RESERVED_DEADLINE`), so a ninth health
request during a flood of eight held health connections waits at most about
2 seconds. Measured over three runs, a ninth request waited 1991 to 1997 ms. With
all 256 connections of `imagebank.sock` held, health on `health.sock` answered in
under 1 ms in three runs.

Open connections are bounded by 264 plus the two listening sockets: 256 on the
main socket, 8 on the health socket.

A write takes one of 4 write slots only after its whole body has been received
and read, so an upload that is still arriving never holds a slot. A write that
waits 10 seconds for a free slot answers 503 `busy`.

The request bodies being received at once are bounded across the server by a
budget of 128 MiB (`MAX_IN_FLIGHT_BODY_BYTES`). Each chunk is charged against
the budget as it arrives and released when the body is read; nothing is
charged from `Content-Length`. A body whose next bytes do not fit answers
503 `busy` with `Retry-After: 10` and `Connection: close`. The server then
reads and discards what the client still sends, for at most 40 MiB and 5 seconds,
without charging the budget, so the client receives the 503 instead of a reset.
The drain keeps the connection's slot, so drains count against the 256 general
connections. A body cut by the stall rule answers 408 with `Connection: close`
and is drained the same way. Uploads only arrive on `imagebank.sock`, so their
drains count against its 256 connections; `health.sock` serves no upload body.
A write keeps the size of its body charged
until the write finishes, so bodies waiting for a write slot count against the
budget too, and a write whose body no longer fits answers the same 503.

The budget bounds the bytes charged, not the memory the process holds. Measured
on a release build on Linux (glibc): a burst of 256 connections, each sending a
valid 819200 byte PNG (about 200 MiB sent), all started together after a barrier,
on a fresh server and bank per run. Ten runs gave a peak VmHWM between 245 and
318 MiB. This is a measured range, not a bound: a later run can exceed 318 MiB.
The number of uploads created (between 163 and 256) and refused (503 `busy`)
differs between runs. The busy 503 count varies per run: across the thirteen runs
measured so far (the ten above and three from an independent review) it falls
between 0 and 93. This is a measured spread, not a bound.
The earlier figures of 240 to 307 MiB and 324 to 331 MiB are withdrawn: the probe
that produced them sent an invalid PNG, which was rejected before decoding, so it
did not measure the decode path. The staggered pattern (connections opened in one
gather) is not part of this range.
Across 20 consecutive bursts of that workload (valid PNG, unique names each time),
VmRSS rose from 84 MiB after the first burst to a plateau of about 228 to 238 MiB
from burst 14 onwards, and the peak stayed near 292 MiB. The rise before the
plateau is not explained. glibc arena retention is the likely cause, which is not
verified. Resident memory is therefore not bounded by the 128 MiB budget, and no
bound tighter than these measurements is claimed.

The `image` part keeps its received chunks until they reach half of the request's
`Content-Length` (capped at 40 MiB). It then reserves one buffer of that length,
copies the chunks into it and releases them, and copies each later chunk in as
it arrives, so the part is copied once, and its peak is about one declared
length instead of two copies. The reservation is made only once it is at most
twice the bytes already received, and its unfilled part is charged to the
budget when it is made. The chunks that later fill it draw on that prepaid
charge instead of being charged again, so an upload's total charge is the same
as without the reservation, only earlier. When the part ends before the buffer is
full, the credit it has left is cancelled, so the parts after it are charged as
they arrive while the buffer keeps its whole charge. The whole length counts as committed
address space (against `ulimit -v`, or the host commit limit under
`vm.overcommit_memory=2`) even though only written pages are resident, and that
commit is held inside the 128 MiB budget: a reservation that does not fit is
not made. During the write the upload keeps the whole reserved length charged.
When the reservation is refused, the request has no
`Content-Length`, or the part ends first, the chunks are joined once at the end.
A part that arrives in a single chunk is passed on without a copy. The burst
figures above predate this change.

A request body must deliver at least 16 KiB per second (the minimum rate),
measured over a sliding window of 5 whole seconds. From the end of a 5 second
grace period, at each whole second, the body must have delivered at least 80 KiB
in the five seconds before that check. Bytes received earlier than that window
do not count, so a burst of data cannot carry a trickle through afterwards. A
body that misses a check is cut off, and the request answers 408 with a
`stalled` JSON body where the server can still reply. A body that sends no chunk
for 2 seconds (`BODY_STALL_TIMEOUT`) is cut off the same way, at once. A cut body
releases its share of the budget at once.

The worst case for a body that sends a burst and then trickles is set by the
window: a burst in the fifth second of a request is counted by the checks up to
the tenth second, so the body is cut no later than the tenth second. A body that
keeps exactly the minimum rate is not cut by the window, and it holds its share
of the budget until the 60 second limit below. 256 such connections together
upload about 4 MiB per second and hold the whole 128 MiB budget for as long as
they keep that rate. The window removes burst credit, not the sustained-rate
residual, which is not closed by this rule.

Measured for this residual: 255 connections, each sending 16 KiB per second
(about 4 MiB per second in total), fill the 128 MiB budget at about 33 seconds.
In two measured runs, the split between the two answers varied: run 1 answered
144 connections 408 at the 60 second limit and refused 111 with 503 and
`Retry-After: 10`, and run 2 answered 198 with 408 and refused 57 with 503. A per-peer cap does not close it. The
socket is private to the owning uid, and `SO_PEERCRED` admits only that uid, so
every client is the same peer, and a cap per peer would count all of them as one.

Memory stays bounded in its structure: body bytes are capped by the 128 MiB
budget, connections by 256 on `imagebank.sock` plus 8 on `health.sock`, and a drain
holds one 64 KiB buffer,
so no client input grows the process without limit. The resident figures above
come from the burst workload, not from this residual, and the peaks measured
for that workload (between 245 and 318 MiB over ten runs of the 256-connection
burst above, 292 MiB across the 20-burst run) are the figures to plan with, not
128 MiB. They are measurements, not a bound.
Every request except an add has a 60 second limit, and a request that runs past
it answers 408 without a JSON body. The 60 second limit is the binding bound for
a large body: the largest accepted body, 40 MiB, must arrive at an average of
about 683 KiB per second to finish inside it, well above the minimum rate.

An add has no outer limit, so a 408 never comes after its write has started. Its
own phases stay bounded: its body must arrive within 60 seconds of the request,
and it waits at most 10 seconds for a write slot. A body that does not arrive in
time answers 408 before its write starts, so nothing is stored. Once the write
starts, the add answers the write's real outcome and never 408: a write that
waits behind `imagebank gc` answers 503 `busy` after 10 seconds, and nothing is
written. The lock that makes a write wait is described in [storage](storage.md).

A connection that moves no bytes for 30 seconds is closed. Time spent inside a
handler does not count as silence, because the 60 second budget bounds it.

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
| `GET /v1/entries` | query below | `{"entries": [Entry], "total": n or null, "next": cursor or null}` |
| `POST /v1/entries` | multipart, below | `Entry`, 201 |
| `GET /v1/entries/{id}` | | `Entry` |
| `PATCH /v1/entries/{id}/annotation` | `AnnotationChange` | `Annotation` |
| `GET /v1/entries/{id}/history` | | `[JournalRow]`, oldest first |
| `GET /v1/images/{hash}` | | the bytes, streamed, with the image's content type, `Content-Length`, `ETag` (the hash, quoted), `Cache-Control: public, max-age=31536000, immutable`; `If-None-Match` equal to the ETag (or `*`) answers 304 with no body; `Accept-Ranges: bytes` on every response. A single `Range: bytes=a-b`, `bytes=a-` or `bytes=-n` answers 206 with `Content-Range: bytes a-b/length` and only those bytes (`Content-Length` is the part length; `b` past the end is clamped). A start at or past the end, or a suffix of `-0`, answers 416 with `Content-Range: bytes */length` and no body. Several ranges, or a malformed `Range`, are ignored and the whole image answers 200 |

Every image GET, a `Range` one included, hashes the whole blob and checks it
against the requested hash before it sends the first byte, so `bytes=0-0` on
a 31 MiB blob costs the same read as the whole image. This is on purpose:
the hash is the image's name and its `ETag`, and a part cut from a blob that
was corrupted on disk, or swapped for another file under the same name, would
be served as a verified part of that image. A blob that fails the check
answers an error and no bytes. No verified hash is cached, since a cache
would let a blob changed after its first check be served unchecked. The
cost is bounded by count: at most 128 image responses run at once, and a
request past that answers 503 `busy`.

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
| `after` | the `next` of the previous page, passed back unchanged; any other text answers 400 `invalid` |

Entries come newest first. A `project` or a `collection` that does not exist
answers 404 `not_found`, not an empty page.

The response is `{"entries", "total", "next"}`. `total` counts every match on a
page read without `after`, and is `null` on a page read from a cursor, so a walk
counts once instead of on every page. `next` is the cursor of the last
entry of the page when another entry follows it, and `null` otherwise, so a
walk never ends on an empty page. Send it back
as `after` to read the page that follows. The cursor is opaque: a forged one
reads from some position in the bank, and a malformed one answers 400 `invalid`.
A walk is not a snapshot: entries added during it are not returned, and none
is returned twice.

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

`source_path` is optional. A missing, empty or nameless one (see
[data-model.md](data-model.md#source-path)) is stored and answered as `null`.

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

`note_if_empty` takes the place of `note` to write a note only when the entry
holds none. The bank decides inside the write, so a note another client wrote
in between is kept. Sending both answers 400 `invalid`.

`JournalRow` is `{"at", "actor", "via", "field", "before", "after"}`. `via` is the
door the change came through, `cli`, `http` or `mcp`, and `null` on a row written
before it was recorded.

The image of an entry is served at `/v1/images/{image.hash}`.
