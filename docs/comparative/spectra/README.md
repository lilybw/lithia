<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Comparison results

Written by `.github/scripts/compare_plot.py` from the JSON files beside it, which `crates/compare` writes on GitHub-hosted runners. Times are per iteration: one write, then reading every leaf. Each sample times enough iterations to take about 10 ms, and each library's values are checked after every sample. The charts leave out create and tree; their numbers are here.

## Linux

CachyOS x86_64; AMD Ryzen 7 8845HS w/ Radeon 780M Graphics, 8 cores, 16 threads, 13 GiB; rustc 1.100.0 (0ef1bc386 2026-11-09) (Arch Linux rust 1:1.100.0-1), release build, mimalloc allocator; tokio 1.54.1; commit `c6f059fa23fa`, run local, 2026-11-29.

- **lithia** (`lithia-core` 1.0.0-rc.1): SourceNode and DerivedNode from node!; as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; on one thread; memos recompute as a write propagates, then every leaf is read.

| case | lithia | leptos | dioxus | sycamore |
|---|---:|---:|---:|---:|
| parallel | 318 µs (180 µs–449 µs) | 1.57 ms (1.57 ms–1.58 ms) | 1.57 ms (1.57 ms–1.59 ms) | 1.55 ms (1.55 ms–1.56 ms) |
| deep | 66.7 µs (66.3 µs–80.1 µs) | 250 µs (249 µs–252 µs) | 35.8 µs (35.5 µs–35.9 µs) | 5.73 µs (5.70 µs–5.76 µs) |
| broad | 263 µs (259 µs–267 µs) | 1.41 ms (1.40 ms–1.50 ms) | 560 µs (545 µs–641 µs) | 296 µs (295 µs–299 µs) |
| diamonds | 31.8 µs (30.2 µs–36.6 µs) | 450 µs (446 µs–459 µs) | 11.2 µs (11.2 µs–11.6 µs) | 1.89 µs (1.85 µs–2.17 µs) |
| tree | 12.1 µs (11.4 µs–14.0 µs) | 4.66 µs (4.65 µs–4.68 µs) | 3.81 µs (3.79 µs–3.86 µs) | 576 ns (575 ns–589 ns) |
| avoidable | 23.0 µs (19.0 µs–27.4 µs) | 9.80 µs (9.66 µs–11.3 µs) | 373 ns (372 ns–381 ns) | 744 ns (737 ns–748 ns) |
| create | 3.60 ms (3.40 ms–4.67 ms) | 330 µs (324 µs–338 µs) | 1.39 ms (940 µs–2.38 ms) | 80.2 µs (79.8 µs–81.4 µs) |

| nodes | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 10 | 54.8 µs (52.5 µs–92.0 µs) | 245 µs (245 µs–247 µs) | 246 µs (245 µs–250 µs) | 242 µs (242 µs–244 µs) |
| 30 | 103 µs (98.1 µs–229 µs) | 736 µs (735 µs–743 µs) | 737 µs (736 µs–747 µs) | 726 µs (726 µs–733 µs) |
| 100 | 495 µs (383 µs–582 µs) | 2.47 ms (2.46 ms–2.52 ms) | 2.46 ms (2.45 ms–2.48 ms) | 2.45 ms (2.42 ms–2.98 ms) |
| 300 | 1.10 ms (901 µs–1.20 ms) | 7.46 ms (7.43 ms–9.19 ms) | 7.39 ms (7.34 ms–8.81 ms) | 7.38 ms (7.32 ms–8.91 ms) |
| 1 000 | 2.73 ms (2.28 ms–3.29 ms) | 25.7 ms (25.5 ms–29.1 ms) | 25.0 ms (24.8 ms–28.1 ms) | 24.6 ms (24.4 ms–26.4 ms) |
| 3 000 | 8.25 ms (6.44 ms–13.9 ms) | 84.0 ms (83.3 ms–85.1 ms) | 78.5 ms (76.9 ms–85.3 ms) | 75.2 ms (74.9 ms–77.6 ms) |
| 10 000 | 27.3 ms (24.7 ms–33.0 ms) | 370 ms (362 ms–380 ms) | 319 ms (310 ms–343 ms) | 267 ms (266 ms–272 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 0 | 33.1 µs (31.0 µs–57.0 µs) | 20.2 µs (20.2 µs–20.3 µs) | 19.5 µs (18.9 µs–22.0 µs) | 4.57 µs (4.55 µs–4.60 µs) |
| 2 500 | 58.2 µs (56.2 µs–76.8 µs) | 214 µs (213 µs–214 µs) | 224 µs (211 µs–226 µs) | 198 µs (198 µs–199 µs) |
| 5 000 | 80.2 µs (77.2 µs–169 µs) | 407 µs (406 µs–409 µs) | 408 µs (403 µs–415 µs) | 391 µs (391 µs–392 µs) |
| 7 500 | 101 µs (98.1 µs–231 µs) | 602 µs (600 µs–606 µs) | 597 µs (596 µs–603 µs) | 584 µs (584 µs–588 µs) |
| 10 000 | 119 µs (113 µs–256 µs) | 797 µs (794 µs–801 µs) | 790 µs (789 µs–802 µs) | 777 µs (777 µs–780 µs) |
| 12 500 | 190 µs (134 µs–322 µs) | 991 µs (989 µs–1.17 ms) | 991 µs (982 µs–1.06 ms) | 970 µs (969 µs–974 µs) |
| 15 000 | 210 µs (140 µs–326 µs) | 1.18 ms (1.18 ms–1.20 ms) | 1.18 ms (1.18 ms–1.22 ms) | 1.17 ms (1.16 ms–1.35 ms) |
| 17 500 | 271 µs (209 µs–380 µs) | 1.38 ms (1.38 ms–1.39 ms) | 1.37 ms (1.37 ms–1.38 ms) | 1.36 ms (1.36 ms–1.60 ms) |
| 20 000 | 350 µs (269 µs–497 µs) | 1.57 ms (1.57 ms–1.60 ms) | 1.57 ms (1.56 ms–1.89 ms) | 1.56 ms (1.56 ms–1.57 ms) |

Each cell: median (fastest–slowest sample).
