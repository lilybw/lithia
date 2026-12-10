<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `heavy-spread`: the heavy mark spreads steps of any size (O8)

Branch `research/rc3-optimizations/heavy-spread`, from BASE `8ecc78c` (1.0.0-rc.3's engine). Judged on many
cores: this machine has two vCPUs.

## Hypothesis

rc.2's fast path runs a step's ready synchronous runs on the host that readied them and spreads them over
runner tasks only once it has measured them: it reads the clock after its first run, and spreads when
the work it holds projects to 50 µs. A node whose last timed run took 20 µs or more is marked heavy
(`Heavy`, `exec/fast_path.rs`), and `pack` spreads a step at once when it readies such a node, but only a
step of at most 16 runs (`PACK`). A wider step of heavy runs, such as `parallel`'s 64, waits for one whole
run on the host before any other worker gets a share: on rc.2's 16-core sweep, fan-outs of heavy nodes are
4–18% slower than rc.1 at 4 to 16 CPUs, and `parallel` 15% slower at 8.

Letting the mark spread a step of any size at once removes that wait.

- **Moves, on many cores:** `parallel` and the `width` and `work` series (fan-outs of nodes doing 20 000
  xorshift rounds or a share of them) at 4 to 16 CPUs, back to or below rc.1's times; at 8 CPUs about one
  run of 64 sooner to start the spread, so `parallel` −5 to −15%.
- **Does not move:** every synchronous case of light nodes (`deep`, `broad`, `diamonds`, `tree`,
  `avoidable`, `create`, the store and cell cases): their nodes are never marked heavy, and the test costs
  at most 16 loads of a flag per step of more than one run. Instructions within ±0.1% and time within
  noise at one and two CPUs here.
- **On two vCPUs** `parallel` may gain a little at two CPUs (one run's head start for the second worker,
  about 1/64 of the work), within this machine's noise.
- **Disproved** if, on a machine with 8 or more cores, `parallel` at 8 CPUs is not faster beyond the overlap
  rule, or any case of light nodes moves beyond noise at any CPU count.

## Design

- `pack` (`exec/fast_path.rs`): a step spreads at once when one of its first `PACK` runs is of a node marked
  heavy, whatever the step's size; before, only a step of at most `PACK` runs did. Looking at the first
  16 runs only keeps the test's cost bounded for wide steps of light nodes such as `broad`'s 1 000, and a
  fan-out's runs are alike, so its first 16 tell.
- `spread_now` stays as it is: about one runner task per worker, at most `PACK` runs each, the host keeping
  the first share; each runner measures again and splits further when its share is worth it.
- Nothing else changes: the mark is set as before, by the runs timed on the fast path.

## Guarantees

- **§11.4 step 4, placement only.** "These times decide only where runs go, never what they do": a run
  spread at once runs as it would after a beat, in a runner task of the same runtime with its own
  `catch_unwind`, its tokens closed when the runner's poll ends. No protocol step reads the mark (loom
  never sees it; models never mark a node heavy), so no model's interleavings change.
- The spec's sentence "A step of at most 16 runs that readies a run of such a node spreads at once" would
  read "A step whose first 16 runs include a run of such a node spreads at once".
- No TLA+ model describes placement.

## As built

Engine commit `0021f33`, in two steps; [`change.diff`](change.diff) against BASE.

1. `b9b0607` as designed: `pack` looks at a step's first `PACK` runs for a heavy one and spreads the whole
   step. On one worker that split `parallel`'s 64 heavy runs into a share kept here and three runners of 16
   that could only take turns: 64 allocations an iteration against BASE's 23
   ([`cloud/ab-first.json`](cloud/ab-first.json)). Under callgrind it also spread `store-all`'s and
   `store-projections`' 128-run steps (+14.9% and +6.9% instructions,
   [`instructions/cloud-first.json`](instructions/cloud-first.json)): valgrind runs code about 50 times
   slower, so their readers' runs time at 20 µs or more and are marked heavy, which natively they never are
   (allocations and time unchanged there).
2. `0021f33`: a step of more than `PACK` runs spreads at once only on a runtime with two or more workers, as
   `Budget::read` spreads only there. A step of at most `PACK` runs keeps BASE's rule, which on one worker
   keeps the whole step here anyway.

```rust
if nodes.iter().take(PACK).any(|node: &NodeRef| node.header().heavy.get())
    && (nodes.len() <= PACK || workers(&nodes[0]) >= 2)
{
    return spread_now(nodes);
}
```

No test was added: where runs go is not observable in what they compute, which the whole suite checks, and
a test that a wide heavy step starts on two workers at once would have to wait on time.

## Results

