<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: p-vs-base

Engine 104dfa3723f94244c67701e0859f4e2e2e618469 at 104dfa3723f94244c67701e0859f4e2e2e618469, on vm (Intel(R) Xeon(R) Processor @ 2.30GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 08:57 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- store-create runs 3.0 instructions a nanosecond against a typical 6.6: its time is not in its instructions (stalls, the kernel or waiting).
- Largest phases by mean share of instructions: fast path and run tasks 20%, releases and decide 14%, value storage and equality 11%.
- Value storage and equality holds 35% of locked instructions against 11% of instructions: it matters more at many cores than its instructions say.
- Hottest function: propagate::release_children, 4.6% of instructions on average and 16% of cell.

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 68.1 µs | 52.3 µs | 434 898 | 6.4 | 4 566 | 2 573 | 16.3 |  |  |
| broad | 541.3 µs | 1.26 ms | 4 274 011 | 7.9 | 50 808 | 48 232 | 85.4 |  |  |
| diamonds | 19.3 µs | 22.7 µs | 157 579 | 8.2 | 1 649 | 927 | 28.6 |  |  |
| tree | 6.0 µs | 7.2 µs | 45 282 | 7.5 | 470 | 418 | 12.1 |  |  |
| avoidable | 1.2 µs | 1.6 µs | 10 133 | 8.1 | 113 | 172 | 7.0 |  |  |
| create | 6.58 ms | 14.61 ms | 47 200 906 | 7.2 | 751 032 | 339 784 | 31 570 |  |  |
| parallel | 2.06 ms | 1.28 ms |  |  |  |  | 23.0 |  |  |
| store | 5.8 µs | 6.6 µs | 36 379 | 6.3 | 768 | 939 | 12.0 |  |  |
| store-all | 73.0 µs | 132.0 µs | 559 926 | 7.7 | 6 540 | 6 765 | 27.0 |  |  |
| store-split | 7.2 µs | 5.7 µs | 32 687 | 4.6 | 763 | 679 | 11.0 |  |  |
| store-projections | 31.1 µs | 27.0 µs | 193 582 | 6.2 | 2 596 | 3 557 | 56.7 |  |  |
| store-create | 786.7 µs | 1.11 ms | 2 334 156 | 3.0 | 21 317 | 21 091 | 2 148 |  |  |
| cell | 10.3 µs | 14.8 µs | 65 721 | 6.4 | 1 422 | 2 857 | 18.0 |  |  |
| store-outputs | 5.7 µs | 5.8 µs | 36 172 | 6.4 | 768 | 971 | 12.0 |  |  |
| cell-outputs | 13.6 µs | 17.6 µs | 93 576 | 6.9 | 1 593 | 3 087 | 89.0 |  |  |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
