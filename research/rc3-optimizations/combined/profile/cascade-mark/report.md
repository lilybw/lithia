<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: cascade-mark

Engine 3b5ab30 at 3b5ab3036710159b28ea5dd49b885f2d9b5f7ac8, on vm (Intel(R) Xeon(R) Processor @ 2.10GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 20:02 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- Largest phases by mean share of instructions: lifetime and support 26%, releases and decide 9%, write: delivery and framing walk 7%.
- Hottest function: _int_malloc, 5.5% of instructions on average and 10% of rerun-children.
- broad: 10.0 of its 14.0 allocations an iteration come from propagate::release_children (propagate.rs:158).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| write-loop | 9.01 ms | 9.64 ms | 56 638 754 | 6.3 | 402 133 | 1 786 189 | 55 533 |  |  |
| hub-drop | 24.37 ms | 25.21 ms | 140 437 551 | 5.8 | 1 225 998 | 1 682 308 | 130 074 |  |  |
| mesh-create | 1.26 ms | 2.11 ms | 6 188 051 | 4.9 | 43 198 | 57 194 | 5 458 |  |  |
| create-writer | 2.36 ms | 2.37 ms | 14 495 115 | 6.1 | 126 143 | 239 001 | 14 024 |  |  |
| rerun-children | 28.39 ms | 28.38 ms | 136 763 147 | 4.8 | 1 576 055 | 2 496 276 | 100 081 |  |  |
| deep | 59.5 µs | 59.7 µs | 358 398 | 6.0 | 3 663 | 9 396 | 1.0 |  |  |
| broad | 623.1 µs | 607.8 µs | 3 552 028 | 5.7 | 36 649 | 81 940 | 14.0 |  |  |
| store | 4.5 µs | 4.7 µs | 32 111 | 7.1 | 225 | 1 287 | 4.0 |  |  |
| create | 2.31 ms | 2.41 ms | 14 482 725 | 6.3 | 126 140 | 239 120 | 14 024 |  |  |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
