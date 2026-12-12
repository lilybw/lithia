<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Comparison results

Written by `.github/scripts/compare_plot.py` from the JSON files beside it, which `crates/compare` writes on GitHub-hosted runners. Times are per iteration: one write, then reading every leaf. Each sample times enough iterations to take about 10 ms, and each library's values are checked after every sample.

## Windows

Minas_Tirith, Microsoft Windows 11 Home 10.0.26300 x86_64; AMD Ryzen 9 7950X3D 16-Core Processor, 16 cores, 32 threads, 63 GiB; rustc 1.97.0 (2d8144b78 2026-07-07), release build, mimalloc allocator; tokio 1.54.1; commit `4cd96fc50bb0`, run local, 2026-12-12.

- **lithia** (`lithia-core` 1.0.0-rc.3): SourceNode and DerivedNode from node!; a store's fields and a cell's outputs are sub-nodes (spec §7.6); as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; a store is reactive_stores 0.4.4's ArcStore of a Vec, read by index; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; a store is dioxus-stores 0.7.10's Store of a Vec, read by index; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; a store is a signal of a Vec with a selector per field; on one thread; memos recompute as a write propagates, then every leaf is read.

| case | lithia | leptos | dioxus | sycamore |
|---|---:|---:|---:|---:|
| parallel | 239 µs (210 µs–257 µs) | 1.50 ms (1.50 ms–1.53 ms) | 1.57 ms (1.56 ms–1.65 ms) | 1.55 ms (1.54 ms–1.56 ms) |
| deep | 25.9 µs (25.8 µs–26.0 µs) | 241 µs (238 µs–244 µs) | 34.9 µs (34.6 µs–48.7 µs) | 6.09 µs (6.03 µs–8.43 µs) |
| broad | 224 µs (216 µs–249 µs) | 1.33 ms (1.32 ms–1.36 ms) | 541 µs (537 µs–551 µs) | 341 µs (333 µs–449 µs) |
| diamonds | 10.5 µs (10.5 µs–10.7 µs) | 436 µs (434 µs–484 µs) | 11.0 µs (10.9 µs–14.1 µs) | 1.88 µs (1.86 µs–2.24 µs) |
| tree | 2.88 µs (2.87 µs–2.93 µs) | 4.76 µs (4.73 µs–4.79 µs) | 3.81 µs (3.78 µs–3.87 µs) | 609 ns (599 ns–805 ns) |
| avoidable | 755 ns (750 ns–775 ns) | 10.3 µs (10.2 µs–10.7 µs) | 385 ns (382 ns–556 ns) | 940 ns (935 ns–968 ns) |
| create | 903 µs (895 µs–918 µs) | 324 µs (323 µs–326 µs) | 887 µs (817 µs–1.04 ms) | 83.7 µs (83.1 µs–85.1 µs) |
| store | 2.18 µs (2.16 µs–2.32 µs) | 11.5 µs (11.4 µs–12.0 µs) | 2.44 µs (2.40 µs–9.69 µs) | 4.35 µs (4.33 µs–4.38 µs) |
| store-all | 38.3 µs (37.0 µs–41.5 µs) | 58.6 µs (58.2 µs–61.1 µs) | 54.4 µs (54.0 µs–55.7 µs) | 10.2 µs (10.1 µs–10.8 µs) |
| store-split | 2.02 µs (2.00 µs–2.12 µs) | 9.44 µs (9.39 µs–9.54 µs) | 1.96 µs (1.92 µs–2.08 µs) | 1.11 µs (1.06 µs–1.13 µs) |
| store-projections | 12.1 µs (12.0 µs–12.7 µs) | 25.9 µs (25.8 µs–26.3 µs) | 10.8 µs (10.7 µs–11.5 µs) | 4.41 µs (4.36 µs–4.89 µs) |
| store-create | 136 µs (131 µs–193 µs) | 67.2 µs (66.8 µs–67.5 µs) | 114 µs (109 µs–139 µs) | 14.2 µs (14.1 µs–15.3 µs) |
| cell | 4.12 µs (4.11 µs–4.14 µs) | 33.5 µs (33.3 µs–35.7 µs) | 11.1 µs (11.0 µs–39.9 µs) | 3.96 µs (3.94 µs–4.03 µs) |
| store-outputs | 2.12 µs (2.11 µs–2.15 µs) | 11.6 µs (11.5 µs–11.8 µs) | 2.44 µs (2.42 µs–3.13 µs) | 4.45 µs (4.43 µs–4.47 µs) |
| cell-outputs | 4.65 µs (4.61 µs–4.96 µs) | 33.3 µs (33.2 µs–34.1 µs) | 11.0 µs (10.9 µs–11.2 µs) | 3.97 µs (3.94 µs–4.05 µs) |

