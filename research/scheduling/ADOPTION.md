<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# What the research hands to nightly

When the research concludes, everything marked *adopt* reaches `nightly` in one pull request built
fresh from `nightly`, with full verification (PROTOCOL, phase 5). That pull request is release
candidate **1.0.0-rc.2** (Lily, 2026-11-30). This file lists what it must carry, so nothing is lost
between rounds.

## Adopted

### H1 `writer-runs`: `flush` runs what its write readies

- **Source:** branch `research/scheduling/writer-runs` at 5be7355, engine commit 3080d75.
- **What:** `flush` delivers with the fast path open on its own thread, runs the synchronous runs it
  keeps, and parks only if something is left. At 2 CPUs: `deep` 176 → 92 µs, `tree` 53 → 8.4 µs,
  `avoidable` 85 → 20 µs. `diamonds` needs H2.
- **Settle before adoption** (raised by Lily, 2026-11-30):
  - The 1 ms `WAIT` bound. Proposed: no constant and no option; `flush` yields by tokio's
    cooperative budget (`tokio::task::coop`) and keeps its runs across the yield, while heavy runs
    go to workers by measured time. To be tried and measured as a further attempt.
  - A synchronous body that waits for its flushing task's own concurrent branch
    (`join!(flush(), open_gate())`) blocks the writer. This cannot be prevented in Rust. It already
    deadlocks on a current-thread runtime today. §11 states a rule that holds wherever a body runs:
    a synchronous body never waits for another task. A diagnostic flags a synchronous body that runs
    long.
  - Task identity. A body is not a task. `tokio::task::id()` in a body is already whichever task
    hosts it. Under `block_on`, as with `#[lithia::main]`, there is none, so it panics. A body also
    sees the writer's `task_local!` values. §11 says a body must not rely on either.
- **The pull request carries:**
  - spec §11, §11.2, §11.3 and §11.4 step 4;
  - a CHANGELOG row and the PDF;
  - the three loom models in `tests/loom/writer.rs`, `ModelScope::flush_batch` and the edge test
    in `edge/runtime.rs`.
  - No TLA+ change: `Scheduling.tla` models runs per node, not the thread that hosts them.

### H4 `empty-bookkeeping`: skip bookkeeping on empty collections

- **Source:** branch `research/scheduling/empty-bookkeeping` at fb7623f, engine commit e756ba1.
- **What:** eleven guards (G1–G11 in its README). About 1 900–2 000 fewer instructions per run,
  about 22% on `deep`, `broad`, `diamonds` and `tree`.
- **Change before adoption:**
  - G11's `allocates_nothing` should destructure `Work` exhaustively, with no `..`, and test
    `closes`. Then a field added later is a compile error, not a silent leak through
    `mem::forget`.
  - G6 needs a comment on `Tokens`'s field: assigning a new list over it would leak the old one,
    since `ManuallyDrop` does not drop on overwrite. Only `swap` and `take` may touch it.
- **The pull request carries:**
  - No spec or CHANGELOG change, since behaviour does not change.
  - `.cargo/mutants.toml` exclusions for each guard's early return, which is an equivalent mutant.

## Findings that shape later work

- **H3 `floor`** (measurement only, nothing to adopt):
  - Combining H5–H7 is worth it: the floor is 0.23 µs per node.
  - H11 stays later. A cut-off before the framing walk (C4) is the cheaper option to weigh first.

## Also in rc.2

- Spec §15 says 10 allocations per run; `docs/BENCHMARKS.md` says 3.2. Bring §15 up to date with
  whatever the adopted changes measure.
