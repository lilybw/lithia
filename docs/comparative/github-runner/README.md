<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Comparison results

Written by `.github/scripts/compare_plot.py` from the JSON files beside it, which `crates/compare` and its Solid runner, `crates/compare/solid`, write. Times are per iteration: one write, then reading every leaf. Each sample times enough iterations to take about 10 ms, and each library's values are checked after every sample.

## Linux

GitHub-hosted ubuntu26 (20261214.36.1); AMD EPYC 7763 64-Core Processor, 2 cores, 4 threads, 16 GiB; rustc 1.97.0 (2d8144b78 2026-07-07), release build, system allocator; tokio 1.54.2; Node v26.15.0 (V8 14.6.202.34-node.58); commit `4503e5b13b1a`, run 50538479652, 2026-12-19.

- **lithia** (`lithia-core` 1.0.0-rc.3): SourceNode and DerivedNode from node!; a store's fields and a cell's outputs are sub-nodes (spec §7.6); as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; a store is reactive_stores 0.4.4's ArcStore of a Vec, read by index; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; a store is dioxus-stores 0.7.10's Store of a Vec, read by index; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; a store is a signal of a Vec with a selector per field; on one thread; memos recompute as a write propagates, then every leaf is read.
- **solid** (`@solidjs/signals` 2.0.5): createSignal, createMemo (eager and equality-checked, as by default) and createRoot from @solidjs/signals, Solid 2.0's reactive core, which solid-js re-exports in its browser build (on Node, solid-js resolves to its server build, which does not react); a store is createStore of an array, read by index, and cell-outputs' outputs are a createProjection; on Node's one thread, each case in a fresh process; each write runs in flush(), which applies it and recomputes the memos it reaches, then every leaf is read; the parallel cases' xorshift runs on two 32-bit halves, JavaScript having no 64-bit integer but BigInt; the times include V8's garbage collection, and allocations are not counted.

