# Providers, accounts and usage

Status: draft

## What it's for

Fugue runs many agent CLIs, and each differs in small ways: where it keeps
its configuration, how you sign in, how it resumes a session, how it takes a
role, which hooks it offers, how much of its quota is left. A provider file
writes those facts down as data, so supporting a new CLI, or fixing one that
changed, is a file edit rather than a Fugue release. The same files let a
person keep several accounts per CLI (work and personal) and see their usage
on the canvas.

## Behaviour

### Provider files

A provider file is a TOML file describing one CLI. Fugue ships built-in files
for the CLIs it supports (Claude Code, Codex, Gemini, …); a person can add
files for others or override a built-in by adding a file with the same id.
`fugue provider dir` prints the folder they go in.

What a file can say, all optional except `id`, `name` and `program`:

- **program:** the executable, and the program names that identify it in a
  command (so `fugue spawn X -- codex --model y` is recognised);
- **accounts:** the environment variable that moves the CLI's home (its
  config directory); which items from the person's own home an account links
  to (instruction files, settings); environment variables to unset at launch
  (for example an API key variable, which some CLIs let override the
  signed-in account); the variable that carries an API key;
- **login, logout, whoami:** arguments for each; how `whoami` says "signed
  in" (exit code 0, or a JSON value) and, optionally, where to read a label
  such as the account's email or plan;
- **turn signals:** launch arguments that attach Fugue's per-run hooks, and
  which provider events mean turn started, turn ended, needs a person,
  session started (see [turn signals](turn-signals.md));
- **resume:** how to start with a chosen session id and how to resume one
  (see [terminals](terminals.md));
- **roles:** a launch flag for a prompt file, or the instruction file names
  the CLI reads (see [roles](roles.md));
- **usage:** a probe command and how to read limits from its output (below);
- **quiet period** for silence-based turn detection.

An illustrative file:

```toml
id = "codex"
name = "Codex CLI"
program = "codex"

[accounts]
home_env = "CODEX_HOME"
link = ["AGENTS.md", "config.toml"]
unset = ["OPENAI_API_KEY"]
key_env = "OPENAI_API_KEY"

[login]
args = ["login"]

[logout]
args = ["logout"]

[whoami]
args = ["login", "status"]
ok = { exit_code = 0 }

[resume]
args = ["resume", "{session}"]
```

### Approval

A provider file names commands Fugue will run, some of them in the
background, so Fugue runs nothing from a file the person has not approved.

- Built-in files are approved by shipping with Fugue.
- Any other file, and any built-in the person has overridden, is
  `needs approval` until approved. `fugue provider approve ID` prints every
  command the file can run and asks for confirmation; Fugue records the
  file's content hash. Any later change to the file needs approval again.
- Approving is for people only: from inside a Fugue terminal it is refused
  with "only a person can approve provider files, from the canvas or a shell
  outside Fugue".
- `fugue provider list` shows each provider as `built-in`, `approved`,
  `needs approval`, `invalid` (with the parse error and line) or
  `not installed`, and flags overrides whose built-in has changed since.
- `fugue provider show ID` prints the effective file;
  `fugue provider reset ID` deletes the person's override after
  confirmation (`--yes` to skip).

### Accounts

Every installed provider has a `default` account: the person's normal setup,
used exactly as if they ran the CLI themselves. Further accounts each get
their own config directory inside Fugue's data directory.

- `fugue account add PROVIDER NAME` creates the account's directory, links in
  the listed items from the person's own home, and runs the provider's login
  in a terminal with that directory. It finishes when `whoami` reports
  signed in, printing the label if there is one.
- `fugue account add PROVIDER NAME --api-key` reads a key from stdin and
  stores it in the system keyring. The key is never written to Fugue's
  database, logs or command lines.
- `fugue account list [PROVIDER]` shows provider, name, signed in or out,
  label and the terminals using it. `whoami` runs when listing, at most
  once a minute per account.
