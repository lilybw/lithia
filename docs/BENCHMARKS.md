# Benchmarks

`cargo bench -p lithia-bench` prints one table of results; `LITHIA_BENCH=spawn,clock` runs only the named
rows, and `cargo bench -p lithia-bench --bench allocs` counts heap allocations. Every figure here comes
from a 2-core shared cloud machine in release mode, unless it names another machine. They show orders of
magnitude and relative costs: measure on your own machine before relying on them.

The graphs behind every row are built in `crates/bench/src/workloads`, the same code that the comparison
harness (`crates/compare`) and the profiling suite (`research/profiling`) run through lithia-bench's runner;
`benches/spec.rs`, `benches/allocs.rs` and `benches/scaling.rs` time them and print the tables.

## Scaling with threads

The spec rows run on one to four threads. `cargo bench -p lithia-bench --bench scaling` runs only when
asked for, and measures lithia's shared state as threads are added. It prints one column per thread
count: the powers of two up to the machine's hardware threads and that count itself, or the counts in
`LITHIA_BENCH_THREADS=1,8,64`. `LITHIA_BENCH` picks rows, as for the spec rows. `LITHIA_BENCH_PIN=dense`
pins worker `i` to logical CPU `i`, and `spread` pins to every other logical CPU first, which on most
machines is one per physical core first. `--features mimalloc` runs it on mimalloc instead of the system
allocator, which shows the allocator's share of a cost. Rows that time one operation per thread give its
median and, in brackets, the fastest and slowest thread; a wide range means threads waiting for each
other.

| Row | Shared state | A cell is | Reads well when |
| --- | --- | --- | --- |
| `last-handle` | the anchor count, no lock (spec §10.1) | per last-handle drop, one dropping body per thread | flat: no contention |
| `let-go` | freeing, the allocator | per creation / per hub drop (letting go and freeing), each thread creating 2 000 effects support holds, then all dropping their hubs at once | flat |
| `let-go-10`, `let-go-100` | freeing, the allocator | per hub drop, with 10 or 100 effects per hub | flat |
| `let-go-kept` | support's counts | per hub drop whose 2 000 effects also read an anchored source: none is let go of, so nothing is freed | flat |
| `let-go-turns` | freeing, the allocator | per hub drop of 2 000 effects, the hubs dropped one at a time, so drops never overlap | flat: one drop alone |
| `churn` | all of them | per cycle of a hub and 10 effects created, flushed and dropped, 200 per thread | flat |
| `create-source` | ids, the allocator | per creation / per free of plain source nodes, which link to nothing, 2 000 a thread | flat |
| `create-source-warm` | the same | the same, timing a second round on the heap the first round freed | flat |
| `create-source-small` | the same, in cache | the same in rounds of 100 nodes, about 125 KB, which stay in L2 | flat |
| `create-shared` | a hub's subscriber list | per effect created on one hub every thread shares | rising: one hub is one lock |
| `alloc` | the allocator, no lithia | per node of blocks of a plain source's allocation sizes, written as they are made: allocation / free, unread | flat |
| `alloc-touch` | the allocator and memory, no lithia | the same, reading every cache line of a block before freeing it, as freeing a node does | flat |
| `alloc-warm`, `alloc-small` | the same | `alloc-touch` as `create-source-warm` and `create-source-small` time it | flat |
| `counter` | one atomic, no lithia | per addition to one shared counter, as each creation adds to `NodeId`'s | rising: it is one cache line |
| `clock` | the version clock | per write, each thread writing a node of its own | flat |
| `readers` | value cells | per write rerunning a 10-node chain on 2 workers, while that many threads read it | flat |
| `fan-out` | runner tasks | per write to 1 000 children, on that many workers | falling: workers help |
| `fan-in` | scheduling locks | per write, 64 writer tasks into one join, on that many workers | flat or falling |
| `rebuild` | generations, drops | per rerun rebuilding 100 children, on that many workers | flat |

