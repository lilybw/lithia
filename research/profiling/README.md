<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profiling

One command that says where lithia spends its time, on any machine and any branch, and draws it so a
reader sees where to look. A research round starts from its report: the report of the round's base is
its baseline, and each experiment's report against that base is its result.

The suite is mostly the scripting for gathering the data and visualising it. The workloads, and the way
they are timed, are lithia-bench's (`crates/bench`): the suite builds its runner, `lithia-bench`, on the
engine profiled, with tokio as lithia-compare runs it (`tokio-full`), runs it under the tools below, and
draws what they report.

```
python3 research/profiling/run.py                      # this checkout's engine, every case
python3 research/profiling/run.py --quick              # six cases, one of each kind of work
python3 research/profiling/run.py --against BASE       # and the engine at BASE, with a diff of the two
python3 research/profiling/run.py --against BASE --stages times  # only the two timed against each other
python3 research/profiling/run.py --against BASE --stages trace  # only their instructions, by phase
python3 research/profiling/run.py --against BASE --stages layout # only their records' sizes and each node's heap
python3 research/profiling/run.py --against BASE --own-bench     # BASE on its own lithia-bench, for an older engine
python3 research/profiling/run.py diff A B             # two earlier results compared
python3 research/profiling/run.py report DIR           # DIR's report drawn again, nothing measured
```

The report is `target/profiling/<label>/report.html`: one page, light or dark with the system, no
scripts. `report.md` and `charts/*.svg` hold the same for a repository, and `summary.json` every figure.

## What it measures

Every case of lithia-bench's runner, built in release with line tables on the engine profiled:

| stage | how | what it gives | where it runs |
|---|---|---|---|
| `times` | each case natively at each CPU count, repeats interleaved; with `--against`, each run of one engine followed by the same run of the other | median, fastest and slowest, p99, allocations and bytes per iteration | anywhere |
| `trace` | callgrind on one CPU, with cache and branch simulation and per-instruction counts | instructions, L1 and last-level misses, mispredicted branches and locked instructions, by phase, kind and function | Linux with valgrind and binutils |
| `allocations` | DHAT on one CPU | allocations and bytes by the lithia function and line that asked for them | Linux with valgrind |
| `threads` | the process's rusage | CPU time in user code and in the kernel, thread switches | Linux, macOS |
| `compile` | a probe crate of many copies of each form of `node!`, built with rustc's own timings | milliseconds to check and to build one invocation, split into expansion, type checking and borrow checking; the lines and bytes it expands to | anywhere |
| `layout` | rustc's type sizes for lithia and a probe crate; the probe's `hold` program under DHAT | the size, alignment, padding and largest fields of the node record, its header, scheduling state, lifetime, entries, releases, stamp record and the handles; the bytes and allocations each kind of node keeps while it lives, by the line that asked | sizes anywhere, the heap on Linux with valgrind |

Traced figures are one iteration's: each case runs at a short and a long fixed count and the difference
is divided out, so set-up and tear-down cancel. `parallel` is only timed, its point being many cores.
Stages a machine cannot run are skipped and named in the report. The compile stage builds the probe with
`RUSTC_BOOTSTRAP=1` for rustc's `-Z time-passes` and `-Z macro-stats` on the stable toolchain; only the probe
is built so, and the timings are the fastest of the repeats, the probe against the same functions without
the copies. The layout stage builds lithia and its own probe so for `-Z print-type-sizes`, which needs no
lithia-bench: its `hold` program makes 128 and then 1 024 nodes of one kind (a source, a derived node run
once, one run again, an effect support holds, a host-node with two outputs, a sub-graph of three fields,
a keyed source and a derived node created in a run, a finished async source block, an effect that writes a source),
lets them settle and exits with them alive, and the difference in what DHAT finds still allocated, divided
by the 896 nodes between, is one node's heap. Handles are forgotten rather than listed, so the heap leaves
them out; their size is in the types.

| option | does |
|---|---|
| `--engine REF` | profiles REF's engine, checked out in a worktree, with this checkout's lithia-bench |
| `--against REF` | profiles REF as well, timing the two engines in turn, and writes `diff.html`: this engine against REF's |
| `--cases A,B` / `--quick` | picks cases; `--quick` takes `deep`, `broad`, `avoidable`, `create`, `store` and `cell-outputs` |
| `--cpus 1,2,8` | CPU counts for times and threads; by default 1 and every logical CPU |
| `--stages times,trace` | picks stages; by default all six |
| `--units N` | copies of each form in the compile probe (200) |
| `--repeats N` | repeats of each timing (3) |
| `--mimalloc` | builds the runner on mimalloc |
| `--own-bench` | builds each engine's runner from lithia-bench at that engine's commit rather than this checkout's, for an engine whose API the current bench crate no longer builds on (before 1.0.0-rc.4's names, such as 4242d12); the cases must be the same work in both |
| `--lock FILE` | holds FILE's lock around every build and run, so measurements on a shared machine take turns (or `LITHIA_PROFILE_LOCK`) |
| `--label NAME`, `--out DIR`, `--machine NAME` | name the result, where it goes and the machine it names |
| `--publish DIR` | copies the report, the summary and the charts into DIR |
| `--fresh` | measures everything again; otherwise traces DIR already holds for the same commit are kept |

