<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Ports round 1: experiments

One outline per experiment (hypothesis, change, evidence, verdict, pitfalls); the full folders are on
the hub at `c1dd3ec`. `versions`, `reserved` and `access` reached `nightly` through `verify/ports-on-rc2`.

`measure.py`, which counted these instructions, is in the history at `4ae34a2`, the commit before its
removal; it built `crates/compare`'s harness and examples as they were then. [research/profiling](../../profiling/README.md)
measures now: `run.py --against BASE --stages trace` gives instructions per iteration against a base.

- PH1 [`parent-filter`](parent-filter.md): reject, +1.2–3% on plain nodes.
- PH1 [`versions`](versions.md): adopt.
- PH4 [`reserved`](reserved.md): adopt, stacked on `versions`.
- PH7 [`access`](access.md): adopt with `reserved`, stacked on it.