- `fugue account login|logout PROVIDER NAME`,
  `fugue account rename PROVIDER OLD NEW`, `fugue account remove PROVIDER
  NAME`. Removing logs out first, then deletes the directory Fugue made;
  refused while terminals use the account.
- Terminals choose an account with `--account NAME` on spawn or recruit, or
  through their preset. Launching with an account sets the config directory
  variable, unsets the listed environment variables and, for key accounts,
  sets the key variable. Changing a running terminal's account restarts it.

Agents may list accounts and recruit with an existing one; adding, removing
and signing in are for people.

### Usage

A provider's usage probe is a command run with an account's environment;
it may be given a request on stdin and must print JSON. The file maps parts
of that JSON to limits, each with a label, how much is used (a percentage, or
used and total), and optionally when it resets.

```
$ fugue usage
codex   work       5h      42%   resets 14:10
                   weekly  18%   resets mon 09:00
codex   default    weekly  71%   resets thu 18:00   (12 min ago)
claude  default    no usage probe
```

**Refresh only while someone is looking.** The daemon probes an account only
while a client is watching: the canvas with usage visible in a focused
window, `fugue usage --watch`, or a one-off `fugue usage` (which refreshes
values older than a minute and waits at most for the probe's timeout). While
watched, each account is probed at most every 5 minutes (a provider file may
ask for longer, never less than a minute). When no one is watching, no probe
runs at all; values shown later carry their age. `--refresh` forces a probe,
still at most once a minute per account.

Probes are killed after 10 s; output over 256 KiB is discarded. A failing
probe marks only that account with the reason; others are unaffected.

## Data

- Built-in provider files are part of Fugue; the person's files live in the
  folder `fugue provider dir` prints.
- The daemon's database keeps approvals (provider id, content hash, when),
  accounts (provider, name, kind, directory) and the last usage reading per
  account with its time, so usage survives restarts as stale values.
- Account config directories live in Fugue's data directory, readable only
  by the user. API keys live in the system keyring.

## Edge cases and errors

- The program is not installed: the provider shows `not installed` and its
  presets are hidden; spawning one fails with the program name.
- Two of the person's files declare the same id: both are refused, naming
  both files, until one is removed.
- A placeholder the file uses is unknown, or a required field is missing:
  the file is `invalid` and ignored.
- An account's directory was deleted by hand: the account shows `missing`;
  `fugue account login` recreates it.
- The login terminal is closed before login completes: the account stays,
  signed out.
- The probe's output has no value where the file points: that limit shows
  `unknown` with the path that was missing.
- No system keyring is available: key accounts are refused with that reason.
- A linked item is missing from the person's own home: skipped.

## Fugue's take

- **Built-ins use the same format.** Fugue's own knowledge of each CLI
  (hooks, resume, role flags) moves into provider files, so a person can see
  and fix any of it.
- **Fugue holds no provider credentials.** Login, whoami and usage all go
  through the CLI's own commands and config directory; Fugue never calls a
  provider's API. API keys stay in the keyring.
- **Nothing runs unseen.** Unapproved files run nothing, approval is by
  content hash and people only, and usage is probed only while someone
  looks.
- **Accounts keep the person's setup.** Listed items are linked, not copied,
  so instructions and settings edited in the person's own home apply to every
  account.

## Open questions

- Which CLIs offer a non-interactive way to read usage? Built-ins without one
  ship without a probe.
- Settings files that mix shared preferences with account-specific values:
  link, copy, or leave out?
- Keyring on headless Linux machines: refuse key accounts, or allow a
  user-only file?
- Should a provider file be able to declare presets (for example one per
  model)?

Sources: Claude Code environment variables (code.claude.com/docs/en/env-vars:
`CLAUDE_CONFIG_DIR`, `ANTHROPIC_API_KEY`); Codex CLI reference
(developers.openai.com/codex/cli/reference: `codex login`, `login status`,
`logout`, `CODEX_HOME`); Gemini CLI configuration
(geminicli.com/docs/reference/configuration: `GEMINI_CLI_HOME`).
