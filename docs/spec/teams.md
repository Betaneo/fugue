# Teams: conductor, recruit, connections, ensembles

Status: partly implemented (conductor, recruit, connect, dismiss; ensembles pending)

## What it's for

One agent coordinates others: it starts teammates, gives them roles, wires
who can talk to whom, and removes them when the work is done. The person stays
in control of which agent may do this.

## Behaviour

### Conductor

Any terminal can be promoted to conductor from its header menu or the new
terminal dialog. Only a conductor can run the team commands below; anyone
else gets "this terminal is not the conductor; promote it on the canvas".
Ordinary agents can still `list`, `ask`, `check`, `send`, and use notes.

### `fugue recruit NAME [--preset P] [--role R] [--dir PATH] [--command C]`

Starts a new terminal next to the conductor's other recruits, connected to
the conductor, and returns when the terminal exists (the agent inside may
still be booting). Without `--preset`, the recruit copies the conductor's
agent. `--dir` defaults to the conductor's directory. A taken name becomes
`NAME (2)`, `NAME (3)`, …

The agent runs as the terminal's command through the user's login shell, so
when the agent exits the person is left at a shell in the same place.
(Not yet: today the agent is the terminal's process, so quitting it ends the
terminal.)

### `fugue connect A B` / `fugue disconnect A B`

Adds or removes a connection between two terminals, a terminal and a note, or
a terminal and an ensemble. Connections are undirected and drawn on the
canvas.

### Ensembles

`fugue ensemble create NAME [MEMBER…] [--without-me]` groups terminals into
one canvas node that shows one member at a time with a member list beside it.
A member reaches everything the ensemble is connected to, plus its own
connections. `ensemble add|remove|dissolve` change membership; dissolving
keeps every member running with its connections.

### `fugue dismiss NAME`

Stops the terminal and removes it with its connections. Asks for nothing;
the conductor is expected to dismiss only teammates it recruited unless the
person asked otherwise.

## Data

Terminals, connections and ensembles are canvas state owned by the daemon
(SQLite). A terminal records: name, preset, command, directory, role, colour,
icon, whether it is the conductor, and its position and size.

## Edge cases and errors

- Recruiting into a directory that does not exist fails before anything is
  drawn.
- Dismissing the conductor itself is refused.
- An ensemble with one member left dissolves automatically.

## Fugue's take

- The conductor flag is visible on the node (badge) and in `fugue list`, so
  people always know which agent can change the canvas.
- Every team command is also available to the person from the canvas, and to
  scripts through the daemon protocol; the CLI is one client, not the API.
- Recruits appear with a short "booting" state until their agent first
  prints, so `ask` can wait for boot instead of failing.
