<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# counted-compile against af703d4

Times are the branch's median over the base's; ≈ marks overlapping fastest-to-slowest ranges, within noise. The two were timed separately, so a change in the machine's load between them falls on one alone.

| case |
|---|
| deep |

## Compiling node!

| form | check, ms | release build, ms | expands to, lines |
|---|---:|---:|---:|
| source | 1.29 → 1.23 | 7.54 → 7.54 | 40 → 40 |
| derived | 3.02 → 3.16 | 11.27 → 11.16 | 53 → 53 |
| derived-4 | 3.95 → 4.31 | 17.48 → 17.35 | 88 → 88 |
| options | 3.24 → 3.02 | 13.59 → 12.37 | 46 → 46 |
| async | 5.39 → 5.25 | 19.84 → 19.19 | 59 → 59 |
| generator | 5.23 → 4.79 | 21.82 → 21.16 | 58 → 58 |
| keyed | 4.37 → 4.46 | 16.48 → 16.71 | 74 → 74 |
| outputs | 9.22 → 8.91 | 31.87 → 29.64 | 147 → 147 |
| fields | 7.16 → 6.60 | 28.77 → 24.37 | 134 → 134 |
| source-host | 7.32 → 6.34 | 28.21 → 25.10 | 118 → 118 |
