# Floors: isolated working copies

Status: draft

## What it's for

Two agents editing the same checkout trip over each other: one runs the tests
while the other is halfway through a refactor. A floor gives an agent its own
working copy of the repository, on its own branch, with the files it needs to
build, and a safe way to bring the work back and clean up afterwards.

## Behaviour

### `fugue floor create NAME [options]`

Creates a floor for the git repository that contains the caller's directory
(or `--repo DIR`) and prints its name, branch and path.

- `--branch B` creates branch B (default: `NAME` as a slug) from `--from
  REF` (default: the base repo's `HEAD`). Refused if B already exists.
- `--checkout B` uses an existing branch instead. Refused if B does not
  exist or is checked out in another working tree.
- `--clone` makes a standalone local clone instead of a git worktree, for
  tools that do not cope with worktrees. Objects are shared through hard
  links where the filesystem allows, so it costs little space.
- `--no-seed` skips seeding (below); `--seed-exclude PATTERN` (repeatable)
  skips more.

Steps, each reported as it happens:

1. Checks: git is installed; the repo has at least one commit; the branch
   name is valid; the branch is free.
2. Records the floor in the daemon's database as `creating`, with what Fugue
   is about to create (path, branch, whether the branch is new).
3. Creates the worktree or clone under the floor root, by default Fugue's
   data directory; a taken path gets `-2`, `-3`, ….
4. Seeds it, then marks the floor `ready`.

If any step fails, Fugue undoes what it created in this attempt (the
working copy, and the branch only if it created it), removes the record and
prints why. If the undo itself fails, the floor stays listed as `broken` with
the reason, for `fugue floor remove` to finish.

From inside Fugue, only a conductor may create, land or remove floors. Any
agent may list them.

### Seeding

A fresh checkout lacks everything git does not track: `.env` files,
installed dependencies, build caches. Seeding copies the base working tree's
untracked and ignored files into the floor, keeping their relative paths.

- Copy-on-write clones are used when the filesystem supports them, plain
  copies otherwise.
- Exclusions: `.git`, anything matching `--seed-exclude`, and the repo's
  saved exclusions (`fugue floor seed-exclude REPO add|remove|list
  PATTERN`), stored by Fugue, not in the repo.
- Progress shows files and bytes copied; ctrl-c (or Cancel on the canvas)
  stops seeding and leaves a usable floor marked `partly seeded`.
- Symlinks are copied as links. Sockets, pipes and device files are skipped.

### Working in a floor

`fugue spawn` and `fugue recruit` take `--floor NAME`: the terminal starts in
the floor, in the same subdirectory relative to the repo root that the
caller (or `--dir`) is in. Such terminals get `FUGUE_FLOOR` (the floor's
name) and `FUGUE_FLOOR_DIR` (its root). The canvas tints terminals by floor.

### `fugue floor list` / `fugue floor status NAME`

One line per floor: name, repo, branch, state, commits ahead of and behind
its target, uncommitted changes, and the terminals running in it.

### `fugue floor land NAME [--into BRANCH] [--message M] [--dry-run] [--remove]`

Brings the floor's commits into its target branch (default: the branch the
base repo had checked out when the floor was created).

- The floor must have no uncommitted changes; otherwise refused, listing
  them. Agents commit their own work first.
- **Target checked out in the base repo:** the base working tree must be
  clean and not in the middle of a merge, rebase, cherry-pick or revert. Fugue
  fast-forwards when it can, otherwise makes a merge commit (message
  `land floor NAME` unless `--message`). On conflict, it aborts the merge, leaving the base repo
  as it was, and lists the conflicting files.
- **Target not checked out anywhere:** the merge is computed without any
  working tree, and the branch is moved only if it still points where it did
  when Fugue read it; if it moved meanwhile, Fugue retries once, then refuses.
  No files change on disk.
- **Target checked out in another working tree:** refused, naming it.
- **Clone floors:** the floor's branch is fetched into the base repo first,
  then landed as above.
- `--dry-run` reports what would happen: fast-forward, merge or conflict
  (with files), commit count and a diffstat. Nothing changes.
- `--remove` removes the floor after a successful landing.

On success the canvas announces it on the floor's terminals and the floor
stays usable for more work.

### `fugue floor sync NAME`

Merges the target branch into the floor's branch, inside the floor. This is
how conflicts are resolved: the agent syncs, fixes the conflicts in its own
working copy, commits, and lands again. The person's checkout is never left
half-merged.

### `fugue floor remove NAME [--stop-terminals] [--discard] [--delete-branch] [--forget]`

- Refused while terminals run in the floor, listing them, unless
  `--stop-terminals`.
- Refused if the floor has uncommitted changes, unless `--discard`. Its
  commits are safe: they stay on its branch.
- Fugue deletes the working copy only when all of these hold: its record says
  Fugue created it, the path is inside the floor root, and git confirms the
  path is that repo's worktree (or, for a clone, a clone of it). Otherwise it
  refuses and explains which check failed; `--forget` then drops only the
  record and leaves the files alone.
- The branch stays unless `--delete-branch`, which deletes it only if Fugue
  created it and it is merged into the target; an unmerged branch needs
  `--delete-branch --discard`, and a branch Fugue did not create is never
  deleted.

### Exit codes

0 success; 1 refused or failed, with the reason; 2 land stopped on conflicts
(the conflicting files are printed, one per line, after the message).

## Data

The daemon's database keeps per floor: name, base repo, path, kind (worktree
or clone), branch, whether Fugue created the branch, target branch, state
(`creating`, `ready`, `partly seeded`, `broken`) and creation time. Saved
seed exclusions are kept per repo. Floors survive restarts. A floor still
`creating` when the daemon starts is rolled back as if creation had failed.

## Edge cases and errors

- Not a git repo, or a repo with no commits: refused before anything is
  written.
- The base directory is itself a worktree: the floor is made from the main
  repository, and the target defaults to the branch checked out where the
  caller is.
- Someone deletes the floor's directory by hand: the floor shows as
  `missing`; `remove` drops the record and git's stale worktree entry, with
  nothing left on disk to check or delete.
- Submodules are not initialised in a new floor; Git LFS files are fetched
  only if LFS is installed. Both are reported after creation.
- Two floors with the same name in one repo are refused; names are unique
  per repo.

## Fugue's take

- **Nothing next to the person's repo.** Floors live under Fugue's data
  directory by default (configurable), so no new folders appear beside the
  project and nothing needs a `.gitignore` entry.
- **Conflicts are solved in the floor.** Landing never leaves the person's
  checkout mid-merge; `sync` moves the conflict to the agent that caused it.
- **Removal is provable.** Fugue deletes only what its own record and git
  both say it created; anything else needs the person's explicit
  `--forget`.
- **Clones work on any filesystem.** Clone floors share git objects through
  hard links where possible, so they stay cheap without special support.

## Open questions

- Should a repo be able to name a setup command (install dependencies, run a
  build) to run after seeding, and a teardown before removal?
- Floor root on a different filesystem than the repo loses copy-on-write
  seeding: warn, or default to a folder beside the repo when that happens?
- Should `land` offer squash or rebase instead of a merge commit?
- Floors on remote machines.
