<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Optimization protocol

**Distributed targeted improvements against a continuous goal variable.** A procedure for improving a
target along one measurable quantity: many small experiments, each against the same frozen base, run in
parallel and independently, with only what the measurements and the maintainer accept carried onto the
target. lithia's research rounds follow it. [The last section](#in-lithia) maps each step onto lithia's
tools.

## Terms

| term | meaning |
|---|---|
| target | what is improved, at one commit: a library, a program, a build, a model checker's run |
| goal variable | the continuous quantity a round improves, with its unit and direction: time per iteration, instructions, build time per invocation, states per second |
| project boundaries | hard rules no change may cross: the target's API, its stated behaviour, its design decisions; each passes or fails, by a check or by review |
| guard variables | the other measured quantities, which should not get worse; a worsening counts against adoption, but doesn't rule it out |
| instrument | what measures both: the benchmarks, the scripts, the machine |
| base | the commit a round starts from; every experiment branches from it and is measured against it |
| hub | the branch, folder and documents a round lives in |
| hypothesis | one proposed change, the effect it predicts, and the result that would disprove it |
| experiment | one hypothesis tried, in a branch and a folder of the same name |
| context bundle | everything one worker needs to run one experiment without asking |
| worker | whoever runs one experiment: a person, or a program working on its own |
| swarm | the workers of one wave, running at once |
| round | one pass through the steps, from base to new baseline |

## Roles

- **The maintainer** sets the goal variable, the project boundaries and the guard variables, approves the
  cull (step 4) and decides adoption
  (step 8). Nothing is adopted on a worker's verdict alone.
- **The coordinator** keeps the hub: writes the hypotheses and the bundles, starts the workers, takes their
  folders onto the hub, keeps the index and backs up the branches.
- **A worker** owns one experiment's branch and folder, and nothing else.

## Steps

### 1. Survey the target and set up the hub

- Give the round's branches one prefix. In a project whose work branches are named
  `<release>/<domain>/<topic>`, it is `<release>/research/<round>`, the release the round's results are
  meant for; elsewhere `research/<round>`. The hub is `<prefix>/main` and each experiment
  `<prefix>/<name>`, so the round's branches are listed, merged and cleared by the prefix alone.
- Name the goal variable, its unit and its direction. A round may track several quantities, but one leads;
  the others are guard variables.
- Name the project boundaries, and for each the check that enforces it, or that review does. Say which
  checks an experiment runs (the quick ones, on one platform, chosen per experiment by what it touches)
  and which wait for adoption (all of them, on every platform). The target's standing boundaries and guard
  variables are written down once, as lithia's are [below](#in-lithia), and each round adds its own.
- Fix the instrument and the decision rule before any result exists: what counts as a difference (for
  example, fastest-to-slowest ranges that don't overlap over interleaved repeats, with a second measure
  moving the same way). Measure the base against itself to learn the noise floor: an effect below it
  can't be seen, so a hypothesis that expects less is not worth running.
- Record the base. Create the hub with a README (the question, the goal variable, the boundaries and guard
  variables), a protocol
  (this procedure as the round applies it: the instrument, the decision rule, the shared resources), the
  hypotheses and the adoption record.
- Freeze the instrument on the hub. Experiments never change it. A new measure is added on the hub, for the
  base and every experiment alike, before anything is judged by it.
- Profile the base along the goal variable: where it goes by phase, function, allocation, lock and kernel
  time. This survey is where hypotheses come from.

### 2. Put what was seen in perspective

- For each pattern the survey shows, find how others met it: papers, other libraries, the language's own
  idioms. Keep a source with each claim, and a date with each claim about the present.
- Note what the target's design rules out (its guarantees, the constraints the maintainer has declined), so
  a hypothesis that needs one says so.

### 3. Write hypotheses

Each in the same shape, numbered, and cited by number from then on:

- **Idea:** the change, in a sentence or two.
- **Evidence:** the survey's figure that points at it, and the literature behind it.
- **Expected effect:** which cases move and by roughly how much, and the result that would disprove it.
- **At risk:** the project boundaries it comes near, and the guard variables it may worsen.
- **Cost:** small, medium or large.

