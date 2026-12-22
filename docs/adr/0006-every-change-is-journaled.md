# 0006. Every annotation change is journaled with its actor

Date: 2026-11-25. Status: accepted.

## Context

Several agents and a person annotate the same entries. Without a trace, an
agent that sets `reject` on the owner's favourite leaves no way to see who
did it or what the value was.

## Decision

Each add and each changed field writes a journal row with the time, the
actor, the door (`cli`, `http` or `mcp`), the field, the value before and the
value after, in the same transaction as the change.

## Consequences

- `history` answers who changed what, when and through which door.
- A wrong change can be reverted by hand from its `before` value.
- The journal grows with every edit; at a few hundred bytes per row this is
  negligible for a personal bank.