| case | lithia | leptos | dioxus | sycamore | solid |
|---|---:|---:|---:|---:|---:|
| parallel | 738 µs (731 µs–905 µs) | 2.42 ms (2.41 ms–2.44 ms) | 2.42 ms (2.41 ms–2.43 ms) | 2.39 ms (2.39 ms–2.41 ms) | 3.70 ms (3.69 ms–3.77 ms) |
| deep | 44.6 µs (44.4 µs–46.8 µs) | 473 µs (471 µs–484 µs) | 51.5 µs (51.4 µs–52.4 µs) | 9.01 µs (8.97 µs–9.03 µs) | 29.6 µs (29.0 µs–30.7 µs) |
| broad | 357 µs (352 µs–376 µs) | 2.27 ms (2.27 ms–2.30 ms) | 865 µs (830 µs–901 µs) | 521 µs (518 µs–534 µs) | 220 µs (216 µs–269 µs) |
| diamonds | 17.7 µs (17.6 µs–17.8 µs) | 650 µs (642 µs–665 µs) | 17.7 µs (17.6 µs–17.9 µs) | 2.81 µs (2.81 µs–2.83 µs) | 10.8 µs (10.5 µs–15.8 µs) |
| tree | 4.98 µs (4.97 µs–5.13 µs) | 6.32 µs (6.31 µs–6.36 µs) | 6.03 µs (6.01 µs–6.12 µs) | 955 ns (953 ns–982 ns) | 3.70 µs (3.57 µs–5.35 µs) |
| avoidable | 1.27 µs (1.27 µs–1.29 µs) | 20.9 µs (20.8 µs–21.1 µs) | 555 ns (554 ns–583 ns) | 1.61 µs (1.60 µs–1.62 µs) | 911 ns (889 ns–1.39 µs) |
| create | 1.64 ms (1.63 ms–2.15 ms) | 645 µs (642 µs–661 µs) | 1.65 ms (1.57 ms–1.87 ms) | 312 µs (308 µs–329 µs) | 286 µs (268 µs–313 µs) |
| store | 3.88 µs (3.86 µs–3.90 µs) | 15.3 µs (15.2 µs–15.5 µs) | 4.25 µs (4.23 µs–4.30 µs) | 5.87 µs (5.79 µs–6.00 µs) | 6.55 µs (6.28 µs–13.5 µs) |
| store-all | 98.4 µs (96.9 µs–119 µs) | 92.5 µs (92.3 µs–93.9 µs) | 110 µs (109 µs–113 µs) | 15.4 µs (15.3 µs–15.6 µs) | 78.2 µs (78.0 µs–81.5 µs) |
| store-split | 3.59 µs (3.57 µs–3.80 µs) | 10.9 µs (10.9 µs–11.1 µs) | 3.11 µs (3.09 µs–3.20 µs) | 1.35 µs (1.34 µs–1.35 µs) | 4.83 µs (4.69 µs–7.09 µs) |
| store-projections | 22.4 µs (21.9 µs–25.7 µs) | 35.5 µs (35.4 µs–37.6 µs) | 18.9 µs (18.8 µs–20.0 µs) | 5.92 µs (5.86 µs–6.02 µs) | 12.6 µs (12.2 µs–21.7 µs) |
| store-create | 280 µs (277 µs–292 µs) | 140 µs (139 µs–160 µs) | 189 µs (183 µs–227 µs) | 35.5 µs (35.0 µs–37.6 µs) | 82.3 µs (81.6 µs–88.3 µs) |
| cell | 7.56 µs (7.46 µs–7.70 µs) | 55.1 µs (54.9 µs–56.3 µs) | 19.3 µs (19.2 µs–22.1 µs) | 5.99 µs (5.95 µs–6.02 µs) | 16.9 µs (16.5 µs–18.1 µs) |
| store-outputs | 3.73 µs (3.71 µs–3.87 µs) | 15.1 µs (15.0 µs–17.0 µs) | 4.19 µs (4.16 µs–4.24 µs) | 5.91 µs (5.82 µs–6.03 µs) | 6.90 µs (6.45 µs–12.5 µs) |
| cell-outputs | 8.36 µs (8.21 µs–8.58 µs) | 45.5 µs (45.4 µs–46.5 µs) | 20.9 µs (20.8 µs–21.4 µs) | 6.03 µs (6.02 µs–6.14 µs) | 25.1 µs (24.3 µs–49.4 µs) |

