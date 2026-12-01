<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# settle-loop (H8)

Branch `research/scheduling/settle-loop`, tip `e9ebfca`, stacked on H4 (`e756ba1`); 2026-11-30.
Engine commit `d6eb10b` (attempt 4).

## Question

When a release changed nothing, does settling the nodes below it in one direct loop, with the same
protocol steps, cut `avoidable` by 35–50% in instructions? Against H4: disproved if `avoidable`
stayed above 105 000 instructions per write (152 362 on H4). From the code, the README itself
expected only −15% to −17%.

## Change

`settle` hands back the release it gathers instead of queuing a `Release` record, and
`release_children` carries a settled child on directly, through an out-of-line `settle_below` loop
reached only once a child settles. A settled child's cascade now runs depth first. Four attempts;
attempt 1's pre-registered queue cost every release about 155–170 instructions. No TLA+ change:
`ReleaseStep` already explores the loop's orders. C4 was not tried.

## Results

claude-cloud:

- `avoidable` 152 363 → 138 783 instructions per write against H4 (−8.9%), 136 per settled node;
  −14.3% against `BASE` with H4.
- `avoidable` at 1 CPU: 21.7 → 19.1 µs per write against H4, within noise only through one slow
  sample; 22.7 → 19.2 µs against `BASE`, beyond noise.
- `deep`, `broad`, `diamonds` and `tree` within 1% of H4. At 2 CPUs nothing can be read.

## Verdict

H8 as stated is disproved. The README and the index say adopt, as a small local gain; ADOPTION.md,
written later, kept it as a candidate to weigh, and rc.2 left it out.

## Found on the way

- A settled node's cost is its protocol steps (lock section, entry, subscriber list, `decide`),
  about 750 instructions, and its framing, about 520; a loop cannot remove them.
- The gain depends on `#[inline(always)]` on `release_child` and `#[inline(never)]` on
  `settle_below`.
- Moving the gathered release, about 100 bytes, cost about 70 instructions per node in copies.
- Time fell more than instructions (−12% against −8.9%): the loop removed four locked
  reference-count changes per settled node.
- C4 as written is unsound: framing is also how a node created mid-propagation learns which epochs
  its parents owe (Case N). H16 cites this.
