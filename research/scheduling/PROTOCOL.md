<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Scheduling research: procedure and protocols

The aim is to cut what lithia's scheduler costs a write at every node, the overhead that shows when
node bodies do little work, while it keeps the promises in the spec. lithia's scheduler derives from
MV-RP (2018), so the work may get experimental. This file is the procedure every experiment follows,
and the index of experiments.

## Rounds

- A round starts from one commit, recorded in [`BASE`](BASE). Every experiment branch is created
  from that commit, and every result names it.
- The benchmarks are frozen at that commit. `run_all.py` builds every branch with this branch's own
  `crates/compare`, so no experiment can change what is measured.
- When `nightly` changes the engine in ways that matter, a new round starts with a new `BASE` and new
  baseline results. Earlier rounds' results stay, each naming its base.

## Branches and folders

- **The hub** is `research/scheduling/main`. It holds this protocol, the scripts and the results, and
  it was not merged into `nightly` before the round ended; then its folder moved to `research/`.
  (Git cannot have a branch `research/scheduling` beside branches `research/scheduling/<name>`, so
  the hub is `…/main`.)
- **An experiment** is a branch `research/scheduling/<name>` created from `BASE`. It holds the engine
  change and the folder `research/scheduling/<name>/`. Names are short, lowercase and hyphenated;
  `main`, `comparisons`, `reference` and `survey` are reserved.
- **A stacked experiment** starts instead from the engine commit of an experiment of the same round
  that was judged *adopt*, its parent, when the two touch the same code. Its README names the
  parent, and it is measured against the parent as well as against `BASE`, so its own effect is
  the difference from the parent.
- **Only the folder goes back to the hub:** on the hub,
  `git checkout research/scheduling/<name> -- research/scheduling/<name>`, then commit. Experiment
  branches are never merged into the hub or each other, and never deleted.
- **Agents** commit on their own experiment branch, in a worktree of their own, and never push. The
  main session reviews, takes the folder onto the hub and pushes.

```
research/scheduling/
  PROTOCOL.md                   this file
  BASE                          the round's base commit
  HYPOTHESES.md                 candidate hypotheses and the culling decisions
  ADOPTION.md                   what the adoption pull request (1.0.0-rc.2) must carry
  survey/                       phase 1's reports: profile, literature, code review
  run_all.py                    every experiment × core count × repeat, on one machine
  marketing.py                  the README's comparison set on one machine, every library on mimalloc
  marketing/<machine>/          that set, measured on an engine branch (research data until published)
  instructions.py               instructions per iteration under callgrind, branch against BASE
  ab_time.py                    two harness binaries timed against each other, interleaved
  charts.py                     comparisons/<host>/ from the results
  <name>/README.md              hypothesis, design, guarantees, results, conclusion
  <name>/change.diff            the engine change against BASE
  <name>/instructions/<host>.json
  <name>/<host>/cpus-<n>/<os>.json
  reference/<host>/<library>/<os>.json   Leptos, Dioxus and Sycamore on that machine
  comparisons/<host>/           charts and tables across experiments
```

## Phases

1. **Hypotheses.** A survey of later work and a profile of the baseline produce candidate
   hypotheses, written to `HYPOTHESES.md`. Each entry gives:
   - the idea;
   - where the time goes today, with evidence;
   - the expected effect;
   - the guarantees at risk;
   - the cost of trying it;
   - sources.
2. **Feasibility review and culling.** The maintainer and Claude review the list. Each entry is
   marked *go*, *later* or *dropped*, with a one-line reason.
3. **Experiments.** Each *go* hypothesis becomes a branch and follows the procedure below.
4. **Conclusions.** Each experiment's README ends with a verdict: *adopt*, *combine*, *reject* or
   *inconclusive*.
5. **Combination and adoption.** Promising experiments may be combined in a new experiment from
   `BASE` and measured as one. Whatever is adopted reaches `nightly` as a fresh pull request with full
   verification: the spec, TLA+, loom, CHANGELOG, `check.py full` and the extended run. Research
   branches are never merged into `nightly`, and no single result gets a pull request of its own.
   [`ADOPTION.md`](ADOPTION.md) lists what that pull request must carry; it is release candidate
   1.0.0-rc.2.

## Experiment procedure

On `research/scheduling/<name>`, created from `BASE`:

1. **Pre-register the hypothesis.** Write `research/scheduling/<name>/README.md` with these sections:
   - **Hypothesis:** what moves, in which cases, by roughly how much, and which result would
     disprove it.
   - **Design.**
   - **Guarantees:** which spec promises it keeps, weakens or drops, by section.

   Commit this before writing any engine code.
2. **Implement in the engine only.** Never edit `crates/compare`, `crates/bench` or the research
   scripts on an experiment branch.
