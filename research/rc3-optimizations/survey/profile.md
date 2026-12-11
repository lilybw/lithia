<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile of BASE

Where lithia spends its instructions, time and allocations at the round's [`BASE`](../BASE): 1.0.0-rc.3's
engine, with outputs and fields (spec §3.7). Measured on 2026-12-05 for [HYPOTHESES.md](../HYPOTHESES.md),
beside rc.2's engine (`a1030a6`, the round's first `BASE`) built with the same harness. It replaces the
profile of rc.2 with sub-nodes, which is in this file's history at `7a1b649`.

## Method

- **Code.** `BASE` and `a1030a6`, each with the hub's harness (`crates/compare`), release with line tables
  (`CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`); the harness's `outputs` feature, which builds the two
  cases of outputs, only on `BASE`. The tables were taken at `7130bb2`, before the review's fixes landed;
  re-measured at `BASE`, every case's instructions per iteration moved by 1.4% or less (`store-outputs`
  61 705 → 62 558, `cell` 65 809 → 66 336, the rest under 0.5%), so they stand.
- **Cases.** The twelve of the round's first profile, and two of outputs:

  | case | what one iteration does |
  |---|---|
  | `store-outputs` | as `store`: writes one of 32 fields, reads the 128 readers, 4 per field; the store is a source host-node with 32 source outputs |
  | `cell-outputs` | as `cell`: writes a source below which one derived host-node emits 32 outputs, one changing per write; reads the 128 readers |

- **Machine.** The same 2-vCPU KVM guest, Ubuntu 24.04, rustc 1.97.0, glibc 2.39's allocator, valgrind 3.22.0.
- **Instructions.** [`profile_run.py`](profile_run.py) under callgrind at `--cpus 1`, `--fixed 10` and
  `--fixed 110` (`create`, `store-create`: 5 and 25); [`callgrind_cost.py`](callgrind_cost.py) per
  iteration, whose phases gain `outputs: emit and land` (`graph/outputs.rs`, `land_item`, `publish_host`).
