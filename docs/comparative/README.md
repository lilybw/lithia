<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Comparison results

`crates/compare` runs the same cases on lithia, Leptos, Dioxus and Sycamore, and `crates/compare/solid` on Solid 2.0 under Node, wherever Node is installed. Each folder here holds one machine's results, written by `.github/scripts/compare_local.py` and named after the machine; the GitHub-hosted runners' results are written after every release to [`github-runner` on the `stats` branch](https://github.com/lilybw/lithia/blob/stats/docs/comparative/github-runner/README.md). Everything below was detected by the runs themselves.

| set | machine | system | compiler and allocator | commit | date | results |
|---|---|---|---|---|---|---|
| minas-tirith | AMD Ryzen 9 7950X3D 16-Core Processor, 16 cores, 32 threads, 63 GiB | Microsoft Windows 11 Home 10.0.26300 x86_64 | rustc 1.97.0 (2d8144b78 2026-07-07), mimalloc allocator | `4cd96fc50bb0` | 2026-12-12 | [numbers](minas-tirith/README.md), [charts](minas-tirith/charts) |
| spectra | AMD Ryzen 7 8845HS w/ Radeon 780M Graphics, 8 cores, 16 threads, 13 GiB | CachyOS x86_64 | rustc 1.100.0 (0ef1bc386 2026-11-09) (Arch Linux rust 1:1.100.0-1), mimalloc allocator | `c6f059fa23fa` | 2026-11-29 | [numbers](spectra/README.md), [charts](spectra/charts) |
