<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: r4-on-o12

Engine b1f3d518f5b1cc991c8cc8ebae92d78e4d04854b at b1f3d518f5b1cc991c8cc8ebae92d78e4d04854b, on vm (Intel(R) Xeon(R) Processor @ 2.30GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 09:15 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- store-create runs 4.0 instructions a nanosecond against a typical 7.3: its time is not in its instructions (stalls, the kernel or waiting).
- Largest phases by mean share of instructions: fast path and run tasks 20%, releases and decide 14%, value storage and equality 11%.
- Value storage and equality holds 35% of locked instructions against 11% of instructions: it matters more at many cores than its instructions say.
- Hottest function: propagate::release_children, 4.7% of instructions on average and 16% of cell.

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 50.5 µs | 55.6 µs | 434 136 | 8.6 | 4 578 | 2 487 | 16.3 |  |  |
| broad | 554.2 µs | 809.7 µs | 4 264 845 | 7.7 | 50 793 | 48 289 | 85.4 |  |  |
| diamonds | 18.1 µs | 18.1 µs | 157 258 | 8.7 | 1 649 | 901 | 28.6 |  |  |
| tree | 5.4 µs | 6.0 µs | 45 162 | 8.4 | 475 | 322 | 12.1 |  |  |
| avoidable | 1.2 µs | 1.3 µs | 10 072 | 8.3 | 113 | 119 | 7.0 |  |  |
| create | 7.43 ms | 14.44 ms | 47 153 009 | 6.3 | 751 036 | 345 142 | 31 568 |  |  |
| parallel | 2.13 ms | 1.22 ms |  |  |  |  | 23.0 |  |  |
| store | 5.7 µs | 7.5 µs | 35 371 | 6.2 | 760 | 868 | 12.0 |  |  |
| store-all | 66.9 µs | 122.2 µs | 559 119 | 8.4 | 6 537 | 6 690 | 27.0 |  |  |
| store-split | 5.4 µs | 6.4 µs | 32 669 | 6.0 | 764 | 659 | 11.0 |  |  |
| store-projections | 25.2 µs | 26.1 µs | 193 132 | 7.7 | 2 594 | 3 502 | 56.7 |  |  |
| store-create | 590.5 µs | 659.5 µs | 2 344 739 | 4.0 | 21 348 | 21 221 | 2 148 |  |  |
| cell | 10.4 µs | 11.0 µs | 66 727 | 6.4 | 1 444 | 2 710 | 18.0 |  |  |
| store-outputs | 5.7 µs | 6.0 µs | 36 620 | 6.4 | 770 | 902 | 12.0 |  |  |
| cell-outputs | 12.9 µs | 25.4 µs | 90 363 | 7.0 | 1 586 | 3 096 | 89.0 |  |  |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
