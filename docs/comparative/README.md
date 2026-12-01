<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Comparison results

`crates/compare` runs the same cases on lithia, Leptos, Dioxus and Sycamore. Each folder here holds one machine's results, written by `.github/scripts/compare_local.py` and named after the machine; the GitHub-hosted runners' results are written after every release to [`github-runner` on the `stats` branch](https://github.com/lilybw/lithia/blob/stats/docs/comparative/github-runner/README.md). Everything below was detected by the runs themselves.

| set | machine | system | compiler and allocator | commit | date | results |
|---|---|---|---|---|---|---|
| spectra | AMD Ryzen 7 8845HS w/ Radeon 780M Graphics, 8 cores, 16 threads, 13 GiB | CachyOS x86_64 | rustc 1.100.0 (0ef1bc386 2026-11-09) (Arch Linux rust 1:1.100.0-1), mimalloc allocator | `c6f059fa23fa` | 2026-11-29 | [numbers](spectra/README.md), [charts](spectra/charts) |
