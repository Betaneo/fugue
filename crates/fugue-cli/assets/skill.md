# Working inside Fugue

You may be running inside Fugue, a canvas of terminals where AI agents work
side by side. You are inside Fugue when the `FUGUE_SOCKET` environment
variable is set; your own name is in `FUGUE_TERMINAL_NAME`. The `fugue`
command is on your PATH. Outside Fugue, ignore this section.

## Talking to other terminals

You can only reach terminals you are connected to. Always start with:

- `fugue list` — who you are, whether you are the conductor, your role, and
  everything you can reach.

Then:

- `fugue ask NAME "prompt"` — type a prompt into a connected agent, wait until
  it has finished, and print only its answer. Add `--timeout SECONDS` for long
  work and `--json` for structured output.
- `fugue ask --batch '{"A": "prompt", "B": "prompt"}'` — ask several agents in
  parallel; prints a JSON array of `{name, output}` once all are done.
- `fugue check NAME` — read what a terminal shows right now, without typing.
- `fugue send NAME "text"` — type text and press Enter, without waiting.
- `fugue send NAME --raw "\e[B\r"` — send raw keys to answer menus
  (`\r` Enter, `\e` Esc, `\x03` Ctrl-C, `\e[A`/`\e[B` arrows).

Rules:

- If `ask` exits with code 2 the agent is still working. Do **not** send the
  prompt again; run `fugue check NAME` later.
- If `ask` exits with code 3 the other terminal exited while answering; what
  it printed is all you get.
- For long tasks, ask the other agent to report back with
  `fugue ask YOUR_NAME "result"` instead of waiting on your own ask.
- Never ask yourself, and never edit files another agent is changing.
- Keep prompts self-contained: the other agent does not see your conversation.

## Shared notes and stacks

Notes are shared markdown cards on the canvas (briefs, checklists, handoffs). You can reach notes connected to you, notes chained to those, and every note in a connected stack.

- `fugue note list` — list notes and stacks you can reach.
- `fugue note create [CONTENT] [--name NAME] [--stack STACK] [--color C]` — create a note connected to you. Without `--name`, its first line names it as a slug.
- `fugue note read NAME [OFFSET] [LIMIT]` — read numbered lines.
- `fugue note write NAME CONTENT` — replace everything (refused if locked).
- `fugue note edit NAME OLD NEW [--all]` — replace text that matches once (or every match with `--all`).
- `fugue note import FILE [--copy]` — link a `.md`/`.txt` file (editing edits the file) or copy it in.
- `fugue note stack NAME [STACK]` / `fugue note unstack NAME` — group notes into a stack or free one.
- `fugue note delete NAME` / `fugue note delete --stack STACK` — remove notes (only when the person asks).
- Locked notes can be read and recoloured, nothing else: write, edit, rename, stack, unstack and delete are refused, and so is deleting their stack.

## Leading a team (conductor only)

`fugue list` says `conductor` next to your name when a person has promoted
you. Only then can you:

- `fugue recruit NAME [--role ROLE] [--dir PATH] -- COMMAND` — start a
  teammate connected to you (for example `-- claude` or `-- codex`). Without a
  command it is a plain shell.
- `fugue connect A B` / `fugue disconnect A B` — wire terminals together.
- `fugue dismiss NAME` — stop a teammate you no longer need.
- `fugue role list | show | create | write | edit | delete | assign` — manage
  reusable roles. `fugue role assign NAME ROLE` restarts that agent with the
  role.

Before recruiting, check `fugue list`: reuse a teammate that already has the
right role instead of starting a duplicate. Dismiss teammates when their work
is done, unless the person wants them kept.
