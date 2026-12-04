<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile of BASE

Where lithia spends its instructions, time and allocations at the round's [`BASE`](../BASE): rc.2's engine
with ports (spec §7.6). Measured on 2026-12-04 for [HYPOTHESES.md](../HYPOTHESES.md). It replaces the
profile of rc.2 without ports (in this file's history at `6a27191`); its six cases moved by −0.1% to
+0.9% (`deep` 420 050 → 423 235 instructions per write), ports and the harness's allocation counter
included.

## Method

- **Code.** `BASE` (`a1030a6`) with the hub's harness (`crates/compare` at `16af38b`), release with line
  tables (`CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`), built as `instructions.py` builds it: the
  harness beside the engine, its `lithia` path pointing at `BASE`'s `crates/lithia`.
- **Cases.** rc.2's six synchronous cases and six new ones that exercise ports:

  | case | what one iteration does |
  |---|---|
  | `store` | writes one of a store's 32 fields (`modify` of a `[u64; 32]` source with 32 value ports), reads the 128 readers, 4 per field |
  | `store-all` | as `store`, but writes all 32 fields |
  | `store-split` | as `store`, with a source per field: the hand-written lower bound |
  | `store-projections` | as `store`, with a plain source and a node projecting each field: lithia without ports |
  | `store-create` | creates a store and its 128 readers, reads them, drops them all |
  | `cell` | writes a source below which one derived node computes 32 outputs as value ports, one changing per write; reads the 128 readers |

  The series `fields` writes one field of a store of 1 to 62 fields with one reader each.
- **Machine.** A 2-vCPU KVM guest ("Intel(R) Xeon(R) Processor"), Ubuntu 24.04, rustc 1.97.0, glibc 2.39's
  allocator, valgrind 3.22.0.
- **Instructions.** [`profile_run.py`](profile_run.py) runs each case under callgrind with `--only lithia
  --cpus 1 --case C`, at `--fixed 10` and `--fixed 110` (`create` and `store-create`: 5 and 25);
  [`callgrind_cost.py`](callgrind_cost.py) takes the difference per iteration and attributes it to
  phases. Its phase table gains `ports` (`graph/ports.rs`, `access/ports.rs`, the harness's diff) and
  matches any value type, not only `u64`.
- **Time, tail and allocations.** `run_all.py --only baseline --cpus 1,2 --repeats 3`, with Leptos,
  Dioxus and Sycamore once for reference (`baseline/cloud/`, `reference/cloud/`). The harness now also
  times up to 2 000 single iterations for the 99th and 99.9th percentile, and counts allocations and
  bytes per iteration with a wrapping allocator on every thread.

## Per write

| case | instructions per iteration | runs | per run |
|---|---:|---:|---:|
| deep (chain of 100) | 423 235 | 100 | 4 232 |
| broad (1 000 readers) | 4 149 195 | 1 000 | 4 149 |
| diamonds (10 in a row) | 153 384 | about 31 | about 4 950 |
| tree (one of 256 sources) | 44 336 | about 9 | about 4 930 |
| avoidable (cut short by `equals`) | 9 984 | 1 | 9 984 |
| create (1 000 nodes) | 46 973 522 | 1 000 | 46 974 per node |
| store (1 of 32 fields, 128 readers) | 56 533 | 4 | — |
| store-all (32 of 32) | 547 032 | 128 | 4 274 |
| store-split | 31 155 | 4 | — |
| store-projections | 188 229 | 36 | 5 229 |
| store-create (129 nodes) | 2 197 436 | 128 | 17 034 per node |
| cell (1 of 32 outputs, 128 readers) | 63 287 | 5 | — |

## Where the instructions go

Share of each case's instructions by phase, attributed through the call graph:

| phase | deep | broad | diamonds | tree | avoidable | create | store | store-all | split | projections | store-create | cell |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fast path and run tasks | 33.4% | 31.0% | 29.1% | 27.5% | 23.3% | 3.0% | 11.4% | 30.4% | 20.8% | 25.4% | 7.6% | 12.6% |
| releases and decide | 17.0% | 16.1% | 14.3% | 11.5% | 8.7% | 1.5% | 24.1% | 15.8% | 10.6% | 24.2% | 4.4% | 33.3% |
| lifetime and support | 2.7% | 2.7% | 2.3% | 2.4% | 2.7% | 79.2% | 1.1% | 2.7% | 3.3% | 2.2% | 35.2% | 1.1% |
| write: delivery and framing walk | 0.6% | 1.4% | 13.2% | 16.5% | 26.9% | 2.2% | 17.2% | 1.8% | 9.1% | 2.4% | 4.7% | 4.0% |
| value storage and equality | 6.6% | 7.7% | 5.8% | 6.3% | 4.3% | 0.6% | 12.6% | 7.6% | 22.6% | 7.7% | 2.0% | 14.2% |
| gathered work (`Work`) | 11.4% | 12.2% | 10.3% | 9.6% | 7.2% | 1.0% | 4.0% | 11.9% | 7.3% | 9.9% | 3.0% | 4.3% |
| run start | 11.6% | 11.9% | 9.6% | 8.9% | 4.9% | 1.0% | 3.5% | 11.5% | 6.3% | 9.4% | 2.9% | 3.9% |
| epoch tokens | 7.4% | 7.3% | 7.0% | 7.5% | 5.6% | 0.8% | 5.0% | 7.1% | 5.8% | 10.0% | 2.6% | 5.7% |
| run poll scaffolding | 7.8% | 7.9% | 6.7% | 6.9% | 7.8% | 1.2% | 3.6% | 7.7% | 5.6% | 6.4% | 3.3% | 3.4% |
| ports | — | — | — | — | — | 0.1% | 12.8% | 1.5% | — | — | 6.3% | 11.5% |
| harness | 0.4% | 0.8% | 0.5% | 0.7% | 1.0% | 8.7% | 3.6% | 0.9% | 5.6% | 1.3% | 26.1% | 4.6% |

By the kind of source the instructions came from:

| kind | deep | broad | diamonds | tree | avoidable | create | store | store-all | split | projections | store-create | cell |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| collections and moves | 36.1% | 34.4% | 36.6% | 36.2% | 37.5% | 36.4% | 36.2% | 34.4% | 31.7% | 34.8% | 31.6% | 35.3% |
| memcpy | 4.7% | 5.0% | 4.2% | 4.2% | 4.3% | 2.5% | 2.0% | 4.6% | 3.4% | 4.3% | 4.3% | 2.2% |
| atomics and `Arc` counts | 6.5% | 7.3% | 6.9% | 6.3% | 5.9% | 9.5% | 11.2% | 7.1% | 9.0% | 7.9% | 5.4% | 11.0% |
| allocator | 1.0% | 0.6% | 4.5% | 6.7% | 10.9% | 23.7% | 5.7% | 1.1% | 6.8% | 6.6% | 27.8% | 5.7% |
| locks and once cells | 1.6% | 1.9% | 1.6% | 1.6% | 1.3% | 2.2% | 4.0% | 1.9% | 6.0% | 2.4% | 3.5% | 4.4% |

### Findings

1. **rc.2's profile still holds for nodes without ports.** A run costs 4 150–4 950 instructions
   whatever the shape; the fast path and run tasks are 23–33% of every synchronous case, collections and
   moves 34–38%, and `create` is 79% lifetime support (47.0 M instructions per 1 000 nodes, as in rc.2).
   Ports cost nodes without them under 1%.
2. **A store write visits every reader of the store, not only the readers of the field that changed.**
   `store` costs 56 533 instructions for 4 reader runs; the same 4 runs from 32 separate sources cost
   31 155. The difference, about 25 400, is about 205 for each of the 124 readers of unchanged fields,
   if all of it is put on them (it also holds the diff and the copy of the 256-byte value):
   - `Subscribers::live` upgrades every subscriber (`ExtractIf` over the `BTreeMap` that holds more
     than 32 of them: 6 837 per write, 53 per child), and the `Arc`s are counted up and down;
   - `release_children` tests each one (10 517) through `Ports::stamp_for` (7 168, 56 per child).
   `cell` shows the same: releases and decide are 33% of it.
3. **So a store's write cost grows with its fields.** The `fields` series (one reader per field, one
   field written): 1.2 µs at 1 field, 2.8 µs at 32, 4.3 µs at 62, about 50 ns per field. Dioxus's
   store, which notifies only the written index's subscribers, stays at 0.8–1.1 µs from 1 to 62 fields.
4. **Ports already beat projections by 3.3× and lose to separate sources by 1.8×.** `store-projections`
   reruns all 32 projections (36 runs, 188 229 instructions); `store` runs 4 readers; `store-split` runs
   the same 4 without visiting the other 124.
5. **When every field changes, a store costs what its runs cost:** `store-all` is 4 274 instructions per
   reader run, like `deep`; ports are 1.5% of it.
6. **Creating nodes is where lithia is furthest behind.** `create` allocates 31.6 times per node (Sycamore
   3, Leptos 10, Dioxus 16) and spends 79% in support sweeps. `store-create` costs 17 000 instructions per
   node, of which 35% is support and 28% the allocator: about 17 allocations per node.
7. **Reading a node costs about 42 instructions** (`read_or_panic`: 5 412 for the 128 reads every store
   case makes), a tenth of `store` and `cell` and a sixth of `store-split`.

## Time, tail and allocations on this machine

Medians of three repeats on the 2-vCPU guest, system allocator (`baseline/cloud`, `reference/cloud`); the
99th percentile of single iterations, and allocations per iteration:

| case | lithia, 1 CPU | lithia, 2 CPUs | Leptos | Dioxus | Sycamore |
|---|---|---|---|---|---|
| deep | 48.9 µs, p99 67.2, 16 | 51.8 µs, p99 78.5, 16 | 339 µs, 10 799 | 40.5 µs, 500 | 4.5 µs, 0 |
| broad | 517 µs, p99 593, 85 | 662 µs, p99 863, 310 | 10.1 ms, 6 002 | 680 µs, 3 010 | 326 µs, 0 |
| diamonds | 17.5 µs, p99 34.6, 29 | 18.0 µs, p99 35.3, 29 | 689 µs, 21 580 | 13.9 µs, 140 | 2.2 µs, 10 |
| tree | 5.1 µs, p99 7.4, 12 | 5.2 µs, p99 8.0, 12 | 7.5 µs, 149 | 4.4 µs, 40 | 0.5 µs, 8 |
| avoidable | 1.2 µs, p99 1.4, 7 | 1.2 µs, p99 1.4, 7 | 15.0 µs, 407 | 0.4 µs, 5 | 0.8 µs, 0 |
| create | 6.19 ms, p99 6.90, 31 569 | 14.0 ms, p99 15.6, 31 568 | 550 µs, 10 003 | 1.36 ms, 16 022 | 96.9 µs, 3 010 |
| parallel | 2.05 ms, 23 | 1.18 ms, 173 | 2.05 ms, 354 | 2.05 ms, 198 | 2.02 ms, 0 |
| store | 8.8 µs, p99 22.8, 17 | 9.1 µs, p99 22.9, 17 | 17.7 µs, 295 | 2.9 µs, 18 | 3.3 µs, 0 |
| store-all | 65.3 µs, p99 86.2, 27 | 143 µs, p99 197, 56 | 111 µs, 1 294 | 75.5 µs, 618 | 9.0 µs, 0 |
| store-split | 5.3 µs, p99 8.0, 11 | 5.3 µs, p99 7.9, 11 | 12.8 µs, 274 | 2.2 µs, 14 | 0.8 µs, 0 |
| store-projections | 24.3 µs, p99 41.9, 57 | 27.1 µs, p99 54.2, 57 | 41.8 µs, 790 | 14.2 µs, 114 | 3.3 µs, 0 |
| store-create | 562 µs, p99 1.08 ms, 2 148 | 1.09 ms, p99 1.44 ms, 2 174 | 145 µs, 2 017 | 173 µs, 2 145 | 17.8 µs, 372 |
| cell | 10.0 µs, p99 25.6, 18 | 10.9 µs, p99 32.2, 18 | 52.2 µs, 1 055 | 15.0 µs, 120 | 3.4 µs, 1 |

Leptos's memos recompute when read and its stores are `ArcStore`s; Dioxus runs `process_events` after
each write; Sycamore has no store, so its store is a signal and a selector per field (its `store` and
`store-projections` are the same graph). Each library's idiom is in the result files' `api` field.

8. **The tail of a store write is 2.6× its median** (`store` p99 22.8 µs against 8.8 µs, `cell` 25.6
   against 10.0), against 1.4–1.5× for `store-split` and `deep`. Not yet explained; the 128 `Arc`
   upgrades and drops per write, and the children's list growing past its inline capacity, are suspects.
9. **Creation and wide writes get slower on a second CPU here:** `create` 6.2 → 14.0 ms, `store-create`
   0.56 → 1.09 ms, `store-all` 65 → 143 µs, `broad` 517 → 662 µs. The writer keeps a step's runs until
   one is measured heavy (rc.2), so these hand work to the second CPU and back; frees move to the drop
   threads. rc.2's core sweep on a 16-core machine showed the same for heavy fan-outs (O8).
10. **lithia allocates 7 times per outside write** (`avoidable`) and 17 per store write, where Sycamore
    allocates none: rc.2's finding 5, unchanged.

## Caveats

- Instruction counts are on one CPU. Locked instructions and traffic between cores cost more than their
  count, so a change aimed at them is judged by time.
- Under valgrind the fast path's 50 µs slice expires after a few runs, so callgrind sees more task
  spawns than a native run; tokio is 0.1–0.9% of the cases here.
- The time table is one guest with two vCPUs and a noisy neighbour; identical builds differ by up to
  15% here. It frames the gaps; experiments are judged by the protocol's overlap rule.
- `diamonds` and `tree` run counts per write are approximate, so are their per-run figures.
