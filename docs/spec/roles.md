# Roles

Status: implemented (global scope; workspace scope waits for workspaces)

## What it's for

A role is a reusable job description ("reviewer", "test writer") given to an
agent when it starts, so a team can be assembled from known parts without
retyping prompts.

## Behaviour

- `fugue role create NAME PROMPT [--scope workspace|global]`,
  `role list`, `role show NAME`, `role edit NAME OLD NEW`, `role write NAME
  PROMPT`, `role delete NAME [--force]`.
- `role list` shows each role's first line and which terminals use it.
- Deleting a role in use is refused unless `--force`, which also unassigns it.
- A role is given at recruit (`--role`) or later with
  `fugue role assign TERMINAL ROLE` (`--none` clears it). Assigning restarts
  the agent so it starts fresh with the role.

### How the agent receives the role

Agents read instructions from files they already know (`CLAUDE.md`,
`AGENTS.md`, …) or from launch flags. Fugue uses, per provider, the first
mechanism that works:

1. **Launch flag** when the provider supports one (for example an "append to
   system prompt" option). The agent starts in the real project directory.
2. **Role directory** otherwise: Fugue writes the role to a directory as every
   instruction file name the provider reads, and starts the agent there. The
   file wraps the prompt with a short note giving the real project directory
   and telling the agent to work there.

### What we measured

Validated with real agents on 2026-12-01: Claude Code received a role
through its prompt-file flag and answered from it while running in the
project; Antigravity read the same role from the run directory. Both
answered within one ask.

Terminals started with a role also get `FUGUE_ROLE` (the role's name) and
`FUGUE_ROLE_FILE` (the rendered prompt), so shells and scripts can read it.

## Data

Roles live in Fugue's data directory (`roles/<id>/role.json` with name,
prompt, colour, icon, scope, workspace), never inside the user's project.
Role directories for mechanism 2 are created under Fugue's data directory too
and removed when the role is deleted.

## Edge cases and errors

- Two roles with the same name in one scope are refused.
- A workspace role shadows a global role with the same name.

## Fugue's take

- Nothing is written into the user's repository, so no `.gitignore` edits are
  needed.
- Preferring a launch flag keeps the agent's working directory, git root and
  relative paths correct from the first command.
