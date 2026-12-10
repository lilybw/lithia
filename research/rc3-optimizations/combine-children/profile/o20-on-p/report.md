<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: o20-on-p

Engine 28480af at 28480afc4036172a10996b087fdff1f9f0de42bc, on vm (Intel(R) Xeon(R) Processor @ 2.30GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 09:10 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- Largest phases by mean share of instructions: fast path and run tasks 20%, releases and decide 14%, value storage and equality 11%.
- Value storage and equality holds 35% of locked instructions against 11% of instructions: it matters more at many cores than its instructions say.
- Hottest function: propagate::release_children, 4.7% of instructions on average and 17% of cell.
- deep: 8.6 of its 16.3 allocations an iteration come from Held::append (epoch.rs:152).
- broad: 50.7 of its 77.4 allocations an iteration come from Held::append (epoch.rs:152).
- store-projections: 33.0 of its 53.7 allocations an iteration come from Subscribers::live (sched.rs:672).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 51.8 µs | 54.1 µs | 434 201 | 8.4 | 4 678 | 2 436 | 16.3 |  |  |
| broad | 698.8 µs | 911.2 µs | 4 222 664 | 6.0 | 50 681 | 48 229 | 77.4 |  |  |
| diamonds | 26.9 µs | 23.3 µs | 157 303 | 5.9 | 1 649 | 824 | 28.6 |  |  |
| tree | 6.0 µs | 5.3 µs | 45 190 | 7.5 | 483 | 279 | 12.1 |  |  |
| avoidable | 1.6 µs | 1.2 µs | 10 121 | 6.4 | 113 | 27.6 | 7.0 |  |  |
| create | 6.61 ms | 15.94 ms | 47 190 889 | 7.1 | 750 734 | 357 760 | 31 567 |  |  |
| parallel | 2.06 ms | 1.24 ms |  |  |  |  | 19.0 |  |  |
| store | 6.2 µs | 6.2 µs | 35 560 | 5.7 | 770 | 805 | 12.0 |  |  |
| store-all | 69.7 µs | 169.7 µs | 557 562 | 8.0 | 6 540 | 6 649 | 27.0 |  |  |
| store-split | 6.4 µs | 5.7 µs | 32 237 | 5.0 | 762 | 542 | 11.0 |  |  |
| store-projections | 24.6 µs | 28.7 µs | 189 865 | 7.7 | 2 594 | 3 367 | 53.7 |  |  |
| store-create | 627.2 µs | 669.4 µs | 2 257 435 | 3.6 | 21 293 | 20 738 | 2 124 |  |  |
| cell | 13.2 µs | 14.1 µs | 62 739 | 4.8 | 1 431 | 2 583 | 13.0 |  |  |
| store-outputs | 7.2 µs | 8.3 µs | 34 849 | 4.8 | 767 | 799 | 12.0 |  |  |
| cell-outputs | 16.4 µs | 14.3 µs | 92 327 | 5.6 | 1 590 | 2 891 | 84.0 |  |  |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
