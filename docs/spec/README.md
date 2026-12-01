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

## Planned order

1. Workspace & canvas (nodes, pan/zoom, persistence)
2. Terminals (spawn, presets, resize, restore)
3. Connections between terminals
4. Ask / check between agents (incl. detecting when an agent is done)
5. Notes (connected, chained, stacked)
6. Recruit & roles
7. Provider accounts & usage (declarative provider files)
8. Isolated floors (git worktrees)
9. Routines (scheduled prompts)
10. Browser portals
