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
- A write goes to a temporary file `.tmpXXXXXX` (six random characters after
  `.tmp`) in the shard directory `blobs/ab/`, is synced, then renamed to
  `<hash>.<ext>`. A crash leaves at worst a `.tmp` file, never a truncated blob.
- Blobs are never modified. `imagebank gc` deletes blobs and `.tmp` files no
  image row refers to.
- An add writes its blob before its catalog row. When the row write fails (a
  `busy` error, a 503 at the server), the blob stays on disk with no row: an
  orphan. The add does not delete it, because a concurrent add of the same
  bytes may have just committed a row for that same file. `gc` removes the
  orphan once its modification time is older than `GARBAGE_MIN_AGE` (one
  hour) and no row refers to it.
- One image is at most 32 MiB. The format and the size come from the header,
  and the container structure is walked to its end: a PNG chunk, JPEG segment,
  GIF block or WebP RIFF size that does not add up, a file cut short, or bytes
  after the end marker is refused, as is anything that is not PNG, WebP, GIF or
  JPEG, and an image with a zero width or a zero height (415 `unsupported_image`).
  An image whose header declares more than 16384 pixels on a side, or more
  than 64 Mpx in all, is refused the same way, before any pixel is read.
  A PNG must open with its 13-byte `IHDR`, carry at least one `IDAT`, end with an
  empty `IEND`, and every chunk's CRC-32 must match its type and data; otherwise
  it is refused as malformed or with a checksum fault. No pixel is ever decoded.
  A file the bank reads must be a regular file: a device, a pipe or a folder
  is refused, and a file over the limit is refused without being read whole.
- An import writes its images in chunks of 256 images or 64 MiB, whichever is
  reached first. The cap is checked after each file, so a chunk closes after
  the file that crosses 64 MiB and can hold up to one file more than the cap
  (at most 32 MiB). For a chunk, every blob is written and synced, the shard
  directories that gained a file are synced, the blob root is synced too
  when the chunk created a shard directory, and only then is one transaction
  committed for the chunk's rows. A catalog row therefore never refers to a
  blob that is not yet on disk. A chunk that fails to commit stops the import:
  the chunks before it stay committed, and importing again skips them.
- Measured on this machine (release build, one run per size for 10,000 images,
  three runs for 500): 10,000 images took 305 s before the chunked import and
  27 s after; 500 images took 6.8 to 13.8 s before and 3.4 to 3.6 s after.
  Peak resident memory was 85 MB on the large files, because a chunk is written
  and released before the next one is read.
- The index (`imagebank.db`, with its `-wal` and `-shm` files) and `gc.lock`
  are created mode 0600, and a wider file found on open is tightened to 0600.
  The data directory's own mode is left as it is.
- Writing bytes that are already stored renews the file's modification
  time, so `gc` counts a re-added image as recent again.
- `gc` only deletes regular files. A symlink in `blobs/`, or a shard that is
  a symlink, is neither followed nor removed.
- A file `gc.lock` in the data directory, created when the bank opens,
  serialises collection against writes. Each add, and each chunk of an import,
  holds a shared lock from the blob write until its catalog rows are committed. `gc` holds the exclusive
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
  agent session is writing. An add that is still waiting after 10 seconds
  answers 503 `busy` and stores nothing, so an add never commits after its
  answer.

## Export

`imagebank export` writes a collection into an empty target directory. The
files go first into a staging folder `.imagebank-export-*` beside the target,
which is renamed to the target only once complete. A failed export removes
the staging folder and leaves no target behind. Each image is written under
`sources/` at the path its name gives, `:` making sub-folders. Two names that
would give one file get a counter (`_2`), and a file name longer than 255
bytes is shortened at a character boundary; the manifest's `source` field
records the path each entry got. The staging folder is
created with mode `0700`, and the exported folder keeps that mode. A missing
parent of the target is created with the default mode of the process (the
umask applies), not `0700`: only the exported folder is private.

The entries are read in one ordered query, not page by page: the export keeps
the newest-first order of the listing and needs no `OFFSET`, whose cost grew
with each page. Measured on 100,000 entries (release build, three runs each): a
full export took 33 to 39 s before this change and 1.3 to 3.3 s after.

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
  taken at the start and a transaction never fails halfway on a lock. An
  import commits one transaction per chunk, not one per image.
- The schema version is `PRAGMA user_version`. Migrations are SQL files
  embedded in the binary and applied in order at open, inside a transaction.
- Migration 0002 adds `entry(collection_id, created_at, id)` and
  `entry(created_at, id)`, which serve the newest-first order of the listing
  without a temporary sort, and `generation(generator)` for the generator
  filter.
- The text search folds case with Unicode lowercasing: each connection
  registers a `casefold` SQL function, so `CAFÉ` matches `café`. SQLite's
  own `LIKE` folds ASCII only.
- The text search is a `LIKE` scan over the names, prompts, negatives and notes,
  not an index. On 100,000 entries a search that matches nothing takes about
  0.08 s, and a page at offset 99,000 with limit 500 took 0.174 s before
  migration 0002 and 0.063 s after. If the bank grows well past that, the path
  is an FTS5 table kept in step with those four columns; it is not built.
