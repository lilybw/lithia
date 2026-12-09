<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: counted-inline

Engine ad56066 at ad5606603e53984d2046a4e058e3c6bdc6444181, on vm (Intel(R) Xeon(R) Processor @ 2.10GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-09 23:24 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- mesh-create spends 11% of its CPU time in the kernel, with 141 thread switches an iteration: look at what wakes threads.
- Largest phases by mean share of instructions: lifetime and support 27%, fast path and run tasks 12%, releases and decide 9%.
- Hottest function: _int_malloc, 5.9% of instructions on average and 9% of rerun-children.
- deep: 8.6 of its 16.3 allocations an iteration come from Held::append (epoch.rs:152).
- broad: 50.7 of its 85.4 allocations an iteration come from Held::append (epoch.rs:152).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| create | 2.14 ms | 2.09 ms | 15 416 645 | 7.2 | 139 175 | 260 559 | 15 087 |  | 0.0 |
| store-create | 285.1 µs | 445.1 µs | 2 113 834 | 7.4 | 18 193 | 31 915 | 2 255 |  | 0.0 |
| create-writer | 2.17 ms | 2.13 ms | 15 424 970 | 7.1 | 139 175 | 260 456 | 15 086 |  | 0.0 |
| write-loop | 9.70 ms | 10.31 ms | 71 818 218 | 7.4 | 531 657 | 2 223 455 | 83 092 | 0.3% | 0.0 |
| hub-drop | 22.02 ms | 24.38 ms | 150 355 627 | 6.8 | 1 266 242 | 2 083 322 | 132 296 |  | 0.0 |
| rerun-children | 29.31 ms | 34.76 ms | 146 454 825 | 5.0 | 1 586 307 | 3 028 679 | 102 303 |  | 0.1 |
| mesh-create | 1.01 ms | 2.06 ms | 6 220 867 | 6.2 | 41 213 | 55 497 | 5 742 | 11% | 141 |
| deep | 60.1 µs | 61.3 µs | 432 952 | 7.2 | 4 678 | 16 894 | 16.3 |  | 0.0 |
| broad | 648.1 µs | 968.3 µs | 4 260 228 | 6.6 | 50 681 | 102 997 | 85.4 | 0.0% | 0.0 |
| store | 10.8 µs | 10.9 µs | 58 519 | 5.4 | 1 263 | 3 236 | 17.0 |  | 0.0 |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
