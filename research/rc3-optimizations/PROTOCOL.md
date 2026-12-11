<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc.3 optimizations: procedure and protocols

The aim is to cut what lithia costs per run, per node created and freed, and on the paths a control
plane takes every frame, while it keeps the promises in the spec. lita reaches lithia through
lithion and is performance sensitive, so these are the costs it feels. This file is the procedure
every experiment follows, and the index of experiments. It is the scheduling research's procedure
(`research/scheduling/main`), which worked, adapted to this hub.

The round is concluded ([README](README.md)). Its experiments are condensed in
[experiments](experiments/README.md); the experiment folders and the scripts this procedure names
(`run_all.py`, `instructions.py`, `ab_time.py`, `charts.py`) are in the hub's history at `617fe7a`. The
procedure below is kept as the round ran it.

## Rounds

- A round starts from one commit, recorded in [`BASE`](BASE). Every experiment branch is created
  from that commit, and every result names it.
- The benchmarks are frozen at that commit. `run_all.py` builds every branch with this branch's own
  `crates/compare`, so no experiment can change what is measured.
- When `nightly` changes the engine in ways that matter, a new round starts with a new `BASE` and new
  baseline results. Earlier rounds' results stay, each naming its base.

## Branches and folders

- **The hub** is `research/rc3-optimizations/main`. It holds this protocol, the scripts and the
  results, and it is not merged into `research-and-development` before the round ends. (Git cannot have
  a branch `research/rc3-optimizations` beside branches `research/rc3-optimizations/<name>`, so the hub
  is `…/main`.)
- **An experiment** is a branch `research/rc3-optimizations/<name>` created from `BASE`. It holds the
  engine change and the folder `research/rc3-optimizations/<name>/`. Names are short, lowercase and
  hyphenated; `main`, `comparisons`, `experiments`, `reference` and `survey` are reserved.
- **A stacked experiment** starts instead from the engine commit of an experiment of the same round
  that was judged *adopt*, its parent, when the two touch the same code. Its README names the
  parent, and it is measured against the parent as well as against `BASE`, so its own effect is
  the difference from the parent.
- **Only the folder goes back to the hub:** on the hub,
  `git checkout research/rc3-optimizations/<name> -- research/rc3-optimizations/<name>`, then
  commit. Experiment branches are never merged into the hub or each other.
- **At a round's end,** once its adoption has reached `research-and-development`, each experiment
  folder is condensed into one file, `experiments/<name>.md` (question, change, results, verdict, what
  it found), and the folders are removed from the hub. The hub then moves to `research/` on
  `research-and-development` by a merge that takes only `research/rc3-optimizations/` and keeps the
  hub's history, so the commits the outlines cite stay reachable, and the maintainer may delete the hub
  and the experiment branches. The scheduling, sub-nodes and TLA+ performance rounds were kept this way.
- **Experiments** are committed on their own branch, in a worktree of their own, and not pushed. The
  maintainer reviews each, takes its folder onto the hub and pushes.

```
research/rc3-optimizations/
  README.md                     the round: question, outcome, where things are
  PROTOCOL.md                   this file
  BASE                          the round's base commit
  HYPOTHESES.md                 candidate hypotheses and the culling decisions
  ADOPTION.md                   what reached research-and-development, and what is still open
  survey/                       phase 1's reports and the profiling tools
  design/                       how node!'s outputs and fields were decided
  reference/<host>/<library>/<os>.json   Leptos, Dioxus and Sycamore on that machine
  comparisons/<host>/           charts and tables across experiments
  experiments/<name>.md         the round's experiments, condensed

While the round ran, also (in the history at 617fe7a):
  run_all.py                    every experiment × core count × repeat, on one machine
  instructions.py               instructions per iteration under callgrind, branch against BASE
  ab_time.py                    two harness binaries timed against each other, interleaved
  charts.py                     comparisons/<host>/ from the results
  <name>/README.md              hypothesis, design, guarantees, results, conclusion
  <name>/change.diff            the engine change against BASE
  <name>/instructions/<host>.json
  <name>/<host>/cpus-<n>/<os>.json
  <name>/profile/<host>/        the profiling suite's report against BASE (research/profiling)
  <name>/compile/<host>.json    the compiler's instructions per node! invocation, by form
```

