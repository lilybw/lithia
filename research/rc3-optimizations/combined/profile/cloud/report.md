<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: rc3-adopted

Engine verify/rc3-adoption at c02e6b4d3fa0ad0fb6a018bcdc905cfefa3c3ab9, on vm (x86_64, Linux-6.18.44-fc-v1478-x86_64-with-glibc2.39), system allocator, 2026-12-10 14:55 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- Largest phases by mean share of instructions: releases and decide 17%, value storage and equality 13%, fast path and run tasks 12%.
- Hottest function: Place::read_or_panic, 8.3% of instructions on average and 25% of store-split.
- broad: 10.0 of its 14.0 allocations an iteration come from propagate::release_children (propagate.rs:158).
- diamonds: 10.0 of its 19.0 allocations an iteration come from propagate::release_children (propagate.rs:158).
- store-all: 7.0 of its 15.0 allocations an iteration come from propagate::release_children (propagate.rs:158).
- store-projections: 33.0 of its 41.0 allocations an iteration come from Subscribers::live (sched.rs:711).
- node! takes 1.20–6.46 ms to check an invocation; outputs costs most, its largest share in type check (2.64 ms).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 39.9 µs | 40.2 µs | 356 653 | 8.9 | 3 663 | 2 208 | 1.0 |  | 0.0 |
| broad | 404.6 µs | 477.4 µs | 3 532 090 | 8.7 | 36 648 | 45 927 | 14.0 | 0.3% | 0.0 |
| diamonds | 14.6 µs | 14.6 µs | 133 792 | 9.2 | 1 296 | 788 | 19.0 | 0.0% | 0.0 |
| tree | 4.2 µs | 4.2 µs | 37 289 | 8.9 | 358 | 326 | 4.0 | 0.0% | 0.0 |
| avoidable | 1.0 µs | 1.0 µs | 8 287 | 8.0 | 91.9 | 110 | 1.0 |  | 0.0 |
| create | 1.59 ms | 1.62 ms | 14 454 626 | 9.1 | 126 141 | 98 439 | 14 024 | 0.0% | 0.0 |
| parallel | 2.04 ms | 1.15 ms |  |  |  |  | 8.0 |  |  |
| store | 3.1 µs | 3.2 µs | 32 097 | 10.3 | 225 | 557 | 4.0 | 0.8% | 0.0 |
| store-all | 55.1 µs | 96.8 µs | 470 253 | 8.5 | 5 253 | 6 169 | 15.0 |  | 0.0 |
| store-split | 2.8 µs | 2.9 µs | 29 561 | 10.4 | 203 | 440 | 4.0 | 0.5% | 0.0 |
| store-projections | 19.7 µs | 20.0 µs | 162 247 | 8.2 | 1 909 | 3 115 | 41.0 |  | 0.0 |
| store-create | 202.0 µs | 302.9 µs | 1 841 151 | 9.1 | 16 525 | 17 484 | 1 710 | 1.3% | 0.0 |
| cell | 6.7 µs | 7.2 µs | 60 032 | 8.9 | 756 | 2 298 | 4.0 |  | 0.0 |
| store-outputs | 3.0 µs | 3.0 µs | 31 796 | 10.7 | 200 | 652 | 4.0 |  | 0.0 |
| cell-outputs | 7.2 µs | 7.8 µs | 66 252 | 9.2 | 743 | 2 672 | 6.0 | 0.0% | 0.0 |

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
| source: a source node of a value | 1.20 | 0.30 | 0.47 | 0.25 | 1.60 | 40 | 1 551 |
| derived: a derived node of one parent | 2.94 | 0.63 | 0.69 | 1.35 | 10.68 | 53 | 2 057 |
| derived-4: a derived node of four parents | 3.07 | 0.82 | 0.67 | 1.29 | 19.61 | 88 | 3 613 |
| options: a derived node with `equals` | 2.86 | 0.68 | 0.66 | 1.26 | 15.08 | 46 | 1 887 |
| async: an async derived node | 3.92 | 0.70 | 0.80 | 2.13 | 16.02 | 59 | 2 405 |
| generator: a generator | 3.81 | 0.66 | 0.82 | 2.10 | 17.97 | 58 | 2 376 |
| keyed: a keyed node made in a body | 3.12 | 0.73 | 0.67 | 1.41 | 16.50 | 74 | 3 133 |
| outputs: a derived node with two outputs it emits | 6.46 | 1.41 | 2.64 | 1.79 | 23.16 | 147 | 7 175 |
| fields: two source fields and a derived one | 5.52 | 1.18 | 1.52 | 1.91 | 14.72 | 134 | 5 498 |
| source-host: a source node with two outputs | 4.43 | 0.91 | 2.31 | 0.72 | 15.60 | 118 | 5 647 |
