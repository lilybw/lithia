<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Profile: counted-compile

Engine ad56066 at ad5606603e53984d2046a4e058e3c6bdc6444181, on vm (x86_64, Linux-6.18.44-fc-v1422-x86_64-with-glibc2.39), system allocator, 2026-12-09 23:32 UTC.

Every figure is one iteration of a case: one write and the runs it causes, or one graph built and freed. Instructions, misses and locked instructions come from callgrind on one CPU, allocations from DHAT, kernel time and thread switches from the process's own accounting; times are native. Shares weigh every case alike. On one core, time follows instructions closely; locked instructions and L1 misses cost more than their count, and more again at many cores.

Open `report.html` for every chart and each case's detail.

## Look here first

- node! takes 1.23–8.91 ms to check an invocation; outputs costs most, its largest share in type check (3.66 ms).

## Cases

| case | instructions | instructions a ns | locked | L1 misses | allocations | kernel | switches |
|---|---:|---:|---:|---:|---:|---:|---:|
| deep |  |  |  |  |  |  |  |

## Compiling node!

Per invocation, from a crate of many copies of each form against one without.

![Milliseconds to check one node! invocation](charts/compile.svg)

| form | check, ms | expand | type check | borrow check | release build, ms | expands to, lines | bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| source: a source node of a value | 1.23 | 0.29 | 0.48 | 0.27 | 7.54 | 40 | 1 551 |
| derived: a derived node of one parent | 3.16 | 0.60 | 0.71 | 1.59 | 11.16 | 53 | 2 057 |
| derived-4: a derived node of four parents | 4.31 | 1.04 | 0.90 | 1.83 | 17.35 | 88 | 3 613 |
| options: a derived node with `equals` | 3.02 | 0.62 | 0.68 | 1.49 | 12.37 | 46 | 1 887 |
| async: an async derived node | 5.25 | 0.90 | 1.08 | 2.89 | 19.19 | 59 | 2 405 |
| generator: a generator | 4.79 | 0.77 | 1.01 | 2.64 | 21.16 | 58 | 2 376 |
| keyed: a keyed node made in a body | 4.46 | 1.00 | 1.03 | 1.89 | 16.71 | 74 | 3 133 |
| outputs: a derived node with two outputs it emits | 8.91 | 1.75 | 3.66 | 2.58 | 29.64 | 147 | 7 175 |
| fields: two source fields and a derived one | 6.60 | 1.50 | 1.91 | 2.24 | 24.37 | 134 | 5 498 |
| source-host: a source node with two outputs | 6.34 | 1.22 | 3.40 | 0.97 | 25.10 | 118 | 5 647 |