## Phases

1. **Hypotheses.** A profile of the baseline and the earlier research's open hypotheses produce
   candidates, written to `HYPOTHESES.md`. Each entry gives the idea, where the time goes today with
   evidence, the expected effect, the guarantees at risk, the cost of trying it, and sources.
2. **Feasibility review and culling.** The maintainer reviews the list. Each entry is
   marked *go*, *later* or *dropped*, with a one-line reason.
3. **Experiments.** Each *go* hypothesis becomes a branch and follows the procedure below.
4. **Conclusions.** Each experiment's README ends with a verdict: *adopt*, *combine*, *reject* or
   *inconclusive*.
5. **Combination and adoption.** Promising experiments may be combined in a new experiment from `BASE`
   and measured as one. Whatever is adopted reaches `research-and-development` as a fresh pull request
   with full verification: the spec, TLA+, loom, CHANGELOG, `check.py full` and the extended run.
   Research branches are never merged into `research-and-development`, and no single result gets a pull
   request of its own. `ADOPTION.md` lists what that pull request must carry; it is the next release
   candidate.

## Experiment procedure

On `research/rc3-optimizations/<name>`, created from `BASE`:

1. **Pre-register the hypothesis.** Write `research/rc3-optimizations/<name>/README.md` with these
   sections:
   - **Hypothesis:** what moves, in which cases, by roughly how much, and which result would
     disprove it.
   - **Design.**
   - **Guarantees:** which spec promises it keeps, weakens or drops, by section.

   Commit this before writing any engine code.
2. **Implement in the engine only.** Never edit `crates/compare`, `crates/bench` or the research
   scripts on an experiment branch.
3. **Pass the correctness gate.**
   - `python3 .github/scripts/check.py full` passes.
   - The TLA+ models for the area touched pass: `tlc.py --tier quick` while iterating, then the full
     models with `tlc.py`. Their counts may move only where the change means them to, and the README
     says why.
   - An experiment that drops a guarantee to measure what it costs is marked **unsound,
     measurement only**. It cannot be adopted as it is.
4. **Measure on two cores.**
   - `python3 research/rc3-optimizations/instructions.py --machine cloud` counts the
     instructions per iteration of each synchronous case, for `BASE` and the branch. It builds both
     with the hub's harness, set up beside each engine in `target/research/harness/` so neither
     checkout changes, and leaves them in `target/research/bin/`; it reads `BASE` from the hub on
     `origin` when the branch has none.
   - Time the two binaries against each other with the hub's `ab_time.py`, interleaved, with five
     repeats at 1 and 2 CPUs. Save the JSON as `research/rc3-optimizations/<name>/cloud/ab.json`.
     Identical builds can differ by 15% here, which is why the overlap rule below decides.
   - Where a phase matters, attribute the instructions with `survey/profile_run.py` and
     `survey/callgrind_cost.py`, as [the profile](survey/profile.md) did.
   - When experiments share the machine, hold its CPU lock around every build, test and measurement:
     `flock <lock file> <command>`.
5. **Write up.**
   - Save `change.diff` from `git diff <BASE> -- crates/`.
   - Add **Results**, quoting the result files.
   - Add a **Conclusion** with a verdict.
6. **Commit on the branch.** The folder then goes onto the hub.

## Measurement rules

- **What is measured.** Release builds of the frozen harness. One allocator across a comparison;
  the results name it. Besides the median of samples, each case records the 99th and 99.9th
  percentile and the slowest of up to 2 000 single iterations, and the allocations and bytes per
  iteration, counted on every thread by a wrapping allocator.
