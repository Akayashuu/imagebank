# Storage

## The data directory

Resolved in this order: `--data <dir>`, then `IMAGEBANK_DATA`, then
`$XDG_DATA_HOME/imagebank`, then `~/.local/share/imagebank`.

```text
<data>/
├── imagebank.db          SQLite index (plus -wal and -shm while open)
└── blobs/
    └── 3f/
        └── 3f9a…c1.png   one file per distinct image, named by its SHA-256
```

The directory is created with mode `0700` on first use.

## Blobs

- The name is the lowercase hex SHA-256 of the bytes, the extension is the
  sniffed format. Two adds of the same bytes write one file.
- A write goes to `<hash>.<ext>.tmp` in the final directory, is synced, then
  renamed. A crash leaves at worst a `.tmp` file, never a truncated blob.
- Blobs are never modified. `imagebank gc` deletes blobs and `.tmp` files no
  image row refers to.
- An add writes its blob before its catalog row. When the row write fails (a
  `busy` error, a 503 at the server), the blob stays on disk with no row: an
  orphan. The add does not delete it, because a concurrent add of the same
  bytes may have just committed a row for that same file. `gc` removes the
  orphan once its modification time is older than `GARBAGE_MIN_AGE` (one
  hour) and no row refers to it.
- One image is at most 32 MiB. The format and the size come from the file
  header only; anything that is not PNG, WebP, GIF or JPEG is refused, and so
  is an image with a zero width or a zero height (415 `unsupported_image`).
- Writing bytes that are already stored renews the file's modification
  time, so `gc` counts a re-added image as recent again.
- `gc` only deletes regular files. A symlink in `blobs/`, or a shard that is
  a symlink, is neither followed nor removed.
- A file `gc.lock` in the data directory, created when the bank opens,
  serialises collection against writes. Each add holds a shared lock from
  the blob write until its catalog row is committed. `gc` holds the exclusive
  lock for its whole run, including the read of the referenced hashes, so an
  add in flight is never swept and a blob written by an add is never removed
  before its row exists. The lock is an advisory `flock`, released when the
  process ends.
- The lock is not fair: `flock` gives no queue, so a steady stream of adds can
  delay a waiting `gc`. An add waits at most `SHARED_LOCK_WAIT` (10 seconds)
  for a running `gc`, then fails with a `Held` error: the server answers 503
  `busy` and the CLI exits unavailable, and nothing is written. `gc` itself
  still blocks on its exclusive lock for its whole sweep, and no server route
  runs `gc`, so only the CLI waits there. Run `imagebank gc` when no import or
  agent session is writing. The 10-second bound keeps an add under the HTTP
  request timeout (60 s), which applies to every request. A client that retries after a 408 gets 409 `conflict` for the same
  name, and must check the collection: when the entry is there, the add
  succeeded.

## Export

`imagebank export` writes a collection into an empty target directory. The
files go first into a staging folder `.imagebank-export-*` beside the target,
which is renamed to the target only once complete. A failed export removes
the staging folder and leaves no target behind. The staging folder is
created with mode `0700`, and the exported folder keeps that mode. A missing
parent of the target is created with the default mode of the process (the
umask applies), not `0700`: only the exported folder is private.

## SQLite

- Bundled SQLite through `rusqlite`, so the binary needs no system library.
- `journal_mode = WAL`, `synchronous = NORMAL`, `foreign_keys = ON`,
  `busy_timeout = 5000`. WAL lets readers run while one writer commits; the
  busy timeout makes a second writer wait instead of failing. With
  `synchronous = NORMAL` a commit is durable at each WAL checkpoint rather than
  on every commit: a power loss can drop the last committed writes, but the
  database stays consistent. A dropped row leaves its blob unreferenced, which
  `gc` removes after an hour.
- Every write is one `BEGIN IMMEDIATE` transaction, so the write lock is
  taken at the start and a transaction never fails halfway on a lock.
- The schema version is `PRAGMA user_version`. Migrations are SQL files
  embedded in the binary and applied in order at open, inside a transaction.

## Concurrency

Every door opens its own connection per call. Any number of processes can
read; writers queue on the SQLite lock for up to five seconds, after which
the call fails with a `busy` error the caller may retry.

The server runs at most 4 uploads at once; further uploads wait up to 10
seconds for a slot and then answer 503 `busy`. On SIGTERM the server stops
accepting and drains open requests, each bounded by the 60-second request
timeout; blocking work still running after that is abandoned 15 seconds
later, so a parked lock wait cannot keep the process alive.

## Backup

Copy the directory while nothing writes, or run
`sqlite3 imagebank.db ".backup copy.db"` and copy `blobs/`. Blobs are
immutable, so an incremental copy of `blobs/` is always consistent with an
index copied after it.
