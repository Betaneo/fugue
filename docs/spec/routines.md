# Routines

Status: draft

## What it's for

Recurring or one-off prompts: "every morning, ask the reviewer to summarise
open pull requests", "remind me at 15:00".

## Behaviour

- `fugue routine create NAME --command TEXT <schedule> [--terminal T]
  [--reminder] [--count N] [--until DATE] [--pre-run CMD] [--no-notify]
  [--disabled]`.
- Schedules: `--every 30m`, `--daily 09:00`, `--weekly mon,fri@09:00`,
  `--once "YYYY-MM-DD HH:MM"`.
- When a routine fires it is delivered like an ask to the target terminal
  (default: the creator). If the target is busy the run is skipped and
  recorded as skipped.
- `--pre-run CMD` runs a shell command first; its output replaces
  `{{output}}` in the routine text.
- `--reminder` notifies the person instead of typing into a terminal.
- `list`, `show`, `edit`, `enable`, `disable`, `run` (fire now), `delete`.
- A `--once` routine is removed after it fires.

## Data

Routines and their run history live in the daemon's database, so they fire
while the desktop app is closed.

## Edge cases and errors

- A schedule in the past is refused.
- If the daemon was down at fire time, the run is recorded as missed and not
  replayed, unless the routine opts in with `--catch-up`.

## Fugue's take

- Routines run in the daemon, not the window: closing the app never stops
  them.
- Run history (fired, skipped, missed, the answer) is kept and visible.
