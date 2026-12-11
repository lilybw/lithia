<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: base

Engine this checkout at e57419cbd417962fa6ebcc8cb8dfc08a607a8b2f, on cloud (Intel(R) Xeon(R) Processor, Ubuntu 24.04.5 LTS), system allocator, 2026-12-05 12:28 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

`report.html`, with every chart and each case's detail, and `summary.json`, every figure, are in the hub's history at `617fe7a`.

## Look here first

- Store-create spends 24% of its CPU time in the kernel, with 290 thread switches an iteration: look at what wakes threads.
- Store-create runs 3.6 instructions a nanosecond against a typical 7.7: its time is not in its instructions (stalls, the kernel or waiting).
- Largest phases by mean share of instructions: fast path and run tasks 19%, releases and decide 16%, lifetime and support 10%.
- Value storage and equality holds 32% of locked instructions against 9% of instructions: it matters more at many cores than its instructions say.
- Hottest function: propagate::release_children, 6.9% of instructions on average and 18% of store.
- Deep: 8.6 of its 16.3 allocations an iteration come from Held::append (epoch.rs:152).
- Broad: 50.7 of its 85.4 allocations an iteration come from Held::append (epoch.rs:152).
- Store-projections: 32.0 of its 56.7 allocations an iteration come from Subscribers::live (sched.rs:635).
- node! takes 0.86–7.04 ms to check an invocation; outputs costs most, its largest share in type check (2.98 ms).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 50.1 µs | 50.1 µs | 434 257 | 8.7 | 4 678 | 2 411 | 16.3 | 0.6% | 0.0 |
| broad | 532.3 µs | 760.3 µs | 4 264 501 | 8.0 | 50 677 | 49 151 | 85.5 |  | 0.0 |
| diamonds | 18.1 µs | 18.4 µs | 157 582 | 8.7 | 1 649 | 831 | 28.6 |  | 0.0 |
| tree | 5.3 µs | 5.3 µs | 44 904 | 8.5 | 483 | 311 | 12.1 |  | 0.0 |
| avoidable | 1.2 µs | 1.2 µs | 10 035 | 8.3 | 113 | 119 | 7.0 |  | 0.0 |
| create | 6.51 ms | 14.22 ms | 49 849 887 | 7.7 | 750 733 | 374 665 | 30 568 |  | 6.3 |
| parallel | 2.05 ms | 1.16 ms |  |  |  |  | 23.0 |  |  |
| store | 8.9 µs | 9.0 µs | 58 331 | 6.6 | 1 262 | 2 489 | 17.0 |  | 0.0 |
| store-all | 66.8 µs | 133.9 µs | 558 284 | 8.4 | 6 539 | 6 648 | 27.0 | 0.6% | 0.0 |
| store-split | 5.4 µs | 5.5 µs | 32 537 | 6.0 | 764 | 567 | 11.0 |  | 0.0 |
| store-projections | 24.9 µs | 25.5 µs | 193 166 | 7.7 | 2 595 | 3 474 | 56.6 | 0.0% | 0.0 |
| store-create | 631.0 µs | 702.3 µs | 2 287 934 | 3.6 | 21 333 | 20 606 | 2 148 | 24% | 290 |
| cell | 10.2 µs | 10.8 µs | 65 397 | 6.4 | 1 430 | 2 763 | 18.0 |  | 0.0 |
| store-outputs | 9.0 µs | 8.9 µs | 61 591 | 6.9 | 1 263 | 2 499 | 17.0 |  | 0.0 |
| cell-outputs | 13.0 µs | 13.6 µs | 92 394 | 7.1 | 1 594 | 3 044 | 89.0 | 0.6% | 0.0 |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)

## Compiling node!

Per invocation, from a crate of many copies of each form against one without.

![Milliseconds to check one node! invocation](charts/compile.svg)

| form | check, ms | expand | type check | borrow check | release build, ms | expands to, lines | bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| source: a source node of a value | 0.86 | 0.24 | 0.34 | 0.16 | 6.28 | 40 | 1 551 |
| derived: a derived node of one parent | 2.43 | 0.50 | 0.57 | 1.14 | 10.22 | 53 | 2 057 |
| derived-4: a derived node of four parents | 3.43 | 0.85 | 0.79 | 1.36 | 14.96 | 88 | 3 613 |
| options: a derived node with `equals` | 2.56 | 0.55 | 0.61 | 1.19 | 11.32 | 46 | 1 887 |
| async: an async derived node | 4.04 | 0.72 | 0.87 | 2.13 | 16.86 | 59 | 2 405 |
| generator: a generator | 4.16 | 0.68 | 0.92 | 2.22 | 18.30 | 58 | 2 376 |
| keyed: a keyed node made in a body | 3.41 | 0.74 | 0.77 | 1.51 | 13.59 | 74 | 3 133 |
| outputs: a derived node with two outputs it emits | 7.04 | 1.43 | 2.98 | 1.91 | 24.76 | 147 | 7 175 |
| fields: two source fields and a derived one | 4.76 | 1.08 | 1.32 | 1.71 | 19.31 | 134 | 5 498 |
| source-host: a source node with two outputs | 4.41 | 0.91 | 2.31 | 0.73 | 19.57 | 118 | 5 647 |