A row that rises with threads while `clock` stays flat points at the state it shares rather than at the
machine; the `alloc` rows and `counter` show what the allocator, the memory a node touches and one shared
counter cost alone. The `alloc` rows make, per node, one block of each size in
`lithia::__private::NODE_ALLOCATIONS`, the engine's own account of a plain source's allocations (its record
and its stamp record, each with its `Arc`'s counts: 1 048 and 88 bytes on 64-bit targets), so they follow
the engine, and a test of lithia-bench checks it against what a plain source allocates; the scaling
benchmark prints them in its header. Set against
`create-source` round for round, they tell what a node's bytes cost from what lithia's own work and shared
state cost. A cell's first round runs on the heap that the cells before it left, so for a heap untouched by
earlier cells run one row and thread count a process (`LITHIA_BENCH=alloc LITHIA_BENCH_THREADS=32`). Record
a run here with the machine's model and core count, as in the history below, where the `let-go` rows have
the names they had until rc.3: `sweeps`, `sweep-10`, `sweep-100`, `sweep-kept` and `sweep-turns`, and
`alloc` made one 896-byte box a node.

### Sweep locks, compared until rc.3

The sweep lock went with counted support in 1.0.0-rc.3 (spec §10.1), and with it `lock_bench.py`, which
ran these rows once per lock variant; the script is at `4242d12`, and the history below keeps its figures.

`python3 .github/scripts/bench_plot.py RESULTS.txt --out plot.html` charts the scaling benchmark's output,
or `lock_bench.py`'s in the history, saved to a file: a chart per row and measure against the thread
count, the median thread as a line and the fastest to the slowest as a band.

## Current figures

Measured on 1.0.0-rc.4 as it stood on 2026-12-20 (`rc4/verification/perf-baselines` at 7beba67, whose
engine is `research-and-development`'s at 7e236dd) against 1.0.0-rc.3's optimization round as merged
(4242d12), on the same 2-core machine as below (Intel Xeon at 2.30 GHz, Ubuntu 24.04, rustc 1.97.0),
which four other jobs were sharing. Each figure is the median of fifteen `cargo bench -p lithia-bench`
runs per build, alternated, each build going first in about half the rounds. Since the two runs of a round
ran back to back, the change is the median over the fifteen rounds of rc.4's figure over rc.3's in the same
round; under 10%, or with rc.4 slower in no more than about two rounds of three, it is "within noise".
`--bench allocs` gave the same counts in every run. Each build ran the bench crate of its own commit:
rc.4's does not build on rc.3, whose access module, option syntax and runtime entry had other names. Their
workloads are the same graphs and work in both, in each one's syntax.

| Benchmark | What it measures | Result | Change |
| --- | --- | --- | --- |
| Spawn overhead | A synchronous node run on the fast path, against 1 ns for a body inline | 0.66 µs per run | within noise |
| Protocol overhead | A node run in a 100-node diamond mesh | 0.70 µs per run | within noise |
| Framing | A write into a 1 000-wide fan-out | 0.82 ms per write | within noise |
| Batching | 100 writes, batched in a lithia task against one batch per write | 23 µs against 147 µs | within noise |
| Fan-in contention | 12 800 writes into a 64-parent join | 4.7 µs per write | within noise |
| Clock contention | Writes from 1, 2 and 4 parallel writers | 0.55, 0.35 and 0.41 µs per write | within noise |
| Writer sets in meshes | Runs for an 8-way binding mesh, against the bound n² = 64 | 15–43, median 21 (rc.3: 15–33, median 19), depending on scheduling | |
| Drop churn | 100 per-item effects recreated on each rerun | 402 µs per rerun | within noise |
| Rebuilding children | A rerun that creates 100 children and releases the last run's 100 | 305 µs per rerun | within noise |
| Keyed rows | 100 rows per list rerun: rebuilt, one changed, reversed, all changed; keyed, every row changed; keyed, one changed or reversed | 319–349 µs; 336 µs; 45–47 µs | within noise |
| Wide creation | 10 000 children created per run | 33 ms per rerun | within noise |
| Letting go of a hub | Dropping a hub's handle, which lets go of its 10 000 handleless watchers and frees them on that thread; freeing as many scoped watchers by their handles | 8.8 ms; 9.2 ms | within noise; +28% |
| Rerun rates | One node driven as fast as `flush` allows | about 724 000 runs/s | within noise |
| Discarded values | A run whose value `equals` keeps; an equal write; a `String` write | 1.2 µs; 53 ns; 183 ns | within noise; −10%; +20% |
| Handles | Clone and drop of a handle, against 13 ns for a bare `Arc`; a read of a `u64` | 25 ns; 11 ns | within noise |
| Creation | A bound effect; one held by support | 1.15 µs; 1.14 µs | within noise |
| Last-handle drops | The `helper(&x.accessor())` idiom on a supported node, one thread; two | 0.14 µs; 0.13 µs | −7%; −7% |
| Allocations | Per run on a chain; per child run on a fan-out; per outside write; per node created | 0.0; 0.0; 2.0; 9.0 | from 0.0; 0.0; 2.0; 8.0 |

- Creating and freeing nodes costs what it cost in rc.3, within noise, though every node now has a stamp
  record from its creation on (spec §7.6), one allocation more: a derived node makes 9 allocations where
  rc.3's made 8. The stamp record is 88 bytes with its `Arc`'s counts, and with the buffer a node keeps
  for its entries once it has run now 88 bytes where it was 512, a derived node that has run keeps 288
  bytes less than rc.3's (the layout stage below).
- Two rows moved beyond noise the other way: freeing 10 000 scoped watchers by their handles (+28%, slower
  in 13 rounds of 15) and a `String` write (+20%, slower in 14 of 15). An equal write (−10%) and a
  last-handle drop (−7%) got faster.
- Runs, writes and reads cost what they cost in rc.3.
- Rows near 1 µs or below spread by 10–20% between runs here, and the slower rows by up to 40%; rc.3's
  own figures in these runs differ from those measured on 2026-12-11 below by as much, so compare the
  change column, not the figures across the two tables.
- Before this round's changes to the engine landed (at 51f1dbc), the same comparison put creation, wide
  creation, rebuilding children, drop churn, rebuilt keyed lists and letting go of a hub 14–25% above
  rc.3, with a derived node at 10 allocations, a stamp record of 128 bytes and a sub-node box of 64 on
  every node.

### The node record's rounds and the performance pass (2026-12-25)

Five engines, each on the bench crate of its own commit, on the same 2-core machine: `526dc97`, the base of
the node-size round; `1d20236`, whose record's parameters are `node!`'s parts; `7387c22`, where sub-nodes are
parents, an emit is a write and the own value is an output; `e057c35`, after the simplification pass; and
`cfa3859`, after the performance pass. Times here spread by a fifth to a half between runs of one engine, so
the measure is instructions: each row of `cargo bench -p lithia-bench` run alone under callgrind
(`LITHIA_BENCH=spawn valgrind --tool=callgrind …/spec`), whose rounds are fixed. A row on one thread counts
the same within 0.01% from run to run; framing and clock contention, on two workers, within 1 to 3%; the
fast path's time budget moves spawn and protocol overhead by up to 1%. Fan-in contention is left out: its
join runs 2 900 to 12 300 times a run, as its threads interleave.

Instructions a row, in millions:

| Row | `526dc97` | `1d20236` | `7387c22` | `e057c35` | `cfa3859` | against `e057c35` | against `526dc97` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Spawn overhead | 95.4 | 104.7 | 109.5 | 131.9 | 114.6 | −13.1% | +20.1% |
| Protocol overhead | 107.9 | 121.3 | 130.5 | 152.6 | 136.2 | −10.7% | +26.3% |
| Framing and batching | 551.8 | 585.0 | 626.4 | 794.8 | 658.7 | −17.1% | +19.4% |
| Clock contention | 489.7 | 502.6 | 546.1 | 590.0 | 591.5 | +0.3% | +20.8% |
| Drop churn | 179.2 | 181.7 | 182.0 | 193.5 | 187.5 | −3.1% | +4.6% |
| Rebuilding children | 87.2 | 86.1 | 86.2 | 92.9 | 89.6 | −3.6% | +2.7% |
| Keyed rows | 400.3 | 410.0 | 406.3 | 429.8 | 415.7 | −3.3% | +3.8% |
| Creation and letting go | 541.0 | 541.7 | 538.0 | 575.3 | 556.2 | −3.3% | +2.8% |
| Wide creation | 1 052.0 | 1 063.2 | 1 061.6 | 1 124.0 | 1 097.2 | −2.4% | +4.3% |
| Last-handle drops | 315.3 | 351.6 | 352.5 | 352.5 | 352.5 | 0.0% | +11.8% |
| Handles | 394.6 | 490.6 | 490.6 | 490.6 | 490.6 | 0.0% | +24.3% |
| Discarded values | 45.9 | 48.6 | 54.8 | 57.8 | 56.9 | −1.5% | +24.0% |

Medians of nine `cargo bench -p lithia-bench` runs an engine, alternated; the last column is the narrowest
and the widest spread, slowest over fastest, of one engine's nine:

| What | `526dc97` | `1d20236` | `7387c22` | `e057c35` | `cfa3859` | spread |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| A synchronous run on the fast path | 560 ns | 618 ns | 619 ns | 692 ns | 621 ns | 26–47% |
| A node run in a 100-node diamond mesh | 618 ns | 647 ns | 724 ns | 788 ns | 720 ns | 11–35% |
| A write into a 1 000-wide fan-out | 628 µs | 652 µs | 636 µs | 662 µs | 691 µs | 19–30% |
| 100 writes batched in a lithia task | 17.4 µs | 17.7 µs | 19.9 µs | 20.5 µs | 19.6 µs | 12–31% |
| A write, one writer | 473 ns | 489 ns | 542 ns | 526 ns | 520 ns | 13–33% |
| 100 per-item effects recreated | 298 µs | 295 µs | 303 µs | 314 µs | 302 µs | 13–25% |
| 100 children rebuilt | 271 µs | 254 µs | 267 µs | 252 µs | 271 µs | 13–19% |
| A bound effect created | 1.14 µs | 1.02 µs | 1.01 µs | 1.03 µs | 1.01 µs | 45–66% |
| A hub's 10 000 watchers let go | 8.3 ms | 7.6 ms | 7.8 ms | 7.6 ms | 8.0 ms | 10–36% |
| A child of 10 000 created in one run | 2.62 µs | 2.46 µs | 2.50 µs | 2.55 µs | 2.56 µs | 10–31% |
| A last-handle drop, one thread | 145 ns | 145 ns | 150 ns | 150 ns | 148 ns | 7–36% |
| A handle's clone and drop | 24 ns | 26 ns | 26 ns | 26 ns | 26 ns | 8–33% |
| A read of a `u64` | 10 ns | 10 ns | 10 ns | 10 ns | 10 ns | 0–38% |
| A run whose value `equals` keeps | 1.30 µs | 1.33 µs | 1.36 µs | 1.22 µs | 1.42 µs | 9–46% |
| A `String` write | 163 ns | 169 ns | 176 ns | 160 ns | 173 ns | 10–44% |

One node driven as fast as `flush` allows reran 751 000, 670 000 and 688 000 times a second on `526dc97`,
`e057c35` and `cfa3859`. No time differs between two engines by more than either's own spread, so the times
say only that the instructions point the right way on the two rows that moved most.

| Measure | `526dc97` | `1d20236` | `7387c22` | `e057c35` | `cfa3859` |
| --- | ---: | ---: | ---: | ---: | ---: |
| Allocations a run on a chain; a child run on a fan-out | 0.0; 0.0 | 0.0; 0.0 | 0.0; 0.0 | 2.0; 2.0 | 0.0; 0.0 |
| Allocations a detached write with one child | 2.0 | 2.0 | 2.0 | 4.0 | 3.0 |
| Allocations a derived node created | 9.0 | 9.0 | 9.0 | 11.0 | 9.0 |
| `.text` of the `spec` bench, bytes | 2 186 510 | 1 883 422 | 1 882 526 | 1 887 678 | 1 891 726 |
| `.text` of the runner, `lithia-bench`, bytes | 2 076 903 | 2 061 239 | 2 090 999 | 2 094 823 | 2 105 607 |
| `lithia-core` alone built in release, seconds | 16.0 | 11.1 | 11.0 | 11.5 | 10.3 |

The heap one node keeps, in bytes, with its allocations, by the profiling suite's layout stage; `e057c35` and
`cfa3859` keep the same, to within two bytes of a keyed source's average:

| Kind | `526dc97` | `1d20236` | `cfa3859` |
| --- | ---: | ---: | ---: |
| A source | 1 128 (2) | 552 (2) | 544 (2) |
| A derived node, run once or again | 1 384 (7) | 1 120 (7) | 1 072 (6) |
| An effect held by support | 1 400 (8) | 1 136 (8) | 1 088 (7) |
| A host-node with two outputs | 1 664 (11) | 1 400 (11) | 1 360 (10) |
| A sub-graph of three fields | 4 872 (15) | 2 880 (15) | 2 768 (13) |
| A keyed source created in a run | 1 517 (5.1) | 1 023 (5.1) | 1 005 (5.1) |
| A derived node created in a run | 1 608 (8) | 1 344 (8) | 1 296 (7) |
| A finished async source block | 1 216 (3) | 904 (3) | 888 (3) |
| An effect that writes a source | 1 480 (9) | 1 216 (9) | 1 168 (8) |

`node!`'s compile time, in milliseconds an invocation, by the suite's compile stage (200 copies of each form,
the fastest of its repeats) with nothing else on the machine, `526dc97` then `cfa3859`:

| Form | to check | to build in release |
| --- | ---: | ---: |
| source | 0.98, 0.98 | 2.07, 1.52 |
| derived | 3.57, 2.84 | 12.99, 10.86 |
| derived-4 | 4.80, 4.30 | 28.06, 23.38 |
| options | 3.89, 3.11 | 15.02, 13.13 |
| async | 4.92, 4.33 | 21.50, 15.27 |
| keyed | 4.77, 3.76 | 20.80, 17.67 |
| outputs | 8.92, 7.74 | 30.08, 27.20 |
| fields | 7.27, 5.95 | 17.28, 17.79 |
| source-host | 6.00, 6.78 | 15.00, 17.68 |

The release build of a plain source, which measured 33% slower on `1d20236` in a run other work shared, is
not slower here: 1.52 ms against 2.07, and 1.90 for `526dc97` in a second run. That second run measured
`cfa3859` beside a job on the other core: 4.15 ms for the plain source, 22.4 for a derived node, and 15.9
for the source host-node the quiet run put at 17.7. Figures of this stage differ by some 15% between quiet
runs and twofold under load, so no form's build is known to be slower, and the 33% was the machine's.

- **What each round cost.** The record of `node!`'s parts (`526dc97` to `1d20236`) costs a node run 12.5% more
  instructions on the protocol row and 9.7% on spawn, a last-handle drop 11.5% and a handle's clone, drop and
  read 24.3%: the header reaches its tail through a vtable, and a handle its header. Function by function,
  the instructions went to the callers of those accessors, `start_run`, `release_children`, `frame`, `decide`
  and `open_entry`, and to the accessors themselves, about 25 calls a node run for the header where there
  were 12, 6 for the scheduling lock and 18 for the run state (`docs/known_bugs.md`). Sub-nodes as parents
  (`1d20236` to `7387c22`) cost 4.6% on spawn, 7.5% on protocol, 7.1% on framing, 8.7% on a write and 12.9% on
  discarded values, and nothing in allocations. The simplification pass (`7387c22` to `e057c35`) cost 20.4% on
  spawn, 17.0% on protocol and 26.9% on framing, and two allocations a run: a control for each run, a buffer
  for each step that released, and each step's record of ten lists made, drained through every list and
  dropped, twice a run.
- **What the performance pass took back** (`e057c35` to `cfa3859`): 13.1% of a spawned run's instructions,
  10.7% of the protocol row's and 17.1% of framing's, and both allocations a run. A step's releases are held
  inline (one allocation a run; 1.9% of the protocol row). A fast path's run makes its control in the
  allocation of the run before it, if `Arc::get_mut` finds nothing else referring to that one (the other
  allocation; 2 to 3%). A step's record is drained where it stands instead of moved into the drain (3%), and
  the steps of one poll share one record, lent drained to each, where each made and dropped its own (5 to
  8%). A detached write with one child still allocates once more than on `7387c22`: the control of the run
  it spawns, which a task of its own does not take from a run before it.
  By the profiling suite's own count (`run.py --engine fdaac72 --against e057c35 --stages trace --quick`), an
  iteration of `deep` costs 14.0% fewer instructions and of `broad` 14.3%, of `store` 5.7%, `create` 4.8%,
  `cell-outputs` 4.0% and `avoidable` 3.3%, and `deep` and `broad` 2.4% fewer locked instructions.
- **The one-step end stays.** Without `end_first_poll`, a spawned run costs 19.1% more instructions, the
  protocol row 17.2% and framing 22.5%, measured on the engine after the pass.
- **What was left against `526dc97`** on `cfa3859` is the record's indirect calls, the edges of sub-nodes, and what the
  simplification pass dropped that stays dropped because each wins less than 5% on every row, measured on
  `cfa3859`: a drain that returns at once when its step gathered nothing (3.3% on spawn, 4.3% on a write,
  2.7% on protocol) and an append of tokens into an empty list that takes the list as it is (1% on spawn,
  protocol and creation); and the code lock an item lands under, about 2% of the protocol row by its profile.
- **The suite's cases against `526dc97`** (`run.py --engine fdaac72 --against 526dc97 --own-bench --stages
  trace --quick`), instructions an iteration: `deep` +23.9%, `broad` +24.4%, `avoidable` +26.1%, `create`
  +0.5%, `store` +30.1%, `cell-outputs` +46.5%. The sub-node cases cost the most: a write of one field walks
  every edge of its store, and a host-node's run releases every edge of every output
  (`docs/to_be_profiled.md`).
- **The header as a field** (`cfa3859` to `66a01ef`, after the tables above were measured). A node reference
  now points at a record that begins with its header, so the header's fields are read in place, and the
  scheduler record is a plain struct in the header, its run state a box made with a node that has a body.
  Instructions a row, in millions, and an iteration of the suite's cases:

  | Row | `526dc97` | `cfa3859` | `66a01ef` | against `cfa3859` | against `526dc97` | against `7387c22` |
  | --- | ---: | ---: | ---: | ---: | ---: | ---: |
  | Spawn overhead | 95.4 | 114.6 | 108.0 | −5.7% | +13.2% | −1.4% |
  | Protocol overhead | 107.9 | 136.2 | 123.7 | −9.2% | +14.7% | −5.2% |
  | Framing and batching | 551.8 | 658.7 | 627.5 | −4.7% | +13.7% | +0.2% |
  | Clock contention | 489.7 | 591.5 | 580.7 | −1.8% | +18.6% | +6.3% |
  | Drop churn | 179.2 | 187.5 | 182.2 | −2.8% | +1.7% | +0.1% |
  | Rebuilding children | 87.2 | 89.6 | 88.0 | −1.7% | +1.0% | +2.1% |
  | Keyed rows | 400.3 | 415.7 | 405.3 | −2.5% | +1.3% | −0.2% |
  | Creation and letting go | 541.0 | 556.2 | 549.6 | −1.2% | +1.6% | +2.2% |
  | Wide creation | 1 052.0 | 1 097.2 | 1 061.7 | −3.2% | +0.9% | 0.0% |
  | Last-handle drops | 315.3 | 352.5 | 335.1 | −4.9% | +6.3% | −4.9% |
  | Handles | 394.6 | 490.6 | 472.6 | −3.7% | +19.8% | −3.7% |
  | Discarded values | 45.9 | 56.9 | 55.7 | −2.1% | +21.3% | +1.6% |

  | Case | `cfa3859` | `66a01ef` | |
  | --- | ---: | ---: | ---: |
  | `deep` | 489 274 | 454 242 | −7.2% |
  | `broad` | 4 874 210 | 4 516 565 | −7.3% |
  | `avoidable` | 11 192 | 10 751 | −3.9% |
  | `store` | 45 184 | 44 679 | −1.1% |
  | `store-all` | 654 746 | 607 330 | −7.2% |
  | `store-split` | 36 670 | 36 246 | −1.2% |
  | `store-outputs` | 41 697 | 41 385 | −0.7% |
  | `cell` | 77 151 | 69 838 | −9.5% |
  | `cell-outputs` | 98 151 | 90 334 | −8.0% |
  | `create` | 16 200 531 | 16 084 508 | −0.7% |

  The header first took 4.0% off the protocol row, 3.8% off a last-handle drop and 3.7% off handles, whose
  read now tests the phase inline; the lock in the header took a further 6.9% off protocol and 4.5% off spawn.
  It costs one allocation a node with a body, 10 a derived node where there were 9, and 8 bytes a record, the
  run state's pointer: a plain source is 552 bytes. Creation costs no more instructions for it. `.text` grew
  to 1 931 294 bytes for the `spec` bench (2.1%) and 2 121 687 for the runner (0.8%). `lithia-core` builds in
  the same time: 9.8, 9.9 and 10.7 s against 9.6, 9.9 and 10.0 s for `cfa3859`, built in turn. The framing
  row, on two workers, counted 627.5 and 656.4 million in two builds of the same engine, so its 4.7% is
  not established. Waking streams through a clone of their sender (`57244f3`) moved no row. The last column is what the simplification pass and
  the performance pass changed together, against `7387c22`, the engine before both: a node run costs 5.2%
  fewer instructions on the protocol row and 1.4% fewer spawned, handles and last-handle drops 3.7% and 4.9%
  fewer, a write 6.3% more, creation 2.2% more, and the rest within 2%; a detached write makes 3
  allocations where it made 2 and a derived node 10 where it made 9.
  What is left of the record's cost is a handle's read of its value and the header's
  reads of its parts, inputs, outputs and write targets, which still go through the vtable.
- **The record flat, and inlining hints** (`57244f3` to `63ca5fa`, `research/node-size/experiments/flat-record.md`).
  What every node shares and its value are read in place from a flat record, and 41 functions on a run's path are
  marked for inlining. Instructions a row, in millions: spawn 108.0 to 99.7 (−7.6%), protocol 121.7 to 114.7 (−5.8%),
  framing 627.8 to 582.4 (−7.2%), handles 472.6 to 412.6 (−12.7%), creation 548.5 to 531.8 (−3.1%), discarded values
  55.6 to 52.9 (−4.9%), and the clock row (−0.8%) and last-handle drops (−0.7%) as they were. The runs' share is the
  hints', which the engine before the round would gain as well; the handles' is mostly the record's. A node keeps 16 bytes
  more, a plain source 568, with the same allocations. `.text` is 2.1% smaller for the `spec` bench and 6.2% for the
  runner. A write costs 18% more than on `526dc97`: the step's record of ten lists, and the list of sub-nodes it changed.
- **The final engine's heap and times** (`57244f3`, whose code `a1ba38f` has). The heap one node keeps, in
  bytes, with its allocations, by the suite's layout stage (`run.py --engine 57244f3 --against 526dc97
  --own-bench --stages layout`); the earlier table's last column is `cfa3859`'s:

  | Kind | `526dc97` | `57244f3` |
  | --- | ---: | ---: |
  | A source | 1 128 (2) | 552 (2) |
  | A derived node, run once or again | 1 384 (7) | 1 080 (7) |
  | An effect held by support | 1 400 (8) | 1 096 (8) |
  | A host-node with two outputs | 1 664 (11) | 1 368 (11) |
  | A sub-graph of three fields | 4 872 (15) | 2 800 (14) |
  | A keyed source created in a run | 1 517 (5.1) | 1 013 (5.1) |
  | A derived node created in a run | 1 608 (8) | 1 304 (8) |
  | A finished async source block | 1 216 (3) | 896 (4) |
  | An effect that writes a source | 1 480 (9) | 1 176 (9) |

  Each node keeps 8 bytes more than on `cfa3859` (the sub-graph, of four, 32), and one with a body one
  allocation more, its run state.

  Medians of 18 `cargo bench -p lithia-bench` runs an engine, `526dc97`, `7387c22` and `57244f3` in turn,
  while nothing else ran; the spread is slowest over fastest of one engine's 18, narrowest and widest of the
  three. The timed table above is the earlier session's, whose engines were not alternated with these runs.

  | What | `526dc97` | `7387c22` | `57244f3` | spread |
  | --- | ---: | ---: | ---: | ---: |
  | A synchronous run on the fast path | 597 ns | 667 ns | 636 ns | 66–93% |
  | A node run in a 100-node diamond mesh | 630 ns | 746 ns | 706 ns | 37–49% |
  | A write into a 1 000-wide fan-out | 674 µs | 652 µs | 687 µs | 32–47% |
  | 100 writes batched in a lithia task | 17.9 µs | 20.5 µs | 19.8 µs | 74–99% |
  | A write, one writer | 508 ns | 548 ns | 540 ns | 74–83% |
  | 100 per-item effects recreated | 329 µs | 340 µs | 332 µs | 30–51% |
  | 100 children rebuilt | 291 µs | 290 µs | 285 µs | 23–37% |
  | A bound effect created | 1.25 µs | 1.18 µs | 1.17 µs | 73–96% |
  | A hub's 10 000 watchers let go | 7.9 ms | 8.1 ms | 7.9 ms | 68–101% |
  | A child of 10 000 created in one run | 2.75 µs | 2.75 µs | 2.63 µs | 28–57% |
  | A last-handle drop, one thread | 152 ns | 160 ns | 152 ns | 52–65% |
  | A handle's clone and drop | 26 ns | 27 ns | 26 ns | 45–76% |
  | A read of a `u64` | 10 ns | 11 ns | 11 ns | 38–67% |
  | A run whose value `equals` keeps | 1.32 µs | 1.44 µs | 1.52 µs | 37–151% |
  | A `String` write | 166 ns | 182 ns | 180 ns | 32–88% |

  No row differs between two engines by more than either's spread, which was wider in this hour than in the
  earlier session. The medians point the way the instructions do: a node run 12% slower than on `526dc97`
  and 5% faster than on `7387c22`, a spawned run 7% slower and 5% faster.
  `node!`'s compile time by the suite's compile stage in the same hour, milliseconds a unit to check and to
  build in release, `526dc97` then `57244f3`: source 1.56, 2.17 and 2.49, 2.38; derived 3.04, 2.91 and
  13.20, 12.85; derived-4 4.29, 5.51 and 28.06, 26.92; options 4.12, 4.79 and 17.24, 17.08; async 5.54, 5.15
  and 21.94, 21.47; keyed 9.67, 9.33 and 43.48, 43.84; outputs 9.80, 10.46 and 33.05, 32.04; fields 15.17,
  14.77 and 34.20, 34.16; source-host 7.89, 6.73 and 17.68, 18.62. One run of each: release builds differ by
  5% at most, inside what this stage moves between runs, so no form is known to build slower or faster.
- Many-core scaling was not measured: the machine has two cores. The allocation a run no longer makes is
  one every thread made at once; nothing else here adds or removes a lock or a shared write.

### The profiling suite, rc.4 against rc.3 (2026-12-20)

The same two engines under `research/profiling` on the same machine, each on its own bench crate:
`run.py --against 4242d12 --own-bench --stages times,layout --cpus 1,2 --repeats 3` for every case, and
`--stages trace` for nine of them. Callgrind's counts of one iteration do not depend on the machine's
load, so they are the measure of what rc.4 adds here; the times of every case, three runs of each engine
in turn, overlapped from fastest to slowest at both CPU counts, so none moved beyond this machine's noise.

| Case | Instructions an iteration, rc.3 → rc.4 | Change | Allocations an iteration, rc.3 → rc.4 |
| --- | ---: | ---: | ---: |
| `deep` | 358 386 → 397 459 | +10.9% | 1 → 1 |
| `broad` | 3 552 012 → 3 965 005 | +11.6% | 14 → 22 |
| `avoidable` | 8 273 → 8 798 | +6.3% | 1 → 1 |
| `store` | 32 112 → 33 730 | +5.0% | 4 → 4 |
| `cell-outputs` | 66 535 → 67 739 | +1.8% | 6 → 6 |
| `create` | 14 482 722 → 15 759 113 | +8.8% | 14 024 → 13 026 |
| `create-writer` | 14 495 075 → 15 761 505 | +8.7% | 14 024 → 13 026 |
| `hub-drop` | 140 439 278 → 152 589 833 | +8.7% | 130 074 → 120 075 |
| `mesh-create` | 6 199 431 → 6 450 845 | +4.1% | 5 458 → 5 428 |

The layout stage's view of one node, rc.3 → rc.4:

| Kind of node | Heap it keeps | Allocations |
| --- | ---: | ---: |
| A source node | 1 048 → 1 136 bytes | 1 → 2 |
| A derived node, run once | 1 680 → 1 392 bytes | 5 → 7 |
| An effect support holds | 1 696 → 1 408 bytes | 6 → 8 |
| A host-node with two outputs | 2 088 → 1 672 bytes | 11 → 11 |
| A sub-graph of three fields | 4 880 → 4 904 bytes | 9 → 15 |

- A run along a graph takes 5–12% more instructions (`deep`, `broad`, `avoidable`, `store`), and
  creating and freeing nodes 9% more (`create`, `create-writer`, `hub-drop`), though the times moved by
  less than this machine's noise. At 51f1dbc, before this round's changes to the engine, runs took 1–5%
  more than rc.3's and creating and freeing 10% more. The functions that gained most are the one end of
  a run, `lifecycle::end_unsuperseded` (+2.2% of a case's instructions on average, where the
  `end_first_poll` it replaced lost 1.4%), and the reads and writes of stamps (`SubNodes::stamp_for`,
  `Slots::newest`, `Slots::set`), against rc.3's `Ports::stamp_for` (−1.7%).
- Each node has its stamp record from its creation on, 88 bytes with its `Arc`'s counts, where rc.3 made
  one only for a node with sub-nodes. A derived node also keeps a sub-node box for what it reads of its
  parent, 48 bytes. The buffer a node keeps for its entries once it has run is 88 bytes, where it was 512
  in rc.3, so a node that has run keeps less than in rc.3, and a creation allocates fewer bytes: `create`
  1.80 MB an iteration against 2.31 MB. The record itself is unchanged at 1 048 bytes with its `Arc`'s
  counts, 24 over 1 KiB.
- A write into the 1 000-wide fan-out of `broad` makes 22 allocations where rc.3 made 14, 97.6 KB against
  80.9 KB, and `parallel` (12 against 8) and `store-projections` (44 against 41) make more too. DHAT
  places `broad`'s in `Subscribers::reading`, which gathers the children a write reaches into a list
  that grows by doubling: nine allocations of 32.7 KB in all a write, where rc.3 sized the list of a
  node without sub-nodes once, one allocation of 16 KB. Every node takes that path now, having stamps.
  The allocation benchmark's 0.0 per child run hides it, being 0.008 more a child.

### Many cores: 1.0.0-rc.3 on a 16-core desktop (2026-12-12)

On a Ryzen 9 7950X3D (16 cores, 32 threads on two dies, Windows 11), at 9240583, with
`LITHIA_BENCH=last-handle,create-source,clock cargo bench -p lithia-bench --bench scaling`, once with the
system allocator and once with `--features mimalloc`. Columns are threads at once; `create-source` gives
creation / free per node, each the median thread's, with the fastest and slowest thread in brackets.

System allocator:

| Row | 1 | 2 | 4 | 8 | 16 | 32 |
|---|---|---|---|---|---|---|
| `last-handle`, per drop | 71 ns | 74 ns | 75 ns | 73 ns | 102 ns | 147 ns |
| `create-source`, create / free | 467 / 318 ns | 394 / 283 ns | 496 / 376 ns | 937 / 745 ns | 2.00 / 2.20 µs | 3.29 (0.52–4.01) / 3.60 (1.37–4.65) µs |
| `clock`, per write | 272 ns | 274 ns | 294 ns | 295 ns | 509 ns | 687 ns |

mimalloc:

| Row | 1 | 2 | 4 | 8 | 16 | 32 |
|---|---|---|---|---|---|---|
| `last-handle`, per drop | 59 ns | 57 ns | 58 ns | 59 ns | 67 ns | 100 ns |
| `create-source`, create / free | 448 / 162 ns | 497 / 164 ns | 696 / 187 ns | 1.05 µs / 194 ns | 1.80 µs / 484 ns | 4.48 (0.44–4.95) µs / 883 ns |
| `clock`, per write | 258 ns | 243 ns | 292 ns | 270 ns | 512 ns | 721 ns |

- A write to a node of each thread's own shares the version clock: it costs 250–295 ns on one to eight
  threads, about twice that on 16 and 2.5 times on 32, where the writers span both dies.
- A last-handle drop on a supported node takes no lock (spec §10.1): 71–75 ns on one to eight threads
  and 147 ns on each of 32 with the system allocator, 57–59 and 100 ns with mimalloc. The row has timed
  lithia-bench's own workload since 2026-12-05, so the 20–26 ns of the 2026-11-28 runs below measured
  another workload and do not compare.
- The allocator shows in freeing: at 32 threads a free takes 3.6 µs with the system allocator and
  0.9 µs with mimalloc. Creating does not follow it: 3.3 µs with the system allocator and 4.5 µs with
  mimalloc at 32 threads, against about 0.45 µs on one, with the fastest thread under 0.6 µs. Threads
  wait for each other as they create, whatever the allocator. What they wait for may be a shared count
  or the memory each node touches: 32 threads creating 2 000 nodes each write about 67 MB of fresh memory
  a round, at rc.3's 1 048 bytes a plain source. The rows of the next section tell the two apart; they
  have not been run on this machine yet.

### Memory against shared state in creating a node, on 2 cores (2026-12-20)

On the 2-core machine of the figures above, at 7beba67, the rows that set a plain source node's creation and
free beside its two allocations, 1 048 and 88 bytes, made without lithia: each cell is the median of seven
processes, one row and thread count each, so that each process's first round meets a fresh heap, with the
middle five of the seven in brackets. Per node, create / free; two threads are on the machine's two cores,
which other work shared.

| Row | 1 thread, system | 2 threads, system | 1 thread, mimalloc | 2 threads, mimalloc |
| --- | ---: | ---: | ---: | ---: |
| `create-source`, a fresh heap | 762 (740–865) / 399 ns | 775 (735–817) / 366 ns | 929 (626–994) / 381 ns | 810 (709–923) / 356 ns |
| `create-source-warm`, the second round | 381 (361–480) / 336 ns | 465 (452–508) / 390 ns | 363 (311–427) / 331 ns | 398 (364–447) / 388 ns |
| `create-source-small`, 100 a round, in L2 | 329 (319–355) / 350 ns | 331 (328–397) / 371 ns | 264 (244–277) / 327 ns | 310 (279–340) / 377 ns |
| `alloc`, the two blocks, written, freed unread | 518 (506–547) / 69 ns | 550 (523–639) / 58 ns | 217 (196–284) / 29 ns | 268 (224–358) / 37 ns |
| `alloc-touch`, every line read before the free | 534 (485–578) / 92 ns | 552 (483–646) / 107 ns | 220 (198–259) / 87 ns | 230 (224–245) / 89 ns |
| `alloc-warm` | 136 (134–157) / 88 ns | 352 (237–436) / 178 ns | 132 (128–157) / 102 ns | 164 (134–253) / 128 ns |
| `alloc-small` | 79 (76–83) / 39 ns | 150 (144–164) / 56 ns | 58 (53–63) / 18 ns | 70 (60–90) / 20 ns |

- With the system allocator, creating a plain source on a fresh heap costs twice what it costs on a heap
  that a round of as many nodes has just freed, 762 against 381 ns, and its two blocks made and written
  without lithia take the same step, 518 against 136 ns: 381 and 382 ns. Half of a creation on a fresh
  heap is the first touch of the node's 1 136 bytes, which the allocator takes from the kernel, not
  lithia's work. A run of the same rows at 51f1dbc, before this round's changes to the engine, when a
  plain source made three allocations of 1 240 bytes, gave 358 and 325 ns.
- With mimalloc the two steps disagree, 566 ns for a creation and 85 for its blocks, and gave 223 and
  309 ns in the run at 51f1dbc: this machine does not settle what a fresh heap costs under mimalloc.
- What remains in cache is lithia's: 329 ns a creation against 79 ns for its blocks with the system
  allocator, 264 against 58 ns with mimalloc, so about 200–250 ns of lithia's own work a plain source.
- Freeing is mostly lithia's own work: 330–400 ns a node against 18–102 ns for its blocks. Reading every
  line of the blocks before freeing them adds 23 ns with the system allocator and 58 ns with mimalloc.
- In rounds that stay in L2, which touch no fresh memory, a creation on each of two threads costs what it
  costs on one with the system allocator (331 against 329 ns), and 46 ns more with mimalloc, where the
  blocks alone cost 71 and 12 ns more. At 51f1dbc the same rows rose by 133 and 183 ns for a creation
  against 102 and 39 for the blocks. Two cores that other work shares do not settle whether creations
  share state. On many cores, a `create-source-small` that rises with threads as `create-source` does
  points at state that creations share, and one that stays flat while `create-source` and `alloc-touch`
  rise points at the memory a node touches.

## History

### 1.0.0-rc.3 against 1.0.0-rc.2 (2026-12-11)

Measured on 1.0.0-rc.3 (`research-and-development` at 85743e5) against 1.0.0-rc.2 (`origin/nightly`,
e7a0f1c), each build in its own checkout and target directory, on 2026-12-11; the last column gives rc.3's
change. The machine has two shared cores (Intel Xeon at 2.30 GHz, Ubuntu 24.04, rustc 1.97.0). Its
run-to-run noise was wider than in earlier measurements, ±10–20% on most rows, so each figure is the
median of fifteen `cargo bench -p lithia-bench` runs per build instead of three, alternated between the
builds, each going first in about half the rounds; a change under 10% is "within noise". `--bench allocs`
gave the same counts in every run. Both builds ran rc.2's `crates/bench`: rc.3's does not build on rc.2,
since its workloads use nodes of fields, which rc.2 lacks, and lithion's access module as rc.3 names it
(spec §7.6). rc.3's own bench crate, run five times beside it on rc.3, prints the same rows and allocation
counts, and times within the spread of these runs.

| Benchmark | What it measures | Result | Change |
| --- | --- | --- | --- |
| Spawn overhead | A synchronous node run on the fast path, against 1 ns for a body inline | 0.53 µs per run | −28% |
| Protocol overhead | A node run in a 100-node diamond mesh | 0.57 µs per run | −31% |
| Framing | A write into a 1 000-wide fan-out | 0.70 ms per write | −34% |
| Batching | 100 writes, batched in a lithia task against one batch per write | 17 µs against 133 µs | within noise |
| Fan-in contention | 12 800 writes into a 64-parent join | 3.57 µs per write | −21% |
| Clock contention | Writes from 1, 2 and 4 parallel writers | 0.50, 0.32 and 0.33 µs per write | within noise; −16%; −15% |
| Writer sets in meshes | Runs for an 8-way binding mesh, against the bound n² = 64 | 16–49 runs, median 24 (rc.2: 15–35, median 15), depending on scheduling | |
| Drop churn | 100 per-item effects recreated on each rerun | 322 µs per rerun | −36% |
| Rebuilding children | A rerun that creates 100 children and releases the last run's 100 | 269 µs per rerun | −35% |
| Keyed rows | 100 rows per list rerun: rebuilt, one changed, reversed, all changed; keyed, every row changed; keyed, one changed or reversed | 291–332 µs; 297 µs; 43–44 µs | −30 to −35%; −49%; −55% and −51% |
| Wide creation | 10 000 children created per run | 28 ms per rerun | −24% |
| Letting go of a hub | Dropping a hub's handle, which lets go of its 10 000 handleless watchers and frees them on that thread; freeing as many scoped watchers by their handles | 6.9 ms; 6.1 ms | −82%; −82% |
| Rerun rates | One node driven as fast as `flush` allows | about 823 000 runs/s | +28% (rc.2: 642 000) |
| Discarded values | A run whose value `equals` keeps; an equal write; a `String` write | 1.4 µs; 55 ns; 128 ns | within noise; within noise; +10% |
| Handles | Clone and drop of a handle, against 13 ns for a bare `Arc`; a read of a `u64` | 23 ns; 10 ns | within noise; −47% |
| Creation | A bound effect; one held by support | 1.15 µs; 1.13 µs | within noise |
| Last-handle drops | The `helper(&x.accessor())` idiom on a supported node, one thread; two | 0.15 µs; 0.15 µs | −73%; −67% |
| Allocations | Per run on a chain; per child run on a fan-out; per outside write; per node created | 0.0; 0.0; 2.0; 8.0 | from 0.1; 0.1; 7.0; 9.2 |

- Every row that moved beyond noise moved in rc.3's favour, except the mesh's run count below and a
  `String` write: +10% here, and +4% in twelve more alternated runs of that row and three others, at the
  edge of noise.
- Letting go of a hub is not a sweep. When the hub's last handle drops, counted support (spec §10.1)
  lets go of each watcher as its count of supported parents falls to zero, with no trial, since no watcher
  writes; the freed watchers drop on that thread (§10.3), where rc.2 handed them to its drop threads.
  rc.3's figure includes freeing them, and is still a fifth of rc.2's. It also spreads far less: 6.2–11 ms
  over the fifteen runs, against rc.2's 15–54 ms.
- A list rerun with no row changed, an equal write of the list that `equals` discards, takes about 0.6 µs
  instead of 7 µs: the discarded list drops on the writing thread, where rc.2 handed it to a drop thread.
- A read of a `u64` takes half as long: a primitive value of up to eight bytes is read from one atomic
  word, without a lock (spec §11). The anchoring count still adds about 10 ns to a handle's clone and
  drop, and a last-handle drop on a supported node costs a third of rc.2's, its rise visiting that node
  alone (§10.1).
- The mesh's run count depends on scheduling: rc.3 gave 16–49 runs, median 24, against rc.2's 15–35,
  median 15, in these runs. rc.3 reruns the mesh more often, as rc.2 did against rc.1; it stays below
  n² = 64.
- Rows near 1 µs or below, such as creation, one writer's clock contention and discarded values, spread
  by 10–20% between runs; no change under 10% is claimed for them.
- 100 writes batched in one lithia task cost under a seventh of what 100 separate batches cost.
- Clock contention stays mild at this scale: two and four parallel writers cost no more per write than
  one.
- Keys pay off when few rows change: with one row changed, a keyed rerun costs 44 µs against 332 µs to
  rebuild the rows. When every row changes, refreshing in place costs about as much as rebuilding
  (297 against 291 µs), where rc.2's cost about a quarter more.
- Not in this table: letting go of a feedback mesh costs more than with sweeps. On lithia-bench's
  `mesh-create` case, the merged engine of the rc.3 optimization round (4242d12) takes 49.7% more
  instructions than the round's base, which let go by sweeps (6.20 against 4.14 million), and 1.49 times
  as long on one CPU, since each node let go of runs a trial of its own
  ([`baseline-adopted`](../research/rc3-optimizations/experiments/baseline-adopted.md)). It is being looked
  at for rc.4.

### 1.0.0-rc.2 against 1.0.0-rc.1 (2026-12-01)

Measured on 1.0.0-rc.2 (`verify/rc2` at 7d9be9a) against 1.0.0-rc.1 (`origin/nightly`,
bae97ab), in separate worktrees, as medians of three `cargo bench -p lithia-bench` runs alternated between
the builds (2026-12-01); the last column gives rc.2's change. The machine has two shared cores, so
run-to-run noise is about ±5%: a change under that, or between ranges that overlap, is "within noise".
`--bench allocs` ran once per build, and its counts are deterministic. `crates/bench` is the same in both
builds.

| Benchmark | What it measures | Result | Change |
| --- | --- | --- | --- |
| Spawn overhead | A synchronous node run on the fast path, against 1 ns for a body inline | 0.58 µs per run | −46% |
| Protocol overhead | A node run in a 100-node diamond mesh | 0.62 µs per run | −40% |
| Framing | A write into a 1 000-wide fan-out | 0.68 ms per write | −40% |
| Batching | 100 writes, batched in a lithia task against one batch per write | 14 µs against 99 µs | −51%; −9% |
| Fan-in contention | 12 800 writes into a 64-parent join | 2.95 µs per write | −14% |
| Clock contention | Writes from 1, 2 and 4 parallel writers | 0.49, 0.27 and 0.29 µs per write | within noise; −23%; −17% |
| Writer sets in meshes | Runs for an 8-way binding mesh, against the bound n² = 64 | 23–25 runs (rc.1: 15–19), depending on scheduling | |
| Drop churn | 100 per-item effects recreated on each rerun | 348 µs per rerun | −19% |
| Rebuilding children | A rerun that creates 100 children and releases the last run's 100 | 282 µs per rerun | −11% |
| Keyed rows | 100 rows per list rerun: rebuilt, one changed, reversed, all changed; keyed, every row changed; keyed, one changed or reversed | 331–345 µs; 421 µs; 69–72 µs | −12 to −19% (one changed: within noise); within noise; −12% and within noise |
| Wide creation | 10 000 children created per run | 30 ms per rerun | within noise |
| Sweep over a hub | Letting go of and freeing 10 000 handleless watchers | 25 ms (15–55 ms over three runs) | within noise |
| Rerun rates | One node driven as fast as `flush` allows | about 777 000 runs/s | ×5.5 (rc.1: 140 000) |
| Discarded values | A run whose value `equals` keeps; an equal write; a `String` write | 1.2 µs; 56 ns; 110 ns | −82%; within noise; −11% |
| Handles | Clone and drop of a handle, against 11 ns for a bare `Arc`; a read | 21 ns; 19 ns | within noise |
| Creation | A bound effect; one held by support | 0.92 µs; 0.95 µs | within noise |
| Last-handle drops | The `helper(&x.accessor())` idiom on a supported node, one thread; two | 0.42 µs; 0.42 µs | within noise; −66% |
| Allocations | Per run on a chain; per child run on a fan-out; per outside write; per node created | 0.1; 0.1; 7.0; 9.2 | from 3.2; 2.5; 11.0; 10.6 |

- Every row that moved beyond noise moved in rc.2's favour, except the mesh's run count below.
- The mesh's run count depends on scheduling: rc.2 gave 23, 24 and 25 runs against rc.1's 15, 17 and 19 in
  these runs, where this row's earlier figures spread from 15 to 24. rc.2 may rerun the mesh a little
  more; it stays far below n² = 64.
- The hub sweep and the scoped-watcher sweep spread several times over between runs (15–55 ms for the hub
  in rc.2), and rows near 5 µs, such as unchanged keyed rows, are mostly noise; no change is claimed for
  them.
- 100 writes batched in one lithia task cost about a seventh of what 100 separate batches cost.
- Clock contention stays mild at this scale: two and four parallel writers cost no more per write than
  one.
- The anchoring count adds about 10 ns to a handle's clone and drop, and a last-handle drop stays within
  its 1 µs budget. Concurrent drops contend on the one sweep lock, which two cores cannot measure.
- Keys pay off when few rows change: with one row changed, a keyed rerun costs about a fifth of rebuilding
  the rows (72 against 345 µs). When every row changes, refreshing in place costs about a quarter more
  than rebuilding (421 against 331 µs).
- The reader-thread row (a chain run after 64 threads have read each node) was not run again.

#### Cores, rc.1 against rc.2 (16-core desktop)

On a Ryzen 9 7950X3D (16 cores, 32 threads, Windows 11) with the system allocator, rc.2's research build
(`research/scheduling/rc2`, d5f4709) against rc.1 over 1 to 32 CPUs, as three interleaved repeats of
the round's `run_all.py --only baseline,rc2` (in the history at 4ae34a2). The charts and their table are
in [`research/scheduling/comparisons/minas-tirith`](../research/scheduling/comparisons/minas-tirith/README.md).

- Every synchronous case is faster at every core count, and rc.2's times no longer grow with cores: deep
  2.2–2.7 times as fast, diamonds 2–4, tree 2.8–5.7, avoidable 18–33, broad 1.5–1.9; creating nodes 4–12%
  faster.
- Fan-outs of heavy nodes are slower at 4 to 16 CPUs: 30–300 nodes of 20 000 rounds by 4–17%, 64 nodes of
  10 000–20 000 rounds by 3–18%, and the `parallel` case by 15% at 8 CPUs, just beyond noise. The writer
  runs a step's runs itself until it has measured one as heavy or spent its slice.
- A run on N CPUs is pinned to the first N logical processors. Windows numbers a core's two threads next
  to each other, so 2 CPUs are most likely one core's two threads.

### Fewer changes to the runtime handle's count, on the 7950X3D (2026-11-28)

`create-source` with mimalloc, `parking_lot`, on fdd1460 against 11491b9 (median thread, create / free):

| Threads | 11491b9 | fdd1460 |
| ---: | ---: | ---: |
| 1 | 324 / 142 ns | 267 / 144 ns |
| 8 | 910 / 825 ns | 594 / 246 ns |
| 16 | 1.73 / 1.39 µs | 1.66 / 0.33 µs |
| 32 | 2.79 / 1.94 µs | 2.64 / 0.63 µs |

A free on many threads is three to four times as fast: a plain source of numbers no longer holds the
runtime's handle, and no freed node copies it. Creation at 32 threads hardly moves. What it still
shares is `NodeId`'s counter, 388 ns at 32 threads, and the allocator, about 360 ns per allocation.

### Shared counts out of the sweep's loop, on the 7950X3D (2026-11-28)

`lock_bench.py --stats` on 11491b9 against 7113ec8, system allocator; ranges over the five locks:

| Row | 7113ec8 | 11491b9 |
| --- | ---: | ---: |
| `sweeps`, lock held per drop, 1 thread | 0.29–0.40 ms | 0.27–0.32 ms |
| `sweeps`, lock held per drop, 32 threads | 1.3–2.0 ms | 1.4–2.0 ms |
| `sweeps`, waited per drop, 32 threads | 18–27 ms | 17–27 ms |
| `sweep-kept`, per drop, 32 threads | 15–20 ms | 15–19 ms |
| `sweep-turns`, lock held, 1 and 32 threads | 0.27–0.35, 0.85–0.93 ms | 0.27–0.31, 0.89–0.91 ms |

- Within noise: the shared counts were not what lengthens a hold on many threads.
- `sweep-turns` shows what does. Its sweeps never overlap (they wait 20–50 ns), yet a hold is three
  times as long with 32 graphs alive as with one: the same 2 000 nodes, read from memory instead of
  cache. Overlapping sweeps (`sweeps`) add about half again.
- What remains at 32 threads is the lock's serial work: 32 holds of about 1.5 ms each, which the
  median drop waits half of.

### Marks on the 7950X3D, and what creation shares (2026-11-28)

`lock_bench.py --stats` on 7113ec8 against the run before it on 3574d3b, system allocator; ranges over
the five locks:

| Row | 1 thread: before → marks | 32 threads: before → marks |
| --- | ---: | ---: |
| `sweeps`, lock held per drop | 0.68–0.72 → 0.29–0.40 ms | 1.8–2.8 → 1.3–2.0 ms |
| `sweeps`, waited per drop | 0 | 26–40 → 18–27 ms |
| `sweep-kept`, per drop | 0.94–1.45 → 0.35–0.42 ms | 27–37 → 15–20 ms |
| `sweep-turns`, lock held | 0.68–0.77 → 0.27–0.35 ms | 1.5 → 0.85–0.93 ms |
| `churn`, lock held per cycle | 3.0–4.0 → 1.8–2.1 µs | 9.7–15 → 5.5–9.0 µs |

The hold halves on one thread, as here, but at 32 threads it is still four times the one-thread hold.
A sweep changed two counts every thread shares for each node it let go of, under the lock: `LET_GO`,
which every free and rise reads or changes too, and its site's count of held nodes, which every
creation at that site raises. Now `LET_GO` changes once per sweep, and the site counts after the
lock.

What a creation shares, `--rows alloc,counter,create-source` with each allocator (median thread):

| Row | 1 thread | 32 threads, system | 32 threads, mimalloc |
| --- | ---: | ---: | ---: |
| `alloc`, a node-sized box: allocate / free | 273 / 77 ns (mimalloc 97 / 6) | 1.68 µs / 324 ns | 357 / 13 ns |
| `counter`, one shared `fetch_add` | 1 ns | 386 ns | 405 ns |
| `create-source`: create / free | 418 / 268 ns (mimalloc 273 / 135) | 3.74 / 4.71 µs | 2.44 / 1.85 µs |

- With mimalloc, a plain source node still costs 9 times as much to create, and 14 times to free, at
  32 threads as on one, with no lithia lock. `NodeId`'s counter alone accounts for 0.4 µs of the
  creation; the rest is other lines every thread writes. One of them is the runtime's handle: every
  creation clones it, an increment of one shared count, and every free drops it. The `runtime` row
  measures that alone: with mimalloc, a clone and drop takes 3 ns on one thread and 915 ns on each of
  32, against 385 ns for the counter.

### Sweeps with marks instead of maps (2026-11-28)

The sweep lock's mean hold per acquisition, `lock_bench.py --stats --locks parking_lot` on 2 cores,
two runs each, one thread and two:

| Row | Maps | Marks |
| --- | ---: | ---: |
| `sweeps` (2 000 effects freed) | 0.80–1.01 ms | 0.48–0.51 ms |
| `sweep-kept` (2 000 effects kept) | 0.90–0.95 ms | 0.50–0.54 ms |
| `sweep-turns` | 0.70–0.84 ms | 0.40–0.44 ms |
| `sweep-100` | 40–67 µs | 20–34 µs |
| `rebuild` | 17–25 µs | 8–21 µs |

A `sweep-kept` drop, which is all lock, takes 0.61–0.68 ms instead of 1.11–1.22 ms. A sweep used to
allocate a map entry, three collections per backward search and copies of child and parent lists for
every node it met; it now marks the nodes and reuses its lists. A drop that frees on 2 cores does not
move, since freeing outside the lock is most of it there.

### mimalloc against the system allocator (2026-11-28)

The same 7950X3D and build, `lock_bench.py` without `--stats`, once with the system allocator and once
with `--features mimalloc`. Each cell is the range over the five locks; `ticket`'s outliers aside.

| Row | 1 thread: system → mimalloc | 32 threads: system → mimalloc |
| --- | ---: | ---: |
| `sweeps`, per creation | 654–717 → 537–572 ns | 6.4–6.8 → 2.3–2.9 µs |
| `sweeps`, per drop | 2.2–2.4 → 1.4–1.5 ms | 31–32 → 18–40 ms |
| `sweep-kept`, per drop | 0.90–1.00 → 0.61–0.79 ms | 26–28 → 17–22 ms |
| `churn`, per cycle | 26–36 → 25–33 µs | 0.32–0.49 → 0.22–0.55 ms |
| `create-shared`, per creation | 518–612 → 332–509 ns | 25–26 → 20–22 µs |
| `rebuild`, per rerun | 141–148 → 113–119 µs | 139–162 → 108–126 µs |

- Most of what creation lost on many threads was Windows' heap: at 32 threads a creation costs 2.6 µs
  with mimalloc instead of 6.6. Against 0.55 µs on one thread, the rest is lithia's own shared state.
- A sweep that keeps everything is a quarter faster: it allocates its maps under the sweep lock.
- Drops at 32 threads and creation on a shared hub hardly move: they wait for a lock.

### Drop threads on the 7950X3D (2026-11-28)

`lock_bench.py --stats` on 753a3f3, system allocator. Each after is the range over the five locks, with
`ticket` in brackets where it is slower than all of them; the lock's figures are `parking_lot`'s.
Before is `parking_lot` in the entry below.

| Row | 1 thread, before → after | 32 threads, before → after | Lock at 32: held, waited |
| --- | ---: | ---: | ---: |
| `sweeps`, per drop | 13.6 → 2.1–2.5 ms | 235 → 31–42 ms (ticket 69) | 2.0 ms, 26 ms |
| `sweep-100`, per drop | 2.22 ms → 99–137 µs (381) | 17.7 → 1.3–2.9 ms (4.3) | 0.11 ms, 1.5 ms |
| `sweep-10`, per drop | 245 → 17–73 µs | 2.36 → 0.15–0.29 ms (0.43) | 13 µs, 175 µs |
| `sweep-turns`, per drop | 17.3 → 2.1–3.9 ms (4.6) | 40 → 3.7–5.9 ms | 1.5 ms, 0 |
| `churn`, per cycle | 59 → 22–33 µs (50) | 1.17 → 0.30–0.48 ms (0.54) | 10 µs, 337 µs |
| `sweep-kept`, per drop | 0.93 ms, unchanged | 27.5 ms, unchanged | 2.0 ms, 26 ms |
| `create-shared`, per creation | 590 ns, unchanged | 25 µs, unchanged | |

- Sweeps that free are 3 to 20 times as fast on one thread, and 6 to 15 times at 32.
- Now the sweep lock is most of what remains on many threads: at 32, a 2 000-effect drop waits 26 of its
  31–42 ms for it, a churn cycle 337 of 483 µs. A hold of the same work grows from 0.7 ms on one
  thread to 2 ms at 32.
- Creation is unchanged, 640 ns on one thread and 6.9 µs at 32, and so is creation on a shared hub.
- The second run's `--features mimalloc` was ignored: `lock_bench.py` did not pass it on, and now
  refuses arguments it does not know.

### The sweep lock's own figures, and drop threads (2026-11-28)

The same 7950X3D, system allocator, `lock_bench.py --stats`; `parking_lot` shown, the other four within
the run-to-run spread of it, as before. Each cell is the median thread's time, then the lock's mean hold
and mean wait per acquisition:

| Row | 1 | 8 | 32 |
| --- | ---: | ---: | ---: |
| `sweeps`, per drop | 13.6 ms; 0.77 ms, 0 | 70.1 ms; 1.35 ms, 3.5 ms | 235 ms; 1.74 ms, 22.6 ms |
| `sweep-kept`, per drop | 0.95 ms; 0.76 ms, 0 | 4.7 ms; 1.12 ms, 3.0 ms | 28.7 ms; 1.61 ms, 23.6 ms |
| `sweep-100`, per drop | 2.22 ms; 40 µs, 0 | 7.1 ms; 43 µs, 118 µs | 17.7 ms; 68 µs, 0.99 ms |
| `sweep-10`, per drop | 245 µs; 10 µs, 0 | 781 µs; 9 µs, 33 µs | 2.36 ms; 11 µs, 164 µs |
| `churn`, per cycle | 59 µs; 4.5 µs, 0 | 393 µs; 8.5 µs, 3.0 µs | 1.17 ms; 12.2 µs, 52 µs |
| `create-shared`, per creation | 654 ns | 3.6 µs | 25.5 µs |

With mimalloc, `last-handle` stays at 21–26 ns and `clock` rises from 306 ns to 834 ns per write.

- Where a sweep frees, the lock is a tenth of a drop's time at 32 threads and a twentieth on one: a
  hub of 10 effects took 245 µs to drop while holding the lock for 10 µs. The rest was tokio's blocking
  pool, whose threads woke and contended for each parcel of 64 bodies a sweep handed on: one 2 000-effect
  drop made 45 000 futex calls on this machine. Deferred drops now go to lithia's own drop threads
  (spec §10.3). On 2 cores, medians of three alternated runs, one thread and two:

  | Row | Blocking pool | Drop threads |
  | --- | ---: | ---: |
  | `sweeps`, per drop | 22.4 ms; 21.7 ms | 5.4 ms; 5.5 ms |
  | `sweep-100`, per drop | 1.59 ms; 1.49 ms | 106 µs; 88 µs |
  | `sweep-10`, per drop | 123 µs; 207 µs | 36 µs; 14 µs |
  | `sweep-turns`, per drop | 22.0 ms; 22.3 ms | 5.6 ms; 5.7 ms |
  | `churn`, per cycle | 104 µs; 213 µs | 37 µs; 44 µs |

  `sweep-kept`, `create-source` and `rebuild` free nothing through the pool and do not move.
- Where a sweep keeps everything, the lock is the time: at 32 threads 24 of 29 ms are spent waiting,
  and the hold itself doubles, the same work done with 31 other sweeps in flight.
- Creation on one shared hub grows 40 times by 32 threads, without the sweep lock: each new child
  takes the hub's scheduling lock to subscribe.

### Sweep lock taken only where something changes, and five locks compared (2026-11-28)

The same 7950X3D, at f91a039 on `optimizations/locking`: rises from zero and falls on a supported node
take no lock (spec §10.1). `python3 .github/scripts/lock_bench.py`, one run per lock:

| Row | Lock | 1 | 2 | 4 | 8 | 16 | 32 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `last-handle`, per drop | `parking_lot` | 20 ns | 21 ns | 21 ns | 21 ns | 22 ns | 26 ns |
| | `fair` | 20 ns | 21 ns | 20 ns | 21 ns | 23 ns | 26 ns |
| | `std` | 20 ns | 20 ns | 20 ns | 21 ns | 24 ns | 24 ns |
| | `spin` | 22 ns | 20 ns | 20 ns | 21 ns | 22 ns | 26 ns |
| | `ticket` | 20 ns | 21 ns | 20 ns | 20 ns | 24 ns | 24 ns |
| `sweeps`, per creation / per sweep | `parking_lot` | 645 ns / 14.53 ms | 626 ns / 6.17 ms | 725 ns / 35.08 ms | 897 ns / 67.73 ms | 3.11 µs / 151.96 ms | 6.58 µs / 293.81 ms |
| | `fair` | 646 ns / 20.63 ms | 665 ns / 4.45 ms | 721 ns / 22.97 ms | 1.45 µs / 148.78 ms | 2.78 µs / 138.57 ms | 6.84 µs / 242.84 ms |
| | `std` | 678 ns / 10.22 ms | 618 ns / 14.49 ms | 750 ns / 44.88 ms | 1.03 µs / 79.74 ms | 3.01 µs / 222.91 ms | 6.54 µs / 383.80 ms |
| | `spin` | 684 ns / 14.62 ms | 610 ns / 16.09 ms | 771 ns / 37.30 ms | 977 ns / 129.50 ms | 2.89 µs / 173.00 ms | 6.45 µs / 583.35 ms |
| | `ticket` | 702 ns / 16.28 ms | 652 ns / 17.07 ms | 786 ns / 49.25 ms | 1.04 µs / 74.83 ms | 2.90 µs / 134.01 ms | 6.38 µs / 362.01 ms |
| `rebuild`, per rerun | `parking_lot` | 151.49 µs | 141.63 µs | 129.49 µs | 151.28 µs | 146.14 µs | 145.21 µs |
| | `fair` | 154.99 µs | 145.50 µs | 130.57 µs | 145.39 µs | 146.94 µs | 137.16 µs |
| | `std` | 149.75 µs | 138.83 µs | 146.58 µs | 139.30 µs | 141.15 µs | 145.05 µs |
| | `spin` | 151.14 µs | 138.69 µs | 134.92 µs | 153.63 µs | 139.28 µs | 137.49 µs |
| | `ticket` | 151.06 µs | 144.53 µs | 136.30 µs | 139.16 µs | 139.30 µs | 148.29 µs |

- A last-handle drop on a supported node no longer takes the lock: 20 ns on one thread instead of 311 ns,
  and 26 ns on each of 32 instead of 91 µs.
- The lock makes no difference beyond run-to-run noise in any row, so `parking_lot` stays.
- What still grows is real work. 32 sweeps of 2 000 nodes each wait about half of 32 sweeps' work in
  turn, as one lock predicts, whichever lock it is. A creation costs ten times as much at 32 threads,
  though it takes the sweep lock nowhere: the allocator (Windows' heap) and the shared counters a
  creation touches (the `NodeId` counter, a per-site count) are the suspects, for a profile to confirm.
  A sweep's figure is the whole `drop(hub)`: the sweep and freeing the 2 000 effects.

### Thread scaling on a 16-core desktop (2026-11-28)

AMD Ryzen 9 7950X3D (16 cores, 32 threads, two 8-core dies, one with 3D V-Cache), 64 GB, Windows, at
0b2da25, `cargo bench -p lithia-bench --bench scaling` with `LITHIA_BENCH=last-handle,clock`:

| Row | 1 | 2 | 4 | 8 | 16 | 32 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `last-handle`, per drop | 311 ns | 810 ns | 1.94 µs | 6.67 µs | 48.18 µs | 91.04 µs |
| `clock`, per write | 415 ns | 516 ns | 551 ns | 652 ns | 703 ns | 992 ns |

The sweep lock does not scale: a last-handle drop costs 290 times as much at 32 threads as at one, though
each thread drops its own nodes. Fully serialised, 32 threads at 311 ns each would cost about 10 µs, so
the lock's waiters cost far more than its work, and the jump between 8 and 16 threads fits contention
spreading across the two dies. The version clock stays within 2.4 times, so the machine is not the
cause. Work on a replacement is on the `optimizations/locking` branch.

### v0.5.0 code review tuning (2026-11-24)

Measured against a build from before the review, alternated over 14 runs. Each change was profiled with
callgrind on the protocol benchmark, whose instruction count fell from 232 to 180 million (−22%); the
review's safety nets had first added 6%, mostly the checked token lists, and the tuning took that back:

- A step skips the parts it left empty (−8% of instructions by itself).
- The fast path reads the clock every fourth run, and a node's rerun counter every 1 024th, under the
  lock its run start already holds.
- Subscribers, children, token and served lists stay inline while small, and a step reuses its thread's
  release buffer; an inline run is boxed only if its first poll leaves it pending. Allocations per chain
  run fell from 10.2 to 3.2.
- The value cell is a reader-writer lock instead of `arc-swap`. An `arc-swap` write walks a list kept by
  every thread that has ever read the cell, so a chain run cost 1.4 µs with no reader threads, 1.7 µs
  after 16 had read and 2.1 µs after 64; the lock keeps it at 1.0 µs. On two cores it also made writes
  10–14%, drop churn 28% and rebuilding children 37% cheaper.
- Smaller items: the change-stream lock only once a stream exists, a run's scope set once without a lock,
  release stores for single-writer run fields, async bodies and leased blocks boxed once, runners spawned
  unboxed, and a per-site atomic for the support pile-up warning instead of a process-wide map.

The figures after the tuning, as medians of 14 runs alternated with the build from before the review
(the last column is the change); noise on this machine was about ±5%:

| Benchmark | What it measures | Result | Change |
| --- | --- | --- | --- |
| Run along a chain | A synchronous node run on the fast path | 1.0 µs per run | −14% |
| Protocol overhead | A node run in a 100-node diamond mesh | 1.0 µs per run | −21% |
| Framing | A write into a 1 000-wide fan-out | 1.0 ms per write | −9% |
| Batching | 100 writes, batched in a lithia task against one batch per write | 28 µs against 103 µs | −26%; −9% |
| Fan-in contention | 12 800 writes into a 64-parent join | 3.3 µs per write | −11% |
| Clock contention | Writes from 1, 2 and 4 parallel writers | 0.50, 0.31 and 0.33 µs per write | −14%; −44%; −42% |
| Writer sets in meshes | Runs for an 8-way binding mesh, against the bound n² = 64 | 15–24 runs, depending on scheduling | |
| Drop churn | 100 per-item effects recreated on each rerun | 381 µs per rerun | −24% |
| Rebuilding children | A rerun that creates 100 children and releases the last run's 100 | 310 µs per rerun | −22% |
| Keyed rows | 100 rows per list rerun: rebuilt; keyed, every row changed; keyed, few changed | 367–409 µs; 409 µs; 68–74 µs | −20 to −31%; −15%; within noise |
| Wide creation | 10 000 children created per run | 29 ms per rerun | −25% |
| Sweep over a hub | Letting go of and freeing 10 000 handleless watchers | 111 ms | −9% |
| Rerun rates | One node driven as fast as `flush` allows | about 143 000 runs/s | |
| Discarded values | A run whose value `equals` keeps; an equal write; a `String` write | 6.8 µs; 55 ns; 124 ns | −8%; −4%; −55% |
| Handles | Clone and drop of a handle, against 11 ns for a bare `Arc`; a read | about 20 ns; 19 ns | within noise; −17% |
| Creation | A bound effect; one held by support | 0.85 µs; 1.1 µs | within noise |
| Last-handle drops | The `helper(&x.accessor())` idiom on a supported node, one thread; two | 533 ns; 2.7 µs | −4%; −10% |
| Allocations | Per run on a chain; per child run on a fan-out; per outside write; per node created | 3.2; 2.9; 11; 11.6 | from 10.2; 7.9; 17; 16.6 |
| Reader threads | A chain run after 0, 16 and 64 threads have each read every node once | 1.0 µs at each | was 1.4, 1.7 and 2.1 µs |

- 100 writes batched in one lithia task cost under a third of what 100 separate batches cost.
- Clock contention stays mild at this scale: four parallel writers cost no more per write than one.
- Lifetimes are cheap where it matters. The anchoring count adds about 8 ns to a handle's clone and
  drop, and a last-handle drop stays within its 1 µs budget. Concurrent drops contend on the one sweep
  lock, which two cores cannot measure.
- Keys pay off when few rows change: a reclaim with equal captures costs under 1 µs, against about
  27 µs to rebuild a row. When every row changes, refreshing in place is still a little cheaper.
- Mesh run counts vary with scheduling and stay far below n².



Each section compares one version with the one before, alternated on the same machine. Machines
differed between sessions, so compare figures within a section only.

### v0.3.0 baseline (2026-11-09 and 2026-11-11)

Three runs of v0.3.0, given as a range where they differ. Two runs of v0.2.5 alternated with the last
two fell in the same ranges except where noted. v0.3.0 ran every run as a task of its own.

| Benchmark | Result | Informs |
|---|---|---|
| Spawn overhead | 4.2–4.5 µs per run spawned vs 1–2 ns per body inline | Whether the fast path (11.4 step 4) belongs in v0 |
| Framing | fan-out of 1000: 3.1–4.1 ms per write; 100 writes: 77–189 µs batched in a lithia task vs 179–187 µs one batch per write | Whether framing needs caching, and batching advice (6.2) |
| Fan-in contention | 12 800 writes into a 64-parent join: 7.5–15 µs per write, join ran 2 300–2 500 times | The lock design (11.4 step 1) |
| Clock contention | 1 writer: 1.5–1.7 µs per write; 2 writers: 1.6–2.0 µs; 4 writers: 1.6–1.9 µs | Falling back to one seen version per parent (5, 7.2) |
| Protocol overhead | 2.0–2.8 µs per node run vs ~1 ns per node recomputed under one global lock | Whether lithia's subset of MV-RP is as cheap as expected (11.4) |
| Writer sets in meshes | n=2: 2 runs; n=3: 3; n=4: 4; n=6: 6–8; n=8: 13–15 (v0.2.5: 8; all well under n²) | Whether accumulation needs tuning (7.4) |
| Drop churn | 100 per-item effects recreated: 2.1–2.5 ms per rerun | Batching drops (10.2, 10.3) |
| Rerun rates | one node driven as fast as `flush` allows: 41 000–50 000 runs/s | The default threshold for the rerun-rate warning (12, 17) |
| Handles (v0.3.0) | clone and drop 19 ns with the anchoring count vs 11 ns for a bare `Arc`; a read 20–21 ns | Whether the per-node token design is needed (10.1) |
| Creation (v0.3.0) | a bound effect 0.8–1.0 µs, one held by support 0.9–1.7 µs | The cost of support at creation (10.1) |
| Sweep over a hub (v0.3.0) | letting go of and freeing 10 000 handle-less watchers: 219–294 ms, vs 216–284 ms to free as many scoped watchers by their handles | The sweep's share of a large let-go (10.1) |
| Rebuilding children (v0.3.0) | 100 children rebuilt: 2.8–3.5 ms per rerun | Generations against value-held children (10.1) |
| Last-handle drops (v0.3.0) | the `helper(&x.accessor())` idiom: 250–570 ns per drop on one thread, 1.0–3.7 µs on each of two | The 1 µs drop budget and the one sweep lock (10.1, 11.4) |
| Keyed rows (v0.3.1) | 100 rows per list rerun, rebuilt against `key = row.id`, median of ten runs: no row changed 2.73 ms vs 78 µs; one changed 2.76 ms vs 90 µs; reversed 2.86 ms vs 81 µs; all changed 2.77 ms vs 2.34 ms | What reclaiming by key saves (10.1, Keyed nodes) |

v0.3.1 against v0.3.0 (2026-11-17, ten alternated runs each): every median of v0.3.1's common benchmarks
falls within v0.3.0's range, so unkeyed nodes pay nothing for keys.

### v0.4.0 against v0.3.1 (2026-11-20)

Runs alternated in the same 2-core machine: two of v0.3.1 (`release`, 38899ee), two of v0.4.0 as first
built, and three after the fixes below.

- Every benchmark falls within v0.3.1's range, keyed rows included (70–90 µs per unchanged list rerun,
  against 72–90 µs), except two:
  - Last-handle drops on a supported node: 605–641 ns, against 499–528 ns. The temporary anchor's arrival
    walks downstream to re-hold what support let go of (spec §10.1), which stops at once at a held node.
    Still within the 1 µs budget.
  - Writer sets in meshes run more, since cut writers rerun once their propagation window settles (spec §7.4):
    n=2: 3 runs; 3: 5; 4: 7; 6: 11; 8: 15–22 (v0.3.1: 2, 3, 4–5, 7–10, 9–16), all far below n².
- Found by the first v0.4.0 runs and removed: `arc_swap` cells in every handle (lease) and node (lease,
  comparator), whose drop scans every thread's debt slots, so a handle's clone and drop took 1.2 µs (now
  20 ns, as before); a full delivery for every reclaimed keyed node (keyed rows took 350–440 µs); an `Arc`
  clone on every anchoring handle (handles took 32–37 ns).

### v0.4.0 performance pass (2026-11-20)

After a code review. Five runs alternated with five of v0.4.0 as first committed (c5b1216), medians. New
rows: `Discarded values` and `Wide creation` in `benches/spec.rs`; `benches/allocs.rs` counts heap
allocations with a counting allocator on a one-thread runtime. `LITHIA_BENCH=spawn,clock` runs only the
named rows.

| Benchmark | Before | After |
|---|---|---|
| Spawn overhead | 4.8 µs per run | 3.9 µs |
| Protocol overhead | 1.8 µs per node run | 1.25 µs |
| Framing | 100 writes: 57 µs batched, 172 µs one batch per write | 35 µs, 123 µs; fan-out unchanged (10 framing-only alternations: +1%) |
| Fan-in contention | 5.9 µs per write | 3.8 µs |
| Clock contention | 0.90 / 1.10 / 1.05 µs per write (1 / 2 / 4 writers) | 0.60 / 0.64 / 0.59 µs |
| Drop churn | 1.86 ms per rerun | 0.60 ms |
| Rerun rates | 77 000 runs/s | 126 000 runs/s |
| Creation and sweeps | bound effect 1.0 µs; sweep freeing 10 000 watchers 177 ms | 0.86 µs; 147 ms |
| Rebuilding children | 3.3 ms per rerun | 0.65 ms |
| Keyed rows | rebuilt 2.7–2.9 ms; keyed, all changed, 2.2 ms | 0.69–0.75 ms; 0.60 ms; keyed with few changes unchanged (73–82 µs) |
| Discarded values | equal run 18 µs; equal write 9.2 µs; `String` write 12.5 µs | 8.4 µs; 57 ns; 260 ns |
| Wide creation | 10 000 children per run: 315 ms per rerun | 77 ms |
| Allocations | chain 17 per run; fan-out 14.6 per child run; detached write 25; creation 24 per node | 10; 7.5; 18; 17 |

- Bug: values `equals` or a superseded run discarded skipped the `needs_drop` check (spec §10.3), so an
  equal `u64` write cost a `spawn_blocking`. Strings and byte buffers now also drop inline, as §10.3 says.
- Drops are gathered per protocol step, run poll and dropped parcel into one blocking task per runtime
  (at most 64 payloads each): most of drop churn, rebuilding and keyed rebuilds was `spawn_blocking`.
- `Header::unsubscribe` scanned the parent's subscriber `Vec`, so freeing n children of one node was
  O(n²) (31% of instructions at 2 000 children in callgrind); subscribers are now a `BTreeMap` by id.
  The creator's `created` list is pruned when it doubles.
- Allocation diet: `ParentMask` keeps 64 bits inline; `Sched::entries` is a sorted `Vec` instead of a
  `BTreeMap` (whose first insert keeps a ~1 KB leaf per framed node); empty polls skip the served-window
  copy and `deliver_into`; token lists are moved, not extended; `start_run` takes ready entries in place.
- Locks: the run waker is set only for futures; `failure` is swapped only when `FAILED` was set, and a
  run start updates the phase in one step; writes to plain source nodes skip `kill_run`; `changes()`
  makes its channel on first use; detached writes cache their task's scope per thread.
- Meshes vary with scheduling in both: n=8 over 15 runs each took 15–42 runs before, 18–58 after
  (medians 21–23 and 25–26), all below n² = 64.
- Left out: merging a run's sched-lock round trips (reorders protocol steps for two uncontended locks;
  deprioritized); pooled scratch buffers and `RunShared` reuse (seven of the ten allocations left per
  run, about 4% of a run; planned for v0.4.1); writer sets kept inline (no allocation on runs that
  write nothing); striped support counters (top-level creation only, beside the one sweep lock); a
  slimmer node record (wide diff, unmeasured); reused sweep buffers (a sweep usually asks once); a
  coarse rerun clock (a vDSO call on Linux). The fast path, runner tasks and padding follow below.

### v0.4.0 fast path (2026-11-20)

`crates/lithia/src/engine/exec/fast_path.rs`, spec §11.4 step 4. A run or runner task keeps the ready synchronous runs
of its own runtime that its steps hand on (up to 16 queued) and polls each as its own `RunFuture` in a
loop, up to 32 runs or 50 µs; then cheap leftovers go on in one runner task and, after a heavy run, each
gets its own task. A step readying several synchronous runs of one runtime packs them into runner tasks,
`ceil(n / workers)` clamped to 1..=16 each, the dispatching task keeping the first share when its fast
path is open for that runtime. Async runs and generators keep their own tasks. Fast-path runs close their
tokens when the task's poll ends, coalesced per propagation window (`PropagationWindow::close_tokens`). Hot statics (`CLOCK`,
`NEXT_NODE`, `NEXT_PROPAGATION_WINDOW`, `WAITERS`, `QUEUED`, `SWEEP`, `ANY_SCOPED`) are 128-byte aligned: `nm` showed
the clock and both id counters on one line, and the settle signal, sweep lock and drop count on another.

Five runs alternated with five of 60b5ba8 (the performance pass), medians:

| Benchmark | Before | After |
|---|---|---|
| Spawn overhead (chain) | 3.9 µs per run | 1.25 µs |
| Framing, 1 000-wide fan-out | 4.0 ms per write | 1.2 ms |
| Fan-in contention | 4.4 µs per write | 3.7 µs |
| Clock contention | 0.64 / 0.79 / 0.74 µs per write | 0.60 / 0.60 / 0.57 µs |
| Drop churn | 632 µs | 536 µs |
| Rebuilding children | 614 µs | 471 µs |
| Keyed rows | rebuilt 682–739 µs; keyed, all changed, 521 µs | 572–604 µs; 346 µs |
| Wide creation | 67 ms | 42 ms |
| Sweep freeing 10 000 watchers | 128 ms | 107 ms |

- Unchanged within the noise: handles, last-handle drops (8 alternations: −0% and −29% on two),
  discarded values, protocol overhead (+2%: on one thread a spawn is already cheap). Allocations per run
  stay at 10: a fast-path run saves its task but boxes its future.
- Meshes, n=8 over five runs each: 26–38 before, 15–24 after.
- Not measurable on two cores: the padding and the coalesced closes, which cut cross-core traffic on
  8–64 cores. Batched token opens (review item 2.8) were not done: the opens of a framing walk hit a
  fresh propagation window no other thread touches yet, and deferring them would let a concurrent disposal close an
  entry's token first and settle the propagation window early.
- Loom: 45 models; bound 3 explores ~390 000 interleavings with the fast path and ~654 000 without
  (`LITHIA_LOOM_FAST_PATH=off`), bound 4 ~5.6 million and ~10.2 million; all pass. CI runs both at bound 3.
