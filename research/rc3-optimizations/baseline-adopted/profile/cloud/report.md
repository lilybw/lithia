<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: base

Engine this checkout at 4242d1253fa5055a37981909664e9cc70954342e, on vm (Intel(R) Xeon(R) Processor @ 2.10GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 23:33 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- mesh-create spends 11% of its CPU time in the kernel, with 141 thread switches an iteration: look at what wakes threads.
- Largest phases by mean share of instructions: lifetime and support 15%, releases and decide 14%, value storage and equality 10%.
- Hottest function: Place::read_or_panic, 6.1% of instructions on average and 25% of store-split.
- broad: 10.0 of its 14.0 allocations an iteration come from propagate::release_children (propagate.rs:158).
- diamonds: 10.0 of its 19.0 allocations an iteration come from propagate::release_children (propagate.rs:158).
- store-all: 7.0 of its 15.0 allocations an iteration come from propagate::release_children (propagate.rs:158).
- store-projections: 33.0 of its 41.0 allocations an iteration come from Subscribers::live (sched.rs:711).
- node! takes 1.27–8.40 ms to check an invocation; outputs costs most, its largest share in type check (3.41 ms).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 57.8 µs | 59.2 µs | 358 397 | 6.2 | 3 663 | 11 207 | 1.0 | 0.0% | 0.0 |
| broad | 580.3 µs | 577.1 µs | 3 552 041 | 6.1 | 36 649 | 75 761 | 14.0 |  | 0.0 |
| diamonds | 21.6 µs | 21.4 µs | 134 569 | 6.2 | 1 295 | 4 192 | 19.0 | 0.8% | 0.0 |
| tree | 6.3 µs | 6.3 µs | 37 462 | 6.0 | 358 | 1 474 | 4.0 | 1.1% | 0.0 |
| avoidable | 1.6 µs | 1.6 µs | 8 272 | 5.3 | 92.3 | 719 | 1.0 |  | 0.0 |
| create | 2.31 ms | 2.37 ms | 14 482 740 | 6.3 | 126 142 | 222 325 | 14 024 | 0.8% | 0.0 |
| parallel | 2.75 ms | 1.52 ms |  |  |  |  | 8.0 |  |  |
| store | 4.4 µs | 4.4 µs | 32 036 | 7.3 | 225 | 1 278 | 4.0 | 0.0% | 0.0 |
| store-all | 79.1 µs | 125.1 µs | 472 827 | 6.0 | 5 253 | 12 332 | 15.0 | 0.0% | 0.0 |
| store-split | 4.1 µs | 4.1 µs | 29 576 | 7.2 | 203 | 1 120 | 4.0 |  | 0.0 |
| store-projections | 28.7 µs | 31.6 µs | 163 189 | 5.7 | 1 910 | 5 694 | 41.0 |  | 0.0 |
| store-create | 294.7 µs | 406.0 µs | 1 843 941 | 6.3 | 16 525 | 31 782 | 1 710 |  | 0.0 |
| cell | 9.8 µs | 10.9 µs | 60 297 | 6.1 | 755 | 3 144 | 4.0 | 0.6% | 0.0 |
| store-outputs | 4.2 µs | 4.3 µs | 31 829 | 7.5 | 200 | 1 316 | 4.0 | 0.6% | 0.0 |
| cell-outputs | 10.6 µs | 11.6 µs | 66 469 | 6.2 | 743 | 3 311 | 6.0 | 0.6% | 0.0 |
| write-loop | 8.87 ms | 9.02 ms | 56 638 848 | 6.4 | 402 131 | 1 792 904 | 55 533 | 0.0% | 0.0 |
| hub-drop | 23.58 ms | 22.80 ms | 140 437 706 | 6.0 | 1 226 002 | 1 913 324 | 130 074 | 0.2% | 0.1 |
| rerun-children | 26.27 ms | 26.30 ms | 136 761 784 | 5.2 | 1 576 060 | 2 657 658 | 100 081 |  | 0.1 |
| create-writer | 2.32 ms | 2.34 ms | 14 495 037 | 6.2 | 126 140 | 222 755 | 14 024 | 0.1% | 0.0 |
| mesh-create | 1.17 ms | 1.94 ms | 6 183 179 | 5.3 | 43 258 | 56 862 | 5 476 | 11% | 141 |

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
| source: a source node of a value | 1.27 | 0.35 | 0.51 | 0.21 | 2.20 | 40 | 1 551 |
| derived: a derived node of one parent | 3.14 | 0.67 | 0.70 | 1.51 | 13.68 | 53 | 2 057 |
| derived-4: a derived node of four parents | 4.18 | 1.15 | 0.90 | 1.67 | 24.54 | 88 | 3 613 |
| options: a derived node with `equals` | 3.34 | 0.78 | 0.75 | 1.54 | 15.47 | 46 | 1 887 |
| async: an async derived node | 5.25 | 0.99 | 1.09 | 2.76 | 21.48 | 59 | 2 405 |
| generator: a generator | 5.28 | 0.92 | 1.13 | 2.82 | 25.54 | 58 | 2 376 |
| keyed: a keyed node made in a body | 4.44 | 1.03 | 1.01 | 1.93 | 20.42 | 74 | 3 133 |
| outputs: a derived node with two outputs it emits | 8.40 | 1.90 | 3.41 | 2.32 | 29.95 | 147 | 7 175 |
| fields: two source fields and a derived one | 6.31 | 1.50 | 1.73 | 2.24 | 18.27 | 134 | 5 498 |
| source-host: a source node with two outputs | 6.01 | 1.30 | 3.10 | 1.00 | 17.00 | 118 | 5 647 |