3. **Pass the correctness gate.**
   - `python3 .github/scripts/check.py full` passes.
   - The TLA+ models for the area touched pass with `tlc.py`. Their counts may move only where the
     change means them to, and the README says why.
   - An experiment that drops a guarantee to measure what it costs is marked **unsound,
     measurement only**. It cannot be adopted as it is.
4. **Measure on two cores.**
   - `python3 research/scheduling/instructions.py --machine claude-cloud` counts the instructions
     per iteration of each synchronous case, for `BASE` and the branch. It builds both and leaves
     them in `target/research/bin/`. Round 1's branches carry a copy of the script that predates the
     `BASE` file: copy the hub's `BASE` in, untracked, before running it, and remove it after. Later
     rounds' copies read `BASE` from the hub on `origin` when the branch has none.
   - Time the two binaries against each other with the hub's `ab_time.py`, interleaved, with five
     repeats at 1 and 2 CPUs. Save the JSON as `research/scheduling/<name>/claude-cloud/ab.json`.
     Identical builds can differ by 15% here, which is why the overlap rule below decides.
   - When agents share the machine, hold its CPU lock around every build, test and measurement:
     `flock <lock file> <command>`.
5. **Write up.**
   - Save `change.diff` from `git diff <BASE> -- crates/`.
   - Add **Results**, quoting the result files.
   - Add a **Conclusion** with a verdict.
6. **Commit on the branch.** The main session then takes the folder onto the hub.

## Measurement rules

- **What is measured.** Release builds of the frozen harness. One allocator across a comparison;
  the results name it.
- **Core counts.** `run_all.py` runs 1, 2, 4, 8, 16, 32, 64 CPUs, up to what the machine has, and
  also the machine's full count when that is not a power of two.
  - One CPU shows the scheduler's own cost, without traffic between cores.
  - A run is limited to the first N logical CPUs the process may use: by process affinity on Linux
    and Windows, and by worker count only on macOS.
  - Windows numbers a core's two hardware threads next to each other; Linux usually numbers every
    core's first thread first. So compare core counts within one machine, never across machines.
- **Interleaving and repeats.** Every experiment runs at every core count, in an order that rotates
  between repeats, three times by default. A result is the median of its repeats' medians, with the
  fastest and slowest sample over all of them.
- **What instruction counts miss.**
  - Under valgrind, the fast path's 50 µs budget runs out after a few runs, so callgrind sees more
    task spawns than a native run makes: about +3% on `deep` and +11% on `broad`.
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
python research/scheduling/run_all.py --mimalloc
```

The script:

1. Fetches.
2. Builds every experiment branch from `origin`, each with the hub's harness. It skips any branch
   not created from `BASE`.
3. Runs every core count and repeat.
4. Runs Leptos, Dioxus and Sycamore once for reference.
5. Writes `<name>/<host>/cpus-<n>/`.
6. Draws `comparisons/<host>/`.
7. Commits on the hub and pushes.

Options:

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
`MYPYPATH=.github/scripts mypy --strict research/scheduling/*.py`, because `charts.py` draws with
`.github/scripts/compare_plot.py`. `instructions.py` needs valgrind, so it runs on Linux.

## Index

| experiment | status | verdict | hypothesis |
|---|---|---|---|
| `baseline` | active | — | the unchanged engine at `BASE`, measured like every experiment |
| `writer-runs` | done (attempt 2) | adopt attempt 2 (tokio's budget, one run kept) | H1: the writer runs what its write readies |
| `lazy-parallel` | done (wave 1) | inconclusive; combine with H1 | H2: cheap steps stay on one thread; parallelism promoted lazily |
| `floor` | done (wave 1) | measurement: H5–H7 worth combining; H11 stays later | H3: one ordered sweep, unsound, measurement only |
| `empty-bookkeeping` | done (wave 1) | adopt | H4: skip bookkeeping on empty collections |
| `run-sections` | done (wave 2, on H4) | adopt | H5: one lock section to start a synchronous run, one to end it |
| `fewer-atomics` | done (wave 2, on H4) | adopt | H6: fewer reference-count changes and locked instructions |
| `run-reuse` | done (wave 2, on H4) | adopt; combine with H5 | H7: no allocation per synchronous run, a lighter publish |
| `settle-loop` | done (wave 2, on H4) | adopt as a small local gain; H8 as stated disproved | H8: a direct loop for unchanged releases |
| `h1h2-combined` | done (attempt 4) | adopt attempt 4 in place of H1 alone | H1 and H2 together |
| `walk-cutoff` | done (on H4) | adopt once the extended TLC run passes (run 46546263737) | H16: no framing walk below a node whose downstream has no diamond |
| `rc2` | done; measured on minas-tirith, 1 to 32 CPUs | 1.0.0-rc.2's engine (ADOPTION.md, Measured) | H4–H7, H1 and H2 (attempt 4) and H16 combined |
