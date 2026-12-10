<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: p-vs-base

Engine ac657d4 at ac657d403c4f8524451945f58386bae98aea192c, on vm (Intel(R) Xeon(R) Processor @ 2.30GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 08:59 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- store-create runs 2.9 instructions a nanosecond against a typical 7.3: its time is not in its instructions (stalls, the kernel or waiting).
- Largest phases by mean share of instructions: fast path and run tasks 20%, releases and decide 14%, value storage and equality 11%.
- Value storage and equality holds 35% of locked instructions against 11% of instructions: it matters more at many cores than its instructions say.
- Hottest function: propagate::release_children, 4.6% of instructions on average and 16% of cell.
- deep: 8.6 of its 16.3 allocations an iteration come from Held::append (epoch.rs:152).
- broad: 50.7 of its 77.4 allocations an iteration come from Held::append (epoch.rs:152).
- store-projections: 33.0 of its 53.7 allocations an iteration come from Subscribers::live (sched.rs:658).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 51.6 µs | 51.9 µs | 435 814 | 8.4 | 4 678 | 2 476 | 16.3 |  |  |
| broad | 539.6 µs | 951.3 µs | 4 246 490 | 7.9 | 50 663 | 50 132 | 77.4 |  |  |
| diamonds | 18.2 µs | 25.8 µs | 158 115 | 8.7 | 1 649 | 866 | 28.6 |  |  |
| tree | 5.7 µs | 5.8 µs | 45 485 | 7.9 | 483 | 245 | 12.1 |  |  |
| avoidable | 1.2 µs | 1.2 µs | 10 148 | 8.3 | 113 | 96.2 | 7.0 |  |  |
| create | 6.56 ms | 17.41 ms | 47 174 902 | 7.2 | 749 736 | 350 190 | 31 569 |  |  |
| parallel | 2.07 ms | 1.29 ms |  |  |  |  | 19.0 |  |  |
| store | 7.5 µs | 6.0 µs | 36 681 | 4.9 | 768 | 886 | 12.0 |  |  |
| store-all | 76.1 µs | 131.7 µs | 560 326 | 7.4 | 6 539 | 6 803 | 27.0 |  |  |
| store-split | 6.6 µs | 5.6 µs | 32 925 | 5.0 | 764 | 526 | 11.0 |  |  |
| store-projections | 31.7 µs | 26.8 µs | 190 839 | 6.0 | 2 596 | 3 507 | 53.7 |  |  |
| store-create | 813.0 µs | 604.2 µs | 2 342 168 | 2.9 | 21 362 | 21 115 | 2 143 |  |  |
| cell | 10.4 µs | 14.7 µs | 64 944 | 6.2 | 1 432 | 2 817 | 13.0 |  |  |
| store-outputs | 5.8 µs | 6.2 µs | 35 752 | 6.2 | 766 | 774 | 12.0 |  |  |
| cell-outputs | 12.8 µs | 24.1 µs | 93 923 | 7.3 | 1 588 | 3 126 | 84.0 |  |  |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
