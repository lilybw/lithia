<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

| Benchmark | Result | Informs |
|---|---|---|
| Spawn overhead | 578 ns per run spawned vs 1 ns per body inline | Whether the fast path (11.4 step 4) belongs in v0 |
| Framing | fan-out of 1000: 464.55 µs per write; 100 writes: 13.47 µs batched in a lithia task vs 234.07 µs one batch per write | Whether framing needs caching, and batching advice (6.2) |
| Fan-in contention | 12800 writes into a 64-parent join: 2.33 µs per write, join ran 5194 times | The lock design (11.4 step 1) |
| Clock contention | 1 writer(s): 439 ns per write; 2 writer(s): 326 ns per write; 4 writer(s): 258 ns per write | Falling back to one seen version per parent (5, 7.2) |
| Protocol overhead | 528 ns per node run vs 1 ns per node under a global lock (MV-RP measured 20–25% for its full machinery) | Whether lithia's subset of MV-RP is as cheap as expected (11.4) |
| Writer sets in meshes | n=2: 3 runs (n²=4); n=3: 5 runs (n²=9); n=4: 7 runs (n²=16); n=6: 12 runs (n²=36); n=8: 21 runs (n²=64) | Whether accumulation needs tuning (7.4) |
| Drop churn | 100 per-item effects recreated: 239.02 µs per rerun | Batching drops (10.2, 10.3) |
| Rerun rates | one node driven as fast as flush allows: 858416 runs/s (warning threshold default 50 000/s) | The default threshold for the rerun-rate warning (12, 17) |
| Handles | clone and drop 21 ns with the anchoring count vs 11 ns for a bare `Arc`; a read 9 ns | Whether the per-node token design is needed (10.1) |
| Creation and letting go | creating a bound effect 1.05 µs, one held by support 1.04 µs; dropping the hub's handle lets go of 10000 watchers and frees them in 6.47 ms, against 7.01 ms to free as many scoped watchers by their handles | The cost of support at creation and of letting go of a hub's downstream (10.1) |
| Rebuilding children | 100 children rebuilt: 220.61 µs per rerun | Generations against value-held children (drop churn above; 6.2) |
| Last-handle drops | 127 ns per drop on one thread, 127 ns on each of two | The cost of a last-handle drop on a supported node, which takes no lock (10.1) |
| Keyed rows | 100 rows, per list rerun: unchanged: 4.37 µs rebuilt, 395 ns keyed; one changed: 224.79 µs rebuilt, 40.13 µs keyed; reversed: 228.53 µs rebuilt, 40.88 µs keyed; all changed: 229.97 µs rebuilt, 192.35 µs keyed | What reclaiming children by key saves over rebuilding them (10.1, Keyed nodes) |
| Discarded values | a run whose value `equals` keeps: 1.10 µs per write and flush; an equal write: 47 ns; a `String` write: 142 ns | Which drops run where they are let go rather than gathered (10.3) |
| Wide creation | one run creating 10000 children: 20.58 ms per rerun, 2.06 µs per child | Creation bookkeeping per run (10.1) |
