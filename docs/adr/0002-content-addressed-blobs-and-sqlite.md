# 0002. Blobs addressed by SHA-256, one SQLite index

Date: 2026-11-25. Status: accepted.

## Context

Three options were weighed: per-project folders with a JSON file next to
each image (readable, versionable, but slow to search, fragile under
concurrent writers, blind to duplicates); indexing existing folders in
place (no copy, but a moved file breaks its link, and captured images still
need a home); a content-addressed store with a database index.

## Decision

Image bytes go to `blobs/<2 hex>/<sha256>.<ext>`, written once and never
modified. Everything else lives in one SQLite database in WAL mode.

## Consequences

- Duplicates cost nothing and are detected for free.
- Search on tags, status, prompt, seed and project is a query, not a walk.
- Concurrent processes are safe through SQLite's locking.
- The bank is not browsable as plain folders; `imagebank export` writes a
  collection back as `manifest.json` plus `sources/` when one is needed.