### 4. Cull

- Estimate each hypothesis's worth as if it succeeded and were carried onto the target: the share of the
  goal variable it addresses, times the part of that share it expects to remove, against its cost and the
  guarantees it puts at risk.
- Drop what is worth little or what the design rules out; mark what is worth more only after another as
  later.
- **4.1 Combine** hypotheses that touch the same code or the same effect into one experiment, so they
  neither collide nor are credited twice.
- **4.2 Order into waves:** independent experiments first; those whose worth depends on another's result
  after it.
- The maintainer approves the cull before any experiment starts.

### 5. Prepare the bundles

- One branch and one folder per experiment, both from the base and both named alike:
  `<prefix>/<name>` and `research/<round>/<name>/`.
- **5.1 Baseline.** Run the instrument on the base and keep the result on the hub. Each bundle quotes the
  part of it that bears on its experiment.
- Each bundle holds at least the hypothesis with its disproof condition, the literature it rests on, the
  sought outcome, the baseline's figures, the procedure of step 6, the checks it runs, the files the
  worker owns, the shared resources and how to take turns on them, and what to report.
- A bundle stands alone: a worker that reads only it, and the hub it points to, can run the experiment.

### 6. Run the swarm

One worker per experiment, in parallel, each on its own branch and in its own working copy. Each worker:

1. **Pre-registers:** commits the folder's README (hypothesis, design, guarantees) before changing the
   target, so the hypothesis can't be fitted to its result.
2. **Changes the target only**, never the instrument.
3. **Stays within the project boundaries,** by the checks its bundle names: the quick ones, on one
   platform. An experiment that has to cross a boundary to measure what it costs says so and is marked
   *unsound, measurement only*; it can't be adopted as it is.
4. **Measures against the base** with the frozen instrument, taking turns on a shared machine (one lock,
   held only for the measurement).
5. **Writes up:** the diff against the base (how the target must change), the results with the result
   files quoted, and a conclusion with a verdict.
6. **Commits at every step that stands.** The coordinator backs the branches up off the machine
   regularly, so a lost machine costs minutes, not days.

A worker stops and reports when its hypothesis is disproved early, or when the change proves unsound in a
way it can't close. What it finds outside its experiment (a bug in the base, a new hypothesis) goes into
its report, not into its branch.

### 7. Settle and summarise

- When the wave has settled, each folder goes onto the hub as it is, and the hub's index gets a row:
  experiment, status, verdict, hypothesis.
- Verdicts: **adopt**, **reject**, **combine** (worth it only with another), **within noise**,
  **unsound** (measurement only), **awaiting** (needs a machine or a run the hub lacks).
- The summary put to the maintainer gives, for each experiment, its effect on the goal variable with its
  range, each guard variable that moved, the size of the change, and the boundaries it came near.
- Hypotheses a wave raised go through steps 3 and 4 and may start another wave.

### 8. Evaluate

- The maintainer accepts or rejects each experiment, weighing its risks against the target's purpose and
  design as well as its numbers. A guard variable that got worse beyond noise counts against it, weighed by
  how much, in which cases and at how many CPUs. Each decision goes into the adoption record with its
  reason.
- Accepted experiments that interact (the same code, overlapping effects) are measured together, as a
  combination from the base, before they are carried over: effects don't always add.

### 9. Apply

- The accepted changes go onto the target together, on one branch, from the target as it is now.
- The full verification runs: every boundary's check, on every platform, the long runs included. The
  combination is new code even where each part passed, and the checks an experiment skipped run here.
- What the target keeps in step with its behaviour follows: specification, changelog, documentation.

### 10. Measure again