- **Time.** `ab_time.py` (in the hub's history at `617fe7a`), rc.2 against `BASE`, interleaved, one CPU,
  five repeats; the outputs cases three runs of the harness on one CPU.

## Per write

| case | rc.2 | rc.3 | change | runs | per run |
|---|---:|---:|---:|---:|---:|
| deep (chain of 100) | 423 161 | 430 901 | +1.8% | 100 | 4 309 |
| broad (1 000 readers) | 4 144 469 | 4 246 338 | +2.5% | 1 000 | 4 246 |
| diamonds (10 in a row) | 153 821 | 155 777 | +1.3% | about 31 | about 5 025 |
| tree (one of 256 sources) | 44 340 | 44 899 | +1.3% | about 9 | about 4 990 |
| avoidable (cut short by `equals`) | 10 013 | 10 104 | +0.9% | 1 | 10 104 |
| create (1 000 nodes) | 46 959 608 | 49 723 490 | +5.9% | 1 000 | 49 723 per node |
| store (1 of 32 fields, 128 readers) | 56 418 | 57 960 | +2.7% | 4 | — |
| store-all (32 of 32) | 546 300 | 556 807 | +1.9% | 128 | 4 350 |
| store-split | 30 866 | 32 525 | +5.4% | 4 | — |
| store-projections | 188 225 | 192 301 | +2.2% | 36 | 5 342 |
| store-create (129 nodes) | 2 215 766 | 2 293 667 | +3.5% | 128 | 17 781 per node |
| cell (1 of 32 sub-nodes, 128 readers) | 63 378 | 65 809 | +3.8% | 5 | — |
| store-outputs (1 of 32 outputs) | — | 61 705 | — | 4 | — |
| cell-outputs (1 of 32 emitted outputs changes) | — | 92 261 | — | 5 | — |

## Where the instructions go

Share of each case's instructions by phase, attributed through the call graph (rc.3):

| phase | deep | broad | diamonds | tree | avoidable | create | store | store-all | split | projections | store-create | cell | store-outputs | cell-outputs |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fast path and run tasks | 32.8% | 30.3% | 28.7% | 27.2% | 23.1% | 2.8% | 11.2% | 29.8% | 19.7% | 24.9% | 7.2% | 12.2% | 10.5% | 8.7% |
| releases and decide | 16.7% | 15.8% | 14.0% | 11.4% | 8.6% | 1.4% | 23.6% | 15.6% | 9.4% | 23.7% | 4.2% | 32.1% | 22.2% | 23.0% |
| lifetime and support | 2.6% | 2.6% | 2.2% | 2.3% | 2.6% | 78.9% | 1.0% | 2.5% | 2.8% | 2.2% | 34.8% | 1.2% | 1.2% | 1.0% |
| write: delivery and framing walk | 0.6% | 1.3% | 13.0% | 15.6% | 26.5% | 2.0% | 17.0% | 1.8% | 8.3% | 2.4% | 4.3% | 4.1% | 15.4% | 2.9% |
| value storage and equality | 6.8% | 8.2% | 6.1% | 6.7% | 4.6% | 0.6% | 14.8% | 8.1% | 26.1% | 8.5% | 2.0% | 16.3% | 13.6% | 9.3% |
| outputs: emit and land | — | — | — | — | — | — | — | — | — | — | — | — | — | 27.4% |
| gathered work (`Work`) | 11.1% | 11.9% | 10.1% | 9.4% | 7.1% | 1.0% | 3.9% | 11.6% | 7.0% | 9.7% | 2.9% | 4.2% | 3.7% | 3.0% |
| run start | 11.4% | 11.6% | 9.5% | 8.8% | 4.9% | 1.0% | 3.4% | 11.3% | 6.1% | 9.2% | 2.7% | 3.7% | 3.2% | 2.7% |
| epoch tokens | 7.2% | 7.3% | 6.9% | 7.7% | 5.4% | 0.8% | 5.0% | 6.9% | 5.4% | 9.8% | 2.4% | 5.5% | 4.7% | 4.2% |
| run poll scaffolding | 9.1% | 9.2% | 7.8% | 8.0% | 8.3% | 1.2% | 3.5% | 9.0% | 6.1% | 7.4% | 3.4% | 4.0% | 3.2% | 3.1% |
| sub-nodes | — | — | — | — | — | 0.1% | 12.5% | 1.4% | — | — | 6.1% | 11.0% | 17.6% | 11.8% |
| harness | 0.4% | 0.7% | 0.4% | 0.7% | 1.7% | 9.5% | 3.1% | 0.8% | 5.8% | 1.1% | 28.0% | 4.0% | 3.2% | 9.7% |

By the kind of source the instructions came from:

| kind | deep | broad | diamonds | tree | avoidable | create | store | store-all | split | projections | store-create | cell | store-outputs | cell-outputs |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| collections and moves | 35.5% | 33.7% | 36.1% | 35.8% | 37.5% | 34.6% | 35.1% | 33.9% | 30.1% | 34.1% | 30.7% | 33.7% | 34.1% | 28.6% |
| memcpy | 4.6% | 5.0% | 4.1% | 4.1% | 4.3% | 2.4% | 2.0% | 4.5% | 3.3% | 4.2% | 4.3% | 2.4% | 1.7% | 1.5% |
| atomics and `Arc` counts | 6.4% | 7.0% | 6.7% | 6.1% | 5.8% | 9.0% | 10.7% | 6.9% | 8.2% | 7.7% | 5.4% | 10.3% | 10.6% | 9.5% |
| allocator | 1.0% | 0.8% | 4.4% | 6.3% | 10.7% | 27.4% | 5.0% | 1.0% | 5.9% | 6.5% | 28.4% | 5.7% | 5.2% | 17.7% |
| locks and once cells | 1.6% | 1.9% | 1.5% | 1.6% | 1.3% | 2.0% | 4.1% | 1.7% | 5.7% | 2.3% | 4.0% | 4.5% | 4.1% | 3.2% |

### Findings

1. **rc.3 costs 0.9–5.9% more instructions than rc.2 on every case rc.2 had**, and 0–6% more time, all
   within noise by the overlap rule (table below). Two causes account for most of it:
   - **A read goes through a place.** A handle holds a `Place` (a node's own value, or an output), and
     `get()` calls `Place::read_or_panic`, which is not inlined, then `Node::read`: in `store` 2 560 + 4 224
     instructions for the 128 reads against rc.2's 5 412, about 11 more per read. It is most of
     `store-split`'s +1 659 and of `store`'s and `cell`'s.
   - **The node record grew by a fat pointer** (`outputs: Box<[…]>`, 16 bytes), and `create`'s extra
     2.8 million instructions per 1 000 nodes are in the allocator (`_int_malloc` +1.70 M,
     `malloc_consolidate` +0.40 M, `unlink_chunk` +0.21 M) with the same 31 568 allocations: the
     record's allocation now takes glibc's slower path.
2. **A source output costs what a sub-node did.** `store-outputs` is 61 705 instructions, `store` 57 960, both
   4 reader runs; at one CPU both take 8.9–9.0 µs and 17 allocations. A write of one output still visits
   every reader of the host-node: `release_children` 10 517 and `Ports::stamp_for` 10 752 (84 per child,
   against `store`'s 56: an output's reader reads its sub-node and the two status stamps ones), and the framing
   walk frames all 128 (delivery 9 523).
3. **Emitting costs about 790 instructions an output.** `cell-outputs` emits all 32 outputs every run, as
   `cell` computes all 32 sub-nodes: 92 261 instructions against 65 809, 12.8 µs against 10.3 µs at one CPU,
   and 89 allocations against 18. `outputs: emit and land` is 25 241 of it: each emit boxes its value in
   an `Arc<dyn Any>`, which landing unwraps and boxes again in an `Arc<T>`, before the output's comparator
   finds 31 of the 32 equal and drops the new box; each emit also locks the output's change sender to
   find no stream.
4. **Readers of unchanged outputs are the rest of a host-node's write.** As for sub-nodes (round one's
   finding 2), the 124 readers of unchanged outputs cost about as much as the 4 that rerun.
5. **rc.2's profile otherwise holds.** A run costs 4 250–5 000 instructions whatever the shape; the fast
   path and run tasks are 23–33% of every synchronous case; `create` is 79% lifetime support; reads,
   tokens and run scaffolding are where rc.2 left them.

## Time, tail and allocations on this machine

Medians of five interleaved repeats on one CPU, rc.2 against rc.3; the 99th percentile of single
iterations, and allocations per iteration:

| case | rc.2 | rc.3 | ratio | p99 rc.2 / rc.3 | allocations |
|---|---:|---:|---:|---|---:|
| deep | 48.9 µs | 50.6 µs | 1.04 ≈ | 72.5 / 75.1 µs | 16.3 |
| broad | 523 µs | 539 µs | 1.03 ≈ | 609 / 627 µs | 85.5 |
| diamonds | 17.5 µs | 18.1 µs | 1.04 ≈ | 34.7 / 35.3 µs | 28.6 |
| tree | 5.2 µs | 5.3 µs | 1.03 ≈ | 7.4 / 8.4 µs | 12.1 |
| avoidable | 1.2 µs | 1.2 µs | 1.02 ≈ | 1.4 / 1.6 µs | 7.0 |
| create | 6.21 ms | 6.48 ms | 1.04 ≈ | 7.30 / 7.01 ms | 31 568 |
| parallel | 2.05 ms | 2.05 ms | 1.00 ≈ | 2.33 / 2.18 ms | 23 |
| store | 8.7 µs | 9.0 µs | 1.03 ≈ | 22.3 / 23.0 µs | 17 |
| store-all | 64.2 µs | 68.4 µs | 1.06 ≈ | 84.7 / 86.2 µs | 27 |
| store-split | 5.3 µs | 5.4 µs | 1.03 ≈ | 7.9 / 8.1 µs | 11 |
| store-projections | 24.2 µs | 25.0 µs | 1.03 ≈ | 41.8 / 41.9 µs | 56.7 |
| store-create | 576 µs | 591 µs | 1.03 ≈ | 1.03 / 1.07 ms | 2 148 |
| cell | 10.0 µs | 10.2 µs | 1.03 ≈ | 25.9 / 25.6 µs | 18 |

| case (rc.3, one CPU, three runs) | median | p99 | allocations |
|---|---:|---:|---:|
| store | 8.9 µs | 23.0 µs | 17 |
| store-outputs | 9.0 µs | 23.0 µs | 17 |
| cell | 10.3 µs | 25.4 µs | 18 |
| cell-outputs | 12.8 µs | 28.5–29.2 µs | 89 |

6. **The tail of a host-node's write is the store's**: p99 2.5–2.6× the median for `store-outputs` and
   `cell-outputs`, as for `store` and `cell` (round one's finding 8, still unexplained).

## Caveats

- Instruction counts are on one CPU; locked instructions and traffic between cores cost more than their
  count, so a change aimed at them is judged by time.
- Under valgrind the fast path's 50 µs slice expires after a few runs, so callgrind sees more task spawns
  than a native run.
- One guest with two vCPUs and a noisy neighbour: identical builds differ by up to 15% here. The tables
  frame the gaps; experiments are judged by the protocol's overlap rule.
- `diamonds` and `tree` run counts per write are approximate, so are their per-run figures.
