<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Working on lithia with Claude

lithia is a thread-safe, fine-grained reactive engine for Rust on tokio. The design spec
(`docs/spec/LITHIA_design_spec_v*.md`) defines its behaviour; `CONTRIBUTING.md` has the layout and the
conventions, `docs/VERIFICATION.md` what checks it, `docs/known_bugs.md` what is known to be wrong.

## Start here

- `python3 .claude/tools/session_start.py` prints the branch, the tools present and a map of the code.
  A SessionStart hook runs it where the project's settings load; run it yourself otherwise.
- Read code through outlines before opening files: `python3 .claude/tools/outline.py show FOLDER`
  (or a file; `--pub` for the public API) gives signatures, doc comments and line numbers, cached per
  folder and rebuilt only when a hash of its sources changes. Then Read just the lines you need.
  `outline.py status` names folders changed since their outline was built; `outline.py hash FOLDER`
  lets you tell later whether code you read has changed.
- `.claude/outlined/`, once generated, mirrors the lithia and lithia-macro crates as Rust-like outlines
  (`crates/lithia/src/run/future.rs` → `.claude/outlined/lithia/src/run/outlined.future.rs`, items
  noted `// L<n>`), readable without running anything. Git ignores them, so each checkout makes its
  own: `python3 .claude/generate-outlines.py` writes or updates them, rebuilding only the stale ones,
  and `--status` says which are stale by the source hash in each header. Repository-wide searches
  skip them (`.ignore`); search them by path.
- The code cites the spec where it implements it, as `spec §7.4`: `python3 .github/scripts/spec_refs.py
  7.4` lists those places (`--file PATH` the reverse, `--coverage` every section's count), and
  `--check`, part of `check.py`, fails on a citation of a section the spec doesn't have. Cite the
  section in the doc comment or a comment of the code you write that implements it.

## Checks

- `python3 .github/scripts/check.py` (fmt, clippy, rustdoc, tests, harness tools) before every commit;
  `check.py full` adds clippy and the loom models under `--cfg lithia_loom`, both with and without
  the fast path, for anything touching the engine. One line per step; logs in `target/check/`.
- `python3 .github/scripts/tlc.py MODEL...` runs TLC and compares each model with
  `docs/tla/models/counts.tsv`. A model or spec change that moves a count is recorded with `--record`
  in the same commit, and the commit says why it moved.
- `tlc.py --tier quick --jobs 2` checks every model in minutes, the larger ones to a depth bound
  (`MODEL/D`). Run it after each spec change while iterating. Pushes of `verify/` branches run only
  this tier and the pull request runs the full models, so before opening one, run them in CI (below)
  and record their moved counts from the job's log with `tlc.py --record-from LOG`.
- `.github/scripts/mutations.py ID` applies a kept mutation; `python3 .github/scripts/mutants.py FILE
  --re REGEX` runs cargo-mutants in place on a few mutants.
- Long runs go to CI instead of this machine: `gh workflow run extended.yml --ref BRANCH -f tlc="MCA
  MCB"`, or `-f mutants="FILE..." -f mutants_re=REGEX`; follow with `gh run view`. Artifacts may not
  download here; read job logs (`gh api repos/OWNER/REPO/actions/jobs/ID/logs`).

## Rules for changes

- Every binding and closure parameter is typed. Python is typed and passes `mypy --strict`; no
  JavaScript (TypeScript without `any`). Doc comments: at most two lines, the standard library's
  voice, an example for generic APIs; no version history in comments. SPDX header on every file.
- A behaviour change updates the spec section, adds a row to the open version's table in
  `CHANGELOG.md` (`| section | what changed | found by |`) and reprints the PDF with
  `python3 .github/scripts/spec_pdf.py`.
- A bug fix comes with a test that fails without the fix: revert the fix and watch it fail before
  committing. Where it fits, add a kept mutation to `.github/scripts/mutations.py`.
- A change to scheduling or lifetimes updates `docs/tla` too, and every old model keeps its count
  unless the change means it to move.
- Tests must not depend on sleeps for ordering: wait on a condition (see `crates/test/src`).

## Git

- Work on a `verify/...` branch from `research-and-development`, the development branch, and open its
  pull request into `research-and-development`; the main session merges it once CI and the extended run
  are green. `nightly` takes only `research-and-development`, fully verified, and only when the
  maintainer asks; crates.io releases are the maintainer's, through `publish.yml`. Never push tags or
  delete remote branches.
- A research round runs on its hub, `research/<round>/main`. When it ends, its folder moves to
  `research/` on `research-and-development` by a merge that takes only that folder
  (`research/README.md`).
- Commit with the identity configured in the clone; don't change it or print it. Agents commit on
  their own branches and never push; the main session merges, checks and pushes.

## Agents

`.claude/agents/` defines `tla-modeler`, `mutants-triager`, `verifier`, `reviewer` and `docs-sync`.
Prefer them to forks: a fork carries the whole conversation into every step, which drains usage. Give
each a brief that stands alone, its own worktree (`git worktree add`) for parallel work, and the
files it owns, so merges don't collide. Skills in `.claude/skills/` hold the longer procedures
(release, spec changes, TLA+ models, mutant triage, parallel work).

Each agent keeps a memory in `.claude/agent-memory/<agent>/MEMORY.md`, committed with its work, so what
one run learns reaches the next session too. Review memory changes like code when merging: they
become instructions for later runs. Add there what you learn about an agent's area yourself.

This machine may have only two cores: run one TLC (`--workers 1` when sharing) and one cargo build at
a time, keep command output filtered, and delete large outputs you no longer need.