| nodes | lithia | leptos | dioxus | sycamore | solid |
|---:|---:|---:|---:|---:|---:|
| 10 | 172 µs (166 µs–185 µs) | 377 µs (376 µs–380 µs) | 377 µs (377 µs–380 µs) | 374 µs (374 µs–376 µs) | 579 µs (578 µs–590 µs) |
| 30 | 403 µs (394 µs–443 µs) | 1.13 ms (1.13 ms–1.15 ms) | 1.13 ms (1.13 ms–1.16 ms) | 1.12 ms (1.12 ms–1.13 ms) | 1.76 ms (1.75 ms–1.82 ms) |
| 100 | 1.11 ms (1.09 ms–1.13 ms) | 3.78 ms (3.78 ms–3.80 ms) | 3.80 ms (3.79 ms–3.83 ms) | 3.75 ms (3.74 ms–3.83 ms) | 5.79 ms (5.77 ms–6.21 ms) |
| 300 | 3.20 ms (3.13 ms–4.14 ms) | 11.5 ms (11.5 ms–11.5 ms) | 11.6 ms (11.6 ms–11.9 ms) | 11.3 ms (11.2 ms–11.3 ms) | 17.6 ms (17.6 ms–17.9 ms) |
| 1 000 | 10.3 ms (10.2 ms–11.2 ms) | 39.7 ms (39.7 ms–39.8 ms) | 39.9 ms (39.6 ms–40.1 ms) | 38.1 ms (38.0 ms–38.5 ms) | 58.1 ms (57.4 ms–59.8 ms) |
| 3 000 | 30.4 ms (30.3 ms–30.8 ms) | 131 ms (131 ms–132 ms) | 123 ms (123 ms–124 ms) | 117 ms (117 ms–118 ms) | 174 ms (172 ms–178 ms) |
| 10 000 | 102 ms (102 ms–129 ms) | 596 ms (595 ms–598 ms) | 421 ms (419 ms–424 ms) | 423 ms (421 ms–427 ms) | 576 ms (574 ms–581 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore | solid |
|---:|---:|---:|---:|---:|---:|
| 0 | 63.1 µs (29.8 µs–73.8 µs) | 30.5 µs (30.5 µs–31.0 µs) | 37.5 µs (37.3 µs–38.2 µs) | 7.93 µs (7.91 µs–8.00 µs) | 19.3 µs (19.1 µs–20.6 µs) |
| 2 500 | 164 µs (160 µs–168 µs) | 329 µs (329 µs–335 µs) | 336 µs (335 µs–346 µs) | 307 µs (306 µs–315 µs) | 508 µs (490 µs–602 µs) |
| 5 000 | 249 µs (243 µs–322 µs) | 627 µs (626 µs–640 µs) | 638 µs (635 µs–648 µs) | 605 µs (604 µs–607 µs) | 979 µs (961 µs–1.00 ms) |
| 7 500 | 326 µs (323 µs–346 µs) | 925 µs (924 µs–953 µs) | 942 µs (938 µs–961 µs) | 903 µs (902 µs–914 µs) | 1.43 ms (1.42 ms–1.55 ms) |
| 10 000 | 410 µs (407 µs–430 µs) | 1.22 ms (1.22 ms–1.23 ms) | 1.25 ms (1.24 ms–1.26 ms) | 1.20 ms (1.20 ms–1.21 ms) | 1.89 ms (1.89 ms–2.06 ms) |
| 12 500 | 495 µs (491 µs–536 µs) | 1.52 ms (1.52 ms–1.53 ms) | 1.55 ms (1.55 ms–1.57 ms) | 1.50 ms (1.50 ms–1.51 ms) | 2.33 ms (2.32 ms–2.40 ms) |
| 15 000 | 577 µs (572 µs–609 µs) | 1.82 ms (1.82 ms–1.87 ms) | 1.85 ms (1.84 ms–1.86 ms) | 1.80 ms (1.80 ms–1.81 ms) | 2.79 ms (2.78 ms–2.84 ms) |
| 17 500 | 654 µs (648 µs–660 µs) | 2.12 ms (2.12 ms–2.12 ms) | 2.15 ms (2.14 ms–2.17 ms) | 2.10 ms (2.09 ms–2.11 ms) | 3.28 ms (3.28 ms–3.35 ms) |
| 20 000 | 739 µs (727 µs–794 µs) | 2.42 ms (2.42 ms–2.43 ms) | 2.45 ms (2.44 ms–2.47 ms) | 2.40 ms (2.39 ms–2.41 ms) | 3.71 ms (3.69 ms–3.81 ms) |

Each cell: median (fastest–slowest sample).

## macOS

GitHub-hosted macos26 (20261215.0569.1); Apple M1 (Virtual), 3 cores, 7 GiB; rustc 1.97.0 (2d8144b78 2026-07-07), release build, system allocator; tokio 1.54.2; Node v26.15.1 (V8 14.6.202.34-node.59); commit `4503e5b13b1a`, run 50538479652, 2026-12-19.

- **lithia** (`lithia-core` 1.0.0-rc.3): SourceNode and DerivedNode from node!; a store's fields and a cell's outputs are sub-nodes (spec §7.6); as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; a store is reactive_stores 0.4.4's ArcStore of a Vec, read by index; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; a store is dioxus-stores 0.7.10's Store of a Vec, read by index; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; a store is a signal of a Vec with a selector per field; on one thread; memos recompute as a write propagates, then every leaf is read.
- **solid** (`@solidjs/signals` 2.0.5): createSignal, createMemo (eager and equality-checked, as by default) and createRoot from @solidjs/signals, Solid 2.0's reactive core, which solid-js re-exports in its browser build (on Node, solid-js resolves to its server build, which does not react); a store is createStore of an array, read by index, and cell-outputs' outputs are a createProjection; on Node's one thread, each case in a fresh process; each write runs in flush(), which applies it and recomputes the memos it reaches, then every leaf is read; the parallel cases' xorshift runs on two 32-bit halves, JavaScript having no 64-bit integer but BigInt; the times include V8's garbage collection, and allocations are not counted.

| case | lithia | leptos | dioxus | sycamore | solid |
|---|---:|---:|---:|---:|---:|
| parallel | 1.16 ms (1.09 ms–1.34 ms) | 2.81 ms (2.65 ms–3.48 ms) | 3.01 ms (2.88 ms–3.18 ms) | 2.89 ms (2.67 ms–6.62 ms) | 6.08 ms (5.16 ms–7.62 ms) |
| deep | 33.1 µs (30.3 µs–37.1 µs) | 540 µs (382 µs–989 µs) | 50.8 µs (45.3 µs–53.1 µs) | 5.41 µs (4.34 µs–10.5 µs) | 20.0 µs (17.0 µs–36.7 µs) |
| broad | 312 µs (262 µs–546 µs) | 2.36 ms (1.74 ms–4.11 ms) | 787 µs (715 µs–944 µs) | 518 µs (471 µs–854 µs) | 199 µs (169 µs–379 µs) |
| diamonds | 13.2 µs (11.6 µs–18.3 µs) | 754 µs (696 µs–1.16 ms) | 16.2 µs (15.2 µs–17.8 µs) | 1.77 µs (1.51 µs–2.92 µs) | 6.22 µs (5.81 µs–11.2 µs) |
| tree | 3.57 µs (3.16 µs–4.98 µs) | 6.72 µs (5.84 µs–14.5 µs) | 5.03 µs (4.82 µs–5.43 µs) | 1.05 µs (701 ns–5.46 µs) | 3.09 µs (2.39 µs–5.75 µs) |
| avoidable | 903 ns (788 ns–1.06 µs) | 16.4 µs (15.3 µs–29.9 µs) | 535 ns (449 ns–950 ns) | 1.94 µs (1.53 µs–2.69 µs) | 664 ns (475 ns–1.24 µs) |
| create | 1.28 ms (1.13 ms–1.72 ms) | 462 µs (434 µs–788 µs) | 2.07 ms (1.33 ms–3.64 ms) | 174 µs (117 µs–276 µs) | 232 µs (194 µs–435 µs) |
| store | 2.93 µs (2.58 µs–3.38 µs) | 12.6 µs (11.5 µs–21.1 µs) | 2.85 µs (2.76 µs–3.04 µs) | 5.07 µs (3.80 µs–14.2 µs) | 5.36 µs (4.50 µs–10.4 µs) |
| store-all | 78.5 µs (55.6 µs–113 µs) | 72.3 µs (62.9 µs–76.6 µs) | 80.8 µs (79.5 µs–85.4 µs) | 12.8 µs (9.02 µs–58.6 µs) | 62.0 µs (45.8 µs–99.7 µs) |
| store-split | 2.66 µs (2.35 µs–7.25 µs) | 9.81 µs (9.24 µs–15.3 µs) | 2.36 µs (2.19 µs–2.90 µs) | 1.37 µs (1.10 µs–3.51 µs) | 4.79 µs (4.11 µs–10.1 µs) |
| store-projections | 16.1 µs (13.8 µs–17.1 µs) | 35.3 µs (30.4 µs–76.0 µs) | 14.8 µs (14.3 µs–15.7 µs) | 3.95 µs (3.55 µs–7.99 µs) | 12.0 µs (9.47 µs–23.6 µs) |
| store-create | 204 µs (180 µs–294 µs) | 94.0 µs (86.3 µs–142 µs) | 128 µs (114 µs–140 µs) | 19.3 µs (16.0 µs–54.6 µs) | 71.2 µs (49.1 µs–125 µs) |
| cell | 5.54 µs (4.94 µs–5.97 µs) | 43.4 µs (39.0 µs–62.1 µs) | 15.3 µs (15.0 µs–17.7 µs) | 4.15 µs (3.70 µs–7.58 µs) | 13.3 µs (11.5 µs–27.1 µs) |
| store-outputs | 3.34 µs (2.50 µs–5.01 µs) | 12.8 µs (11.3 µs–23.6 µs) | 2.96 µs (2.74 µs–3.32 µs) | 5.00 µs (3.65 µs–10.6 µs) | 7.19 µs (4.78 µs–12.4 µs) |
| cell-outputs | 8.34 µs (5.69 µs–10.1 µs) | 43.6 µs (40.4 µs–54.1 µs) | 16.1 µs (14.6 µs–16.5 µs) | 4.97 µs (3.73 µs–9.37 µs) | 20.0 µs (16.5 µs–38.5 µs) |

| nodes | lithia | leptos | dioxus | sycamore | solid |
|---:|---:|---:|---:|---:|---:|
| 10 | 242 µs (200 µs–317 µs) | 432 µs (392 µs–559 µs) | 447 µs (407 µs–519 µs) | 436 µs (421 µs–756 µs) | 878 µs (807 µs–1.21 ms) |
| 30 | 643 µs (511 µs–916 µs) | 1.31 ms (1.26 ms–1.46 ms) | 1.27 ms (1.23 ms–1.82 ms) | 1.32 ms (1.25 ms–3.19 ms) | 2.70 ms (2.36 ms–3.63 ms) |
| 100 | 2.01 ms (1.50 ms–26.9 ms) | 4.07 ms (3.95 ms–4.49 ms) | 5.12 ms (4.81 ms–8.99 ms) | 4.98 ms (4.34 ms–8.10 ms) | 9.67 ms (8.17 ms–52.1 ms) |
| 300 | 5.13 ms (4.31 ms–5.87 ms) | 13.4 ms (12.5 ms–17.8 ms) | 15.8 ms (14.9 ms–22.4 ms) | 15.6 ms (12.5 ms–26.2 ms) | 28.1 ms (24.8 ms–32.8 ms) |
| 1 000 | 15.2 ms (14.2 ms–24.6 ms) | 47.1 ms (41.9 ms–59.1 ms) | 49.1 ms (42.6 ms–57.5 ms) | 54.0 ms (43.5 ms–343 ms) | 89.3 ms (80.0 ms–102 ms) |
| 3 000 | 50.7 ms (45.2 ms–67.4 ms) | 161 ms (145 ms–219 ms) | 148 ms (128 ms–186 ms) | 136 ms (130 ms–151 ms) | 271 ms (238 ms–364 ms) |
| 10 000 | 156 ms (147 ms–286 ms) | 804 ms (661 ms–1.05 s) | 469 ms (439 ms–801 ms) | 506 ms (447 ms–569 ms) | 814 ms (789 ms–919 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore | solid |
|---:|---:|---:|---:|---:|---:|
| 0 | 21.6 µs (20.0 µs–53.2 µs) | 25.5 µs (22.4 µs–30.9 µs) | 31.4 µs (26.9 µs–51.9 µs) | 5.48 µs (5.31 µs–5.60 µs) | 11.3 µs (10.5 µs–14.0 µs) |
| 2 500 | 276 µs (214 µs–526 µs) | 375 µs (349 µs–604 µs) | 378 µs (353 µs–557 µs) | 318 µs (305 µs–328 µs) | 720 µs (663 µs–872 µs) |
| 5 000 | 325 µs (281 µs–380 µs) | 718 µs (680 µs–1.47 ms) | 764 µs (694 µs–1.11 ms) | 648 µs (605 µs–706 µs) | 1.34 ms (1.17 ms–1.50 ms) |
| 7 500 | 612 µs (471 µs–1.01 ms) | 997 µs (922 µs–1.15 ms) | 1.04 ms (992 µs–3.30 ms) | 910 µs (905 µs–1.04 ms) | 2.01 ms (1.75 ms–2.15 ms) |
| 10 000 | 605 µs (512 µs–851 µs) | 1.30 ms (1.22 ms–2.13 ms) | 1.43 ms (1.39 ms–1.87 ms) | 1.22 ms (1.21 ms–1.32 ms) | 2.48 ms (2.33 ms–3.46 ms) |
| 12 500 | 806 µs (662 µs–957 µs) | 1.72 ms (1.52 ms–1.89 ms) | 1.76 ms (1.64 ms–2.48 ms) | 1.80 ms (1.51 ms–2.09 ms) | 3.34 ms (2.93 ms–3.68 ms) |
| 15 000 | 802 µs (744 µs–1.11 ms) | 2.17 ms (2.02 ms–3.39 ms) | 2.12 ms (2.03 ms–3.65 ms) | 2.05 ms (1.94 ms–2.33 ms) | 3.90 ms (3.52 ms–4.43 ms) |
| 17 500 | 1.00 ms (861 µs–1.91 ms) | 2.28 ms (2.13 ms–2.50 ms) | 2.58 ms (2.40 ms–4.96 ms) | 2.28 ms (2.13 ms–2.53 ms) | 4.54 ms (4.05 ms–5.14 ms) |
| 20 000 | 1.23 ms (1.11 ms–1.62 ms) | 2.76 ms (2.53 ms–4.10 ms) | 2.78 ms (2.66 ms–4.03 ms) | 2.77 ms (2.71 ms–2.98 ms) | 5.26 ms (5.00 ms–5.71 ms) |

Each cell: median (fastest–slowest sample).

## Windows

GitHub-hosted win25-vs2026 (20261213.340.1); AMD EPYC 7763 64-Core Processor, 2 cores, 4 threads, 16 GiB; rustc 1.97.0 (2d8144b78 2026-07-07), release build, system allocator; tokio 1.54.2; Node v26.15.1 (V8 14.6.202.34-node.59); commit `4503e5b13b1a`, run 50538479652, 2026-12-19.

- **lithia** (`lithia-core` 1.0.0-rc.3): SourceNode and DerivedNode from node!; a store's fields and a cell's outputs are sub-nodes (spec §7.6); as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; a store is reactive_stores 0.4.4's ArcStore of a Vec, read by index; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; a store is dioxus-stores 0.7.10's Store of a Vec, read by index; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; a store is a signal of a Vec with a selector per field; on one thread; memos recompute as a write propagates, then every leaf is read.
- **solid** (`@solidjs/signals` 2.0.5): createSignal, createMemo (eager and equality-checked, as by default) and createRoot from @solidjs/signals, Solid 2.0's reactive core, which solid-js re-exports in its browser build (on Node, solid-js resolves to its server build, which does not react); a store is createStore of an array, read by index, and cell-outputs' outputs are a createProjection; on Node's one thread, each case in a fresh process; each write runs in flush(), which applies it and recomputes the memos it reaches, then every leaf is read; the parallel cases' xorshift runs on two 32-bit halves, JavaScript having no 64-bit integer but BigInt; the times include V8's garbage collection, and allocations are not counted.

| case | lithia | leptos | dioxus | sycamore | solid |
|---|---:|---:|---:|---:|---:|
| parallel | 770 µs (756 µs–812 µs) | 2.44 ms (2.43 ms–2.51 ms) | 2.45 ms (2.44 ms–2.47 ms) | 2.40 ms (2.40 ms–2.48 ms) | 3.73 ms (3.71 ms–3.97 ms) |
| deep | 48.4 µs (47.7 µs–62.1 µs) | 759 µs (755 µs–777 µs) | 74.8 µs (74.3 µs–113 µs) | 9.52 µs (9.39 µs–9.80 µs) | 30.9 µs (30.4 µs–31.6 µs) |
| broad | 407 µs (402 µs–419 µs) | 2.93 ms (2.92 ms–3.05 ms) | 1.14 ms (1.09 ms–1.53 ms) | 518 µs (517 µs–551 µs) | 220 µs (216 µs–231 µs) |
| diamonds | 20.0 µs (19.8 µs–25.5 µs) | 1.40 ms (1.39 ms–2.40 ms) | 23.4 µs (23.0 µs–38.2 µs) | 3.55 µs (3.53 µs–3.66 µs) | 10.8 µs (10.5 µs–17.9 µs) |
| tree | 5.38 µs (5.33 µs–6.12 µs) | 13.1 µs (13.0 µs–17.6 µs) | 10.6 µs (10.5 µs–10.7 µs) | 1.55 µs (1.53 µs–1.58 µs) | 3.65 µs (3.53 µs–6.29 µs) |
| avoidable | 1.34 µs (1.33 µs–1.49 µs) | 30.8 µs (30.6 µs–31.8 µs) | 827 ns (811 ns–858 ns) | 1.36 µs (1.35 µs–1.40 µs) | 844 ns (830 ns–1.15 µs) |
| create | 2.81 ms (2.75 ms–2.93 ms) | 1.03 ms (925 µs–1.49 ms) | 2.00 ms (1.85 ms–2.14 ms) | 241 µs (240 µs–246 µs) | 309 µs (300 µs–342 µs) |
| store | 4.06 µs (4.01 µs–4.34 µs) | 25.5 µs (25.3 µs–26.0 µs) | 4.86 µs (4.79 µs–5.23 µs) | 6.31 µs (6.29 µs–6.38 µs) | 6.53 µs (6.18 µs–16.2 µs) |
| store-all | 130 µs (128 µs–144 µs) | 167 µs (166 µs–195 µs) | 126 µs (123 µs–129 µs) | 16.6 µs (16.6 µs–19.8 µs) | 73.9 µs (72.8 µs–135 µs) |
| store-split | 3.84 µs (3.76 µs–3.95 µs) | 21.3 µs (21.1 µs–22.3 µs) | 3.69 µs (3.59 µs–3.81 µs) | 1.57 µs (1.57 µs–1.63 µs) | 4.76 µs (4.65 µs–6.17 µs) |
| store-projections | 27.5 µs (23.7 µs–29.9 µs) | 66.1 µs (65.5 µs–101 µs) | 24.6 µs (24.3 µs–32.0 µs) | 7.72 µs (7.55 µs–7.89 µs) | 14.4 µs (11.9 µs–24.5 µs) |
| store-create | 460 µs (352 µs–530 µs) | 181 µs (180 µs–197 µs) | 257 µs (238 µs–296 µs) | 35.3 µs (35.2 µs–58.1 µs) | 79.4 µs (74.7 µs–128 µs) |
| cell | 8.48 µs (7.79 µs–10.3 µs) | 84.9 µs (83.9 µs–91.4 µs) | 25.5 µs (25.2 µs–26.5 µs) | 6.58 µs (6.53 µs–6.73 µs) | 18.9 µs (16.6 µs–33.0 µs) |
| store-outputs | 4.15 µs (4.02 µs–7.77 µs) | 25.5 µs (25.3 µs–26.0 µs) | 4.92 µs (4.84 µs–5.12 µs) | 6.32 µs (6.28 µs–6.34 µs) | 7.09 µs (6.22 µs–16.3 µs) |
| cell-outputs | 9.14 µs (8.37 µs–15.5 µs) | 84.3 µs (84.0 µs–85.6 µs) | 25.3 µs (25.2 µs–37.7 µs) | 6.52 µs (6.50 µs–6.83 µs) | 33.6 µs (23.5 µs–50.7 µs) |

| nodes | lithia | leptos | dioxus | sycamore | solid |
|---:|---:|---:|---:|---:|---:|
| 10 | 215 µs (178 µs–238 µs) | 380 µs (378 µs–392 µs) | 381 µs (379 µs–388 µs) | 375 µs (374 µs–377 µs) | 592 µs (582 µs–682 µs) |
| 30 | 427 µs (420 µs–519 µs) | 1.14 ms (1.14 ms–1.16 ms) | 1.14 ms (1.14 ms–1.20 ms) | 1.12 ms (1.12 ms–1.16 ms) | 1.75 ms (1.74 ms–2.02 ms) |
| 100 | 1.13 ms (1.11 ms–1.17 ms) | 3.82 ms (3.81 ms–3.95 ms) | 3.83 ms (3.81 ms–3.94 ms) | 3.76 ms (3.74 ms–3.88 ms) | 5.83 ms (5.78 ms–6.28 ms) |
| 300 | 3.14 ms (3.10 ms–3.32 ms) | 11.6 ms (11.5 ms–11.8 ms) | 11.5 ms (11.5 ms–11.6 ms) | 11.3 ms (11.3 ms–11.6 ms) | 17.5 ms (17.4 ms–18.3 ms) |
| 1 000 | 10.2 ms (10.1 ms–13.5 ms) | 40.1 ms (40.0 ms–40.9 ms) | 39.2 ms (38.7 ms–40.3 ms) | 38.0 ms (37.9 ms–38.5 ms) | 58.2 ms (57.6 ms–60.1 ms) |
| 3 000 | 30.9 ms (30.6 ms–39.2 ms) | 135 ms (134 ms–137 ms) | 121 ms (120 ms–124 ms) | 117 ms (116 ms–118 ms) | 174 ms (173 ms–182 ms) |
| 10 000 | 104 ms (103 ms–115 ms) | 600 ms (598 ms–602 ms) | 422 ms (419 ms–430 ms) | 418 ms (417 ms–419 ms) | 582 ms (579 ms–592 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore | solid |
|---:|---:|---:|---:|---:|---:|
| 0 | 107 µs (103 µs–110 µs) | 43.5 µs (43.3 µs–44.8 µs) | 40.8 µs (40.6 µs–44.5 µs) | 8.66 µs (8.60 µs–8.93 µs) | 18.2 µs (17.9 µs–19.9 µs) |
| 2 500 | 197 µs (195 µs–205 µs) | 343 µs (341 µs–345 µs) | 340 µs (339 µs–345 µs) | 308 µs (306 µs–323 µs) | 504 µs (491 µs–774 µs) |
| 5 000 | 276 µs (271 µs–302 µs) | 643 µs (640 µs–668 µs) | 640 µs (639 µs–645 µs) | 607 µs (604 µs–609 µs) | 973 µs (965 µs–1.05 ms) |
| 7 500 | 367 µs (355 µs–466 µs) | 943 µs (940 µs–985 µs) | 943 µs (936 µs–1.01 ms) | 906 µs (903 µs–916 µs) | 1.44 ms (1.43 ms–1.54 ms) |
| 10 000 | 446 µs (436 µs–550 µs) | 1.25 ms (1.24 ms–1.30 ms) | 1.24 ms (1.24 ms–1.26 ms) | 1.20 ms (1.20 ms–1.21 ms) | 1.91 ms (1.89 ms–2.03 ms) |
| 12 500 | 524 µs (511 µs–542 µs) | 1.54 ms (1.54 ms–1.61 ms) | 1.54 ms (1.54 ms–1.55 ms) | 1.51 ms (1.50 ms–1.53 ms) | 2.35 ms (2.33 ms–2.48 ms) |
| 15 000 | 607 µs (592 µs–640 µs) | 1.84 ms (1.84 ms–1.87 ms) | 1.84 ms (1.84 ms–1.86 ms) | 1.81 ms (1.80 ms–1.83 ms) | 2.80 ms (2.78 ms–3.01 ms) |
| 17 500 | 690 µs (671 µs–736 µs) | 2.14 ms (2.14 ms–2.16 ms) | 2.14 ms (2.14 ms–2.21 ms) | 2.11 ms (2.10 ms–2.17 ms) | 3.32 ms (3.29 ms–3.75 ms) |
| 20 000 | 777 µs (759 µs–835 µs) | 2.44 ms (2.43 ms–2.45 ms) | 2.45 ms (2.43 ms–2.65 ms) | 2.41 ms (2.39 ms–2.50 ms) | 3.74 ms (3.70 ms–3.92 ms) |

Each cell: median (fastest–slowest sample).