- A search chooses its join order per query. Before the page, a bounded count
  of matching annotations runs (at most 2,001 rows, `SELECTIVE_MATCHES` in
  `catalog/plan.rs`), through the `annotation_status` index that migration 0004
  adds. At most 2,000 matches start from the annotations and sort the few rows
  they yield. More matches read the entries newest first from the
  `entry_created` index and look each annotation up by its key, so the page
  needs no temporary sort. When the status is dense and another filter is
  selective (its seed, generator, tag, collection or project matches at most
  2,000 entries, counted the same bounded way), the search starts from that
  filter's index instead, so a rare seed does not scan every entry. The count
  that runs before each page always keeps the planner's free join order, so a
  status page is not slowed by its count. Other filters keep the earlier join
  order.
- Measured on a 200,000-entry bank built by direct SQL inserts on the migrated
  schema: every entry shares one image hash and has origin uploaded, 199,900
  entries are keep annotations and 100 are reject annotations (1 in 2,000).
  Project pets and collection cats hold 1,500 entries each, generator gen-3
  holds 20,000 entries, and seed 999999 and seed 7 each sit on one keep entry.
  The release CLI ran `search --limit 100` for each query, median of 5 runs.
  The before tree is b03cf8e, the commit before the dense-status driver, and
  the after tree is 605323e, the branch head at measurement. Output was
  byte-identical between the two trees on every query.

  | Query | Before (b03cf8e) | After (605323e) |
  |---|---|---|
  | Dense keep, seed 999999 | 76 ms | 2 ms |
  | Dense keep, seed 7 | 73 ms | 2 ms |
  | Project pets | 43 ms | 19 ms |
  | Project pets and collection cats | 39 ms | 16 ms |
  | Generator gen-3 | 16 ms | 14 ms |
  | Keep, limit 100 | 36 ms | 25 ms |
  | Reject, 100 matches | 4 ms | 4 ms |
  | Reject, seed 999999 | 3 ms | 3 ms |

  Against main (c661b49) on the same bank: project pets 66 to 22 ms, generator
  gen-3 48 to 16 ms, collection cats 19 to 18 ms.
- Mid densities with the 2,000 threshold: 2,105 reject matches take 10 ms and
  8,000 take 12 ms, on both trees. The threshold was set on these counts only,
  and the crossover was not swept finely.
- Core search can continue from a keyset cursor: `SearchQuery::after` takes the
  `SearchPage::next` of the previous page, and the page query then reads from
  that position instead of skipping rows. On the 200,000-entry fixture, a text
  page at offset 40,000 took 0.17 to 0.19 s and the same page from its cursor
  took under 1 ms. The total is still a full count, which costs the same scan
  on every page. The HTTP API, the MCP server and the CLI all pass that cursor
  as `after`, so every door pages the same way.

## Concurrency

Every door opens its own connection per call. Any number of processes can
read; writers queue on the SQLite lock for up to five seconds, after which
the call fails with a `busy` error the caller may retry.

A walk with `after` is not a snapshot. Entries added during the walk sort ahead
of the cursor, so they are not returned. An entry whose `created_at` sorts
behind a cursor the walk has already passed is not returned either, which only
happens when the system clock steps back, since every entry takes the current
time when it is added. A walk never returns an entry twice, because the cursor
compares `(created_at, id)` strictly.

The server runs its blocking work, which is every catalog read and write, on at
most 32 threads (`MAX_BLOCKING_THREADS` in `crates/imagebank/src/serve.rs`).
This is separate from the cap of 256 connections served at once
(`MAX_CONNECTIONS` in `crates/imagebank-server/src/transport.rs`). At most 4
uploads run at once; further uploads wait up to 10 seconds for a slot and then
answer 503 `busy`. A request that runs past the 60-second timeout answers 408,
but the timeout cannot stop a blocking closure that is already running, so an
abandoned slow call keeps its thread until it ends. On SIGTERM the server stops
accepting and drains open requests, each bounded by its request limits (an add by its own phases,
see [http-api](http-api.md)); blocking work
still running 15 seconds later is abandoned, so a parked lock wait cannot keep
the process alive.

Pooled connections must never be used across a `fork`. A forked child inherits
the parent's open file descriptors, but SQLite's unix VFS keeps its lock and
WAL-index state per process, so a connection carried into the child would act on
locks the child does not own. Closing any descriptor on a file drops the POSIX
locks the process holds on that file, so a child that closes its copy can
release the parent's locks. A child opens its own catalog after the fork and
never reuses an idle connection from the pool the parent holds.

Under 1,000 text searches at 256 concurrent clients on the 200,000-entry
fixture, the default pool of 512 threads grew to 289 threads and a peak resident
size of 656 to 678 MB, with p95 at 4.0 to 5.2 s. The cap of 32 kept 65 threads and peaked at 98 MB, with p95 at 2.1 s and
the same throughput (8.1 s wall against 8.9 to 10.4 s).

A single add costs about 13 ms on the SSD that holds the bank, against 2.2 ms on
tmpfs over the same 300 adds, so about 11 ms of each add is the durable write of
its blob: the blob is synced before it is renamed into place, and its shard
directory is synced after. The catalog row commits only after the blob is
durable, so a crash never leaves a row pointing at a missing blob. Syncing the
blob and its directory is what buys that order, and no cheaper order keeps it.
An import amortises the directory syncs over each chunk of up to 256 images, and
the file sync stays per image.

## Backup

Copy the directory while nothing writes, or run
`sqlite3 imagebank.db ".backup copy.db"` and copy `blobs/`. Blobs are
immutable, so an incremental copy of `blobs/` is always consistent with an
index copied after it.
