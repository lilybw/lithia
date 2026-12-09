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
| guard variables | what must not get worse: correctness (tests, models), the target's stated guarantees, every other quantity measured |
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

- **The maintainer** sets the goal variable and the guards, approves the cull (step 4) and decides adoption
  (step 8). Nothing is adopted on a worker's verdict alone.
- **The coordinator** keeps the hub: writes the hypotheses and the bundles, starts the workers, takes their
  folders onto the hub, keeps the index and backs up the branches.
- **A worker** owns one experiment's branch and folder, and nothing else.

## Steps

### 1. Survey the target and set up the hub

- Name the goal variable, its unit and its direction, and the guard variables. A round may track several
  quantities, but one leads; the others are guards.
- Fix the instrument and the decision rule before any result exists: what counts as a difference (for
  example, fastest-to-slowest ranges that don't overlap over interleaved repeats, with a second measure
  moving the same way). Measure the base against itself to learn the noise floor: an effect below it
  can't be seen, so a hypothesis that expects less is not worth running.
- Record the base. Create the hub with a README (the question, the goal variable, the guards), a protocol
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
- **Guarantees at risk:** which promises it keeps, weakens or drops.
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
  `research/<round>/<name>` and `research/<round>/<name>/`.
- **5.1 Baseline.** Run the instrument on the base and keep the result on the hub. Each bundle quotes the
  part of it that bears on its experiment.
- Each bundle holds at least the hypothesis with its disproof condition, the literature it rests on, the
  sought outcome, the baseline's figures, the procedure of step 6, the files the worker owns, the shared
  resources and how to take turns on them, and what to report.
- A bundle stands alone: a worker that reads only it, and the hub it points to, can run the experiment.

### 6. Run the swarm

One worker per experiment, in parallel, each on its own branch and in its own working copy. Each worker:

1. **Pre-registers:** commits the folder's README (hypothesis, design, guarantees) before changing the
   target, so the hypothesis can't be fitted to its result.
2. **Changes the target only**, never the instrument.
3. **Passes the correctness gate:** the target's tests and models. An experiment that has to break a
   guarantee to measure what it costs says so and is marked *unsound, measurement only*; it can't be
   adopted as it is.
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
  range, the guard variables, the size of the change and the risks to guarantees.
- Hypotheses a wave raised go through steps 3 and 4 and may start another wave.

### 8. Evaluate

- The maintainer accepts or rejects each experiment, weighing its risks against the target's purpose and
  design as well as its numbers. Each decision goes into the adoption record with its reason.
- Accepted experiments that interact (the same code, overlapping effects) are measured together, as a
  combination from the base, before they are carried over: effects don't always add.

### 9. Apply

- The accepted changes go onto the target together, on one branch, from the target as it is now.
- The correctness gate runs again, in full: the combination is new code even where each part passed.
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
- Move the hub's folder onto the development branch by a merge that keeps the hub's history, so the commits
  the summaries cite stay reachable. The experiment branches may then be deleted, if the maintainer
  chooses.

## Throughout

- **One base per round.** When the target changes underneath in ways that matter, start a new round rather
  than move experiments onto the new commit.
- **Fair measurement.** Builds of the base and the experiment interleave and repeat on the same machine,
  with one allocator; results name the machine, compiler, allocator and commit.
- **Separate files.** No experiment edits another's files; a folder goes onto the hub alone.
- **Decisions are the maintainer's.** Workers and the coordinator recommend.

## In lithia

| step | in lithia |
|---|---|
| 1 | the hub `research/<round>/main` and its `BASE` file; the instrument is lithia-bench and [profiling](profiling/README.md), whose `run.py --label base --publish research/<round>/survey/profile/<machine>` is the survey |
| 2 | the hub's `survey/` and `design/`, with sources |
| 3, 4 | the hub's `HYPOTHESES.md` |
| 5, 6 | branches `research/<round>/<name>`; `run.py --against <BASE> --publish research/<round>/<name>/profile/<machine>`; the gate is `check.py full`, and `tlc.py` for scheduling or lifetimes |
| 7, 8 | the index in the hub's `PROTOCOL.md`; `ADOPTION.md` |
| 9 | a `verify/` branch onto `research-and-development`, with the spec, `CHANGELOG.md` and the PDF |
| 10 | `run.py` on the merged engine, published as the next round's base |
| 11 | `research/<round>/experiments/`, and the round's row in [the README](README.md) |

Worked examples: [scheduling](scheduling/experiments/README.md), concluded, and rc.3's optimizations on
`research/rc3-optimizations/main`.
