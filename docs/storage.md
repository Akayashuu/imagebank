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

Links inside the data directory are never followed. A symbolic link at the root,
at `blobs/`, at `imagebank.db` (or its `-wal` and `-shm`) is refused with a link
refusal, and so is a path that is not the folder or file the bank needs, or a
folder owned by another user. Nothing is read or written through a link.

The bank opens the root folder once, checks its owner on that open folder, and
opens `blobs/` from it. Each add and each collection takes the lock on that
folder and is refused as replaced when the data path no longer names it, so a
folder moved or swapped after the bank opened it is never written to in its
place.

Blobs are written and read through the folders held open at start: `blobs/`
and each shard folder are opened relative to the held `blobs/` descriptor with
no link followed. A write creates a temporary file in the held shard and renames
it inside that same descriptor, so a shard swapped for a link after it was
opened cannot redirect the write: it lands in the folder that was opened, and
the add is refused as a link when the shard name refers to a link at that point.

The bank refuses to run on a network filesystem. The root and `blobs/` are
checked with `fstatfs` when opened, and a folder on NFS, CIFS or SMB (including
SMB2 and SMB3), Ceph, Lustre, GPFS, 9P, AFS (both magics), Coda, NCP, GFS2 or
OCFS2 is refused with a network filesystem refusal, because their locks and
renames do not give the guarantees the bank relies on.

Every FUSE mount is refused too, including local ones such as encfs or
gocryptfs. The kernel reports the same type for sshfs, rclone and other remote
FUSE mounts as for a local FUSE filesystem, and their locks and renames depend
on a user-space daemon the bank cannot inspect. The refusal is a false positive
for local FUSE, and it is the accepted cost: a remote FUSE mount must not be
run as a data folder. Keep the data folder on a local disk or a local
filesystem. The FUSE refusal is not measured on a real sshfs mount, because no
such mount exists on the machine where it was written.

One gap remains: a shard folder or a mount placed below `blobs/` is not checked
one by one.

## Blobs

- The name is the lowercase hex SHA-256 of the bytes, the extension is the
  sniffed format. Two adds of the same bytes write one file.
- A write goes to a temporary file `.tmp<pid>-<counter>` (the writing process id
  and a counter local to it) in the shard directory `blobs/ab/`, created with
  `O_EXCL` so it never reuses a name another writer holds, then synced and
  renamed to `<hash>.<ext>`. A crash leaves at worst a `.tmp` file, never a
  truncated blob.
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
- The index (`imagebank.db`, with its `-wal` and `-shm` files) is created
  mode 0600, and a wider file found on open is tightened to 0600.
  The data directory's own mode is left as it is.
- Writing bytes that are already stored renews the file's modification
  time, so `gc` counts a re-added image as recent again.
- Every read of a blob (the image bytes, the server's image route, export, the
  MCP view) hashes the file before its bytes leave the bank. A file that does
  not hash to its name is refused with an integrity error and is never served.
  A file larger than the image limit (32 MiB) is refused the same way, and the
  read stops at that limit rather than reading the file whole.
  Writing bytes that are already stored hashes the stored copy the same way,
  and replaces it when it is damaged.
- Export hashes each blob it copies, on purpose. Nothing earlier on the
  export path reads the bytes: the catalog only names the hash, so the hash
  check is the one thing that stops a blob corrupted on disk, or swapped for
  another file under the same name, from being published as that entry. It
  costs a sha256 per entry and is kept for that reason.
- A blob path that is a symlink is refused on read. On write it is replaced by
  the new file, never written through, so the link's target is left alone.
- Before a new blob is written, and before each entry of an export, the bank
  checks that the filesystem has at least 512 MiB plus the size of the pending
  write free. For an export entry the pending write is the image file plus its
  manifest line, checked with one `fstatvfs` call before either is written. The
  check stays per entry rather than once per export, so a disk that fills while
  the export runs is still caught before the next write. Below that the write is
  refused with an I/O error of kind storage-full, and no partial file is left
  behind.
- SQLite WAL growth is not covered by this reserve. The reserve gates blob and
  export writes only, so catalog writes can still fill the disk until the WAL
  is checkpointed.
- `gc` only deletes regular files. A symlink in `blobs/`, or a shard that is
  a symlink, is neither followed nor removed. The walk holds each folder open
  and removes entries relative to that handle, so a folder swapped for a link
  during the walk is not followed either.
