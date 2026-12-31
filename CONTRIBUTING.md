# Contributing to lithia

The design spec defines how lithia behaves, so most of this file is about keeping the code, the tests
and the spec in step.

Work against the spec in development,
[lilybw.com/lithia/versions/dev/spec/](https://lilybw.com/lithia/versions/dev/spec/). It is rebuilt from
[`docs/spec/`](docs/spec/) on every push to `research-and-development`, and its roadmap (§16) lists what
comes next. [lilybw.com/lithia/spec/](https://lilybw.com/lithia/spec/) has the spec of the latest
release on crates.io; `?v=<version>` gives an older one.

## How a change lands

1. Fork the repository and branch from `research-and-development`, the development branch. Name the
   branch `<release>/<domain>/<topic>`: the release it is meant for, the kind of work (`feature`, `fix`,
   `verification`, `optimization`, `docs`, `tooling`) and the change, as in `rc4/feature/node-ids`.
2. Open a pull request into `research-and-development`. CI ([`ci.yml`](.github/workflows/ci.yml)) must
   pass, and the maintainer reviews. The slower checks of
   [`extended.yml`](.github/workflows/extended.yml) run too but do not gate a merge.
   [`docs/VERIFICATION.md`](docs/VERIFICATION.md) lists what each workflow runs.
3. `research-and-development` goes to `nightly`, the default branch, by pull request when the
   maintainer asks, once CI and the extended checks pass on it. Each push to `nightly` runs the full
   test matrix again. A `nightly` commit on which the extended checks have passed too is a release
   candidate, which the maintainer may publish to crates.io (below); a published version becomes a
   GitHub release, and the docs site is rebuilt.

Changes reach `nightly` only through `research-and-development`; the maintainer may also push directly.
A research round runs on its own branches, `<release>/research/<round>/...`, and measures with
`research/profiling`; when it ends, its folder moves to [`research/`](research/README.md) on
`research-and-development`.

## Publishing to crates.io

[`publish.yml`](.github/workflows/publish.yml) publishes `lithia-ecosystem` and `lithia-parsing`, each at its
own version, then `lithia-macro` and `lithia-core`, from a release candidate: a `nightly` commit
whose `nightly` run passed and whose full `extended` run passed too, cargo-mutants included
(`gh workflow run extended.yml --ref nightly` starts one). The maintainer runs it by hand from `nightly`,
with the version already committed there. A version such as `1.0.0-rc.1` publishes a pre-release, which
Cargo picks only when asked for it.

- The version input confirms what is committed and changes nothing. The run refuses unless
  `lithia-macro` and `lithia-core` have that version, `lithia-macro` is pinned to it with `=`, no tag
  `v<version>` exists, and crates.io lacks it. `lithia-parsing` and `lithia-ecosystem` keep their own
  versions, which the workspace requires as `=` and `^` respectively; one crates.io already has at its
  version is skipped, and refused if its sources changed since the last release's tag, so raise its
  version whenever it changes. A release also needs `CHANGELOG.md`'s section dated, the spec file of that
  version with its PDF, and the README's install line; a dry run reports those as warnings.
- A dry run is the default. It runs every check, `cargo package` of every crate, the docs, and
  `cargo-semver-checks` of `lithia-core` and `lithia-ecosystem` against their last published versions
  (`lithia-macro` takes any compatible `lithia-ecosystem`), and publishes nothing.
- The publish job runs in the `crates-io` environment, which must require the
  maintainer's approval. With `auth: trusted`, crates.io's trusted publishing gives the job a token
  that lives for the job only; set it up on crates.io for `publish.yml` and the `crates-io`
  environment once every crate exists. A release with a crate crates.io lacks needs `auth: token`: one
  token per crate to publish, each with only the `publish-new` and `publish-update` scopes for that
  crate, stored as the `CRATES_IO_LITHIA_PARSING`, `CRATES_IO_LITHIA_ECOSYSTEM`, `CRATES_IO_LITHIA_MACRO`
  and `CRATES_IO_LITHIA_CORE` secrets (of the repository, or of the
  environment, which keeps them from other jobs); give them a short expiry, which the job cannot read.
  Each crate is published with its own token. The job refuses crates that share a token, or a token
  that can read `/api/v1/me`, which only a token not limited by scopes can; afterwards it revokes every
  token it was given, so each publishes once.
- `waive-runs` lets the maintainer publish a commit before its `nightly` and full `extended` runs have
  passed; a run that already failed still stops it.
- After publishing, the job tags `v<version>` and makes a GitHub release with the packages, the docs and
  the spec PDF, then rebuilds the docs site, pre-releases included; each push to
  `research-and-development` rebuilds it too, with that branch as the version in development
  (`versions/dev/`, never the latest). `compare.yml` then runs `crates/compare` and its Solid 2.0 runner on
  Linux, macOS and Windows runners and commits the results, their charts and the
  README's verification badges to the `stats` branch. It never fails the release. Run by hand, it
  publishes only from `research-and-development` or `nightly`, unless told otherwise.
- A run that failed between crates can be run again; it skips each crate crates.io already has.

## Layout

| Directory | Package | Holds |
|---|---|---|
| `crates/lithia` | `lithia-core` | The engine and its public API, as the library `lithia` |
| `crates/macro` | `lithia-macro` | `node!` (`node/`, one module per form and part of the expansion), `types!` (`types/`), the capture analysis (`captures/`), `#[lithia::main]` and `#[lithia::test]` (`attrs.rs`); the tests across modules in `src/tests`, the expansions' snapshots in `snapshots/` |
| `crates/parsing` | `lithia-parsing` | What `lithia-macro` reads of `node!` and `types!()`, internal to it: the syntax tree and its parsers (`input`, `hosted`, `layout`), where each call stands in its file (`site`), the names lithia generates (`names`), the macros it knows (`macros`), the helpers both macros share (`syntax`) and the messages of spec §4.6 (`diagnostics`); unit tests beside the code, the frontend's fixture tests in `site/tests`, the forms' in `tests/` |
| `crates/ecosystem` | `lithia-ecosystem` | The crates of lithia's ecosystem and the attributes each adds to generated types, and the reader of a crate's `Cargo.toml` that finds which it depends on, for `lithia-macro` |
| `crates/validation` | `lithia-validation` | The spec's validation cases (§13), verbatim, in `tests/validation`, grouped by the sub-domain of the behaviour they validate, a file each under `api`, `propagation`, `failure` or `lifetime`, built as one binary; a new case goes to the file of its sub-domain; the compile-fail cases in `tests/compile_errors`, one folder per domain with each expected error beside its test (`access` for a stale access hash), the programs that must compile in `tests/compiles`, and named sub-graph types across real modules in `tests/named_types` |
| `crates/validation/features-off` | `lithia-features-off` | The compile errors of lithia built without its features (§4.6), from a workspace of its own, where lithia-test cannot turn them on; `check.py` runs them |
| `crates/validation/renamed` | `lithia-renamed` | Case CM: a crate that depends on lithia-core as `reactive`, so every path an expansion writes must be the one its `Cargo.toml` gives (§4.3, §4.5) |
| `crates/test` | `lithia-test` | The helpers the test crates share (`src/`), the edge-case tests (`tests/edge/`, one module per area, built as one binary), the deep-chain test, the test of the `rises` trace event and the loom models (`tests/loom/`, likewise) |
| `crates/bench` | `lithia-bench` | lithia's workloads (`src/workloads`, by what they exercise) and how they are measured (`src/measure`, `src/cpus.rs`): the spec's benchmarks (§15, `benches/`, with `scaling` and `cut_short` run only on request), and the comparison harness's cases, which its runner `lithia-bench` writes as lithia-compare does and the profiling suite runs, and which `cases.json` lists for the Solid runner (`LITHIA_CASES=overwrite cargo test -p lithia-bench --test cases_json` writes it anew) |
| `crates/compare` | `lithia-compare` | Leptos, Dioxus and Sycamore in the harness's cases, beside lithia's from lithia-bench, each measured by lithia-bench; a workspace of its own, so other builds never compile those libraries |
| `crates/compare/solid` | `lithia-compare-solid` (npm) | Solid 2.0 in the same cases, in TypeScript that Node 22.18+ runs as it is: it reads the cases, sizes and timing from lithia-bench's `cases.json`, measures as lithia-bench does, and writes results in lithia-compare's format; `package-lock.json` pins its packages, and `check.py` runs `tsc` on it, and `main.ts --check` to read the cases, once `npm ci --prefix crates/compare/solid` has installed them |
| `docs/spec` | | The design spec; on `research-and-development`, the version in development |
| `docs/tla` | | The TLA+ models of the scheduling protocol and of node lifetimes, and their TLC models |
| `docs/comparative` | | Each machine's comparison results and charts, and their index |
| `docs/design` | | Design studies and reviews behind parts of the spec |
| `docs/site` | | The docs site's styling and fonts |
| `research` | | Concluded research rounds: protocol, hypotheses, one outline per experiment, what was adopted; and `research/profiling`, the one command that profiles an engine, which every round measures with; [index](research/README.md) |
| `.github/scripts` | | The checks, the TLC and fault-injection runners, and the site, PDF, benchmark and comparison tooling |

Inside `crates/lithia/src`:

| Module | Holds |
|---|---|
| `api/` | The public API: the free functions (`free.rs`); handles and what reads them (`handle/`: the handles and capability traits, a handle's `node`, the state and error readers, `Ref`, change streams); sub-graphs and named types (`sub_graph/`, with `named`, the trait that links a named type's views, spec §4.3); sites, states, options, tasks and the value bound |
| `engine/graph/` | The node record (`node.rs`), flat: a field for each domain every node shares (`identity.rs`, `visible_state.rs`, `scheduling/`, `lifetime.rs`, and `diag.rs` beside this folder), then one for each part of `node!`'s syntax, a type parameter each (`parts.rs`: chroma, inputs, outputs, body, key; `async_block.rs`: the body of an async source); ids and the clock, chains of single parents, landing a value, flicker suppression, scheduler state (`scheduling/`: entries, the run slot, subscribers, waves), sets, scopes, propagation windows, lineages, sub-node stamps, outputs' cells, keyed nodes, where a handle's value lives |
| `engine/protocol/` | The scheduling protocol (§7, §11.4): batches, the read and write path, delivery, propagation, the run lifecycle, linking, keyed reclaim, defers, the work done after unlocking (`after_unlock.rs`, `AfterUnlock`) |
| `engine/run/` | A run's future and control block, a body's emits |
| `engine/lifetime/` | Operations, handle counts and leases, counted support (`support/`: counts and settling, rises, marks, edges), disposal, teardown and freeing, drops (§10) |
| `engine/exec/` | Spawning, the fast path, and the loom executor |
| `engine/context.rs`, `diag.rs`, `sync.rs`, `value_cell.rs` | The thread's frame and closure guards, diagnostics, the lock and atomic types every module uses, and the value cells: a primitive of up to eight bytes in one atomic word, any other in an `Arc` |
| `expand/` | Only what the macro's expansions call: creation, keyed lookups, captures, outputs and sub-graphs as `node!` declares them, the hidden traits, the entry points; `exports.rs` is `__private` |
| `testing/` | `lithia::testing`, built with `test-util`: settledness, its trace of created and written nodes, progress; without the feature the trace and progress are empty |
| `access/` | What crates built on lithia reach of it, one module each (spec §7.6): linbo's hook on a named type's subtles (§4.3), lita's options and sub-node sets, and the sub-node sets they share; `generated.rs` holds the names, which `.github/scripts/access.py` writes |

## Commands

```sh
cargo test --workspace --features lithia-bench/counters  # everything, the compile-fail cases and the runner's counters too
cargo test -p lithia-validation # the spec's cases
cargo test -p lithia-validation --test validation case_bv  # one case, by its letter
cargo test -p lithia-test --test edge  # the edge-case tests
cargo bench -p lithia-bench     # prints a results table; LITHIA_BENCH=spawn,clock runs only those rows
cargo bench -p lithia-bench --bench allocs  # heap allocations per run, per write and per node
cargo bench -p lithia-bench --bench scaling # only on request: shared state at 1 to N threads
cargo bench -p lithia-bench --bench cut_short  # only on request: a write `equals` cuts short, over 100 to 10 000 nodes
cargo run --release -p lithia-bench --features tokio-full -- --case deep --cpus 1  # a harness case, into target/bench/lithia
python3 research/profiling/run.py --quick --against research-and-development  # where the engine's time goes, and what moved
RUSTFLAGS="--cfg lithia_loom" CARGO_TARGET_DIR=target/loom cargo test --release -p lithia-test --test loom
LITHIA_RANDOM_SEEDS=500 cargo test -p lithia-test --test edge --release -- random  # more random graphs
python3 .github/scripts/tlc.py MCReturn  # one TLA+ model, against its recorded state count; Java 11+
python3 .github/scripts/tlc.py --tier quick --jobs 2  # every model in minutes, the larger to a depth bound
python3 .github/scripts/check.py full    # fmt, clippy, rustdoc, tests and loom, one line per step
.github/scripts/fault_injection.py    # each fault-injection (FI) test must be caught (docs/VERIFICATION.md)
.github/scripts/fault_injection.py --compiles  # FI tests new, changed or in changed files compile; --all: each
.github/scripts/fault_injection.py W4  # one FI test by its id, even one disabled while its part is changed
.github/scripts/stress.sh 100 50 50  # every test binary 100 times in release, 50 in debug, 50 on one core
python3 .github/scripts/site.py snapshot --version 0.0.0 --out target/site-snapshot  # needs pandoc and npx
python3 .github/scripts/generated_faults.py crates/lithia/src/api/free.rs  # cargo-mutants in place on a few files
python3 .github/scripts/coverage.py  # line, region and function coverage per crate; needs cargo-llvm-cov
python3 .github/scripts/spec_pdf.py  # reprints the spec's PDF; needs pandoc and Playwright
python3 .github/scripts/compare_local.py --mimalloc  # this machine's set and the index in docs/comparative; Solid 2.0 needs Node
python3 tools/outline.py show crates/lithia/src --pub  # signatures and docs, no bodies
```

`tools/outline.py` caches each folder's outline under `target/outline`, with a hash of its sources.

Loom explores every thread interleaving up to a preemption bound: 3 by default, and
`LOOM_MAX_PREEMPTIONS=4` goes deeper in minutes rather than seconds. `LITHIA_LOOM_FAST_PATH=off` gives
every ready run a task of its own; CI runs the models both ways. `.cargo/config.toml` puts every
`#[lithia::test]` under a timeout, so a `flush` or `settled` that never returns fails its test. A change
to the scheduling protocol or to lifetimes updates its TLA+ model in [`docs/tla`](docs/tla) too.

The compile-fail cases' expected errors depend on the compiler: CI uses the toolchain in
`rust-toolchain.toml`, and `TRYBUILD=overwrite cargo test -p lithia-validation --test compile` updates
them on that version. A change to `node!`'s expansion shows in `crates/macro/snapshots`: review the
diff, then `LITHIA_SNAPSHOTS=overwrite cargo test -p lithia-macro` updates them.

## Conventions

- Every binding and closure parameter has a type annotation. Python scripts are typed and pass
  `mypy --strict`.
- Doc comments are at most two lines, in the standard library's voice, with an example for generic APIs;
  the reasoning behind a design belongs in the spec.
  The pages of the crate root, `node!` and `types!` are exempt: they are markdown files, `crates/lithia/docs/crate.md`
  and `crates/macro/docs/{node,types}.md`, whose examples are doctests of `lithia-core`.
- Code cites the spec section it implements as `spec §7.4`. In docs rustdoc shows, the citation is a link to
  the section on the site, `[spec §7.4](https://lilybw.com/lithia/spec/#74-writes-during-propagation)`, or,
  where that would push the comment past two lines, `[spec §7.4]` with its definition below the text;
  `.github/scripts/spec_links.py --write` writes them, and `spec_refs.py --check` holds them to the spec's
  headings. Elsewhere, in `//` comments and private items' docs, a citation stays plain.
- Behaviour changes update the spec and `CHANGELOG.md`, with a validation case that pins the behaviour
  down. Until 1.0 a new spec version replaces the file in `docs/spec`, and git history keeps the old
  ones; from 1.0 each released version keeps its own file.
- A bug fix comes with a test that fails without it. Tests wait on a condition, never on a sleep, for
  ordering (`crates/test/src` has the helpers).
- `cargo fmt`, and clippy without warnings (`-D warnings`), in both the normal and the loom build.
- New source files start with the two-line SPDX header the others have:

  ```rust
  // SPDX-FileCopyrightText: 2026 lithia Authors
  // SPDX-License-Identifier: MPL-2.0
  ```

## License

Contributions are made under the project's license, MPL-2.0. Add yourself to
[AUTHORS](AUTHORS) in your first pull request.
