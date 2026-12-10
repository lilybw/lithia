<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: counted-repaired

Engine 4975979 at 4975979407ab4316a94f0fda726b46f4764dbf83, on vm (Intel(R) Xeon(R) Processor @ 2.30GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 13:10 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- rerun-children runs 4.6 instructions a nanosecond against a typical 8.0: its time is not in its instructions (stalls, the kernel or waiting).
- mesh-create spends 13% of its CPU time in the kernel, with 136 thread switches an iteration: look at what wakes threads.
- Largest phases by mean share of instructions: lifetime and support 28%, fast path and run tasks 9%, releases and decide 9%.
- Hottest function: _int_malloc, 5.9% of instructions on average and 9% of rerun-children.
- deep: 8.6 of its 16.3 allocations an iteration come from Held::append (epoch.rs:152).
- broad: 50.7 of its 85.4 allocations an iteration come from Held::append (epoch.rs:152).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| create | 1.81 ms | 1.72 ms | 15 434 976 | 8.5 | 139 175 | 102 497 | 15 086 |  | 0.0 |
| store-create | 244.9 µs | 339.5 µs | 2 122 776 | 8.7 | 18 192 | 18 425 | 2 255 |  | 0.0 |
| create-writer | 1.74 ms | 1.73 ms | 15 461 769 | 8.9 | 139 174 | 102 109 | 15 087 | 0.7% | 0.0 |
| write-loop | 9.09 ms | 10.51 ms | 75 683 400 | 8.3 | 584 655 | 538 112 | 85 092 |  | 0.0 |
| hub-drop | 20.95 ms | 19.91 ms | 150 663 856 | 7.2 | 1 266 246 | 1 126 290 | 132 296 |  | 0.1 |
| rerun-children | 31.85 ms | 31.09 ms | 146 346 605 | 4.6 | 1 616 303 | 1 447 317 | 102 303 | 0.0% | 0.1 |
| mesh-create | 883.3 µs | 2.01 ms | 6 835 389 | 7.7 | 50 162 | 31 130 | 5 625 | 13% | 136 |
| deep | 52.7 µs | 50.1 µs | 432 438 | 8.2 | 4 678 | 2 422 | 16.3 |  | 0.0 |
| broad | 548.6 µs | 713.3 µs | 4 254 431 | 7.8 | 50 681 | 48 717 | 85.3 |  | 0.0 |
| store | 9.1 µs | 9.8 µs | 58 562 | 6.4 | 1 263 | 2 497 | 17.0 | 0.4% | 0.0 |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
