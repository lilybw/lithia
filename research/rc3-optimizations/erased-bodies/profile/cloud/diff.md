<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# erased-bodies against 8ecc78c

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed separately, so a change in the machine's load between them falls on one alone.

| case |
|---|
| deep |
| broad |
| diamonds |
| tree |
| avoidable |
| create |
| parallel |
| store |
| store-all |
| store-split |
| store-projections |
| store-create |
| cell |
| store-outputs |
| cell-outputs |

## Compiling node!

| form | check, ms | release build, ms | expands to, lines |
|---|---:|---:|---:|
| source | 0.74 → 1.62 | 10.58 → 1.36 | 40 → 40 |
| derived | 3.28 → 3.28 | 12.99 → 13.83 | 53 → 53 |
| derived-4 | 4.33 → 5.63 | 21.54 → 20.56 | 88 → 88 |
| options | 3.68 → 4.06 | 15.59 → 14.21 | 46 → 46 |
| async | 5.34 → 6.14 | 23.73 → 28.95 | 59 → 59 |
| generator | 5.17 → 7.32 | 24.58 → 31.12 | 58 → 58 |
| keyed | 5.17 → 5.37 | 17.13 → 25.70 | 74 → 74 |
| outputs | 8.49 → 12.20 | 33.30 → 36.51 | 147 → 147 |
| fields | 6.84 → 9.00 | 27.22 → 25.21 | 134 → 134 |
| source-host | 6.21 → 6.80 | 27.49 → 20.43 | 118 → 118 |
