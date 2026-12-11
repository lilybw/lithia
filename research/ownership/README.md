<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Ownership

A design round on how lithia's nodes are let go and their values dropped. Started 2026-12-05 from
`research-and-development` at `BASE`.

## The questions

1. **Scopes for host-nodes.** A node with sub-nodes can now hold a whole graph: its outputs and fields,
   and the nodes its body makes. Could such a node open a memory scope that owns them, so their lifetimes
   and clean-up follow the host's? Scopes were looked at before and declined as one more constraint on
   using lithia; host-nodes, and stores built from them, are reason to look again.
2. **Clean-up without a collector.** Nodes are let go by support, a reachability sweep from anchors, and
   values are dropped on lithia's own drop threads. That is a garbage collector's shape, in Rust. Which
   designs make letting go deterministic and cheap enough that no thread of lithia's needs to do it?

## Shapes to keep in view

Cycles are common, not rare (the maintainer, 2026-12-05): nodes may be declared at global scope, and a node
that writes what it reads closes a loop without trying. Her example, absurd on purpose:

```rust
// one file, at global scope
let local_user = node!(id: -1, name: "guest", age: -1);
// another file
let user_synchronizer = node!(|local_user.id| {
    let user_data = fetch_user(local_user.id.get());
    local_user.name.set(user_data.name);
    user_data
});
```

Nothing holds `user_synchronizer` but `local_user`'s ability to change, and `user_synchronizer` writes
`local_user`. While `local_user` is held from outside, both live. If that last outside hold goes, the two
form a loop that keeps itself "alive" with nothing outside able to change it: freeing it is the normal
case, not an edge case, and no topological order may be assumed to find it.

## Contents

- `survey/prior-art.md`: how other reactive libraries and Rust's own patterns own and free.
- `survey/lithia.md`: what lithia does today, why each part exists, what it costs, and what earlier
  rounds decided.
- `design/options.md`: the options for both questions, against lithia's guarantees, its cases and lita's
  needs; a recommendation, for the maintainer to decide.
- `counted-model/`: option B in `Lifetimes.tla` (branch `research/ownership/counted-model`). B as designed
  loses nodes: a rise absorbed by another thread's crossing returns its handle before that thread's ±1s
  arrive, and a fall frees an effect the risen node reaches (`MCReturnCounted`, 18 states). Repaired
  without a lock: a crossing makes its ±1s before it releases its node's lock, and a rise crosses the
  lagging nodes below what it raised before its handle is the caller's. Every counted model then keeps
  every property; the rise's walk can reach as far as today's sweep region, which is the cost to narrow.
- `counted-support/`: option B in the engine (branch `research/ownership/counted-support`). Stage 3 builds
  the repair above (a loom model of the absorbed rise fails without it); the rise's walk then costs about
  what the sweeps did where a writer registers, half of it a hashed visited set. Earlier stages, before it: Stage 1, counting: `create` −69% instructions (0.28× at one
  CPU), controls unchanged, but graphs with loops cost more (`write-loop` +36%, `mesh-create` +50%), and
  more than one fall in ten starts a trial there. Stage 2, drops where the thread first holds no lithia
  lock, no drop threads: `hub-drop` 0.50×, `store-create` 0.37× at one CPU. Open: two test gaps its
  mutations showed (a scoped writer's targets; a trial's loop beyond an older trial's walk), and why a
  body that only reads `user.id` gets a writer edge to it.

## Decided (the maintainer, 2026-12-05, evening)

- **Option D is out**: no budget per call. **Option B** (counted support with local trial deletion) is the
  direction: it removes the global sweep lock, and lithia should keep no global state. Next: an experiment
  measuring B against the base, and its TLA+ model.
- **Sub-nodes die with their host.** A host-node holds its sub-nodes (its outputs and fields); when the host
  goes, each sub-node that nothing else holds goes with it, even if a parent outside could still change it,
  as a field of a struct goes with the struct. A sub-node's handle cloned out of the bundle keeps that
  sub-node, as a value moved out of a struct survives the struct's drop, so sub-nodes stay counted. This is
  an explicit rule for sub-nodes only: elsewhere lithia keeps a node while something can still make it run.

## After adoption (rc.3, `4242d12`)

Counted support, its repair, the cascade mark and inline drops reached `research-and-development` with rc.3.
The round's new baseline (`research/rc3-optimizations/experiments/baseline-adopted.md`, on `research-and-development`) leaves two questions here:

- **`mesh-create`:** +49.7% instructions and ≈1.49× at one CPU against the rc.3 round's `BASE`. Letting the
  mesh go takes 32 trials an iteration, one per node let go, each claiming about 17 nodes (543 claims where
  `BASE`'s sweeps walked 49); `support::trials` is 19% of the case, and the cost grows with the square of the
  mesh. Open: whether one operation's falls can share a trial, and why each trial lets go of one node only.
- **`hub-drop`:** +6.3% allocations, all from `support.rs`'s `keep_to_end(vec![me])`, a one-element list for
  every node support lets go.
