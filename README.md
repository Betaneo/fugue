# Fugue

An open, lightweight workspace for orchestrating AI coding agents on a spatial
canvas. Put Claude Code, Codex, Gemini, OpenCode or a plain shell side by side,
wire them together, and let them hand work to each other.

> Status: early. The daemon, CLI and a first desktop canvas work.

## Why

- **Light.** A Rust daemon plus a Tauri app — no bundled Chromium.
- **Open.** Community-built; every feature is free.
- **Headless-first.** The daemon owns terminals and state. The desktop app,
  the `fugue` CLI that agents call, and future remote/mobile clients are all
  just clients of it.

## Architecture

```
fugued  (crates/fugue-core)        the daemon
 ├─ PTYs (portable-pty) + headless VT screen (vt100) per terminal
 ├─ state in SQLite ($XDG_DATA_HOME/fugue/state.db)
 └─ newline-delimited JSON over a Unix socket ($XDG_RUNTIME_DIR/fugue/fugue.sock)

fugue   (crates/fugue-cli)         the client agents run inside terminals
fugue-protocol                      wire types shared by everything above
apps/desktop                        Tauri 2 + SolidJS + xterm.js canvas
```

Every terminal the daemon starts gets `FUGUE_SOCKET`, `FUGUE_TERMINAL_ID`,
`FUGUE_TERMINAL_NAME`, and the `fugue` binary on its `PATH`, so an agent can
discover and talk to its neighbours.

## Try it

```sh
cargo build
target/debug/fugued &                       # start the daemon
target/debug/fugue spawn Lead -- bash       # open a terminal
target/debug/fugue conductor Lead on        # people promote conductors
target/debug/fugue send Lead 'fugue recruit Helper -- bash'
target/debug/fugue send Lead 'fugue ask Helper "echo hi"'
target/debug/fugue check Lead               # read its screen
target/debug/fugue list
```

Inside a Fugue terminal, `fugue` knows who is calling: `list` shows what you
can reach, `ask` types a prompt into a connected terminal and waits until it
has been quiet for a moment, then prints only the answer. A conductor can
`recruit`, `connect`, `disconnect` and `dismiss`, and give agents a role
(`fugue role create Reviewer "..."`, `fugue recruit Rev --role Reviewer --
claude`). See
[`docs/spec/agent-messaging.md`](docs/spec/agent-messaging.md) and
[`docs/spec/teams.md`](docs/spec/teams.md) and [`docs/spec/roles.md`](docs/spec/roles.md).

## Teach your agents

```sh
fugue skills install     # claude skill + AGENTS.md/GEMINI.md blocks for the clis you have
fugue skills show        # what they will read
fugue skills uninstall   # remove it again, leaving the rest of those files alone
```

With the guide installed, an agent inside Fugue finds `fugue` on its own:
asked to "have Helper run a command", Claude Code loads the skill, calls
`fugue ask Helper …` and reports the answer.

## Desktop app

Needs the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)
for your OS.

```sh
cargo build -p fugue-core          # the app starts fugued if it isn't running
cd apps/desktop && npm install
npx tauri dev
```

Terminals live in the daemon, not the window: close the app and reopen it and
they are still there. Terminals an agent starts with `fugue spawn` show up on
the canvas on their own.

Canvas: drag the background to pan, scroll to pan, ctrl+scroll to zoom, drag a
terminal by its header, resize it from the corner.

## Development

```sh
git config core.hooksPath .githooks   # once per clone: commit message guard
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --all
```

Feature behaviour is specified in [`docs/spec/`](docs/spec/) before it is built.
Read [`AGENTS.md`](AGENTS.md) before contributing.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. Unless you explicitly state
otherwise, any contribution you submit for inclusion in Fugue shall be dual
licensed as above, without any additional terms or conditions.