- Run the instrument on the improved target: the new baseline.
- Compare the actual change with the adopted experiments' expected effects. A shortfall, or a guard
  variable that got worse, is research of its own (why the effects didn't add, what interacted), and may
  start a follow-up experiment or the next round.
- The new baseline is the next round's survey of its base.

### 11. Close the round

- Condense each experiment's folder into a short summary in `research/<round>/experiments/<name>.md`:
  hypothesis, change, result, verdict, and the commits it cites. Rejected and inconclusive experiments are
  summarised too; a negative result spares the next round from repeating it.
- The adoption record says what reached the target, and in which release.
- Move the hub's folder onto the development branch by a merge that takes only that folder and keeps the
  hub's history.
- Keep the experiments' commits. An experiment's folder reaches the hub as a copy, so its commits are on
  its own branch alone. A second merge, which changes no file, takes every experiment branch's tip as a
  parent, so each commit a summary cites stays reachable.
- Every branch of the round is then merged into the development branch, and the maintainer may delete
  them. Delete only branches merged into the development branch: a branch that is left was not merged,
  and its commits would be lost with it.

## Throughout

- **One base per round.** When the target changes underneath in ways that matter, start a new round rather
  than move experiments onto the new commit.
- **Fair measurement.** Builds of the base and the experiment interleave and repeat on the same machine,
  with one allocator; results name the machine, compiler, allocator and commit.
- **Separate files.** No experiment edits another's files; a folder goes onto the hub alone.
- **Decisions are the maintainer's.** Workers and the coordinator recommend.

## In lithia

### Project boundaries

Enforced by a check. An experiment runs the quick tiers on Linux x86-64: `check.py`, and where it touches
scheduling or lifetimes, `check.py full` and `tlc.py --tier quick`. Adoption runs the full verification,
as every merge into `research-and-development` does: CI on every platform and `extended.yml`.

| boundary | checked by | in an experiment | upon adoption |
|---|---|---|---|
| stated behaviour holds (spec) | validation cases A–CH (§13), edge tests, the random differential test | `check.py` | CI, stress runs |
| each misuse §4.6 lists fails to compile | the compile-error tests and the expansion snapshots | `check.py` | CI |
| the access module's surface is unchanged | `access.py --check` | `check.py` | CI |
| nothing leaks | `live_nodes` in the validation cases | `check.py` | CI |
| concurrency holds | loom, with and without the fast path | bound 3, `check.py full` | bound 4, `extended.yml` |
| unsafe code is sound | `#![deny(unsafe_code)]`; each exception allowed by name, with its reason; Miri | the lint | Miri, `extended.yml` |
| the TLA+ models hold, each at its recorded state count unless the change means it to move | `tlc.py` | quick tier | every model in full |
| every kept mutation is still caught; one is dropped only with a reason | `mutations.py`, `tla_mutations.py` | those the change touches | all, `extended.yml` |
| it builds and passes everywhere | the CI matrix: Linux x86-64 and ARM, Windows, macOS | Linux x86-64 | every platform |
| stable Rust only: the pinned toolchain, and no older than the minimum version | `rust-toolchain.toml`, `rust-version` | the build | CI |
| clean lints, formatting and docs | clippy with warnings denied, rustfmt, rustdoc | `check.py` | CI |

Enforced by review, the maintainer's decisions:

- **The public API is unchanged.** A change to what users write or call is a design change, not an
  optimization.
- **No constraints on `node!`.** What only restricted bodies would allow belongs in a layer above lithia,
  such as lita's `process!` (spec §1, Usage Limitations).
- **No assumed order.** The graph may be any graph: no topological order is assumed or imposed, cycles
  are allowed, and every cycle lithia can attribute terminates (spec §1, Goals).
- **No new global state.** Process-wide locks, modes and registries may go; none may come.
- **The same rule everywhere.** A fast path may take a shortcut inside, never a different rule outside
  (spec §1, Behavioural Consistency).

### Guard variables

Measured by the [profiling](profiling/README.md) suite and the round's instruments, against the base. A
worsening beyond noise counts against adoption (step 8), weighed by how much, in which cases and at how
many CPUs.

- Each case's time at 1 CPU and at every count measured up to N, with the fastest and the slowest.
- The tail: the 99th and 99.9th percentiles and the slowest single iteration, which bound what lita can
  promise for real-time work.
- Instructions per iteration, under callgrind.
- Allocations and bytes per iteration, and the size of a node's record.
- `node!`'s compile time per invocation, to check and to build.
- The longest single call on one thread, such as one letting go of a large graph.

### Where each step happens

| step | in lithia |
|---|---|
| 1 | the hub `<release>/research/<round>/main`, as in `rc4/research/node-size/main`, and its `BASE` file; the instrument is lithia-bench and [profiling](profiling/README.md), whose `run.py --label base --publish research/<round>/survey/profile/<machine>` is the survey |
| 2 | the hub's `survey/` and `design/`, with sources |
| 3, 4 | the hub's `HYPOTHESES.md` |
| 5, 6 | branches `<release>/research/<round>/<name>`; `run.py --against <BASE> --publish research/<round>/<name>/profile/<machine>`; the quick checks above |
| 7, 8 | the index in the hub's `PROTOCOL.md`; `ADOPTION.md` |
| 9 | a work branch, `<release>/optimization/adopt-<round>`, onto `research-and-development`, through the full verification above, with the spec, `CHANGELOG.md` and the PDF |
| 10 | `run.py` on the merged engine, published as the next round's base |
| 11 | `research/<round>/experiments/`, the round's row in [the README](README.md), and the merges and clean-up below |

CI runs on work branches but not on a round's: experiments run the quick checks above, and adoption runs
the rest. Rounds begun before the release prefix keep their `research/<round>/...` branches until they
close.

Worked examples: [scheduling](scheduling/experiments/README.md) and
[rc.3's optimizations](rc3-optimizations/experiments/README.md), both concluded.

### Closing a round

The coordinator merges, on a work branch from `research-and-development`, once the hub holds the
summaries:

```sh
release=rc4 round=node-size
prefix=$release/research/$round   # research/$round for a round begun without the release
git fetch origin
git switch -c $release/docs/close-research-$round origin/research-and-development
# The hub's folder alone, with the hub's history.
git merge --no-ff -s ours --no-commit origin/$prefix/main
git checkout origin/$prefix/main -- research/$round
git commit -m "research/$round: the concluded round's hub, condensed, from $prefix/main"
# Every experiment branch's tip as a parent, no file changed; git drops tips already reachable.
git merge --no-ff -s ours -m "research/$round: keep the experiments' commits reachable" \
    $(git branch -r --no-merged HEAD --format='%(refname:short)' | grep "^origin/$prefix/")
# Every commit the summaries cite is now in the history.
grep -ohE '`[0-9a-f]{7,12}`' research/$round/*.md research/$round/experiments/*.md | tr -d '`' | sort -u |
    while read -r sha; do git merge-base --is-ancestor "$sha" HEAD || echo "not kept: $sha"; done
```

Then the branch goes through the checks and onto `research-and-development` as every work branch does,
and the round's row in [the README](README.md) says it concluded.

The maintainer deletes the round's branches, only those merged into `research-and-development`; with
`'^rc4/'` as the pattern, the same clears a release's merged work branches:

```sh
prefix=rc4/research/node-size
git fetch origin
git branch -r --merged origin/research-and-development --format='%(refname:lstrip=3)' |
    grep "^$prefix/" | xargs git push origin --delete
```

```powershell
$prefix = 'rc4/research/node-size'
git fetch origin
git branch -r --merged origin/research-and-development --format='%(refname:lstrip=3)' |
    Select-String "^$prefix/" | ForEach-Object { git push origin --delete $_.Line }
```

A branch of the round still there afterwards was not merged: look at what it holds before deleting it by
hand. `git cherry` shows whether its changes arrived another way:

```sh
git cherry origin/research-and-development origin/$branch
```

It lists the branch's commits missing from the development branch's history, each marked `-` when a
commit with the same diff is there and `+` when none is. A branch whose commits were re-made elsewhere
shows only `-` lines and can go. A `+` commit may still have arrived edited or combined with others, so
read it before deciding.
