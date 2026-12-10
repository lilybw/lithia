<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: counted-paths

Engine b3f27f6 at b3f27f64e848aab776e95fa674f92fb1d271a657, on vm (Intel(R) Xeon(R) Processor @ 2.30GHz, Ubuntu 24.04.5 LTS), system allocator, 2026-12-10 13:21 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- Largest phases by mean share of instructions: lifetime and support 42%, write: delivery and framing walk 8%, releases and decide 5%.
- Hottest function: _int_malloc, 7.9% of instructions on average and 9% of store-create.

## Cases

| case | time, 1 CPU | time, 2 CPUs | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| create-writer | 1.78 ms | 2.28 ms | 15 454 152 | 8.7 | 139 174 | 102 227 | 15 086 |  |  |
| write-loop | 6.87 ms | 8.53 ms | 60 341 763 | 8.8 | 432 159 | 514 698 | 64 593 |  |  |
| mesh-create | 915.3 µs | 2.07 ms | 6 824 507 | 7.5 | 50 154 | 31 571 | 5 583 |  |  |
| store-create | 308.1 µs | 379.0 µs | 2 121 313 | 6.9 | 18 193 | 18 435 | 2 255 |  |  |

## Where the instructions go

![Share of instructions by phase and case](charts/phases.svg)

## Hottest functions

![Functions by mean share of instructions](charts/functions.svg)

## Locked instructions

![Share of locked instructions by phase and case](charts/locked.svg)
