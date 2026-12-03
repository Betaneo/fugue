# Feature specs

One file per feature, written **before** it is built, in our own words
(see the clean-room rule in [`AGENTS.md`](../../AGENTS.md)).

Template:

```md
# <Feature>

Status: draft | agreed | implemented

## What it's for
One paragraph: the problem it solves for the person or the agent.

## Behaviour
What the user sees and does, step by step. CLI commands with their exact
arguments, output and exit codes.

## Data
What is stored, where, and what survives a restart.

## Edge cases and errors
Missing targets, name clashes, the target is busy, the daemon is down, ...

## Fugue's take
Where we deliberately do the same, differently, or better — and why.

## Open questions
```

## Specs

| spec | status |
|---|---|
| [agent messaging: ask, check, send](agent-messaging.md) | partly implemented |
| [teams: conductor, recruit, connections, ensembles](teams.md) | partly implemented |
| [roles](roles.md) | implemented |
| [notes and stacks](notes.md) | implemented |
| [routines](routines.md) | draft |
| [turn signals and prompt delivery](turn-signals.md) | draft |
| [terminals: presets, resize, restore](terminals.md) | draft |
| [floors: isolated working copies](floors.md) | draft |
| [providers, accounts and usage](providers.md) | draft |

## Still to write

1. Workspace & canvas (nodes, pan/zoom, persistence)
2. Browser portals
