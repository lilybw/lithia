<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: adopted

Engine this checkout at 4242d1253fa5055a37981909664e9cc70954342e, on vm (Intel(R) Xeon(R) Processor @ 2.10GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 23:49 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- Largest phases by mean share of instructions: lifetime and support 15%, releases and decide 14%, value storage and equality 10%.
- Hottest function: Place::read_or_panic, 6.1% of instructions on average and 25% of store-split.
- broad: 10.0 of its 14.0 allocations an iteration come from propagate::release_children (propagate.rs:158).
- diamonds: 10.0 of its 19.0 allocations an iteration come from propagate::release_children (propagate.rs:158).
- store-all: 7.0 of its 15.0 allocations an iteration come from propagate::release_children (propagate.rs:158).
- store-projections: 33.0 of its 41.0 allocations an iteration come from Subscribers::live (sched.rs:711).

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| deep | 60.8 µs | 60.4 µs | 358 317 | 5.9 | 3 663 | 11 205 | 1.0 |  |  |
| broad | 593.2 µs | 647.8 µs | 3 552 027 | 6.0 | 36 649 | 75 759 | 14.0 |  |  |
| diamonds | 22.6 µs | 22.2 µs | 134 580 | 5.9 | 1 295 | 4 191 | 19.0 |  |  |
| tree | 6.5 µs | 6.4 µs | 37 435 | 5.8 | 357 | 1 473 | 4.0 |  |  |
| avoidable | 1.7 µs | 1.6 µs | 8 262 | 4.9 | 92.1 | 718 | 1.0 |  |  |
| create | 2.39 ms | 2.80 ms | 14 482 727 | 6.0 | 126 142 | 222 316 | 14 024 |  |  |
| parallel | 2.77 ms | 1.57 ms |  |  |  |  | 8.0 |  |  |
| store | 4.5 µs | 4.7 µs | 32 112 | 7.1 | 225 | 1 281 | 4.0 |  |  |
| store-all | 83.0 µs | 137.9 µs | 472 737 | 5.7 | 5 253 | 12 332 | 15.0 |  |  |
| store-split | 4.1 µs | 4.5 µs | 29 564 | 7.1 | 203 | 1 120 | 4.0 |  |  |
| store-projections | 28.6 µs | 37.9 µs | 163 177 | 5.7 | 1 909 | 5 694 | 41.0 |  |  |
| store-create | 300.3 µs | 468.3 µs | 1 844 002 | 6.1 | 16 526 | 31 788 | 1 710 |  |  |
| cell | 10.3 µs | 11.2 µs | 60 312 | 5.8 | 756 | 3 144 | 4.0 |  |  |
| store-outputs | 4.3 µs | 4.5 µs | 31 762 | 7.4 | 200 | 1 317 | 4.0 |  |  |
| cell-outputs | 10.8 µs | 12.6 µs | 66 550 | 6.1 | 743 | 3 313 | 6.0 |  |  |
| write-loop | 9.08 ms | 9.66 ms | 56 638 990 | 6.2 | 402 133 | 1 792 892 | 55 533 |  |  |
| hub-drop | 25.01 ms | 24.06 ms | 140 439 154 | 5.6 | 1 225 998 | 1 913 185 | 130 074 |  |  |
| rerun-children | 30.79 ms | 30.98 ms | 136 761 578 | 4.4 | 1 576 055 | 2 657 647 | 100 081 |  |  |
| create-writer | 2.34 ms | 2.36 ms | 14 495 071 | 6.2 | 126 142 | 222 749 | 14 024 |  |  |
| mesh-create | 1.27 ms | 2.01 ms | 6 197 679 | 4.9 | 43 286 | 57 557 | 5 447 |  |  |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
