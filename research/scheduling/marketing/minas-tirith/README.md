<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Comparison results

Written by `.github/scripts/compare_plot.py` from the JSON files beside it, which `crates/compare` writes on GitHub-hosted runners. Times are per iteration: one write, then reading every leaf. Each sample times enough iterations to take about 10 ms, and each library's values are checked after every sample. The charts leave out create and tree; their numbers are here.

## Windows

Minas_Tirith, Microsoft Windows 11 Home 10.0.26300 x86_64; AMD Ryzen 9 7950X3D 16-Core Processor, 16 cores, 32 threads, 63 GiB; rustc 1.97.0 (2d8144b78 2026-07-07), release build, mimalloc allocator; tokio 1.54.1; commit `7d9be9ae6152`, run local, 2026-12-01.

- **lithia** (`lithia-core` 1.0.0-rc.2): SourceNode and DerivedNode from node!; as #[lithia::main] runs it: a lithia scope in block_on on a multi-threaded tokio runtime with a worker per logical core; flush() after each write, then every leaf is read.
- **leptos** (`reactive_graph` 0.2.16): ArcRwSignal and ArcMemo, Leptos's thread-safe reference-counted signals and memos; on one thread; after each write every leaf is read, and memos recompute when read.
- **dioxus** (`dioxus-signals` 0.7.10): Signal and Memo in a VirtualDom with an empty app; on one thread; process_events() after each write, then every leaf is read.
- **sycamore** (`sycamore-reactive` 0.9.4): create_signal and create_selector in a root; on one thread; memos recompute as a write propagates, then every leaf is read.

| case | lithia | leptos | dioxus | sycamore |
|---|---:|---:|---:|---:|
| parallel | 238 µs (215 µs–274 µs) | 1.47 ms (1.45 ms–1.49 ms) | 1.43 ms (1.42 ms–1.44 ms) | 1.45 ms (1.42 ms–1.48 ms) |
| deep | 31.5 µs (30.9 µs–37.3 µs) | 226 µs (223 µs–262 µs) | 32.0 µs (31.7 µs–32.8 µs) | 5.49 µs (5.40 µs–5.66 µs) |
| broad | 276 µs (262 µs–288 µs) | 1.26 ms (1.24 ms–1.27 ms) | 496 µs (487 µs–510 µs) | 309 µs (306 µs–332 µs) |
| diamonds | 11.8 µs (11.5 µs–12.3 µs) | 431 µs (425 µs–506 µs) | 10.5 µs (10.3 µs–10.9 µs) | 1.82 µs (1.75 µs–1.94 µs) |
| tree | 3.36 µs (3.31 µs–3.43 µs) | 4.35 µs (4.28 µs–4.53 µs) | 3.51 µs (3.47 µs–3.94 µs) | 579 ns (567 ns–596 ns) |
| avoidable | 789 ns (772 ns–803 ns) | 9.75 µs (9.58 µs–10.3 µs) | 349 ns (346 ns–414 ns) | 902 ns (853 ns–1.11 µs) |
| create | 2.94 ms (2.92 ms–3.05 ms) | 314 µs (306 µs–323 µs) | 946 µs (912 µs–1.05 ms) | 79.3 µs (78.7 µs–83.0 µs) |

| nodes | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 10 | 70.6 µs (63.4 µs–82.4 µs) | 232 µs (222 µs–236 µs) | 226 µs (222 µs–230 µs) | 225 µs (223 µs–228 µs) |
| 30 | 159 µs (149 µs–174 µs) | 695 µs (683 µs–710 µs) | 668 µs (665 µs–671 µs) | 693 µs (675 µs–731 µs) |
| 100 | 310 µs (268 µs–360 µs) | 2.29 ms (2.22 ms–2.35 ms) | 2.34 ms (2.22 ms–2.39 ms) | 2.22 ms (2.12 ms–2.36 ms) |
| 300 | 586 µs (509 µs–680 µs) | 6.88 ms (6.55 ms–7.30 ms) | 6.78 ms (6.67 ms–6.98 ms) | 6.89 ms (6.75 ms–7.23 ms) |
| 1 000 | 1.72 ms (1.55 ms–1.87 ms) | 23.6 ms (22.9 ms–24.8 ms) | 23.3 ms (22.7 ms–24.5 ms) | 22.6 ms (21.8 ms–23.6 ms) |
| 3 000 | 3.83 ms (3.58 ms–4.30 ms) | 77.5 ms (74.5 ms–81.0 ms) | 71.8 ms (69.2 ms–76.4 ms) | 70.4 ms (67.2 ms–73.2 ms) |
| 10 000 | 10.9 ms (10.6 ms–11.4 ms) | 330 ms (323 ms–342 ms) | 262 ms (249 ms–269 ms) | 248 ms (240 ms–255 ms) |

| rounds of work per node | lithia | leptos | dioxus | sycamore |
|---:|---:|---:|---:|---:|
| 0 | 20.8 µs (20.5 µs–21.4 µs) | 18.8 µs (18.4 µs–23.5 µs) | 17.6 µs (17.0 µs–18.0 µs) | 4.94 µs (4.85 µs–5.15 µs) |
| 2 500 | 80.5 µs (76.6 µs–95.0 µs) | 194 µs (193 µs–195 µs) | 200 µs (193 µs–205 µs) | 187 µs (184 µs–190 µs) |
| 5 000 | 121 µs (115 µs–135 µs) | 370 µs (369 µs–372 µs) | 393 µs (387 µs–400 µs) | 345 µs (343 µs–357 µs) |
| 7 500 | 148 µs (133 µs–164 µs) | 539 µs (531 µs–549 µs) | 559 µs (552 µs–577 µs) | 563 µs (532 µs–570 µs) |
| 10 000 | 159 µs (155 µs–170 µs) | 763 µs (747 µs–771 µs) | 758 µs (744 µs–788 µs) | 713 µs (707 µs–722 µs) |
| 12 500 | 183 µs (178 µs–205 µs) | 914 µs (901 µs–933 µs) | 984 µs (963 µs–1.02 ms) | 883 µs (880 µs–888 µs) |
| 15 000 | 208 µs (198 µs–244 µs) | 1.09 ms (1.06 ms–1.11 ms) | 1.12 ms (1.11 ms–1.18 ms) | 1.04 ms (1.02 ms–1.06 ms) |
| 17 500 | 225 µs (209 µs–235 µs) | 1.24 ms (1.21 ms–1.26 ms) | 1.26 ms (1.21 ms–1.32 ms) | 1.29 ms (1.19 ms–1.32 ms) |
| 20 000 | 249 µs (227 µs–272 µs) | 1.50 ms (1.47 ms–1.53 ms) | 1.42 ms (1.37 ms–1.45 ms) | 1.45 ms (1.42 ms–1.48 ms) |

Each cell: median (fastest–slowest sample).
