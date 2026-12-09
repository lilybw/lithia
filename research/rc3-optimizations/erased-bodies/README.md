<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `erased-bodies`: a node's body type-erased early, so the engine's generic code is compiled once (O22)

Branch `research/rc3-optimizations/erased-bodies`, from BASE `8ecc78c` (1.0.0-rc.3's engine).

## Hypothesis

Each `node!` body is a closure of its own type, so the engine's generic code is compiled again for every
node. Put the body behind a `dyn` call at the boundary, so that code is compiled once per value type.
The suite's compile stage on BASE ([`survey/profile/cloud`](../survey/profile/cloud/report.md)) puts a
release build at 6.3 ms an invocation for a source node, 10.2 ms for a derived node of one parent and
up to 24.8 ms for a node with two outputs; checking takes 0.9–7.0 ms of it.

- **Moves:** the release build per invocation, halved; checking hardly, as type and borrow checking of
  the expansion stay. Run time unchanged within 1%: one indirect call a run, which there is already.
- **Disproved if** the release build per invocation falls by less than 25%.

**Known before implementing.** The body is already behind `dyn` once it reaches the engine: `derived`
puts it in an `Arc<dyn Fn() -> K>` before `new_node`, and the run futures, nodes and commits are generic
over the value type only. What a release build compiles again per invocation, by `-Z print-mono-items`
on a probe like the suite's, is the creation entry points themselves and what they call with the
closures' types:

| form | engine instances per invocation |
|---|---|
| source | `Made::__lithia_source`, `source_made`, `source`, `source_async`, `Options::or_implicit` |
| derived | `derived`, `Options::or_implicit` |
| outputs | `derived_host`, `output_decl` twice, `Options::or_implicit` three times |
| keyed | `derived` twice, `Reclaimed::derived`, `Options::or_implicit` three times |

Most are made distinct by the default comparator's chooser alone: the closure `node!` passes so that the
value type's `PartialEq` is found once the type is known (`|p: Implicit<_>| (&&p).__lithia_implicit()`).
A plain source node of a value has no body, yet compiles five engine functions for that closure, among
them `source_async`, for the future it does not have. For a derived node of one parent, `derived`'s
instance is 463 bytes of the 1 970 bytes of machine code an invocation adds, and `or_implicit`'s 107;
monomorphization, code generation and LLVM are about 70% of its release build (`-Z time-passes`), type
and borrow checking and expansion the rest. So what erasing can remove is smaller than the hypothesis assumed; the
measurement decides by the threshold above.

## Design

- The comparator's chooser becomes a function pointer, `fn(Implicit<K>) -> Option<Equals<K>>`, in every
  entry point, in `Options::or_implicit`, `output_decl` and `Reclaimed::{derived, source}`. The
  closure `node!` passes captures nothing, so it coerces as it is, and `no_implicit` is a function
  already: `node!` does not change.
- Each entry point that takes a body (`derived`, `derived_async`, `derived_gen`, `derived_host`,
  `derived_host_async`, `source_async`, `source_gen`, `source_host_async`) is split: a shim generic over
  the body erases it, as each does now (`Body::Sync(Arc::new(body))`, the boxed future, the outputs'
  declarations collected), and calls a function generic over the value type only, which does the rest:
  the comparator, `new_node`, the handle. `source_host`, whose body runs during creation, keeps its body
  generic and hands the rest on the same way.
- `Made::__lithia_source` and `source_made` lose the closure's type with the chooser, so a plain source
  node compiles none of them again.
- Per run nothing changes: the body is the same `Arc<dyn Fn>` in the same `Body`, called the same way.
  Per creation, the chooser is called through a pointer rather than inlined.
- The public API does not change, nor does `node!`'s expansion. `lithia::__private`, which only
  `node!`'s expansion names, loses type parameters. The access module's surface is untouched.

## Guarantees

- None at risk: what a creation does, in what order, and what a run does are unchanged; only which
  generic functions the creation calls through, and their type parameters, change.
- §6.4 (the default comparator): kept; the same chooser picks it, called once per creation, as now.
- TLA+: no scheduling or lifetime step changes, so the specs and their counts are unchanged and TLC is
  not run.

## Results

Engine commit `dd2f3ce`; [`change.diff`](change.diff) against BASE. Measured on `cloud` (the 2-vCPU KVM
guest of the [profile](../survey/profile.md), glibc's allocator), which other measurements shared
throughout, taking turns through the CPU lock.

**Beyond the pre-registered design.** As first written, with the shims and the two cores plain
functions, LLVM inlined `derived_node` back into every `derived` shim: its instance grew from BASE's 463
bytes to 847, and a derived invocation added more machine code than at BASE. So the cores (`source_node`,
`derived_node`, and `source_host_node`, the rest of `source_host` once its body has run) are
`#[inline(never)]`, and the shims `#[inline]`. A derived invocation then adds 1 176 bytes of machine code
to a probe of 100 copies, against BASE's 1 374 (1 234 with the shims not marked), and the probe without
copies, ten functions of four plain source nodes, shrinks from 200 086 bytes to 140 507 (`nm`).

**Gate.** `check.py full` on `dd2f3ce`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 351 tests with trybuild's compile-fail snapshots unchanged, the 69 loom models with and without
the fast path, tools, spec citations, access names, mypy: all pass. No test is added, as no behaviour
changes. TLC not run: no scheduling or lifetime step changed.

**Compile, timed** ([`profile/cloud/diff.md`](profile/cloud/diff.md): the suite's compile stage, 200
copies of each form, the fastest of three builds; the branch built first, then BASE; per invocation):

| form | check, ms | release build, ms | change |
|---|---:|---:|---:|
| source | 0.74 → 1.62 | 10.58 → 1.36 | −87% |
| derived | 3.28 → 3.28 | 12.99 → 13.83 | +6% |
| derived-4 | 4.33 → 5.63 | 21.54 → 20.56 | −5% |
| options | 3.68 → 4.06 | 15.59 → 14.21 | −9% |
| async | 5.34 → 6.14 | 23.73 → 28.95 | +22% |
| generator | 5.17 → 7.32 | 24.58 → 31.12 | +27% |
| keyed | 5.17 → 5.37 | 17.13 → 25.70 | +50% |
| outputs | 8.49 → 12.20 | 33.30 → 36.51 | +10% |
| fields | 6.84 → 9.00 | 27.22 → 25.21 | −7% |
| source-host | 6.21 → 6.80 | 27.49 → 20.43 | −26% |

These decide nothing but `source`. Checking builds no code, so the change cannot move it, yet it moved
by 0 to +119% between the two runs; BASE's release builds read 1.3 times the survey's of 5 December
on the same machine (`derived` 12.99 ms against 10.22, `keyed` 17.13 against 13.59). The machine's
load changed between and within the runs by more than the effect. So the compiler's own work was
counted instead.

**Compile, counted** ([`compile/cloud.json`](compile/cloud.json)): the instructions rustc executes
(cachegrind, every thread) for a release build of the suite's probe, per invocation. *From 20 to 40* is
the probe of 40 copies less the probe of 20, over 20: the marginal cost of one more invocation, with what
a form's first use instantiates once cancelled. *From none* is the probe of 20 less the probe without
copies, over 20, the suite's own method at a tenth of its copies, which carries that first use. Repeat
counts agree to 0.2% (`derived` from none: 103.05 and 103.24 M).

| form | from 20 to 40, M | change | from none, M | change |
|---|---:|---:|---:|---:|
| source | 89.7 → 17.3 | −81% | 69.9 → 5.2 | −93% |
| derived | 115.8 → 75.4 | −35% | 120.9 → 103.2 | −15% |
| derived-4 | | | 180.8 → 163.8 | −9% |
| options | 125.9 → 77.7 | −38% | 132.7 → 144.6 | +9% |
| async | 160.5 → 121.5 | −24% | 161.3 → 151.8 | −6% |
| generator | | | 175.5 → 164.9 | −6% |
| keyed | 119.7 → 89.2 | −25% | 132.1 → 111.8 | −15% |
| outputs | 202.2 → 148.2 | −27% | 481.5 → 457.6 | −5% |
| fields | 173.3 → 97.8 | −44% | 278.4 → 225.7 | −19% |
| source-host | 160.6 → 102.5 | −36% | 418.6 → 381.1 | −9% |

- Each invocation costs a quarter to two fifths less to build with a body, four fifths less without one.
- The first copies cost more than the next ones on the branch: from none exceeds from 20 to 40 by
  28 M an invocation for `derived` (about 550 M over the first 20), against 5 M at BASE. Part of it is
  what the first derived node instantiates once (`derived_node`, and `new_node` out of line, which LLVM
  inlines into `source_node` while that is its one caller); the rest was not split out. The probe
  without copies, whose eight plain source nodes compile no engine function of their own now, costs 3%
  less (12 309 → 11 945 M), and every probe costs less in all than at BASE: 0.8% (`options`) to 12%
  (`source`) at 20 copies, 6–20% at 40.
- Not marking the shims `#[inline]` (a scratch build, not committed) gave `derived` 75.9 M and `options`
  86.0 M from 20 to 40, against 75.4 and 77.7 marked.

**Instructions per iteration** (callgrind, one CPU, [`instructions/cloud.json`](instructions/cloud.json)):

| case | BASE | erased-bodies | change |
|---|---:|---:|---:|
| deep | 432 814 | 432 139 | −0.2% |
| broad | 4 249 851 | 4 248 124 | −0.0% |
| diamonds | 156 861 | 156 809 | −0.0% |
| tree | 44 883 | 44 894 | +0.0% |
| avoidable | 10 101 | 10 051 | −0.5% |
| create | 49 843 570 | 49 964 586 | +0.2% |
| store | 58 027 | 57 989 | −0.1% |
| store-all | 557 468 | 557 870 | +0.1% |
| store-split | 31 892 | 33 056 | +3.7% |
| store-projections | 192 876 | 192 741 | −0.1% |
| store-create | 2 280 049 | 2 318 171 | +1.7% |
| cell | 65 372 | 65 220 | −0.2% |
| store-outputs | 61 804 | 61 764 | −0.1% |
| cell-outputs | 92 097 | 92 156 | +0.1% |

Counted again (not written), `store-split` read 32 455 → 32 523 (+0.2%), `store-create` 2 254 827 →
2 266 420 (+0.5%), `create` +0.0% and `deep` +0.1%: BASE's own `store-split` moved by 1.8% between the two
counts, which is callgrind's run-to-run variation here, not the change.

**Time and allocations** ([`cloud/ab.json`](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs;
the median over repeats, ≈ where the fastest-to-slowest ranges overlap):

| case | CPUs | BASE µs [fastest–slowest] | branch | ratio | allocations |
|---|---:|---|---|---:|---|
| deep | 1 | 60.3 [59.6–85.1] | 62.1 [59.4–91.0] | 1.03 ≈ | 16.3 → 16.3 |
| deep | 2 | 61.2 [59.8–79.0] | 62.0 [59.5–85.9] | 1.01 ≈ | 16.3 → 16.3 |
| broad | 1 | 653.5 [635.2–2 316.5] | 689.6 [629.3–1 093.3] | 1.06 ≈ | 85.3 → 85.4 |
| broad | 2 | 966.9 [751.1–1 298.9] | 975.6 [859.3–1 458.3] | 1.01 ≈ | 348.4 → 367.7 |
| diamonds | 1 | 21.7 [21.4–29.1] | 21.9 [21.3–28.5] | 1.01 ≈ | 28.6 → 28.6 |
| diamonds | 2 | 22.0 [21.3–30.1] | 22.1 [21.4–32.4] | 1.00 ≈ | 28.6 → 28.6 |
| tree | 1 | 6.6 [6.3–9.5] | 6.4 [6.3–7.8] | 0.98 ≈ | 12.1 → 12.1 |
| tree | 2 | 6.6 [6.3–9.5] | 6.5 [6.3–8.1] | 0.98 ≈ | 12.0 → 12.0 |
| avoidable | 1 | 1.5 [1.4–2.0] | 1.5 [1.4–1.9] | 1.03 ≈ | 7.0 → 7.0 |
| avoidable | 2 | 1.5 [1.4–2.5] | 1.5 [1.4–2.0] | 1.00 ≈ | 7.0 → 7.0 |
| create | 1 | 7 922.7 [7 566.1–10 539.2] | 8 105.8 [7 375.6–10 355.4] | 1.02 ≈ | 31569.3 → 31569.3 |
| create | 2 | 14 658.9 [9 852.0–17 085.6] | 14 803.1 [9 297.4–23 402.5] | 1.01 ≈ | 31569.3 → 31569.3 |
| parallel | 1 | 2 456.1 [2 423.3–7 226.7] | 2 469.2 [2 429.2–3 741.5] | 1.01 ≈ | 23.0 → 23.0 |
| parallel | 2 | 1 457.9 [1 364.8–2 193.2] | 1 473.4 [1 388.5–2 639.4] | 1.01 ≈ | 173.0 → 173.0 |
| store | 1 | 10.8 [10.5–14.9] | 10.8 [10.5–13.5] | 1.00 ≈ | 17.0 → 17.0 |
| store | 2 | 10.8 [10.6–22.1] | 11.1 [10.6–19.1] | 1.02 ≈ | 17.0 → 17.0 |
| store-all | 1 | 80.8 [79.6–103.9] | 82.7 [79.0–106.5] | 1.02 ≈ | 27.0 → 27.0 |
| store-all | 2 | 153.6 [140.9–224.0] | 147.0 [136.2–186.7] | 0.96 ≈ | 62.4 → 61.6 |
| store-split | 1 | 6.5 [6.4–8.0] | 6.6 [6.2–7.9] | 1.01 ≈ | 11.0 → 11.0 |
| store-split | 2 | 6.7 [6.3–9.8] | 6.8 [6.5–11.3] | 1.01 ≈ | 11.0 → 11.0 |
| store-projections | 1 | 30.4 [29.5–52.8] | 30.0 [29.3–42.2] | 0.99 ≈ | 56.7 → 56.6 |
| store-projections | 2 | 38.0 [31.3–95.7] | 39.4 [30.0–83.7] | 1.04 ≈ | 57.9 → 57.0 |
| store-create | 1 | 720.3 [403.5–1 010.3] | 773.6 [444.5–1 413.1] | 1.07 ≈ | 2148.0 → 2148.0 |
| store-create | 2 | 739.9 [604.1–1 189.0] | 665.2 [601.5–1 425.6] | 0.90 ≈ | 2181.9 → 2184.1 |
| cell | 1 | 12.2 [12.0–16.8] | 12.2 [11.9–14.4] | 1.00 ≈ | 18.0 → 18.0 |
| cell | 2 | 14.0 [12.9–37.3] | 15.1 [12.7–23.5] | 1.07 ≈ | 18.0 → 18.0 |
| store-outputs | 1 | 10.8 [10.6–15.2] | 10.8 [10.5–13.9] | 1.00 ≈ | 17.0 → 17.0 |
| store-outputs | 2 | 11.2 [10.7–15.8] | 11.3 [10.7–14.8] | 1.01 ≈ | 17.0 → 17.0 |
| cell-outputs | 1 | 15.4 [15.2–27.3] | 15.6 [15.2–23.9] | 1.01 ≈ | 89.0 → 89.0 |
| cell-outputs | 2 | 63.8 [18.9–92.5] | 32.8 [19.0–88.7] | 0.51 ≈ | 91.4 → 92.0 |

Every case at both CPU counts is within noise, and allocations are BASE's. Times are a fifth above
`plain-call`'s BASE four days before (`deep` 60.3 µs against 50.3): the machine was busier.

## Conclusion

**Adopt**, on the instruction counts. The hypothesis as written is disproved in its premise and holds,
short of its expected size, in its effect:

- Its premise was wrong. Bodies were behind `dyn` already, and the run futures, nodes and commits were
  compiled once per value type at BASE. What each `node!` compiled again was the creation entry points,
  made distinct by the default comparator's chooser, a closure of its own type at every invocation; a
  plain source node, which has no body, paid for five of them.
- A release build of one more invocation executes 24–44% fewer compiler instructions for every form
  with a body that was counted, 81% fewer for a plain source node: past the 25% that would disprove it
  for all but `async` (24%) and at it for `keyed` (25%), and short of half except for source nodes. The
  timed builds could not show it either way, the machine's load moving checking times by up to 119%, a
  step the change cannot touch.
- Run time is unchanged: instructions within callgrind's variation, every timing within noise, the same
  allocations.

What it found: what an invocation still costs is the user's code, the body's closure with its vtable and
`Arc`, and `node!`'s own expansion inline in the calling function (the capture session, the
dependencies, the site's statics and its path function), not the engine's generic code. Expanding,
type checking and borrow checking it, untouched here, were about 30% of a derived invocation's release
build at BASE.

For the maintainer:

- Time the compile stage again on a quiet machine before the adoption pull request; this run cannot
  stand as the timing.
- The first derived nodes of a value type cost more than the next ones, more so than at BASE (above);
  every probe measured still costs less in all, but a crate with only a few nodes of a type gains less
  than the marginal figures say.
- `lithia::__private` loses type parameters (`derived`, `source`, `output_decl`, `Reclaimed::derived`
  and the rest take `fn(Implicit<K>) -> Option<Equals<K>>`), so `lithia-macro` and `lithia-core` must
  move together, as they do.