- **Sub-nodes through the access module.** The store cases reach sub-nodes as lithion does, through
  `lithia::__lithion_access!` and the hash of the access module's surface. An experiment that changes
  that surface renames the module, so the hub's harness no longer builds against it: keep the surface
  as it is, or say so in the README and update the hash on the hub before measuring.
- **Core counts.** `run_all.py` runs 1, 2, 4, 8, 16, 32, 64 CPUs, up to what the machine has, and
  also the machine's full count when that is not a power of two.
  - One CPU shows lithia's own cost, without traffic between cores.
  - A run is limited to the first N logical CPUs the process may use: by process affinity on Linux
    and Windows, and by worker count only on macOS.
  - Windows numbers a core's two hardware threads next to each other; Linux usually numbers every
    core's first thread first. So compare core counts within one machine, never across machines.
- **Interleaving and repeats.** Every experiment runs at every core count, in an order that rotates
  between repeats, three times by default. A result is the median of its repeats' medians, with the
  fastest and slowest sample over all of them.
- **What instruction counts miss.**
  - Under valgrind, the fast path's 50 µs slice runs out after a few runs, so callgrind sees more
    task spawns than a native run makes.
  - Locked instructions and traffic between cores cost far more than their count shows.
  - So judge a change aimed at those by time, not by instructions.
- **What counts as a difference.**
  - On a machine, the experiment's and the baseline's fastest-to-slowest ranges must not overlap.
  - On two cores, the instruction counts must move the same way.
  - Anything less is reported as *within noise*.
- **The machine.** Plugged in, a performance power profile, nothing else heavy running. The runs
  themselves record the host name, CPU, cores and threads, memory, OS, compiler, allocator, the CPUs
  used and the commit.

## Running everything on a machine

On a checkout of the hub:

```
python research/rc3-optimizations/run_all.py --mimalloc
```

The script fetches; builds every experiment branch from `origin` with the hub's harness, skipping any
branch not created from `BASE`; runs every core count and repeat; runs Leptos, Dioxus and Sycamore
once for reference; writes `<name>/<host>/cpus-<n>/`; draws `comparisons/<host>/`; and commits on the
hub and pushes.

| option | does |
|---|---|
| `--only` | runs only the named experiments |
| `--cpus` | picks the core counts |
| `--cases` | picks the cases |
| `--repeats` | sets how many repeats |
| `--no-reference` | skips the other libraries |
| `--no-commit` / `--no-push` | stops before committing or pushing |

## The scripts

They are typed Python, checked with
`MYPYPATH=.github/scripts mypy --strict research/rc3-optimizations/*.py research/rc3-optimizations/survey/*.py`,
because `charts.py` draws with `.github/scripts/compare_plot.py`. `instructions.py` and the profiling
tools need valgrind, so they run on Linux. They were copied from the scheduling hub with its paths
changed, and run here first in round 1's dry run.

## Index

Each experiment's branch is `research/rc3-optimizations/<name>`; the status gives its tip.

