# Contributing to Fugue

Thanks for helping. Fugue is built in the open by people who use AI agents
every day; every feature is free.

## Before you start

- Read [`AGENTS.md`](AGENTS.md). It holds the rules for code, comments,
  naming, commits and the clean-room policy. They apply to people and agents
  alike.
- Look at [`docs/spec/`](docs/spec/). Features are specified before they are
  built. If you want to add or change behaviour, open an issue or a pull
  request that changes the spec first.
- Small, focused pull requests are reviewed fastest.
- Claude Code delegates Fugue changes to the project agent
  [`fugue-engineer`](.claude/agents/fugue-engineer.md) (or ask for
  `@agent-fugue-engineer`), which works spec → failing test → change → checks
  → local commit. Codex reads `AGENTS.md` as is; point Gemini CLI at it with
  the `context.fileName` setting.

## Setting up

```sh
git clone https://github.com/Betaneo/fugue && cd fugue
git config core.hooksPath .githooks       # commit message guard
cargo test                                # daemon, cli, protocol
cd apps/desktop && npm install && npx tauri dev
```

The desktop app needs the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS.

## Checks

CI runs these on every pull request; run them before you push:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/desktop && npm run typecheck && npm run format:check
```

Every behaviour change ships with a test. Daemon behaviour is tested end to
end over a real socket in `crates/fugue-core/tests/`.

## Commits

Conventional commits, lowercase, in English, single line only (no body), at
most 72 characters in the subject: `feat(core): …`, `fix(desktop): …`,
`docs(spec): …`. No co-authored-by trailers or tool attribution. The hook and
CI enforce this.

## Releasing

Maintainers tag `vX.Y.Z` on `main`. The release workflow builds the `.deb`
and AppImage with `fugued` and `fugue` bundled, and opens a draft release.
