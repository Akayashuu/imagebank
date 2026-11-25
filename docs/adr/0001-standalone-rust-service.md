# 0001. A standalone Rust project, Herrscher talks to it through a plugin

Date: 2026-11-25. Status: accepted.

## Context

The first need came from Herrscher: look at PixelLab output, pick what
ships, keep the prompt and seed of every image. Agents need the same thing.
A bank tied to Herrscher would be useless to anyone, human or agent, who
does not run it.

## Decision

imagebank is its own open source project, written in Rust, with no
knowledge of Herrscher. Herrscher gets a separate Go plugin that captures
the PixelLab backend's outbox into the bank and shows the bank in its GUI,
through the HTTP API.

## Consequences

- The bank's model stays generic: a generator is a name, its parameters are
  data.
- The HTTP API is a public contract the plugin depends on; it is versioned
  under `/v1`.
- Rust gives one static binary with bundled SQLite, nothing to install next
  to it.
