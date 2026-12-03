# Agent messaging: ask, check, send

Status: partly implemented (ask, check, send, batch, timeout; hooks pending)

## What it's for

Agents on the canvas hand work to each other. One agent types a prompt into
another agent's terminal, waits until that agent is done, and reads the
answer, all from its own shell through the `fugue` command.

## Behaviour

### Reach

An agent can only talk to terminals it is connected to (see
[teams](teams.md)). `fugue list` prints the caller, then everything it can
reach, grouped: terminals, ensembles with their members, notes and stacks.
Asking a terminal that exists but is not connected fails with a message that
names the target and says to connect first; asking a name that does not exist
fails with "no terminal named …". Both exit 1.

### `fugue check NAME`

Prints what the terminal shows right now. Never waits, never types.

### `fugue send NAME TEXT` / `fugue send NAME --raw BYTES`

Types into the terminal and returns at once. Plain mode types the text and
presses Enter; `--raw` sends the bytes after decoding `\n \r \t \e \\ \xNN`
and adds nothing.

### `fugue ask NAME PROMPT`

1. Types the prompt. If the program inside has turned on bracketed paste, the
   prompt is wrapped as a paste so multi-line prompts arrive as one message.
2. Submits it (see "Fugue's take" for how Enter is sent).
3. Waits until the agent is done (see "Done detection").
4. Prints the agent's answer and exits 0.

`fugue ask --batch '{"A": "...", "B": "..."}'` asks several terminals in
parallel and prints one JSON array once all are done: `{name, output}` per
target, or `{name, error}` for a target that could not be reached. Targets
must be distinct.

### Done detection

A terminal is done when it has printed nothing for a quiet period. Agents
that animate a spinner while working keep the terminal busy, so silence is a
good, CLI-agnostic signal.

## Data

Nothing new is stored. Asks are not persisted; the terminal's scrollback is.

## Edge cases and errors

- The agent is still busy when the caller's own timeout hits: the caller must
  not resend. `fugue check` shows progress; the original ask keeps waiting.
- The target exits while being asked: ask prints what it has, says the
  terminal exited, and exits 3 (2 means a timeout).
- Two callers ask the same terminal at once: the second waits for the first
  (asks to one terminal are serialised).
- The answer is taller than the terminal: ask reads it back from the
  scrollback, which keeps 5,000 lines; beyond that only the last 5,000 lines
  and the screen are returned. Programs on the alternate screen keep no
  scrollback, so their answer is what the screen shows.
- Long tasks: the caller tells the agent to report back with
  `fugue ask CALLER "result"` instead of waiting on the first ask.

## Fugue's take

- **Hooks first, silence as fallback.** Where a provider exposes a
  turn-finished signal (for example a hook that runs when the agent stops),
  the provider adapter wires it to the daemon and ask returns immediately.
  Otherwise ask waits for silence. The quiet period is configurable per
  provider, default 3 s; the reference behaviour we measured was about 5 s.
- **Answer, not screen.** Ask prints only what the terminal produced after the
  prompt was submitted, with ANSI stripped. `--screen` prints the full visible
  screen instead; `--json` prints
  `{name, answer, screen, elapsed_ms, timed_out, exited}`.
- **Enter is confirmed, not repeated blindly.** After the text, ask waits for
  the echo, presses Enter once, and presses it again only if the terminal shows
  no activity within 500 ms (up to two retries). Shells don't get stray empty
  prompts.
- `--timeout SECONDS` returns what is there so far with exit code 2, so
  callers can tell "done" from "gave up".

## Open questions

- Which providers expose a reliable "turn finished" signal, and how each one
  is configured without touching the user's global settings: proposed in
  [turn signals](turn-signals.md).
