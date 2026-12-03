<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# TLA+ performance: procedure and protocols

The aim is to make TLC check lithia's specs faster while every model still checks what it checks
today. The scheduling research's procedure (`research/scheduling/main`) is followed, with an
equivalence gate in place of the engine's correctness gate.

## Rounds

- A round starts from one commit, recorded in [`BASE`](BASE). Every experiment branch is created
  from it, and every result names it.
- The baseline set ([`BASELINE`](BASELINE)) and the measuring script are frozen on the hub: an
  experiment never changes what is measured.

## Branches and folders

- **The hub** is `research/tla-performance/main`: this protocol, the surveys, the scripts and the
  results. It was not merged into `nightly` before the round ended; then its folder moved to
  `research/`, without `.github/workflows/tla-measure.yml`, which is in the history at `31152b0`.
- **An experiment** is a branch `research/tla-performance/<name>` from `BASE`. It changes only
  `docs/tla` and the scripts that run TLC (`docs/tla/tlc.sh`, `.github/scripts/tlc.py`,
  `.github/scripts/tla_mutations.py`), and holds the folder `research/tla-performance/<name>/`.
  `main`, `survey`, `experiments` are reserved names.
- **A stacked experiment** starts from an adopted experiment's commit when the two touch the same
  definitions, and is measured against its parent as well as `BASE`.
- **Only the folder goes back to the hub:** `git checkout research/tla-performance/<name> --
  research/tla-performance/<name>`, then commit.
- **At the round's end** each folder is condensed into `experiments/<name>.md`, the folders leave the
  hub, and the maintainer may delete the experiment branches.
- **Agents** commit on their own branch in a worktree of their own and never push. The main session
  reviews, takes the folder onto the hub and pushes.

## Phases

1. **Survey:** a profile of TLC on these models, the literature on making TLC fast, and a review of
   the specs and the model suite ([`experiments/survey.md`](experiments/survey.md)).
2. **Hypotheses and culling** (`HYPOTHESES.md`): each entry gives the idea, where the time goes with
   evidence, the expected effect, what it could stop checking, the cost, sources; marked *go*,
   *later* or *dropped*.
3. **Experiments,** in waves, by the procedure below.
4. **Verdicts:** *adopt*, *combine*, *reject* or *inconclusive*, tracked in `ADOPTION.md`.
5. **Adoption:** `verify/tla-performance` from `BASE` with everything adopted, its counts recorded
   and every check below passing on the whole suite.

## Experiment procedure

1. **Pre-register** `research/tla-performance/<name>/README.md`: **Hypothesis** (what gets faster,
   by roughly how much, which result disproves it), **Design**, **What it could stop checking**.
   Commit before changing a model.
2. **Change** only what the protocol allows (above).
3. **Pass the equivalence gate** on every model the change touches:
   - **Same state space or an argued reduction.** A change meant to cost less per state keeps every
     touched model's distinct-state count and depth. A change meant to explore fewer states (symmetry,
     a view, merged steps, smaller constants, a constraint) says in the README why every behaviour it
     drops is equivalent to one it keeps, for every property the model checks.
   - **Same catches.** `tla_mutations.py` on the touched models: every mutation `BASE` catches is
     still caught, by the same property or a stated stronger one, and the quick tier catches at
     least what it catches at `BASE` (41 of 45 scheduling and lifetimes rules in the quick tier, all
     on their own models).
   - **Same properties.** Every invariant and temporal property a model's `.cfg` checks at `BASE`
     is still checked there, unless the hypothesis is about checking it elsewhere, and then the
     catches above show nothing is lost.
4. **Measure** with `measure.py` on the baseline set, `BASE` against the branch, as below. Full
   models over about 20 minutes are measured in CI: the main session pushes the branch and dispatches
   `extended.yml -f tlc="…"`.
5. **Write up:** **Results** quoting the result files, a **Conclusion** with a verdict, and
   `change.diff` (`git diff <BASE> -- docs/tla .github/scripts`).

## Measurement rules

- One TLC at a time, one worker, under the machine's CPU lock
  (`flock /tmp/claude-0/-home-claude/2f651456-48d8-55bd-9132-cde6a4fba1ca/scratchpad/cpu.lock`).
  One worker keeps the counts exact and the times comparable.
- `BASE` and the branch run alternately, three repeats; a result is the median, with the fastest and
  slowest. A difference counts only where the two ranges do not overlap.
- About one run in five is 1.3–1.5× slower than the rest, in spells (profile). `measure.py` therefore
  also prints the ratio of the fastest runs; a verdict quotes both, and an experiment uses five
  repeats on the rows its claim rests on. The jar is pinned (`--jar`, default the round's pinned
  `tla2tools-pinned.jar`, sha256 `df7cef5d…2469`).
- Report distinct states, depth, wall seconds and states per second per model, and the set's total.
- CI timings compare only with CI timings of the same job type.
- **In CI** (`ci_measure.py`, `tla-measure.yml`): each row runs on its own runner, five repeats, BASE and
  the branch alternating; every job of a run uses one jar, the rolling release of that day. An A/A row
  set (BASE against itself) runs with every request. The first ([`ci-results/aa.json`](ci-results/aa.json),
  run 46979672615) gave row ratios from 0.649 to 1.015, one of them outside the overlap rule
  (MCCutChain 0.649, its runner slowing within the job), fastest-run ratios from 0.61 to 1.51, and 0.946
  for the set (0.920 by the fastest). So in CI a row counts only if its median ratio lies outside 0.6–1.6
  and the ranges do not overlap, and the set only outside 0.9–1.1.