A full run takes about an hour on a two-core machine, most of it under valgrind; `--quick` about a
quarter of that.

## Reading the report

- **Look here first** lists what stands out, unusual cases before common ones: a case whose time is not in
  its instructions (in the kernel, waiting, stalled), a phase whose locked instructions far exceed its
  instructions, the hottest function, and a site that makes most of a case's allocations.
- **Cases** has one row a case: times at each CPU count, and per iteration its instructions, instructions
  a nanosecond, locked instructions, L1 misses, allocations, kernel share and thread switches. On one
  core time follows instructions closely (lithia runs about eight instructions a nanosecond on a 2.7 GHz
  core); a case well below the others spends its time elsewhere.
- **Where the instructions go** is a heatmap of phases by cases: each phase's share of a case's
  instructions, darker for more, the mean over cases first. A row dark across many cases is a cost every
  workload pays; a single dark cell is one case's problem. Hover a cell for its count.
- **Hottest functions** ranks functions by mean share of instructions, inlined code included; hover a bar
  for the full name, its share of locked instructions and the case it weighs most in.
- **Locked instructions** and **L1 misses** are the same heatmap for atomics and locks, which cost far more
  than their count when cores share a line, and for simulated cache misses.
- **Compiling node!** ranks the forms by what checking one invocation costs, and splits it into expansion
  (the macro itself), type checking and borrow checking of what it wrote, beside the release build and
  the expansion's size. Expansion that is a small share points at the generated code, not the macro.
- **What a node is made of**, from the layout stage, gives each record's and handle's size, padding and
  largest fields, and what one node of each kind keeps on the heap, by the line that asked: the record,
  its stamp record, its sub-node box and what a run leaves behind, such as its entries.
- **Each case** opens to its own hottest functions and its allocation sites.
- **diff.html**, from `--against` or `diff`, shows each case's time as a ratio (≈ where the fastest-to-slowest
  ranges overlap, which is within noise) and instructions as a change, and a heatmap of where instructions
  moved: blue where the branch saves, red where it costs, and **Bytes**: each type's size and each kind of
  node's heap in both. `--against` times the two engines in turn, so a change in the machine's load falls
  on both; `diff` of two separate runs says that it cannot.

Phases are lithia's own steps: a function that a rule in `suite/config.py` names takes that phase, any
other shares its cost among its callers' phases by what each call cost, and code inlined from a file
such as `graph/propagation_window.rs` takes that file's phase. The rules name lithia's functions, so they follow the
engine: when the report says too much falls in no phase, update them, and `run.py report DIR` draws the
earlier results again with the new rules.

## In a research round

1. **Baseline.** On the round's hub, at its base:
   `run.py --label base --publish research/<round>/survey/profile/<machine>`. Its findings and heatmaps
   are where the round's hypotheses start.
2. **Experiments.** On an experiment's branch:
   `run.py --against <BASE> --publish research/<round>/<name>/profile/<machine>`. The diff is the result,
   judged by the round's protocol. While an experiment is under way, `--stages times` or `--stages trace`
   with `--against` answers whether it is faster, or does less, in minutes.
3. Raw traces stay under `target/profiling/`; only the report, summary and charts are committed.

## Files

| file | what |
|---|---|
| `run.py` | the command |
| `suite/config.py` | default cases and counts, and the phase and kind rules |
| `suite/build.py` | the engine's checkout, lithia-bench's runner built on it, the probe crates' manifests, the machine's lock |
| `suite/valgrind.py` | valgrind's runs, each recorded once, and the runner's command for them |
| `suite/times.py`, `suite/callgrind.py`, `suite/dhat.py`, `suite/threads.py`, `suite/compile.py`, `suite/layout.py` | the six stages |
| `suite/summary.py` | shares across cases, the hottest functions, the findings |
| `suite/report.py`, `suite/svg.py` | the report and its charts |
| `test_suite.py` | tests of the readers and charts, run by `check.py` |
