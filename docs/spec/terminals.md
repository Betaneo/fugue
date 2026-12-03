# Terminals

Status: draft

## What it's for

A terminal is where an agent or a shell runs. People start them from the
canvas, conductors recruit them, and both expect them to keep running, keep
their output, and come back after a restart with as little lost as possible.

## Behaviour

### What Fugue does today

- The daemon owns every PTY. The desktop app and the CLI are clients: closing
  the app leaves every terminal running, and reopening it shows the current
  screen.
- A terminal's command runs inside the user's login shell, so a shell remains
  when the agent exits.
- When the daemon starts, it relaunches every terminal that was not removed,
  with its command, directory, role and conductor flag. A terminal whose
  directory is missing is not launched but keeps its place and connections;
  one whose role was deleted comes back without it.
- Output from before the restart is lost.

The rest of this spec is new.

### Presets

A preset is a named way to start a terminal: a command, optionally a
[provider](providers.md) and an account, and defaults for the options below.

- `fugue preset list` shows name, command, provider and account.
- `fugue preset create NAME [--provider ID] [--account A] [--resume]
  [--keep-alive tmux] [--no-history] -- COMMAND…` and
  `fugue preset delete NAME`. From inside Fugue, only a conductor may create
  or delete presets.
- Built-in presets: `shell`, plus one per built-in provider whose program is
  installed (`claude`, `codex`, `gemini`, …). They cannot be deleted, only
  hidden from the canvas menu.
- `fugue spawn NAME --preset P` and `fugue recruit NAME --preset P` use one.
  Without `--preset`, a command given after `--` is matched to a provider by
  its program name, so turn signals and resume still work; `--provider none`
  turns that off. A recruit without either copies the conductor's preset, as
  [teams](teams.md) says.

### Size

New terminals start at 40 rows × 120 columns unless `--size ROWSxCOLS` is
given. A terminal has one size. The canvas fits it to the node as the person
resizes the node; when several clients show the same terminal, it follows
the client the person last typed into or focused, and the others draw the
same grid scaled to fit. Sizes outside 1–1000 are refused. Resizing an exited
terminal does nothing.

### `fugue restart NAME [--fresh]`

Relaunches a terminal in place with its command, directory, role and account;
its node, name and connections stay. A running terminal is stopped first. The
history so far is kept, followed by a dim separator line. `--fresh` skips
session resume. Same reach rules as `kill`: people anywhere, agents only as
conductor.

### History across restarts

The daemon writes each terminal's history (the last 5,000 lines it keeps for
`ask`, with colours, plus the visible screen) to disk when it shuts down and
every 30 s while output changes. When the terminal is relaunched, the saved
history is drawn first, then a dim `restored HH:MM` separator, then the new
process starts. An `ask` never reads across the separator.

`--no-history` on spawn or preset keeps a terminal's history in memory only,
for terminals that show secrets. Removing a terminal deletes its history.

### Resuming an agent's session (opt-in)

With `--resume` (or a preset that sets it), a relaunched agent continues its
last conversation instead of starting fresh:

1. Fugue learns the agent's session id: it chooses one at launch when the
   provider accepts it (Claude Code `--session-id`), and otherwise records
   the id that arrives with the session-started or turn signals of
   [turn signals](turn-signals.md). A new id (the person cleared the
   conversation) replaces the old one.
2. On relaunch, Fugue starts the provider's resume form with that id instead
   of the plain command: `claude --resume ID`, `codex resume ID`,
   `gemini --resume ID`, with the same role flag and turn hooks the plain
   command would get. The terminal's command itself does not change.
3. If no id is known, or the resumed agent exits within 5 s with an error,
   Fugue starts the plain command and prints a dim line saying the session
   could not be resumed.

`fugue restart --fresh` and terminals without `--resume` always start
fresh. Resume is off by default.

### Keeping agents alive

- **Default:** a terminal lives as long as the daemon.
- **Daemon as a service:** `fugue daemon service install` registers `fugued`
  as a user service (systemd user unit on Linux, launch agent on macOS) that
  starts at login and is restarted if it crashes; `uninstall` removes it.
  Then terminals only restart on reboot or upgrade.
- **Per terminal, `--keep-alive tmux`:** the command runs in a tmux session
  on a tmux server private to Fugue (its own socket in Fugue's runtime
  directory, never the person's default server). A daemon restart or upgrade
  reattaches to the session instead of relaunching, so the agent never
  stops; nothing survives a reboot. tmux redraws the screen on reattach.
  Kept-alive terminals need no resume. Removing the terminal ends its tmux
  session.

### Relaunch order

Terminals relaunch in the order they were created, at most four at a time,
so a canvas of twenty agents does not start twenty logins at once. Each shows
`booting` until it first prints.

## Data

The daemon's database keeps per terminal, in addition to today's name,
command, directory, role and conductor flag: preset, provider, account,
size, the resume flag and last session id, keep-alive mode and whether
history is kept. Presets live in the same database. History files live in
the daemon's data directory, one per terminal, readable only by the user,
capped at 4 MiB.

## Edge cases and errors

- `--keep-alive tmux` without tmux installed: refused with "tmux is not
  installed; start the terminal without --keep-alive or install tmux".
- A tmux session from Fugue's server with no matching terminal at daemon
  start (the terminal was removed while the daemon was down): ended.
- A history file that cannot be read: skipped with a warning in the log; the
  terminal starts empty. A full disk never blocks a terminal; history is just
  not saved.
- A directory that comes back after a restart: the waiting terminal starts
  on the next daemon start or with `fugue restart NAME`.
- The agent's program is no longer installed: the login shell reports it and
  stays, as today; resume is not attempted.
- Resizing to the same size is a no-op and sends nothing to the program.

## Fugue's take

- **Headless by design.** Restarts are about the daemon, not the window; the
  app can come and go without touching any agent.
- **Resume by id.** Fugue gets the agent's session id through the
  provider's documented flags and hooks, and restarts with the provider's own
  resume option; shutdown needs no cooperation from the agent.
- **tmux is optional and private.** Most people never need it; those who do
  get a server Fugue owns and cleans up, separate from their own sessions.
- **History on disk is opt-out and private** (user-only permissions,
  deleted with the terminal).

## Open questions

- Should resume be on by default for agent presets once it has been used for
  a while?
- Other OSes: a service for Windows, and keep-alive without tmux.
- When the daemon stopped mid-turn, should the relaunched terminal say the
  last turn was cut short?

Sources: Claude Code CLI reference (code.claude.com/docs/en/cli-reference:
`--session-id`, `--resume`); Codex CLI reference
(developers.openai.com/codex/cli/reference: `codex resume`); Gemini CLI
session management (geminicli.com/docs/cli/session-management: `--resume`).
