# Turn signals and prompt delivery

Status: draft

## What it's for

`fugue ask`, routines, the canvas and the person all need the same answers:
is this agent working, is it done, or is it stuck waiting for someone? And
when Fugue types a prompt into an agent's terminal, it must not mix with
another prompt or with the person's own typing. This spec defines one
turn state per terminal, decided in the daemon, and one delivery queue per
terminal. [Agent messaging](agent-messaging.md) builds on both.

## Behaviour

### Turn state

Every running terminal is in exactly one state:

| state | meaning |
|---|---|
| `booting` | started, nothing printed yet |
| `working` | the agent is busy with a turn |
| `idle` | the turn is over; the agent waits for the next prompt |
| `attention` | the agent is blocked on a person: a permission prompt, a question, a sign-in |
| `exited` | the process ended (exit code kept) |

The daemon decides the state; clients only display it. `fugue list` shows it
in place of today's `running`:

```
Helper · role Reviewer
  working 42s · claude · ~/src/app
Tester
  needs you: Allow edit to src/main.rs? · codex · ~/src/app
```

`--json` adds `turn: {state, since_ms, message}` to each terminal. The canvas
shows the state on the node header and marks terminals whose turn ended while
the person was looking elsewhere as unread, until the person focuses them.

### Where the state comes from

Fugue uses the strongest signal a terminal offers, in this order:

1. **Provider signals.** When a terminal runs a provider that supports them
   (from a preset, or recognised from its command; see
   [terminals](terminals.md) and [providers](providers.md)), Fugue launches the
   agent with its own turn hooks attached for that run only. The agent then
   reports "turn started", "turn ended" and "needs a person" to the daemon.
2. **Silence.** Otherwise, any output means `working` and a quiet period
   with no output means `idle`. The quiet period is per provider, default
   3 s, as in agent messaging.

