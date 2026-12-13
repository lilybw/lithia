<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O22 `erased-bodies`: a node's body type-erased early, so the engine's generic code is compiled once

Branch `research/rc3-optimizations/erased-bodies` (tip `9eac104`, engine `dd2f3ce`) from BASE `8ecc78c`.
Measured on `cloud`, the 2-vCPU KVM guest (glibc's allocator), shared with other measurements throughout.

**Hypothesis.** Each `node!` body is a closure of its own type, so the engine's generic code is compiled
again for every node; the suite's compile stage put a release build at 6.3 ms an invocation for a source
node, 10.2 ms for a derived node and up to 24.8 ms for one with two outputs. Erasing the body at the
boundary halves the release build per invocation. *Disproved if* it falls by less than 25%.

Known before implementing: bodies were already behind `dyn` at BASE. What each invocation compiled again
(`-Z print-mono-items`) was the creation entry points, made distinct by the default comparator's chooser,
a closure of its own type; a plain source node, with no body, compiled five of them.

## Change

- The chooser becomes a function pointer, `fn(Implicit<K>) -> Option<Equals<K>>`, in every entry point,
  `Options::or_implicit`, `output_decl` and `Reclaimed`; `node!` does not change.
- Each entry point taking a body is a shim generic over the body (`#[inline]`) that erases it and calls a
  core generic over the value type only (`source_node`, `derived_node`, `source_host_node`,
  `#[inline(never)]`: inlined, `derived_node` grew each shim past BASE's size). `lithia::__private` loses
  type parameters; the public API and the access module's surface are unchanged.

## Result

Gate: `check.py full` (351 tests, trybuild snapshots unchanged, 69 loom models). TLC not run.

- Timed compile stage (200 copies, fastest of three): `source` 10.58 → 1.36 ms a release build (−87%);
  the other forms −26% to +50%, but checking, which the change cannot move, moved by up to +119% between
  runs. Too noisy to decide anything but `source`.
- The compiler's instructions per invocation (cachegrind, release build), from 20 to 40 copies:

| form | BASE, M | erased-bodies, M | change |
|---|---:|---:|---:|
| source | 89.7 | 17.3 | −81% |
| derived | 115.8 | 75.4 | −35% |
| options | 125.9 | 77.7 | −38% |
| async | 160.5 | 121.5 | −24% |
| keyed | 119.7 | 89.2 | −25% |
| outputs | 202.2 | 148.2 | −27% |
| fields | 173.3 | 97.8 | −44% |
| source-host | 160.6 | 102.5 | −36% |

- The first copies of a value type cost more than at BASE (`derived`: about 550 M over the first 20,
  against 100 M), so a crate with few nodes per type gains less; every probe still costs less in all,
  1–12% at 20 copies, 6–20% at 40.
- Run time unchanged: instructions −0.5% to +0.2% (`store-split` +3.7% once, +0.2% recounted), every
  timing within noise, allocations BASE's.

## Verdict

**Adopt**, on the instruction counts: 24–44% fewer compiler instructions per invocation with a body, 81%
for a source node; past the 25% bound but for `async` (24%) and at it for `keyed`. The premise was wrong,
and what an invocation still costs is the user's code and `node!`'s own expansion.

**Decided** (2026-12-10): adopt, its compile stage timed again on a quiet machine before the combined
branch was checked in full. In `research-and-development` through merge `4242d12` (`1f3212c`),
1.0.0-rc.3. No quiet-machine timing is recorded on the hub, and the new baseline did not compare
compile times with BASE ([baseline-adopted](baseline-adopted.md)); the combined run noted `node!`'s check
time for `source` and `options` +15% from single means.

Full folder: `research/rc3-optimizations/erased-bodies/` at `617fe7a`.
