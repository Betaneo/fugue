# working on fugue (humans and agents)

these rules apply to every change, commit and pull request. `CLAUDE.md` is a
symlink to this file.

## clean-room rule

fugue is an independent implementation. features are often inspired by other
products, but:

- never copy code, minified or not, from another product into this repo. that
  includes code recovered by decompilers or reverse-engineering tools.
- behaviour is described in `docs/spec/` in our own words: what the user sees,
  what the cli accepts and prints, edge cases. no pasted source, no internal
  identifiers from someone else's code.
- implement from the spec, not from someone else's source.
- licensing, trial, activation or update-server logic of other products is out
  of scope entirely: don't study it, don't spec it, don't reimplement it.
- don't use other products' names, logos or assets in fugue's ui or docs.

## directory layout

```
crates/
  fugue-protocol/        wire types and pure helpers; no io, no async
  fugue-core/            daemon (bin: fugued)
    src/daemon.rs        request handling, transport-agnostic
    src/server.rs        unix-socket transport
    src/store.rs         sqlite, forward-only migrations
    src/terminal.rs      one pty + its headless screen
    tests/               end-to-end tests over a real socket
  fugue-cli/             the `fugue` command agents run (bin: fugue)
apps/
  desktop/               tauri 2 app (src-tauri/ + ui/)
docs/
  spec/                  one file per feature, kebab-case.md
.githooks/               commit-msg guard (see below)
```

- one module per concern; split a file when it grows a second concern, not
  when it grows long.
- new crates are named `fugue-<area>` and live under `crates/`.
- unit tests sit at the bottom of the file in `mod tests`; daemon behaviour is
  tested end to end in `crates/fugue-core/tests/`.

## naming

rust:

- functions and methods: `snake_case`, starting with a verb that says what
  they do: `spawn_terminal`, `decode_escapes`, `handle_connection`,
  `wait_for_shutdown`.
- getters have no `get_` prefix: `info()`, `screen()`.
- conversions use `to_` / `into_` / `as_`; constructors are `new`, `open`,
  `with_<thing>`.
- booleans read as questions: `is_running`, `has_exited`, `can_attach`.
- types and enum variants: `PascalCase` nouns. constants:
  `SCREAMING_SNAKE_CASE`. files and modules: `snake_case`.
- test names are sentences describing behaviour:
  `names_are_made_unique_and_exit_is_reported`.

wire and environment:

- json fields and protocol methods: `snake_case`.
- environment variables: `FUGUE_<NAME>`.

typescript (desktop ui):

- functions and variables `camelCase`, components and types `PascalCase`,
  files `kebab-case.ts(x)`.

## comments

- no comments by default. names and small functions carry the meaning.
- write one only when the *why* can't be read from the code: an invariant, a
  `safety:` note on `unsafe`, a non-obvious workaround.
- comments are always lowercase.
- no commented-out code, no narration of what the next line does, no doc
  comments that restate the signature.
- cli help text lives in clap attributes (`#[arg(help = "...")]`), lowercase.

## commits

conventional commits, in english, lowercase, **single line only** (no body):

```
<type>(<scope>): <subject>
```

- types: `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`,
  `ci`, `chore`, `revert`. append `!` for breaking changes.
- scopes: `protocol`, `core`, `cli`, `desktop`, `spec`, `deps`, `repo`.
- subject: imperative, lowercase, no trailing period, at most 72 characters.
- no multi-line body paragraphs; the hook and ci reject them.
- one logical change per commit; tests and code for it go together.
- never add `co-authored-by` trailers, "generated with" lines, or any ai/tool
  attribution, in commits, pull requests, code, docs or anywhere else.

enable the guard once per clone:

```sh
git config core.hooksPath .githooks
```

## before committing

```sh
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
# ui changes, in apps/desktop:
npm run typecheck && npm run format:check && npx vite build
```

- new or changed behaviour is written in its `docs/spec/` file first (template
  and status table in `docs/spec/README.md`), in the same commit or before.
- every behaviour change ships with a test that fails without the change.
- errors returned to clients carry an `ErrorCode` and a message a person can
  act on.
- changing the json wire shape is breaking: bump `PROTOCOL_VERSION` and update
  the tests that pin it. add fields with `#[serde(default)]` rather than
  changing existing ones.
- never edit an existing migration; add a new one.
- no new dependency without a stated reason; prefer what the workspace already
  uses.
- to run `fugued` by hand, give it its own `--data-dir` and `--socket` in a
  temp dir and stop it afterwards. inside a fugue terminal `FUGUE_SOCKET`
  points at the live daemon.
