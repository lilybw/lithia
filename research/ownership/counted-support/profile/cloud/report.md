<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: counted

Engine 6854c05 at 6854c059d8885f8045f3c4b403671ff182ed429a, on vm (Intel(R) Xeon(R) Processor @ 2.10GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-09 22:48 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- store-create spends 25% of its CPU time in the kernel, with 301 thread switches an iteration: look at what wakes threads.
- store-create runs 2.8 instructions a nanosecond against a typical 5.5: its time is not in its instructions (stalls, the kernel or waiting).
- write-loop spends 15% of its CPU time in the kernel, with 3,101 thread switches an iteration: look at what wakes threads.
- hub-drop spends 21% of its CPU time in the kernel, with 12,510 thread switches an iteration: look at what wakes threads.
- mesh-create spends 12% of its CPU time in the kernel, with 211 thread switches an iteration: look at what wakes threads.
- Largest phases by mean share of instructions: lifetime and support 28%, fast path and run tasks 12%, releases and decide 9%.
- Hottest function: _int_malloc, 5.8% of instructions on average and 9% of rerun-children.
- deep: 8.6 of its 16.3 allocations an iteration come from Held::append (epoch.rs:152).
- broad: 50.7 of its 85.4 allocations an iteration come from Held::append (epoch.rs:152).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| create | 2.23 ms | 8.08 ms | 15 564 374 | 7.0 | 143 193 | 262 220 | 14 487 | 0.4% | 4.6 |
| store-create | 814.1 µs | 691.9 µs | 2 239 159 | 2.8 | 19 254 | 40 520 | 2 255 | 25% | 301 |
| create-writer | 2.27 ms | 7.26 ms | 15 570 361 | 6.9 | 143 194 | 263 352 | 15 087 | 0.5% | 4.4 |
| write-loop | 14.24 ms | 23.03 ms | 73 081 753 | 5.1 | 540 300 | 2 140 812 | 83 093 | 15% | 3 101 |
| hub-drop | 45.79 ms | 52.93 ms | 159 892 515 | 3.5 | 1 348 236 | 2 670 102 | 132 297 | 21% | 12 510 |
| rerun-children | 36.33 ms | 43.46 ms | 147 451 164 | 4.1 | 1 588 551 | 2 877 006 | 103 385 | 0.9% | 554 |
| mesh-create | 1.10 ms | 2.48 ms | 6 216 695 | 5.7 | 41 276 | 56 047 | 5 804 | 12% | 211 |
| deep | 60.8 µs | 60.4 µs | 432 168 | 7.1 | 4 678 | 15 260 | 16.3 |  | 0.0 |
| broad | 643.4 µs | 877.6 µs | 4 255 272 | 6.6 | 50 701 | 98 408 | 85.5 | 0.0% | 0.0 |
| store | 10.9 µs | 11.0 µs | 58 294 | 5.4 | 1 262 | 3 220 | 17.0 |  | 0.0 |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
