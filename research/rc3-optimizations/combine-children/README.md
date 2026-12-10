<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# combine-children: subscriber-list (O20) on children-reserve (O16) and subnode-readers (O11)

Branch `research/rc3-optimizations/combine-children`, from `BASE` (`8ecc78c`).

subscriber-list (O20) was judged *combine*: `store` −1.6% alone, 19 fewer allocations per store of 128
readers created, too small to judge by itself. This experiment measures its increment on top of the two
adopted experiments it builds on, in two steps, one commit each:

1. **P** = `BASE` + children-reserve (O16, engine `b99b1d6`, `2d1ee49`) + subnode-readers (O11, engine
   `98a73fc`, `8faadc9`; TLA+ `4de0173`, `553f364`).
2. **P + O20** = P + subscriber-list (O20, engine `7a923bf`), with O20's list giving O16's reserve its
   exact count.

O20's effect here is the difference between the two steps; the whole combination is also measured
against `BASE`.

## Hypothesis

What P leaves for O20 (from the three experiments' figures on `cloud`):

- **A filtered write walks the map.** O11's `Subscribers::reading` tests each subscriber's mask before
  upgrading it, but over the `BTreeMap` with `extract_if`: in `store` that walk is 3 236 instructions per
  write for 128 entries, about 25 an entry, of which 4 are upgraded (O11's `cloud/store-phases.txt`), out
  of about 36 k per iteration. O20 alone found a dense walk costs about 11 instructions an entry less than
  the map's before the upgrade; with no upgrade for 124 of the 128 entries, the map's share is most of
  what is left. A dense loop over the list, testing one word per entry, should cost about 5–8 an entry.
- **An unfiltered release** (`live`: derived nodes, nodes without sub-nodes, deliveries that told a
  status) walks the map as at `BASE`, and O20 alone measured it: `cell` −0.8%, `cell-outputs` −2.6%,
  `broad` −0.3%.
- **Creating 128 readers of one node** builds the map's nodes: O20 alone `store-create` −3.2%, 2 148 →
  2 129 allocations.
- **O16 in P.** O16's reserve is in `live`; O11's filtered writes gather through `reading`, which O16 does
  not size (reserving the whole count there would ask for 2 KiB to gather `store`'s 4 readers). So in P
  `store` and `store-outputs` keep O11's 12 allocations per write, and `store-all`, whose write reaches
  all 128 readers through `reading`, keeps `BASE`'s 27 where O16 alone made it 22. O20 changes neither:
  it gives `live` the count of entries not removed (`list.len() − removed`), the number the map's length
  gave, so no case's allocations per write should move from P.

**Expected, P + O20 against P:**

- `store` and `store-outputs`: −4% to −8% in instructions (about 2.2 k of 36 k: the map walk's 3.2 k
  down to about 1 k). Time: about −0.3 µs of 5.7, likely within noise on this machine.
- `cell-outputs` −1% to −3%, `cell` −0.5% to −1%, `store-create` −2% to −4%, `broad` and `store-all` under
  −1%; every other case within ±0.5%.
- Allocations per iteration: `store-create` 19 fewer; every other case as P.
- The spec bench's rows that free many children of one node (`creation`, `rebuild`, `wide-creation`,
  `last-handle`, `framing`) no slower than P; the rerun freeing and recreating 10 000 children faster, as
  O20 alone found.

**Whole combination against `BASE`:** `store` about −41% and `store-outputs` about −44% in instructions,
`cell` about −2%, `store-create` −2% to −3%, `create` about −5% (O11's allocator effect),
`cell-outputs` near zero (O16's +2% in glibc against O20's −2.6%); `store` and `store-outputs` faster
beyond noise in time.

**Disproved** if, against P, `store` falls by less than 3% in instructions, or any case's instructions
rise by more than 0.5% with the counts of both binaries repeated, or any freeing row of the spec bench
slows beyond noise (ranges not overlapping over three alternated runs).

## Design

- **P.** O16 and O11 both change `Subscribers` (`graph/sched.rs`). O11 turns each entry into a
  `Subscriber { child, reads }` and adds `reading`; O16 adds `len` and reserves in `live`. Merged: `live`
  reserves as O16 built it; `reading` gathers as O11 built it, growing its list by doubling, since the
  count of readers of the changed sub-nodes is not known before the walk. O16's test inserts with
  `PortSet::ALL`, as O11's tests do.
- **P + O20.** O20's list carries O11's entries: `SmallVec<[(NodeId, Option<Subscriber>); 2]>` in id
  order and a count of removed entries, `None` marking a removed one (32 bytes an entry, as in P's map;
  O20 alone had 24). Insert, remove and the compaction at half are O20's. `live` and `reading` both run
  O20's one pass (`keep`): `live` upgrades every unmarked entry; `reading` upgrades only entries whose
  mask meets the changed sub-nodes, keeps the others without touching their `Weak`, and drops marked
  entries in the same pass. `live` reserves `list.len() − removed`.
- What O11's `reading` promised stays: a reader of unchanged sub-nodes is neither upgraded nor pruned
  (its unit test kept). Marked entries are dropped by every pass, filtered or not.

## Guarantees and boundaries at risk

- **Spec §7.5, children in id order:** kept; the list is O20's, in id order.
- **Spec §7.6, a write reaches only the readers of the sub-nodes it changed:** O11's filter, unchanged
  in its test; the TLA+ models O11 added (`ParentFilter`, `WritesReachReaders`, MCPortsReach*) come with it.
- **Spec §12, the last subscriber leaving an unread memo:** `is_empty` counts unmarked entries.
- **TLA+:** the models change only with O11's commits; P's counts are O11's, and O20 touches no model, so
  P + O20 must keep every count of P. O11's kept TLA+ mutations (S64–S70, `.github/scripts/tla_mutations.py`)
  come with its models.
- **Guard variables:** freeing many children of one node (O20 replaced the map that made it
  logarithmic; its compaction is one O(n) pass on the unsubscribe that reaches half), the rerun of
  10 000 children, the longest single call, and the memory a list keeps: a list whose subscribers leave
  keeps its buffer (`truncate` does not shrink it), where the map freed its nodes.

## As built

- **P** (`ac657d4`): subnode-readers' files taken whole (engine, `docs/tla`, and its kept TLA+ mutations
  S64–S70 in `.github/scripts/tla_mutations.py`), then children-reserve's diff applied. One conflict, in
  `Subscribers::live`: O11's entry type with O16's reserve. Resolutions that change either side:
  - O16's reserve reaches only `live`. O11's `reading` gathers unsized, as O11 built it; so in P a
    filtered write that reaches every reader (`store-all`) keeps `BASE`'s allocations, where O16 alone
    removed 5 a write.
  - O16's test links its subscribers with `PortSet::ALL`, O11's new argument.
- **P + O20** (`28480af`): O20's `Subscribers` with O11's entries, as designed above. Resolutions:
  - An entry is `(NodeId, Option<Subscriber>)`, 32 bytes, against O20's 24; `None` marks a removed one.
  - `reading` is a second user of O20's one pass (`keep`). `keep` clears the count of removed entries,
    so every closure it runs must drop marked entries, also one that keeps unvisited subscribers; its
    doc comment says so.
  - `live` reserves `len()`, now the entries not removed (`list.len() − removed`), where O16 took the
    map's length; O20 alone did not reserve.
  - Tests: O20's two replace the map's; O11's test runs on the list and also checks that a removed entry
    goes in a filtered pass; O16's test uses its own counts (O20 removes `SPILL`) and checks the exact
    count: 8 linked, 3 removed and still listed, gathered into a list of capacity 5.

## Results

**Correctness.** `check.py full` passed at both steps: 353 tests (1 ignored), loom 69 and 69 with and
without the fast path. `tlc.py --tier quick --jobs 1`: 69 of 69 at their recorded counts at both steps;
no count moved (O11's models came with their recorded counts).

**O20 on P, instructions** ([cloud/steps.json](cloud/steps.json): the hub's harness on each engine,
three alternated counts each; change of the medians):

| case | P | P + O20 | change | ranges |
|---|---:|---:|---:|---|
| store | 36 705 | 35 031 | −4.6% | apart |
| store-outputs | 35 695 | 34 879 | −2.3% | apart |
| cell | 65 001 | 62 808 | −3.4% | apart |
| cell-outputs | 93 790 | 91 940 | −2.0% | apart |
| store-create | 2 315 777 | 2 235 953 | −3.4% | apart |
| store-split | 32 978 | 32 659 | −1.0% | apart |
| broad, store-projections, store-all | | | −0.6%, −0.6%, −0.5% | apart |
| deep, tree | | | −0.4%, −0.4% | apart |
| diamonds, avoidable, create | | | −0.4%, −0.3%, −0.1% | overlapping |

No case rises. The profile's single traces ([profile/o20-on-p](profile/o20-on-p/diff.md)) agree in
sign everywhere (`store` −2.3%, `store-outputs` −5.4%, `cell` −2.1%, `cell-outputs` −2.1%, `store-create`
−3.5%), but P traced twice, once in each profile, differs by 0.7% on `store`, 3.0% on `store-outputs`
and 1.3% on `cell`: the count noise of these short cases is a few hundred instructions.

**Where it goes** (functions in the two profiles' traces of P and P + O20, per iteration):

- A filtered write (`store`, `store-outputs`): the map's `extract_if` 3 236 → `Sched::children_reading`
  (the list's pass, inlined) 2 099, −1 137 a write, 3.1% of P. The pass costs about 15.5 instructions
  for each of the 124 entries it does not upgrade, against about 25 in the map, not the 5–8 predicted.
- An unfiltered release of 128 (`cell`, `cell-outputs`): `extract_if` 6 942, the inline list's `retain`
  154 and a collect 135 → `Subscribers::live` 5 489 (267 in P), −2 009 a write.
- Creating and freeing 128 readers (`store-create`): `Subscribers::insert` 23 288 → 6 294, and the map's
  node splits, drops and `retain` gone: −80 k an iteration.

**Allocations** ([profile/o20-on-p](profile/o20-on-p/diff.md)): `store-create` 2 143 → 2 124; every other
case as P, as predicted.

**Time, O20 on P** ([profile/o20-on-p](profile/o20-on-p/diff.md), three interleaved repeats): every case
within noise at 1 and 2 CPUs (`store` 6.8 → 6.2 µs at one CPU, ranges 5.7–8.8 and 5.6–8.3 µs; `cell`
13.0 → 13.2 µs). The tails moved both ways within the same ranges.

**Freeing many children of one node** ([cloud/freeing.txt](cloud/freeing.txt), two sets of 5 and 7
alternated runs; [cloud/freeing-instructions.txt](cloud/freeing-instructions.txt), two callgrind counts
of each row):

| row | time, P | time, P + O20 | instructions, P | instructions, P + O20 |
|---|---|---|---:|---:|
| a rerun freeing and recreating 10 000 children (`wide-creation`) | 34.8 ms (28.4–49.4) | 29.0 ms (27.0–41.8) | 1 016.5–1 022.8 M | 976.6–980.3 M |
| one sweep letting go of 10 000 watchers | 33.1 ms (28.2–46.5) | 42.8 ms (25.7–73.9) | 513.7–531.0 M | 509.8–512.3 M |
| 10 000 scoped watchers freed by their handles | 24.0 ms (19.5–32.8) | 23.6 ms (11.5–42.7) | (same row) | |
| 100 children rebuilt (`rebuild`) | 300 µs (258–336) | 270 µs (265–351) | 80.3–80.9 M | 78.2–78.5 M |
| a write into a fan-out of 1 000 | 703 µs (544–831) | 660 µs (519–887) | | |
| last-handle drops | 0.4–0.6 µs | 0.4–0.6 µs | | |

Times are the second set's medians and ranges; every row overlaps P in both sets. In instructions the
rerun of 10 000 falls 4.0% and the rebuild 2.6%; `BASE` counts 1 006.9–1 007.0 M and 79.3–79.4 M, so P
had raised both by 1–1.5% and P + O20 is below `BASE`.

**The whole combination against `BASE`** ([instructions/cloud.json](instructions/cloud.json),
[cloud/ab.json](cloud/ab.json), five interleaved repeats at 1 and 2 CPUs):

| case | instructions | time, 1 CPU | time, 2 CPUs | allocations |
|---|---:|---|---|---|
| store | −40.0% | 8.8 → 5.6 µs (8.6–10.1 against 5.3–7.9) | 9.0 → 5.7 µs (8.5–27.7 against 5.4–8.5) | 17 → 12 |
| store-outputs | −43.8% | 8.9 → 5.5 µs (8.7–13.3 against 5.4–7.1) | 9.0 → 5.6 µs (8.5–11.8 against 5.4–7.7) | 17 → 12 |
| create | −5.8% | ≈ | ≈ | |
| cell | −4.2% | ≈ 10.1 → 9.9 µs | ≈ | 18 → 13 |
| store-projections | −2.0% | ≈ | ≈ | 56.7 → 53.7 |
| store-create | −1.8% | ≈ | ≈ | 2 148 → 2 124 |
| broad | −1.0% | ≈ | ≈ | 85.2 → 77.5 |
| store-all | −0.3% | ≈ | ≈ | 27 → 27 |
| deep | −0.1% | ≈ | ≈ | |
| store-split, tree, diamonds | +0.5%, +0.6%, +0.7% | ≈ | ≈ | |
| cell-outputs | +1.1% | ≈ | ≈ | 89 → 84 |
| avoidable | +1.2% | ≈ | ≈ | |
| parallel | (not counted) | ≈ | ≈ | 23 → 19 |

≈ is within noise. The 99th percentile of `store` falls from 21.3 to 7.2 µs at one CPU, of
`store-outputs` from 11.6 to 6.8 µs. A first timing ([cloud/ab-first.json](cloud/ab-first.json)) was not
used: its ranges were up to twice the second's and `BASE`'s `store` read 11.4 µs, against 8.8–8.9 µs in
this and every earlier experiment's runs; it shows the same `store` and `store-outputs` ratios.

The step against `BASE` ([profile/p-vs-base](profile/p-vs-base/diff.md)) is P's: `store` −36.4%,
`store-outputs` −42.6%, `create` −5.5%; `cell-outputs` +1.9%, `tree`, `store-split` and `store-create`
+1.3%, `avoidable` +1.0%: the partners' own rises, which each showed alone (O16's glibc consolidation in
`cell-outputs`, +0.2% to +0.9% from each on the short chains).

## Conclusion

**Adopt O20 on top of its partners.** Against P it lowers the instructions of every case, 11 of 14
beyond the noise of repeated counts (`store` −4.6%, `cell` and `store-create` −3.4%, `store-outputs`
−2.3%, `cell-outputs` −2.0%), takes 19 allocations off each store of 128 readers created, and costs the
rows that free many children of one node 2.6–4.0% fewer instructions, the rerun of 10 000 included. In
time it is within noise everywhere on this machine, so by the protocol's rule its gain is in work, not
yet in time. No guard variable got worse against P.

The hypothesis holds at its threshold but short of its estimate: the filtered walk saves 1 137
instructions a write (3.1% of P's `store`; −4.6% in the repeated counts, −2.3% in one profile trace),
against the 2.2 k expected, because the list's pass costs about 15.5 instructions an entry it skips, not
5–8. O16 and O20 combine as expected where `live` gathers (`cell`, `cell-outputs`: the reserve and the
dense walk both hold); they do not meet on filtered writes, which O16 never sized.

Guard variables, the whole combination against `BASE`: `avoidable` +1.2%, `cell-outputs` +1.1%,
`diamonds` +0.7%, `tree` +0.6% and `store-split` +0.5% in instructions, all from the partners (P's figures
are as high or higher) and all within noise in time. Not measured by any instrument here: a list keeps
its buffer when its subscribers leave (`truncate` does not shrink it), so a node that once had 10 000
children holds 320 KB until it is freed, where the map gave its nodes back; and the compaction at half
is one pass over the whole list on the unsubscribe that reaches it, about 10 000 swaps of 32 bytes for a
hub of 10 000 (the last-handle rows did not move).

Found on the way:

- Shrinking the list's buffer in the compaction once it is under a quarter used would bound the memory
  kept; it costs one reallocation per halving.
- The filtered pass reads each entry's 32 bytes to test 8; masks kept in an array of their own beside
  the entries would let the test run over 8 bytes an entry, and in wide groups (the grouping by mask
  O11's conclusion proposed).
- `reading` could size its list exactly with a first pass over the masks alone, cheap on the list:
  worth it for writes that reach most readers (`store-all`: 5 allocations a write) and not for `store`.