| nodes | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 10 | 66.4 µs (65.1 µs–71.2 µs) | 234 µs (233 µs–235 µs) | 245 µs (244 µs–263 µs) | 241 µs (240 µs–256 µs) |
| 30 | 153 µs (150 µs–166 µs) | 703 µs (699 µs–718 µs) | 733 µs (731 µs–746 µs) | 723 µs (721 µs–730 µs) |
| 100 | 303 µs (280 µs–401 µs) | 2.35 ms (2.34 ms–2.37 ms) | 2.44 ms (2.43 ms–2.53 ms) | 2.41 ms (2.41 ms–2.46 ms) |
| 300 | 614 µs (522 µs–706 µs) | 7.12 ms (7.09 ms–7.19 ms) | 7.35 ms (7.31 ms–7.59 ms) | 7.25 ms (7.24 ms–7.32 ms) |
| 1 000 | 1.57 ms (1.38 ms–1.84 ms) | 24.5 ms (24.4 ms–25.1 ms) | 24.8 ms (24.6 ms–25.8 ms) | 24.5 ms (24.3 ms–25.0 ms) |
| 3 000 | 3.55 ms (3.27 ms–3.83 ms) | 84.8 ms (79.7 ms–90.9 ms) | 75.0 ms (74.5 ms–76.6 ms) | 74.8 ms (74.6 ms–76.6 ms) |
| 10 000 | 10.6 ms (10.3 ms–11.2 ms) | 371 ms (368 ms–385 ms) | 258 ms (257 ms–263 ms) | 272 ms (271 ms–280 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 0 | 16.8 µs (16.7 µs–17.5 µs) | 21.4 µs (21.3 µs–22.6 µs) | 19.6 µs (19.4 µs–25.3 µs) | 5.31 µs (5.26 µs–5.46 µs) |
| 2 500 | 83.2 µs (81.7 µs–91.4 µs) | 215 µs (214 µs–224 µs) | 212 µs (211 µs–218 µs) | 198 µs (197 µs–199 µs) |
| 5 000 | 111 µs (107 µs–120 µs) | 408 µs (406 µs–433 µs) | 406 µs (402 µs–428 µs) | 390 µs (389 µs–419 µs) |
| 7 500 | 135 µs (130 µs–149 µs) | 600 µs (599 µs–610 µs) | 597 µs (595 µs–609 µs) | 581 µs (581 µs–584 µs) |
| 10 000 | 156 µs (150 µs–175 µs) | 796 µs (792 µs–840 µs) | 789 µs (786 µs–803 µs) | 773 µs (772 µs–784 µs) |
| 12 500 | 177 µs (171 µs–194 µs) | 986 µs (984 µs–991 µs) | 986 µs (977 µs–1.01 ms) | 965 µs (964 µs–974 µs) |
| 15 000 | 196 µs (190 µs–212 µs) | 1.19 ms (1.18 ms–1.25 ms) | 1.17 ms (1.17 ms–1.20 ms) | 1.16 ms (1.16 ms–1.16 ms) |
| 17 500 | 217 µs (209 µs–229 µs) | 1.38 ms (1.37 ms–1.40 ms) | 1.37 ms (1.36 ms–1.44 ms) | 1.35 ms (1.35 ms–1.38 ms) |
| 20 000 | 238 µs (212 µs–263 µs) | 1.56 ms (1.56 ms–1.57 ms) | 1.56 ms (1.55 ms–1.58 ms) | 1.54 ms (1.54 ms–1.58 ms) |

Each cell: median (fastest–slowest sample).
