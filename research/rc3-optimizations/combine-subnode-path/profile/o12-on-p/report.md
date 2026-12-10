<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: o12-on-p

Engine 46249af12d88cdfedc404ed48c408676632c1cbe at 46249af12d88cdfedc404ed48c408676632c1cbe, on vm (Intel(R) Xeon(R) Processor @ 2.30GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 09:06 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- store-create runs 3.6 instructions a nanosecond against a typical 6.3: its time is not in its instructions (stalls, the kernel or waiting).
- Largest phases by mean share of instructions: fast path and run tasks 20%, releases and decide 14%, value storage and equality 11%.
- Value storage and equality holds 35% of locked instructions against 11% of instructions: it matters more at many cores than its instructions say.
- Hottest function: propagate::release_children, 4.6% of instructions on average and 16% of cell.

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 52.1 µs | 51.2 µs | 434 128 | 8.3 | 4 577 | 2 512 | 16.3 |  |  |
| broad | 701.1 µs | 819.9 µs | 4 263 165 | 6.1 | 49 672 | 48 355 | 85.3 |  |  |
| diamonds | 23.2 µs | 19.8 µs | 157 266 | 6.8 | 1 649 | 888 | 28.6 |  |  |
| tree | 7.4 µs | 5.5 µs | 45 174 | 6.1 | 486 | 360 | 12.1 |  |  |
| avoidable | 1.3 µs | 1.6 µs | 10 055 | 7.9 | 113 | 95.8 | 7.0 |  |  |
| create | 8.71 ms | 14.71 ms | 47 132 508 | 5.4 | 749 738 | 345 053 | 31 568 |  |  |
| parallel | 2.14 ms | 1.34 ms |  |  |  |  | 23.0 |  |  |
| store | 5.9 µs | 8.7 µs | 36 136 | 6.1 | 760 | 901 | 12.0 |  |  |
| store-all | 68.5 µs | 146.9 µs | 559 246 | 8.2 | 6 540 | 6 705 | 27.0 |  |  |
| store-split | 6.4 µs | 5.6 µs | 32 350 | 5.1 | 763 | 643 | 11.0 |  |  |
| store-projections | 25.4 µs | 28.1 µs | 193 581 | 7.6 | 2 597 | 3 547 | 56.6 |  |  |
| store-create | 648.3 µs | 1.00 ms | 2 339 783 | 3.6 | 21 337 | 21 082 | 2 148 |  |  |
| cell | 10.3 µs | 14.0 µs | 65 605 | 6.4 | 1 296 | 2 712 | 18.0 |  |  |
| store-outputs | 5.8 µs | 6.7 µs | 36 006 | 6.2 | 765 | 896 | 12.0 |  |  |
| cell-outputs | 13.1 µs | 18.2 µs | 93 096 | 7.1 | 1 591 | 3 052 | 89.0 |  |  |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
