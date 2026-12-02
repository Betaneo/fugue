# Notes and stacks

Status: implemented

## What it's for

Shared markdown on the canvas: a brief the person writes for agents, a
checklist agents keep up to date, a handoff between two agents.

## Behaviour

- `fugue note create [CONTENT] [--name NAME] [--stack STACK] [--color C]`
  creates a note beside the caller and connects it to the caller. Prints the
  assigned name.
- Without `--name`, a note is named after its first line, as a slug
  (lowercase, accents and punctuation dropped, spaces to hyphens). When the
  first line changes, the name follows and the command that changed it prints
  the new name. With `--name`, or after the person renames it, the name is
  fixed.
- `note read NAME [OFFSET] [LIMIT]` prints numbered lines (1-based) after a
  `[N lines total]` header.
- `note write NAME CONTENT` replaces everything.
- `note edit NAME OLD NEW` replaces text that occurs exactly once.
- `note import FILE [--copy]` links a note to a `.md`/`.txt` file (editing the
  note edits the file) or copies it in.
- `note stack NAME [STACK]` files a note into a stack (created if missing);
  `note unstack NAME` frees it. A terminal connected to a note that gets
  stacked becomes connected to the stack.
- `note delete NAME` and `note delete --stack STACK` remove notes; agents only
  do this when the person asks.
- Locked notes can be read but not written, renamed, moved into or out of a
  stack, or deleted, by anyone; the person unlocks them first. Their colour
  can still change. A stack holding a locked note cannot be deleted.
- Agents can reach notes connected to them, and notes chained to those.
  They file notes (`create --stack`, `import --stack`, `stack`) only into a
  stack they already reach, or a new one.

## Data

Note text lives in a file per note in the workspace's data directory; the
canvas node holds name, colour, size and position, and whether the name is
fixed.

## Edge cases and errors

- `edit` with text that is not in the note: "text not found", exit 1.
- `edit` with text found more than once: refused, listing the line numbers,
  unless `--all` is given.
- Writing, renaming, stacking, unstacking or deleting a locked note: "note is
  locked", exit 1. Deleting a stack that holds one also names the note.

## Fugue's take

- Ambiguous edits are an error instead of silently changing the first match.
- Every write records who made it (terminal or person) so the canvas can show
  "edited by Bach, 2 min ago".
