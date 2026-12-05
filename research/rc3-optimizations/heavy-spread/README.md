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