Measured on `cloud` (the 2-vCPU KVM guest of the [profile](../survey/profile.md), glibc's allocator), engine
commit `0021f33`.

**Gate.** `check.py full` at `0021f33`: fmt, clippy (with `lithia_loom`, scaling and the lock variants),
rustdoc, 351 tests, the 69 loom models with and without the fast path, tools, spec citations, access names,
mypy: all pass. TLC not run: no model describes placement. Loom models never mark a node heavy (the mark is
set only by timed runs, which models do not make), so their interleavings are unchanged.

**Instructions per iteration** ([`instructions/cloud.json`](instructions/cloud.json), callgrind, one CPU):
every case within +0.0% to +0.4% but `store` (+1.5%) and `store-split` (+1.4%). Both are within callgrind's
spread on these cases here, and both take BASE's branch (steps of four runs): under valgrind a run's timing,
and so which nodes are marked heavy, varies from run to run. With one worker, which is what callgrind
measures, a wide step behaves as at BASE.

| case | BASE | heavy-spread | change |
|---|---:|---:|---:|
| deep | 431 207 | 431 881 | +0.2% |
| broad | 4 249 211 | 4 256 165 | +0.2% |
| create | 49 812 811 | 49 864 948 | +0.1% |
| store | 58 173 | 59 063 | +1.5% |
| store-all | 558 270 | 559 160 | +0.2% |
| store-split | 32 233 | 32 675 | +1.4% |
| the other eight | | | +0.0% to +0.4% |

**Time** ([`cloud/ab.json`](cloud/ab.json), `ab_time.py`, five interleaved repeats at 1 and 2 CPUs): every
case and CPU count within noise by the overlap rule (30 of 30). The fan-out cases and the wide synchronous
steps:

| case | CPUs | BASE median [fastest–slowest] | heavy-spread | ratio | allocations BASE / branch |
|---|---:|---|---|---:|---|
| parallel | 1 | 2,051 µs [2,043–2,094] | 2,052 µs [2,045–2,094] | 1.00 ≈ | 23 / 23 |
| parallel | 2 | 1,191 µs [1,154–2,167] | 1,174 µs [1,124–2,192] | 0.99 ≈ | 173 / 171 |
| broad | 1 | 546 µs [540–651] | 541 µs [534–588] | 0.99 ≈ | 85.4 / 85.5 |
| broad | 2 | 828 µs [733–1,027] | 837 µs [731–972] | 1.01 ≈ | 332 / 339 |
| create | 1 | 6,508 µs [6,229–7,112] | 6,512 µs [6,147–6,854] | 1.00 ≈ | 31 567 / 31 568 |
| create | 2 | 15,259 µs [6,782–18,842] | 14,596 µs [9,361–16,957] | 0.96 ≈ | 31 570 / 31 569 |
| deep | 1 | 50.6 µs [50.2–55.2] | 50.4 µs [50.0–53.3] | 1.00 ≈ | 16.3 / 16.3 |
| deep | 2 | 50.4 µs [49.8–51.8] | 51.1 µs [50.2–68.3] | 1.01 ≈ | 16.4 / 16.3 |
| store-all | 2 | 151 µs [130–174] | 161 µs [137–195] | 1.06 ≈ | 67.6 / 64.5 |

`parallel` at two CPUs starts its second worker one heavy run sooner, about 1/64 of its work, and moves by
−1.4%, inside this machine's noise as expected. The synchronous cases do not move.

**On many cores.** The hypothesis is about 4 to 16 CPUs, which this machine cannot show. On a checkout of the
hub, once this branch is on `origin`, the maintainer's 16-core Windows machine runs `baseline` (BASE) and
this branch interleaved, at each CPU count, with the fan-outs of heavy nodes (`parallel` and the `width` and `work`
series) and the synchronous cases that must not move:

```
python research/rc3-optimizations/run_all.py --mimalloc --only baseline,heavy-spread --cpus 1,2,4,8,16 --cases parallel,width,work,broad,create,deep --no-reference
```

It writes `heavy-spread/<host>/cpus-<n>/<os>.json` and the same under `baseline/`, draws
`comparisons/<host>/`, and commits and pushes on the hub (`--no-commit` to look first). The `width` series'
widest points (3 000 and 10 000 nodes of 20 000 rounds each) take longest; dropping `width` keeps the
command to `parallel` and the `work` series. A research-and-development checkout gives the same comparison
with `python3 research/profiling/run.py --engine research/rc3-optimizations/heavy-spread --against 8ecc78c
--stages times --cases parallel,broad,create,deep --cpus 1,2,4,8,16`.

### On 16 cores (`minas-tirith`)

AMD Ryzen 9 7950X3D, 16 cores and 32 threads, Windows 11, mimalloc, rustc 1.97.0; the comparison is
[`comparisons/minas-tirith`](../comparisons/minas-tirith/README.md), the runs `heavy-spread/minas-tirith/`
and `baseline/minas-tirith/`. Speed-up over BASE (BASE's median time over the branch's); every cell is
within noise, the two ranges overlapping:

| case | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs | 16 CPUs |
|---|---:|---:|---:|---:|---:|
| `parallel` | ≈1.00× | ≈1.04× | ≈0.99× | ≈1.10× | ≈1.07× |
| `width` at 10 000 | ≈1.01× | ≈1.01× | ≈1.00× | ≈1.01× | ≈1.01× |
| `work` at 0 | ≈0.97× | ≈0.98× | ≈0.98× | ≈1.00× | ≈0.95× |
| `broad` | ≈1.00× | ≈0.95× | ≈1.00× | ≈0.99× | ≈1.01× |
| `create` | ≈1.00× | ≈1.00× | ≈0.97× | ≈1.00× | ≈0.99× |
| `deep` | ≈1.00× | ≈0.99× | ≈0.92× | ≈0.95× | ≈0.97× |

`parallel`'s median falls 10% at 8 CPUs (304 → 276 µs) and 6% at 16 (239 → 225 µs), as predicted, but
inside BASE's own spread on this machine; no light case moves beyond noise either.

## Conclusion

**Reject.** Disproved by its own measure: on 16 cores `parallel` at 8 CPUs is not faster beyond the overlap
rule (≈1.10×), and neither is any heavy fan-out at any count. The medians lean the predicted way at 8 and 16
CPUs, but by less than BASE's spread there, so the change buys nothing this round can show. It stays sound
and free on the light cases, so it is worth trying again only with a case whose heavy steps are wide enough,
or many enough, to lift the gain above that spread.

Found on the way: under callgrind, nodes whose runs are light natively are marked heavy, because valgrind
runs them about 50 times slower. Any measurement of the fast path's placement under valgrind sees spreads
that a native run never makes. BASE's rule for steps of at most 16 runs does this too, which may be part of
the spread of `store` and `store-split` between callgrind runs.