- The lock that serialises collection against writes is an advisory `flock` on
  the data directory itself. The bank opens that directory once, when it opens,
  and every add and `gc` takes the lock on that descriptor, so no file name
  takes part in locking: renaming, replacing or removing any file in the folder
  cannot split the lock. Every process that opens the same data directory takes
  the same lock. If the data directory path later names another folder, each add
  and `gc` refuses with a `Replaced` refusal, because the bank holds the old one.
  A `gc.lock` file left by an older version is never opened. Each add, and each
  chunk of an import, holds a shared lock from the blob write until its catalog
  rows are committed. `gc` waits up to 10 seconds for the exclusive lock before
  each batch and fails with a held error if it does not get it. It walks the
  folders without the lock, one shard at a time. It then removes the candidates
  in batches of 256 files, taking the exclusive lock for each batch and
  releasing it before the next. Each candidate is checked against the index
  again under the lock, so a blob written by an add is never removed before its
  row exists, and an add in flight is never swept. The lock is released when the
  process ends.
- The exact guarantee: a sweep and a write serialise through that one lock, so
  a batch and an add never run at the same time. Order is not guaranteed by the
  lock. Fairness comes from the two markers described below, which make a
  waiting write and a waiting sweep yield to each other. The sweep does not
  split or bypass the lock; it only releases it between batches.
- The handover between batches is what lets a waiting add in. `flock` gives no
  queue, so without it a sweep that takes the lock again straight after each
  batch starves the adds. A write that waits for the lock announces itself with
  a shared lock on `gc.intent`, a second file in the data directory, for as
  long as it waits. After each batch `gc` tries that file: when a write holds
  it, `gc` leaves the lock free for 10 milliseconds before the next batch. Waiting
  writes poll every 5 milliseconds, so one of them takes the lock inside that
  gap. A write therefore waits at most two batches plus about 15 milliseconds,
  not the whole sweep. The price is a longer sweep while writes arrive.
  Measured on 200,000 blobs in release with a write every 20 milliseconds, the
  sweep took 13.1 seconds before the handover, with writes waiting up to 7.5
  seconds. With the handover it took 22.7 seconds, and all 789 writes finished,
  p50 5.9 milliseconds, p95 15.9 milliseconds, the slowest 52.9 milliseconds.
- A sweep that is about to wait for the exclusive lock announces itself with an
  exclusive lock on `gc.sweep`. A write that finds `gc.sweep` held yields for
  1 millisecond and polls again, instead of queueing on the main lock behind a
  sweep that is already waiting. Measured with saturating writers on 200,000
  orphans: with 3 writers and with 5 writers, no write failed, and the slowest
  write waited 7.4 milliseconds and 18.7 milliseconds. On the previous code
  (2d057d3) the same saturating five-writer test fails with `Held` after 10
  seconds.
- The sweep holds one batch in memory at a time. It walks the shards lazily and
  stops at 256 candidates, so the memory of a sweep is bounded by the batch and
  not by the number of orphans. Measured on 200,000 orphans with the sweep alone
  in release: peak resident memory 27.7 MB, against 51.3 MB for the previous
  code, which collected every candidate before the first removal.
- An add waits at most `SHARED_LOCK_WAIT` (10 seconds) for a running `gc`,
  then fails with a `Held` error: the server answers 503 `busy` and the CLI
  exits unavailable, and nothing is written. `gc` itself still blocks on its
  exclusive lock for its whole sweep, and no server route runs `gc`, so only the
  CLI waits there. Run `imagebank gc` when no import or agent session is
  writing. An add that is still waiting after 10 seconds answers 503 `busy` and
  stores nothing, so an add never commits after its answer.

## Export

`imagebank export` writes a collection into an empty target directory. Each
exported file and the manifest are created owner-only (mode `0600`) with
`O_EXCL` and `O_NOFOLLOW`: a file that already exists, or a link at its path, is
refused and never overwritten or written through. Names that differ only by case
get different files, so a case-insensitive filesystem cannot hold two images
under one name. The files go first into a staging folder `.imagebank-export-*`
beside the target, which is renamed to the target only once complete. The
staging folder is created and written through a descriptor the bank holds open,
and before the rename the bank checks that its name still refers to that folder.
The rename is `renameat2` with `RENAME_NOREPLACE` on the two held descriptors,
so it never replaces an existing target. A filesystem without that flag refuses
the export: there is no plain-rename fallback. A failed export removes the
staging folder and leaves no target behind. The parent folder of the target is
taken as the user named it: links among its components are followed, as for any
path the user gives. Each image is written under `sources/` at the path its name
gives, `:` making sub-folders. Two names that would give one file get a counter
(`_2`), and a file name longer than 255 bytes is shortened at a character
boundary; the manifest's `source` field records the path each entry got. The
staging folder is created with mode `0700`, and the exported folder keeps that
mode. A missing parent of the target is created with the default mode of the
process (the umask applies), not `0700`: only the exported folder is private.

