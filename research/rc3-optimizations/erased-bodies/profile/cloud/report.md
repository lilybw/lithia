<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: erased-bodies

Engine research/rc3-optimizations/erased-bodies at dd2f3cef3312c4614f74d759480af9089d446dc4, on cloud (x86_64, Linux-6.18.44-fc-v1422-x86_64-with-glibc2.39), system allocator, 2026-12-09 17:08 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- node! takes 1.62–12.20 ms to check an invocation; outputs costs most, its largest share in borrow check (4.66 ms).

## Cases

| case | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|
| deep |  |  |  |  |  |  |  |
| broad |  |  |  |  |  |  |  |
| diamonds |  |  |  |  |  |  |  |
| tree |  |  |  |  |  |  |  |
| avoidable |  |  |  |  |  |  |  |
| create |  |  |  |  |  |  |  |
| parallel |  |  |  |  |  |  |  |
| store |  |  |  |  |  |  |  |
| store-all |  |  |  |  |  |  |  |
| store-split |  |  |  |  |  |  |  |
| store-projections |  |  |  |  |  |  |  |
| store-create |  |  |  |  |  |  |  |
| cell |  |  |  |  |  |  |  |
| store-outputs |  |  |  |  |  |  |  |
| cell-outputs |  |  |  |  |  |  |  |

## Compiling node!

Per invocation, from a crate of many copies of each form against one without.

![Milliseconds to check one node! invocation](charts/compile.svg)

| form | check, ms | expand | type check | borrow check | release build, ms | expands to, lines | bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| source: a source node of a value | 1.62 | 0.40 | 0.64 | 0.26 | 1.36 | 40 | 1 551 |
| derived: a derived node of one parent | 3.28 | 0.69 | 0.73 | 1.49 | 13.83 | 53 | 2 057 |
| derived-4: a derived node of four parents | 5.63 | 1.31 | 1.17 | 2.48 | 20.56 | 88 | 3 613 |
| options: a derived node with `equals` | 4.06 | 0.80 | 0.99 | 1.79 | 14.21 | 46 | 1 887 |
| async: an async derived node | 6.14 | 1.21 | 1.58 | 2.92 | 28.95 | 59 | 2 405 |
| generator: a generator | 7.32 | 1.61 | 2.17 | 2.88 | 31.12 | 58 | 2 376 |
| keyed: a keyed node made in a body | 5.37 | 1.19 | 1.37 | 2.21 | 25.70 | 74 | 3 133 |
| outputs: a derived node with two outputs it emits | 12.20 | 2.48 | 3.92 | 4.66 | 36.51 | 147 | 7 175 |
| fields: two source fields and a derived one | 9.00 | 1.68 | 2.47 | 3.46 | 25.21 | 134 | 5 498 |
| source-host: a source node with two outputs | 6.80 | 1.31 | 3.71 | 0.99 | 20.43 | 118 | 5 647 |
