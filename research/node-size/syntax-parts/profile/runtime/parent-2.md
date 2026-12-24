<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

| Benchmark | Result | Informs |
|---|---|---|
| Spawn overhead | 588 ns per run spawned vs 1 ns per body inline | Whether the fast path (11.4 step 4) belongs in v0 |
| Framing | fan-out of 1000: 494.02 µs per write; 100 writes: 14.46 µs batched in a lithia task vs 83.91 µs one batch per write | Whether framing needs caching, and batching advice (6.2) |
| Fan-in contention | 12800 writes into a 64-parent join: 2.25 µs per write, join ran 7858 times | The lock design (11.4 step 1) |
| Clock contention | 1 writer(s): 425 ns per write; 2 writer(s): 225 ns per write; 4 writer(s): 270 ns per write | Falling back to one seen version per parent (5, 7.2) |
| Protocol overhead | 593 ns per node run vs 1 ns per node under a global lock (MV-RP measured 20–25% for its full machinery) | Whether lithia's subset of MV-RP is as cheap as expected (11.4) |
| Writer sets in meshes | n=2: 3 runs (n²=4); n=3: 5 runs (n²=9); n=4: 7 runs (n²=16); n=6: 12 runs (n²=36); n=8: 20 runs (n²=64) | Whether accumulation needs tuning (7.4) |
| Drop churn | 100 per-item effects recreated: 218.17 µs per rerun | Batching drops (10.2, 10.3) |
| Rerun rates | one node driven as fast as flush allows: 820026 runs/s (warning threshold default 50 000/s) | The default threshold for the rerun-rate warning (12, 17) |
| Handles | clone and drop 22 ns with the anchoring count vs 11 ns for a bare `Arc`; a read 9 ns | Whether the per-node token design is needed (10.1) |
| Creation and letting go | creating a bound effect 950 ns, one held by support 926 ns; dropping the hub's handle lets go of 10000 watchers and frees them in 5.89 ms, against 5.64 ms to free as many scoped watchers by their handles | The cost of support at creation and of letting go of a hub's downstream (10.1) |
| Rebuilding children | 100 children rebuilt: 214.41 µs per rerun | Generations against value-held children (drop churn above; 6.2) |
| Last-handle drops | 128 ns per drop on one thread, 128 ns on each of two | The cost of a last-handle drop on a supported node, which takes no lock (10.1) |
| Keyed rows | 100 rows, per list rerun: unchanged: 1.09 µs rebuilt, 432 ns keyed; one changed: 221.04 µs rebuilt, 42.33 µs keyed; reversed: 219.57 µs rebuilt, 42.36 µs keyed; all changed: 217.60 µs rebuilt, 200.90 µs keyed | What reclaiming children by key saves over rebuilding them (10.1, Keyed nodes) |
| Discarded values | a run whose value `equals` keeps: 1.18 µs per write and flush; an equal write: 43 ns; a `String` write: 150 ns | Which drops run where they are let go rather than gathered (10.3) |
| Wide creation | one run creating 10000 children: 19.70 ms per rerun, 1.97 µs per child | Creation bookkeeping per run (10.1) |
