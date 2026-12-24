<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

| Benchmark | Result | Informs |
|---|---|---|
| Spawn overhead | 505 ns per run spawned vs 1 ns per body inline | Whether the fast path (11.4 step 4) belongs in v0 |
| Framing | fan-out of 1000: 448.50 µs per write; 100 writes: 14.55 µs batched in a lithia task vs 98.74 µs one batch per write | Whether framing needs caching, and batching advice (6.2) |
| Fan-in contention | 12800 writes into a 64-parent join: 2.21 µs per write, join ran 2945 times | The lock design (11.4 step 1) |
| Clock contention | 1 writer(s): 424 ns per write; 2 writer(s): 220 ns per write; 4 writer(s): 222 ns per write | Falling back to one seen version per parent (5, 7.2) |
| Protocol overhead | 532 ns per node run vs 1 ns per node under a global lock (MV-RP measured 20–25% for its full machinery) | Whether lithia's subset of MV-RP is as cheap as expected (11.4) |
| Writer sets in meshes | n=2: 3 runs (n²=4); n=3: 5 runs (n²=9); n=4: 7 runs (n²=16); n=6: 11 runs (n²=36); n=8: 16 runs (n²=64) | Whether accumulation needs tuning (7.4) |
| Drop churn | 100 per-item effects recreated: 243.32 µs per rerun | Batching drops (10.2, 10.3) |
| Rerun rates | one node driven as fast as flush allows: 855921 runs/s (warning threshold default 50 000/s) | The default threshold for the rerun-rate warning (12, 17) |
| Handles | clone and drop 21 ns with the anchoring count vs 11 ns for a bare `Arc`; a read 9 ns | Whether the per-node token design is needed (10.1) |
| Creation and letting go | creating a bound effect 1.02 µs, one held by support 1.07 µs; dropping the hub's handle lets go of 10000 watchers and frees them in 6.52 ms, against 5.78 ms to free as many scoped watchers by their handles | The cost of support at creation and of letting go of a hub's downstream (10.1) |
| Rebuilding children | 100 children rebuilt: 224.72 µs per rerun | Generations against value-held children (drop churn above; 6.2) |
| Last-handle drops | 126 ns per drop on one thread, 126 ns on each of two | The cost of a last-handle drop on a supported node, which takes no lock (10.1) |
| Keyed rows | 100 rows, per list rerun: unchanged: 437 ns rebuilt, 399 ns keyed; one changed: 224.27 µs rebuilt, 40.30 µs keyed; reversed: 232.40 µs rebuilt, 41.73 µs keyed; all changed: 223.28 µs rebuilt, 194.93 µs keyed | What reclaiming children by key saves over rebuilding them (10.1, Keyed nodes) |
| Discarded values | a run whose value `equals` keeps: 1.12 µs per write and flush; an equal write: 47 ns; a `String` write: 140 ns | Which drops run where they are let go rather than gathered (10.3) |
| Wide creation | one run creating 10000 children: 21.93 ms per rerun, 2.19 µs per child | Creation bookkeeping per run (10.1) |
