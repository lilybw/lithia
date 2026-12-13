<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Comparison results

Written by `.github/scripts/compare_plot.py` from the JSON files beside it, which `crates/compare` writes on GitHub-hosted runners. Times are per iteration: one write, then reading every leaf. Each sample times enough iterations to take about 10 ms, and each library's values are checked after every sample.

## Linux

GitHub-hosted ubuntu26 (20261129.15.1); AMD EPYC 9V74 80-Core Processor, 2 cores, 4 threads, 16 GiB; rustc 1.97.0 (2d8144b78 2026-07-07), release build, system allocator; tokio 1.54.2; commit `fe679bd13a82`, run 49113064629, 2026-12-13.

- **lithia** (`lithia-core` 1.0.0-rc.3): SourceNode and DerivedNode from node!; a store's fields and a cell's outputs are sub-nodes (spec §7.6); as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; a store is reactive_stores 0.4.4's ArcStore of a Vec, read by index; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; a store is dioxus-stores 0.7.10's Store of a Vec, read by index; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; a store is a signal of a Vec with a selector per field; on one thread; memos recompute as a write propagates, then every leaf is read.

| case | lithia | leptos | dioxus | sycamore |
|---|---:|---:|---:|---:|
| parallel | 626 µs (621 µs–640 µs) | 2.12 ms (2.12 ms–2.13 ms) | 2.12 ms (2.12 ms–2.14 ms) | 2.10 ms (2.10 ms–2.11 ms) |
| deep | 36.0 µs (35.9 µs–36.5 µs) | 391 µs (389 µs–393 µs) | 45.5 µs (45.3 µs–47.2 µs) | 7.93 µs (7.92 µs–8.22 µs) |
| broad | 278 µs (277 µs–282 µs) | 1.89 ms (1.89 ms–1.96 ms) | 679 µs (645 µs–695 µs) | 419 µs (409 µs–430 µs) |
| diamonds | 13.9 µs (13.9 µs–14.1 µs) | 549 µs (541 µs–559 µs) | 14.9 µs (14.9 µs–15.1 µs) | 2.49 µs (2.48 µs–2.51 µs) |
| tree | 4.00 µs (3.99 µs–4.77 µs) | 5.35 µs (5.34 µs–5.39 µs) | 5.08 µs (5.05 µs–5.17 µs) | 782 ns (776 ns–795 ns) |
| avoidable | 946 ns (941 ns–991 ns) | 18.4 µs (18.3 µs–18.6 µs) | 482 ns (478 ns–485 ns) | 1.45 µs (1.44 µs–1.51 µs) |
| create | 1.26 ms (1.25 ms–1.29 ms) | 530 µs (528 µs–542 µs) | 1.49 ms (1.42 ms–1.67 ms) | 244 µs (243 µs–247 µs) |
| store | 3.10 µs (3.09 µs–3.13 µs) | 12.9 µs (12.9 µs–13.1 µs) | 3.64 µs (3.62 µs–3.71 µs) | 5.22 µs (5.18 µs–5.29 µs) |
| store-all | 73.2 µs (71.9 µs–74.4 µs) | 76.5 µs (76.5 µs–77.0 µs) | 88.1 µs (87.7 µs–88.9 µs) | 12.9 µs (12.9 µs–13.0 µs) |
| store-split | 2.85 µs (2.83 µs–3.01 µs) | 9.31 µs (9.30 µs–9.36 µs) | 2.60 µs (2.59 µs–3.09 µs) | 1.38 µs (1.38 µs–1.41 µs) |
| store-projections | 17.2 µs (16.9 µs–17.5 µs) | 31.1 µs (31.1 µs–31.3 µs) | 15.1 µs (15.1 µs–19.6 µs) | 5.23 µs (5.21 µs–5.27 µs) |
| store-create | 217 µs (215 µs–224 µs) | 116 µs (115 µs–126 µs) | 178 µs (164 µs–219 µs) | 30.8 µs (30.3 µs–31.9 µs) |
| cell | 5.96 µs (5.87 µs–6.37 µs) | 39.1 µs (39.0 µs–39.8 µs) | 16.4 µs (16.3 µs–16.6 µs) | 4.98 µs (4.97 µs–5.05 µs) |
| store-outputs | 3.02 µs (3.01 µs–3.16 µs) | 12.8 µs (12.8 µs–13.0 µs) | 3.39 µs (3.37 µs–3.48 µs) | 5.18 µs (5.16 µs–5.24 µs) |
| cell-outputs | 6.68 µs (6.61 µs–7.03 µs) | 40.6 µs (40.5 µs–40.8 µs) | 16.3 µs (16.2 µs–17.2 µs) | 4.99 µs (4.98 µs–5.24 µs) |