With provider signals, a turn-ended signal is confirmed by a short quiet
period (500 ms) so the final answer has finished drawing. If the agent is
still printing 3 s later, something asked it to continue (for example the
person's own stop hook); Fugue goes back to `working` and waits for the next
turn-ended signal.

A hooked terminal falls back to silence when the agent leaves: on the
provider's session-ended signal, or when the terminal's foreground program
is the shell again, whichever comes first. Running the agent a second time by
hand in the same shell gets no hooks, so it is judged by silence.

### `attention`

A terminal enters `attention` when:

- the provider signals a permission request or a question for the person;
- an agent calls `fugue attention [MESSAGE]` for itself (for example a
  conductor that needs a decision); `fugue attention --clear` leaves it;
- a hooked terminal has been quiet for twice its quiet period without a
  turn-ended signal. Agents that animate while working go quiet mid-turn only
  when they wait for input, so this is shown as "probably needs you".

`attention` ends at the next turn-started or turn-ended signal, or once the
agent prints again after the person typed into it (they answered).
Attention an agent raised itself ends with `--clear` or when its next turn
starts. Focusing the terminal clears its unread mark, not `attention`.

While a target is in `attention`, `fugue ask` stops waiting and returns the
visible screen (which shows the question) with exit code 4, so a conductor can
tell the person instead of timing out. In `--batch`, that entry carries
`attention: MESSAGE`. Fugue never answers permission prompts on anyone's
behalf.

### Provider hooks, per run

Fugue never edits the user's own agent settings to get signals. Each hook
runs `fugue signal EVENT --provider ID`, a hidden plumbing command that reads
the provider's payload, reports it for the terminal named by
`FUGUE_TERMINAL_ID` in its environment, prints nothing and always exits 0
within one second, even when the daemon is down, so it can never slow or
block the agent. An agent can only signal its own terminal.

What the public docs offer today (see Sources):

- **Claude Code.** Accepts an extra settings file for one session
  (`--settings FILE`) whose hooks merge with the user's own. Fugue writes one
  file in its data directory and adds the flag at launch. Events used:
  `UserPromptSubmit` (turn started), `Stop` (turn ended, carries the final
  message), `StopFailure` (turn ended with an error), `Notification` with type
  `permission_prompt`, `elicitation_dialog` or `agent_needs_input`
  (attention), `SessionStart` and `SessionEnd` (session id, see
  [terminals](terminals.md)). `SubagentStop` and the `idle_prompt` reminder
  are ignored.
- **Codex CLI.** Runs a `notify` program on `agent-turn-complete`, with the
  final message, and accepts any config key for one run with `-c`. Fugue
  launches it with `-c notify=[…]`. That replaces the user's own `notify`
  for the run, so Fugue reads their configured `notify` at launch and calls it
  with the same payload after reporting. Codex lifecycle hooks
  (`PermissionRequest`, `Stop`, …) need the person to trust each hook first,
  so Fugue does not rely on them; attention comes from the quiet-without-
  turn-ended rule above.
- **Gemini CLI.** Hooks (`BeforeAgent`, `AfterAgent`, `Notification` of type
  `ToolPermission`, `SessionStart`, `SessionEnd`) live only in settings files.
  The one per-run lever is an environment variable that moves the system
  defaults or system override settings file. Fugue uses it only once we have
  confirmed hooks from that layer merge with the user's (open question);
  until then Gemini terminals use silence.
- **Antigravity CLI** and others without a per-run option use silence. A
  person may opt in with `fugue hooks install PROVIDER`, which adds Fugue's
  hooks to that provider's user file between markers, like `fugue skills
  install`, and `fugue hooks uninstall PROVIDER` removes exactly that block.
  Installed hooks do nothing outside Fugue terminals.

### Delivery

Everything that types a prompt into a terminal goes through that terminal's
delivery queue: `fugue ask`, plain `fugue send`, routine runs and prompts the
person sends from the canvas. Deliveries run one at a time, in arrival order,
and never interleave:

- a `send` leaves the queue once its text is typed and submitted;
- an `ask` holds the queue until its turn ends (as agent messaging already
  says for two asks).

`fugue send --raw` bypasses the queue, so control keys such as Escape or
ctrl-c always get through, even to a terminal that is mid-turn.

A delivery types the prompt, submits it as agent messaging describes, and is
confirmed when the provider reports "turn started"; without that signal the
existing echo-and-Enter rule applies.

### The person comes first

Keystrokes from a canvas client are marked as the person's; `fugue send` and
anything an agent types are not.

- A delivery does not start while the person has typed into that terminal
  in the last 3 s. It waits, and the queue shows "waiting for you to finish
  typing".
- If the person types after a delivery started typing but before it was
  submitted, Fugue stops: no Enter, no retry. The text stays where it is for
  the person to keep or delete. The ask exits 5 with "a person typed into
  Helper; nothing was submitted" (`person_typed: true` in `--batch`). Later
  deliveries keep waiting under the 3 s rule.

Routines that skip when busy treat `working`, `attention`, a non-empty queue
and recent typing by the person as busy.

### CLI summary

| command | effect | exit |
|---|---|---|
| `fugue list` | adds the turn state per terminal | 0 |
| `fugue attention [MESSAGE]` / `--clear` | raise or clear attention on the caller's own terminal | 0, 1 outside Fugue |
| `fugue hooks install\|uninstall PROVIDER` | opt-in user-level hooks for providers with no per-run option | 0, 1 |
| `fugue ask …` | as in agent messaging; new: 4 target needs a person, 5 a person typed | 0–5 |

## Data

- Turn state, queues and unread marks live in daemon memory; after a
  daemon restart every terminal starts in `booting`.
- Per-provider hook settings files are written into Fugue's data directory,
  rewritten when Fugue is upgraded, and never placed in the user's project
  or agent config.
- The last final message from a turn-ended signal is kept in memory per
  terminal for `ask`, not on disk.

## Edge cases and errors

- The daemon restarts while an agent is mid-turn: the hook calls fail
  silently; the terminal is relaunched (see [terminals](terminals.md)) and
  starts in `booting`.
- A provider changes or drops a hook event: unknown event names and
  malformed payloads are logged and ignored; the terminal falls back to
  silence after the next quiet period.
- The person has their own hooks for the same events: they still run.
  Claude Code merges hook lists; for Codex, Fugue chains the person's
  `notify`.
- A terminal is killed while deliveries are queued: each queued ask returns
  exit 3, each queued send fails with "terminal exited".
- Two clients type at once (canvas on two machines): both are the person;
  the 3 s rule applies to either.

## Fugue's take

- **One place decides.** The daemon owns the state machine; the CLI, the
  canvas and routines only read it, so `ask`, badges and "skip if busy"
  always agree.
- **Signals first, silence as fallback**, as agent messaging promised; the
  hooks are attached per run, so nothing in the person's own agent setup
  changes.
- **The agent's own words.** When a turn-ended signal carries the final
  message (Claude Code `Stop`, Codex `notify`, Gemini `AfterAgent`), `ask`
  prints that as the answer instead of reading it off the screen. `--json`
  says which with `answer_from: "agent" | "screen"`; `--screen` is unchanged.
- **The person wins.** Deliveries wait for the person and give up rather
  than submit a mix of their text and ours.
- **Asks don't hang on questions.** A blocked target ends the ask with exit
  4 instead of a timeout.

## Open questions

- Gemini CLI: do hooks from the system defaults layer merge with the user's
  hooks, or are they replaced? Decides whether Gemini gets per-run hooks.
- Do all three CLIs pass their own environment to hook processes, so
  `FUGUE_TERMINAL_ID` arrives? To verify for each one.
- Should terminal bells and desktop-notification escape sequences printed by
  an agent also count as an attention hint?
- Is 3 s of recent typing the right hold, or should Fugue also look for
  unsent text on the agent's input line before typing?
- Codex: is trusting one Fugue `PermissionRequest` hook worth a one-time
  prompt, for exact attention instead of the quiet-without-turn-ended rule?

Sources: Claude Code hooks reference (code.claude.com/docs/en/hooks) and CLI
reference (code.claude.com/docs/en/cli-reference); Codex advanced
configuration and hooks (developers.openai.com/codex/config-advanced,
developers.openai.com/codex/hooks); Gemini CLI hooks reference and
configuration (geminicli.com/docs/hooks/reference,
geminicli.com/docs/reference/configuration); Antigravity CLI hooks
(antigravity.google/docs/hooks).