`manifest.json` is one valid JSON object that is not pretty-printed: its header
fields (`project`, `collection`, `purpose`, `metadata`, `exported_at`) open the
file, then each element of `entries` is written compact on its own line, so a
line-by-line reader gets one entry per line and a JSON parser reads the whole
object.

The summary and every entry are read inside one read transaction, which is one
snapshot of the index. An add or an annotation that lands while the export runs
does not appear in it, and it does not make the export skip an entry. The `entry` table has no
`AUTOINCREMENT`, so SQLite can give a new entry the id of a deleted row only when
that row had the highest id. Within one export this cannot skip or repeat an
entry; across two exports the ids and their order are not a stable identity.

The entries come from one prepared statement, streamed row by row in `id`
order inside that snapshot. The statement is prepared once, and no page boundary
re-runs a query. The snapshot is held only while the rows are read: the image
files are written after it is released. The manifest still holds the metadata
of every entry in memory, but never the image bytes, which are read one file at
a time.

While the snapshot is open SQLite cannot checkpoint the WAL past its start, so
the WAL grows by the bytes of the writes committed during the reading phase and
no more. The bound is therefore the reading time times the commit rate. Measured
on 100,000 entries with one writer adding entries in a loop (release build, one
run each): the previous paged reads (one query per 500 rows) took 1.55 s and
the WAL peaked at 194 MB while 4,458 writes landed; the single streamed statement
took 155 ms and the WAL peaked at 20.5 MB while 479 writes landed. Seeding
took 34 to 37 s in both runs. The WAL is not capped by the disk reserve (see
above), so a long reading phase on a busy bank is the case to watch.

## SQLite

- Bundled SQLite through `rusqlite`, so the binary needs no system library.
- The database is opened through the held data directory descriptor. Its name is
  checked against the held file before the open, after it, and after WAL is set:
  a link is refused, and so is a file whose device and inode differ from the held
  one. SQLite is told not to follow a link on the final path component
  (`SQLITE_OPEN_NOFOLLOW`). The `-wal` and `-shm` files are checked for links and
  owner only: SQLite creates and deletes them at each last close, so their identity
  cannot be pinned.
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
  took under 1 ms. The total is counted on the first page only: a page read
  from a cursor leaves it out (`null` over HTTP and MCP), so later pages pay
  no full count. The HTTP API, the MCP server and the CLI all pass that cursor
  as `after`, so every door pages the same way.

### Residual: SQLite opens the database by path

`rusqlite` takes a path, not a descriptor, so the open itself is not made
through the held data directory: the name is checked before and after it, and
`SQLITE_OPEN_NOFOLLOW` refuses a link on the final component. A link swapped
in during the window between the check and the open is not caught by that
open. This is accepted. The data directory is created and kept at mode `0700`
and checked to be owned by the running user, so anything able to replace an
entry inside it already runs as that user and could read or change the
database directly. The bank does not defend against its own owner. FS round 6
judges this residual.

### WAL growth during a long read

A reader holds a snapshot, and a checkpoint cannot go past the oldest snapshot
still open, so the WAL keeps the commits made while that snapshot lives. The
growth is therefore bounded by the length of the longest snapshot, not by the
number of writes. Measured once: a 126 ms snapshot during which 417 adds ran
left a WAL of 17,930,272 bytes. That is one run, not a curve. The bound is
reasoned from how SQLite checkpoints, not measured across lengths. No keyset
paging was added for this.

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
accepting and drains open requests, each bounded by its request limits (an add
by its own phases, see [http-api](http-api.md)); blocking work still running 15
seconds later is abandoned, so a parked lock wait cannot keep the process alive.

Pooled connections must never be used across a `fork`. A forked child inherits
the parent's open file descriptors, but SQLite's unix VFS keeps its lock and
WAL-index state per process, so a connection carried into the child would act on
locks the child does not own. Closing any descriptor on a file drops the POSIX
locks the process holds on that file, so a child that closes its copy can
release the parent's locks. A child opens its own catalog after the fork and
never reuses an idle connection from the pool the parent holds.

Under 1,000 text searches at 256 concurrent clients on the 200,000-entry
fixture, the default pool of 512 threads grew to 289 threads and a peak resident
size of 656 to 678 MB, with p95 at 4.0 to 5.2 s. The cap of 32 kept 65 threads
and peaked at 98 MB, with p95 at 2.1 s and the same throughput (8.1 s wall
against 8.9 to 10.4 s).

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