| nodes | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 10 | 141 µs (139 µs–148 µs) | 331 µs (331 µs–332 µs) | 333 µs (332 µs–334 µs) | 328 µs (328 µs–331 µs) |
| 30 | 337 µs (335 µs–354 µs) | 993 µs (993 µs–995 µs) | 999 µs (997 µs–1.03 ms) | 986 µs (983 µs–994 µs) |
| 100 | 939 µs (934 µs–1.06 ms) | 3.32 ms (3.32 ms–3.34 ms) | 3.34 ms (3.33 ms–3.37 ms) | 3.29 ms (3.28 ms–3.36 ms) |
| 300 | 2.71 ms (2.68 ms–2.76 ms) | 10.1 ms (10.1 ms–10.1 ms) | 10.4 ms (10.3 ms–10.5 ms) | 9.90 ms (9.88 ms–12.5 ms) |
| 1 000 | 8.93 ms (8.83 ms–9.54 ms) | 34.8 ms (34.7 ms–38.8 ms) | 35.6 ms (34.6 ms–35.8 ms) | 33.4 ms (33.3 ms–40.4 ms) |
| 3 000 | 26.7 ms (26.6 ms–28.1 ms) | 113 ms (113 ms–119 ms) | 108 ms (107 ms–111 ms) | 103 ms (103 ms–107 ms) |
| 10 000 | 89.4 ms (89.1 ms–90.7 ms) | 481 ms (480 ms–493 ms) | 372 ms (368 ms–375 ms) | 365 ms (363 ms–367 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 0 | 23.0 µs (22.6 µs–30.0 µs) | 26.1 µs (26.1 µs–26.4 µs) | 30.0 µs (29.9 µs–30.5 µs) | 6.32 µs (6.28 µs–8.80 µs) |
| 2 500 | 128 µs (125 µs–129 µs) | 288 µs (288 µs–290 µs) | 295 µs (293 µs–297 µs) | 269 µs (268 µs–270 µs) |
| 5 000 | 204 µs (201 µs–217 µs) | 550 µs (549 µs–553 µs) | 561 µs (557 µs–564 µs) | 531 µs (530 µs–539 µs) |
| 7 500 | 274 µs (271 µs–278 µs) | 812 µs (811 µs–820 µs) | 828 µs (823 µs–840 µs) | 793 µs (791 µs–800 µs) |
| 10 000 | 343 µs (340 µs–387 µs) | 1.07 ms (1.07 ms–1.08 ms) | 1.09 ms (1.09 ms–1.10 ms) | 1.05 ms (1.05 ms–1.06 ms) |
| 12 500 | 414 µs (410 µs–477 µs) | 1.34 ms (1.33 ms–1.34 ms) | 1.36 ms (1.36 ms–1.38 ms) | 1.32 ms (1.31 ms–1.32 ms) |
| 15 000 | 488 µs (480 µs–584 µs) | 1.60 ms (1.60 ms–1.61 ms) | 1.63 ms (1.62 ms–1.65 ms) | 1.58 ms (1.58 ms–1.59 ms) |
| 17 500 | 557 µs (553 µs–562 µs) | 1.86 ms (1.86 ms–1.88 ms) | 1.89 ms (1.89 ms–1.94 ms) | 1.84 ms (1.84 ms–1.85 ms) |
| 20 000 | 628 µs (623 µs–685 µs) | 2.12 ms (2.12 ms–2.13 ms) | 2.16 ms (2.15 ms–2.21 ms) | 2.10 ms (2.10 ms–2.14 ms) |

Each cell: median (fastest–slowest sample).

## macOS

GitHub-hosted macos26 (20261207.0551.1); Apple M2 Pro (Virtual), 5 cores, 14 GiB; rustc 1.97.0 (2d8144b78 2026-07-07), release build, system allocator; tokio 1.54.2; commit `fe679bd13a82`, run 49113064629, 2026-12-13.

- **lithia** (`lithia-core` 1.0.0-rc.3): SourceNode and DerivedNode from node!; a store's fields and a cell's outputs are sub-nodes (spec §7.6); as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; a store is reactive_stores 0.4.4's ArcStore of a Vec, read by index; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; a store is dioxus-stores 0.7.10's Store of a Vec, read by index; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; a store is a signal of a Vec with a selector per field; on one thread; memos recompute as a write propagates, then every leaf is read.

| case | lithia | leptos | dioxus | sycamore |
|---|---:|---:|---:|---:|
| parallel | 859 µs (768 µs–990 µs) | 2.63 ms (2.34 ms–2.86 ms) | 2.49 ms (2.37 ms–2.71 ms) | 2.46 ms (2.23 ms–2.71 ms) |
| deep | 29.1 µs (26.8 µs–106 µs) | 367 µs (332 µs–559 µs) | 38.1 µs (36.6 µs–39.6 µs) | 4.66 µs (4.08 µs–5.53 µs) |
| broad | 349 µs (320 µs–394 µs) | 1.82 ms (1.75 ms–2.43 ms) | 605 µs (586 µs–777 µs) | 467 µs (440 µs–509 µs) |
| diamonds | 11.8 µs (11.3 µs–12.9 µs) | 698 µs (660 µs–1.04 ms) | 12.8 µs (11.9 µs–13.6 µs) | 1.64 µs (1.37 µs–1.84 µs) |
| tree | 2.87 µs (2.65 µs–3.11 µs) | 4.76 µs (4.66 µs–5.28 µs) | 4.10 µs (3.86 µs–5.17 µs) | 549 ns (516 ns–603 ns) |
| avoidable | 766 ns (667 ns–809 ns) | 12.5 µs (12.3 µs–14.5 µs) | 422 ns (404 ns–438 ns) | 1.23 µs (1.11 µs–1.42 µs) |
| create | 1.10 ms (949 µs–1.18 ms) | 447 µs (387 µs–484 µs) | 862 µs (797 µs–1.07 ms) | 89.1 µs (83.9 µs–102 µs) |
| store | 2.53 µs (2.45 µs–2.66 µs) | 11.9 µs (10.8 µs–13.0 µs) | 2.29 µs (2.19 µs–2.47 µs) | 3.11 µs (2.87 µs–3.28 µs) |
| store-all | 33.2 µs (31.8 µs–54.5 µs) | 66.6 µs (63.9 µs–75.0 µs) | 65.9 µs (62.1 µs–76.7 µs) | 8.84 µs (7.47 µs–9.53 µs) |
| store-split | 2.34 µs (2.21 µs–2.50 µs) | 9.48 µs (8.95 µs–11.3 µs) | 1.78 µs (1.69 µs–1.88 µs) | 837 ns (756 ns–884 ns) |
| store-projections | 14.0 µs (13.4 µs–15.7 µs) | 33.9 µs (31.1 µs–40.5 µs) | 11.5 µs (11.1 µs–12.4 µs) | 2.90 µs (2.70 µs–3.52 µs) |
| store-create | 122 µs (117 µs–192 µs) | 78.4 µs (75.3 µs–105 µs) | 100 µs (94.9 µs–116 µs) | 14.5 µs (13.4 µs–15.6 µs) |
| cell | 4.80 µs (4.65 µs–5.12 µs) | 42.5 µs (39.8 µs–94.3 µs) | 12.0 µs (11.1 µs–13.9 µs) | 3.20 µs (2.91 µs–3.54 µs) |
| store-outputs | 2.42 µs (2.14 µs–2.52 µs) | 11.1 µs (10.7 µs–12.0 µs) | 2.40 µs (2.27 µs–2.68 µs) | 3.03 µs (2.79 µs–3.28 µs) |
| cell-outputs | 5.23 µs (5.11 µs–5.52 µs) | 40.0 µs (38.4 µs–44.4 µs) | 13.0 µs (11.9 µs–13.8 µs) | 3.14 µs (2.90 µs–3.35 µs) |

| nodes | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 10 | 154 µs (149 µs–205 µs) | 416 µs (396 µs–461 µs) | 402 µs (351 µs–449 µs) | 389 µs (351 µs–434 µs) |
| 30 | 433 µs (373 µs–526 µs) | 1.21 ms (1.05 ms–1.38 ms) | 1.22 ms (1.11 ms–1.28 ms) | 1.18 ms (1.09 ms–1.32 ms) |
| 100 | 905 µs (878 µs–1.23 ms) | 4.20 ms (3.86 ms–4.67 ms) | 4.12 ms (3.82 ms–4.28 ms) | 3.74 ms (3.51 ms–4.36 ms) |
| 300 | 2.51 ms (2.44 ms–3.13 ms) | 13.1 ms (11.4 ms–15.0 ms) | 12.1 ms (11.2 ms–12.9 ms) | 11.6 ms (10.9 ms–13.3 ms) |
| 1 000 | 7.97 ms (7.84 ms–15.0 ms) | 43.1 ms (40.6 ms–46.3 ms) | 41.3 ms (36.7 ms–44.2 ms) | 39.7 ms (37.5 ms–44.8 ms) |
| 3 000 | 23.6 ms (23.5 ms–26.9 ms) | 145 ms (133 ms–161 ms) | 131 ms (124 ms–140 ms) | 121 ms (118 ms–131 ms) |
| 10 000 | 80.3 ms (79.0 ms–111 ms) | 595 ms (580 ms–618 ms) | 428 ms (401 ms–447 ms) | 423 ms (386 ms–487 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 0 | 19.4 µs (15.8 µs–21.8 µs) | 21.6 µs (20.9 µs–23.3 µs) | 22.3 µs (20.1 µs–24.4 µs) | 5.27 µs (4.69 µs–12.3 µs) |
| 2 500 | 192 µs (168 µs–224 µs) | 328 µs (319 µs–378 µs) | 345 µs (295 µs–373 µs) | 311 µs (286 µs–376 µs) |
| 5 000 | 273 µs (234 µs–316 µs) | 632 µs (620 µs–651 µs) | 651 µs (612 µs–712 µs) | 643 µs (568 µs–909 µs) |
| 7 500 | 358 µs (314 µs–434 µs) | 937 µs (887 µs–991 µs) | 947 µs (884 µs–1.05 ms) | 936 µs (839 µs–1.01 ms) |
| 10 000 | 426 µs (384 µs–548 µs) | 1.23 ms (1.18 ms–1.28 ms) | 1.31 ms (1.24 ms–1.45 ms) | 1.27 ms (1.12 ms–1.40 ms) |
| 12 500 | 516 µs (457 µs–629 µs) | 1.53 ms (1.47 ms–1.59 ms) | 1.61 ms (1.48 ms–1.72 ms) | 1.57 ms (1.54 ms–1.72 ms) |
| 15 000 | 580 µs (503 µs–819 µs) | 1.77 ms (1.75 ms–1.82 ms) | 2.04 ms (1.72 ms–2.26 ms) | 1.90 ms (1.82 ms–2.00 ms) |
| 17 500 | 778 µs (586 µs–1.23 ms) | 2.13 ms (2.05 ms–2.30 ms) | 2.46 ms (2.27 ms–2.60 ms) | 2.41 ms (2.27 ms–2.80 ms) |
| 20 000 | 928 µs (809 µs–3.25 ms) | 2.43 ms (2.34 ms–2.57 ms) | 2.55 ms (2.43 ms–2.68 ms) | 2.44 ms (2.29 ms–2.52 ms) |

Each cell: median (fastest–slowest sample).

## Windows

GitHub-hosted win25-vs2026 (20261207.335.1); AMD EPYC 7763 64-Core Processor, 2 cores, 4 threads, 16 GiB; rustc 1.97.0 (2d8144b78 2026-07-07), release build, system allocator; tokio 1.54.2; commit `fe679bd13a82`, run 49113064629, 2026-12-13.

- **lithia** (`lithia-core` 1.0.0-rc.3): SourceNode and DerivedNode from node!; a store's fields and a cell's outputs are sub-nodes (spec §7.6); as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; a store is reactive_stores 0.4.4's ArcStore of a Vec, read by index; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; a store is dioxus-stores 0.7.10's Store of a Vec, read by index; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; a store is a signal of a Vec with a selector per field; on one thread; memos recompute as a write propagates, then every leaf is read.

| case | lithia | leptos | dioxus | sycamore |
|---|---:|---:|---:|---:|
| parallel | 783 µs (765 µs–815 µs) | 2.45 ms (2.44 ms–2.48 ms) | 2.47 ms (2.45 ms–2.63 ms) | 2.40 ms (2.40 ms–2.56 ms) |
| deep | 49.7 µs (49.3 µs–56.7 µs) | 773 µs (770 µs–803 µs) | 75.1 µs (74.5 µs–124 µs) | 9.04 µs (9.01 µs–9.27 µs) |
| broad | 417 µs (407 µs–514 µs) | 2.96 ms (2.94 ms–3.07 ms) | 1.08 ms (1.05 ms–1.46 ms) | 682 µs (636 µs–747 µs) |
| diamonds | 19.9 µs (19.7 µs–21.4 µs) | 1.39 ms (1.38 ms–1.49 ms) | 24.8 µs (24.7 µs–26.6 µs) | 3.39 µs (3.38 µs–3.59 µs) |
| tree | 5.81 µs (5.45 µs–9.33 µs) | 13.2 µs (13.1 µs–13.4 µs) | 8.33 µs (8.26 µs–8.64 µs) | 1.28 µs (1.27 µs–1.36 µs) |
| avoidable | 1.37 µs (1.36 µs–1.38 µs) | 30.9 µs (30.7 µs–32.9 µs) | 800 ns (793 ns–1.17 µs) | 1.35 µs (1.34 µs–1.50 µs) |
| create | 2.90 ms (2.86 ms–2.99 ms) | 1.12 ms (957 µs–1.91 ms) | 2.01 ms (1.93 ms–2.43 ms) | 242 µs (241 µs–262 µs) |
| store | 4.20 µs (4.11 µs–4.52 µs) | 25.7 µs (25.6 µs–26.9 µs) | 5.00 µs (4.92 µs–5.37 µs) | 6.18 µs (6.14 µs–6.90 µs) |
| store-all | 132 µs (126 µs–137 µs) | 167 µs (166 µs–184 µs) | 125 µs (124 µs–127 µs) | 16.2 µs (16.1 µs–16.6 µs) |
| store-split | 4.20 µs (3.91 µs–6.85 µs) | 21.5 µs (21.4 µs–36.2 µs) | 3.59 µs (3.50 µs–3.81 µs) | 1.43 µs (1.42 µs–1.70 µs) |
| store-projections | 28.9 µs (25.5 µs–34.9 µs) | 65.2 µs (64.9 µs–67.9 µs) | 24.4 µs (24.1 µs–37.0 µs) | 6.19 µs (6.17 µs–6.22 µs) |
| store-create | 376 µs (364 µs–397 µs) | 185 µs (184 µs–196 µs) | 259 µs (247 µs–311 µs) | 37.1 µs (36.9 µs–52.3 µs) |
| cell | 8.16 µs (7.79 µs–8.71 µs) | 87.0 µs (86.2 µs–94.5 µs) | 25.3 µs (25.1 µs–26.6 µs) | 6.44 µs (6.40 µs–6.80 µs) |
| store-outputs | 4.12 µs (4.07 µs–4.73 µs) | 25.8 µs (25.7 µs–26.6 µs) | 5.03 µs (4.99 µs–5.26 µs) | 6.30 µs (6.23 µs–6.67 µs) |
| cell-outputs | 9.50 µs (9.04 µs–10.2 µs) | 85.5 µs (83.2 µs–95.8 µs) | 25.1 µs (25.0 µs–31.4 µs) | 6.37 µs (6.33 µs–6.41 µs) |

| nodes | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 10 | 179 µs (171 µs–226 µs) | 381 µs (379 µs–395 µs) | 382 µs (380 µs–439 µs) | 375 µs (374 µs–378 µs) |
| 30 | 431 µs (422 µs–528 µs) | 1.16 ms (1.16 ms–1.24 ms) | 1.14 ms (1.14 ms–1.16 ms) | 1.13 ms (1.12 ms–1.14 ms) |
| 100 | 1.16 ms (1.13 ms–1.53 ms) | 3.83 ms (3.81 ms–3.86 ms) | 3.83 ms (3.81 ms–3.94 ms) | 3.76 ms (3.74 ms–3.85 ms) |
| 300 | 3.23 ms (3.15 ms–4.20 ms) | 11.6 ms (11.6 ms–11.8 ms) | 11.5 ms (11.5 ms–12.0 ms) | 11.3 ms (11.3 ms–11.4 ms) |
| 1 000 | 10.5 ms (10.3 ms–14.0 ms) | 40.8 ms (40.6 ms–41.2 ms) | 39.9 ms (39.1 ms–41.4 ms) | 38.3 ms (38.1 ms–38.7 ms) |
| 3 000 | 31.5 ms (31.3 ms–41.0 ms) | 138 ms (136 ms–144 ms) | 126 ms (121 ms–163 ms) | 119 ms (118 ms–120 ms) |
| 10 000 | 105 ms (104 ms–123 ms) | 621 ms (616 ms–627 ms) | 419 ms (414 ms–424 ms) | 447 ms (443 ms–462 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 0 | 109 µs (106 µs–113 µs) | 43.6 µs (43.4 µs–44.4 µs) | 40.1 µs (39.9 µs–50.6 µs) | 8.58 µs (7.68 µs–10.6 µs) |
| 2 500 | 201 µs (198 µs–215 µs) | 346 µs (343 µs–352 µs) | 341 µs (338 µs–345 µs) | 311 µs (309 µs–324 µs) |
| 5 000 | 281 µs (276 µs–292 µs) | 646 µs (642 µs–656 µs) | 643 µs (640 µs–652 µs) | 610 µs (606 µs–639 µs) |
| 7 500 | 363 µs (356 µs–371 µs) | 1.22 ms (948 µs–7.18 ms) | 943 µs (940 µs–970 µs) | 908 µs (903 µs–954 µs) |
| 10 000 | 449 µs (442 µs–473 µs) | 1.25 ms (1.24 ms–1.26 ms) | 1.24 ms (1.24 ms–1.26 ms) | 1.21 ms (1.20 ms–1.25 ms) |
| 12 500 | 539 µs (521 µs–556 µs) | 1.56 ms (1.55 ms–1.59 ms) | 1.54 ms (1.54 ms–1.56 ms) | 1.51 ms (1.50 ms–1.52 ms) |
| 15 000 | 609 µs (600 µs–656 µs) | 1.85 ms (1.84 ms–1.93 ms) | 1.84 ms (1.83 ms–1.85 ms) | 1.81 ms (1.80 ms–1.90 ms) |
| 17 500 | 703 µs (681 µs–732 µs) | 2.15 ms (2.14 ms–2.19 ms) | 2.14 ms (2.13 ms–2.21 ms) | 2.11 ms (2.10 ms–2.18 ms) |
| 20 000 | 781 µs (764 µs–818 µs) | 2.48 ms (2.44 ms–3.34 ms) | 2.44 ms (2.44 ms–2.46 ms) | 2.41 ms (2.40 ms–2.47 ms) |

Each cell: median (fastest–slowest sample).