| experiment | status | verdict | hypothesis |
|---|---|---|---|
| [`baseline`](experiments/baseline.md) | measured on `cloud` and `minas-tirith` (`8ecc78c`) | — | the unchanged engine at `BASE`, measured like every experiment |
| [`emit-once`](experiments/emit-once.md) | done (`61d3b0a`) | adopt; in rc.3 | R1: an emit allocates once, and only for a value that changed |
| [`stream-flag`](experiments/stream-flag.md) | done (`025377f`) | reject; its host-node flag fix in rc.3 | R5: an output's change wakes streams only where one exists |
| [`inline-reads`](experiments/inline-reads.md) | done (`7b8e582`) | adopt; in rc.3 | R2: reads inline through the place |
| [`record-size`](experiments/record-size.md) | done (`2cee743`) | adopt; in rc.3, its 1 000-byte bound set aside | R3: the node record keeps rc.2's size |
| [`reader-stamp`](experiments/reader-stamp.md) | done (`29832d0`) | reject alone; adopted in `combine-subnode-path` | R4: an output's reader tests its sub-node and one told stamp |
| [`tell-on-change`](experiments/tell-on-change.md) | done (`533b210`) | combine; adopted in `combine-subnode-path` | O12: status stamps told only where a status can change |
| [`whole-version`](experiments/whole-version.md) | done (`2389ade`) | adopt; in rc.3 | O13: a whole reader tests its parent's version, not every sub-node |
| [`subnode-allocs`](experiments/subnode-allocs.md) | done (`367f826`) | adopt (creation); in rc.3 | O14: sub-node records allocate once |
| [`in-place`](experiments/in-place.md) | done (`5337abb`) | adopt; in rc.3 | O15: values over 32 bytes replaced in place when unshared |
| [`children-reserve`](experiments/children-reserve.md) | done (`1ec42f5`) | adopt; in rc.3 | O16: children lists sized once |
| [`second-cpu`](experiments/second-cpu.md) | done (`7988d76`) | the guest, mostly | O17: why a second CPU slows creation and wide writes (measurement only) |
| [`drop-wakes`](experiments/drop-wakes.md) | done (`11b93f1`) | adopt; replaced by inline drops before the merge | O18: freeing nodes wakes a drop thread once per operation |
| [`subscriber-list`](experiments/subscriber-list.md) | done (`2c3d5e3`) | combine; adopted in `combine-children` | O20: subscribers in a list pruned lazily |
| [`token-lists`](experiments/token-lists.md) | done (`7015899`) | adopt; in rc.3 | O21: token lists that never spill to the heap |
| [`plain-call`](experiments/plain-call.md) | done (`af3746f`) | adopt; in rc.3 | O3: a synchronous body runs as a plain call |
| [`records-by-reference`](experiments/records-by-reference.md) | done (`58d4ca6`) | reject | O4: records by reference |
| [`outside-write-allocs`](experiments/outside-write-allocs.md) | done (`271ca9e`) | adopt; in rc.3 | O6: a write from outside lithia allocates nothing |
| [`subnode-readers`](experiments/subnode-readers.md) | done (`553f364`) | adopt; in rc.3 | O11: a write reaches only the readers of the sub-nodes it changed |
| [`creation-sweeps`](experiments/creation-sweeps.md) | done (`dcc4357`) | adopt; replaced by counted support before the merge | O1: no support sweep per handle dropped while a chain is built |
| [`lock-free-reads`](experiments/lock-free-reads.md) | done (`f95e17f`) | adopt, with inline-reads; in rc.3 | O19: reads without a lock round trip |
| [`heavy-spread`](experiments/heavy-spread.md) | done (`fedb10b`), on `cloud` and `minas-tirith` | reject | O8: the heavy mark spreads steps of any size (judged on many cores) |
| [`erased-bodies`](experiments/erased-bodies.md) | done (`9eac104`) | adopt; in rc.3 | O22: a node's body type-erased early, compiled once |
| [`combine-subnode-path`](experiments/combine-subnode-path.md) | done (`fb7c7dd`) | adopt O12 and R4; in rc.3 | O12 then R4 on O11 and O13: telling only on change, a reader's told slot, on filtered releases and one version per node |
| [`combine-children`](experiments/combine-children.md) | done (`ac60d32`) | adopt O20; in rc.3 | O20 on O16 and O11: a subscriber list sized and walked once |
| [`combined`](experiments/combined.md) | measured on `cloud` (`verify/rc3-adoption` at `c02e6b4`) | — | every adopted experiment, with counted support and inline drops, before the full verification |
| [`baseline-adopted`](experiments/baseline-adopted.md) | measured on `cloud` (`4242d12`) | — | the merged engine against `BASE`, the next rounds' base (step 10) |
