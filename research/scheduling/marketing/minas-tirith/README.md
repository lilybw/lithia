<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Comparison results

Written by `.github/scripts/compare_plot.py` from the JSON files beside it, which `crates/compare` writes on GitHub-hosted runners. Times are per iteration: one write, then reading every leaf. Each sample times enough iterations to take about 10 ms, and each library's values are checked after every sample. The charts leave out create and tree; their numbers are here.

## Windows

Minas_Tirith, Microsoft Windows 11 Home 10.0.26300 x86_64; AMD Ryzen 9 7950X3D 16-Core Processor, 16 cores, 32 threads, 63 GiB; rustc 1.97.0 (2d8144b78 2026-07-07), release build, mimalloc allocator; tokio 1.54.1; commit `d5f4709f7dde`, run local, 2026-12-01.

- **lithia** (`lithia-core` 1.0.0-rc.1): SourceNode and DerivedNode from node!; as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; on one thread; memos recompute as a write propagates, then every leaf is read.

| case | lithia | leptos | dioxus | sycamore |
|---|---:|---:|---:|---:|
| parallel | 244 µs (217 µs–280 µs) | 1.49 ms (1.45 ms–1.54 ms) | 1.47 ms (1.44 ms–1.52 ms) | 1.49 ms (1.46 ms–1.54 ms) |
| deep | 32.9 µs (31.9 µs–33.9 µs) | 225 µs (224 µs–231 µs) | 32.3 µs (31.6 µs–33.4 µs) | 5.63 µs (5.32 µs–6.09 µs) |
| broad | 269 µs (259 µs–299 µs) | 1.29 ms (1.26 ms–1.34 ms) | 481 µs (469 µs–494 µs) | 303 µs (300 µs–413 µs) |
| diamonds | 11.9 µs (11.6 µs–13.0 µs) | 418 µs (411 µs–469 µs) | 10.2 µs (9.85 µs–10.7 µs) | 1.75 µs (1.64 µs–2.34 µs) |
| tree | 3.37 µs (3.35 µs–3.52 µs) | 4.31 µs (4.23 µs–4.43 µs) | 3.62 µs (3.56 µs–3.80 µs) | 573 ns (546 ns–671 ns) |
| avoidable | 770 ns (767 ns–802 ns) | 10.2 µs (10.0 µs–10.7 µs) | 355 ns (346 ns–390 ns) | 879 ns (855 ns–1.01 µs) |
| create | 3.08 ms (3.01 ms–3.18 ms) | 310 µs (303 µs–331 µs) | 908 µs (759 µs–985 µs) | 87.8 µs (78.3 µs–110 µs) |

| nodes | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 10 | 69.2 µs (65.1 µs–76.4 µs) | 234 µs (232 µs–238 µs) | 231 µs (226 µs–235 µs) | 223 µs (220 µs–236 µs) |
| 30 | 158 µs (149 µs–184 µs) | 672 µs (664 µs–680 µs) | 687 µs (677 µs–703 µs) | 704 µs (678 µs–749 µs) |
| 100 | 312 µs (279 µs–338 µs) | 2.18 ms (2.14 ms–2.31 ms) | 2.17 ms (2.14 ms–2.23 ms) | 2.15 ms (2.12 ms–2.34 ms) |
| 300 | 638 µs (526 µs–768 µs) | 6.77 ms (6.75 ms–7.41 ms) | 6.87 ms (6.43 ms–7.11 ms) | 6.61 ms (6.40 ms–8.03 ms) |
| 1 000 | 1.71 ms (1.47 ms–1.77 ms) | 24.1 ms (22.5 ms–25.8 ms) | 23.7 ms (22.3 ms–24.5 ms) | 22.6 ms (21.6 ms–24.5 ms) |
| 3 000 | 3.91 ms (3.63 ms–4.16 ms) | 78.4 ms (74.2 ms–81.7 ms) | 74.1 ms (71.2 ms–82.3 ms) | 69.9 ms (66.4 ms–74.2 ms) |
| 10 000 | 11.1 ms (10.7 ms–11.8 ms) | 328 ms (315 ms–336 ms) | 257 ms (245 ms–282 ms) | 250 ms (241 ms–254 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 0 | 21.7 µs (20.9 µs–23.5 µs) | 18.8 µs (18.2 µs–19.1 µs) | 18.4 µs (17.3 µs–23.7 µs) | 4.36 µs (4.28 µs–4.89 µs) |
| 2 500 | 83.6 µs (78.1 µs–92.2 µs) | 201 µs (195 µs–205 µs) | 198 µs (186 µs–209 µs) | 176 µs (174 µs–182 µs) |
| 5 000 | 121 µs (116 µs–135 µs) | 368 µs (356 µs–390 µs) | 381 µs (373 µs–395 µs) | 363 µs (357 µs–369 µs) |
| 7 500 | 148 µs (140 µs–163 µs) | 546 µs (525 µs–556 µs) | 554 µs (545 µs–572 µs) | 547 µs (517 µs–601 µs) |
| 10 000 | 170 µs (162 µs–188 µs) | 697 µs (692 µs–776 µs) | 759 µs (720 µs–803 µs) | 711 µs (708 µs–754 µs) |
| 12 500 | 189 µs (176 µs–361 µs) | 914 µs (901 µs–930 µs) | 926 µs (909 µs–975 µs) | 899 µs (885 µs–913 µs) |
| 15 000 | 207 µs (194 µs–230 µs) | 1.08 ms (1.03 ms–1.14 ms) | 1.14 ms (1.12 ms–1.16 ms) | 1.07 ms (1.06 ms–1.07 ms) |
| 17 500 | 236 µs (221 µs–247 µs) | 1.26 ms (1.25 ms–1.28 ms) | 1.27 ms (1.25 ms–1.29 ms) | 1.24 ms (1.24 ms–1.26 ms) |
| 20 000 | 240 µs (220 µs–283 µs) | 1.43 ms (1.42 ms–1.50 ms) | 1.50 ms (1.48 ms–1.54 ms) | 1.45 ms (1.43 ms–1.56 ms) |

Each cell: median (fastest–slowest sample).
