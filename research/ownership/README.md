<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Ownership

A design round on how lithia's nodes are let go and their values dropped. Started 2026-12-05 from
`research-and-development` at `BASE` (`af703d4`). Concluded 2026-12-19.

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

## Outcome

- **Question 2: counted support, in 1.0.0-rc.3.** The maintainer chose option B, counted support with local
  trial deletion, and declined D, a budget per call (2026-12-05). Its model ([counted-model](experiments/counted-model.md))
  found B as designed loses nodes, in the counting rather than the trials, and that eager edges and a rise
  that finishes the cascades below it close the race without a lock; a cascade mark later bounded that walk.
  Built and measured in the engine ([counted-support](experiments/counted-support.md)) with drops made
  inline, it was folded into the rc.3 optimization round (2026-12-10) and merged with it as `4242d12`:
  counted support with its repair `9e91be6`, the walk's list `c02e6b4`, the cascade mark `3b5ab30`, the
  field-path fix `f631d37`, the TLA+ models `effff09` and `64edbab`. lithia has no sweep lock, no
  process-wide mode of support and no drop threads since.
- **The cost:** graphs whose loops lose their handles one at a time pay more than the sweeps did (the
  round's threshold 3, met), most of all `mesh-create`.
- **Question 1: the host as the holder of its sub-nodes**, decided (2026-12-05), not built in rc.3.

The decisions, with their dates, and what reached rc.3 are in [ADOPTION.md](ADOPTION.md).

## Handed on

What the round leaves open, each where it now lives:

- **`mesh-create`'s trials** (+49.7% instructions and ≈1.49× at one CPU against the rc.3 round's base; one
  trial per node let go, each claiming about 17, quadratic in the mesh; whether one operation's falls can
  share a trial, why each trial lets go of one node, and option C in reserve): `docs/known_bugs.md`,
  Performance.
- **`write-loop`'s trials that end at an anchored neighbour** (half of them; +5.7% instructions):
  `docs/to_be_profiled.md`.
- **`hub-drop`'s allocation per node let go** (`keep_to_end(vec![me])` in `support.rs`, +6.3%):
  `docs/to_be_profiled.md`.
- **The writer edge on a body that only reads `user.id`**: fixed for bodies without `move` (`f631d37`, spec
  §4.2); a `move` body's dependency is still captured whole: `docs/to_be_profiled.md`.
- **The scaling rows of threshold 4** (32 threads letting go of hubs), never measured on counted support:
  `docs/to_be_profiled.md`.
- **The two test gaps counted-support's mutations showed** (a scoped writer's targets; a trial's loop beyond
  an older trial's walk): closed at its stage 3 (`84d246a`) and in rc.3, where kept mutations S4 and R2 are
  caught by `a_scoped_writer_without_handles_supports_none_of_its_targets` and
  `a_younger_trial_hands_over_a_loop_beyond_the_older_one`. Nothing is left of them.
- **Sub-nodes die with their host**: withdrawn on 2026-12-19, since a host-node does not own its sub-graph; [ADOPTION.md](ADOPTION.md), Withdrawn.

## Where things are

- [experiments/](experiments/README.md): the two experiments' summaries, with the index.
- [ADOPTION.md](ADOPTION.md): the maintainer's decisions and what reached rc.3.
- [survey/prior-art.md](survey/prior-art.md): how other reactive libraries and Rust's own patterns own and
  free.
- [survey/lithia.md](survey/lithia.md): what lithia did at `BASE`, why each part exists, what it cost, and
  what earlier rounds decided.
- [design/options.md](design/options.md): the options for both questions, against lithia's guarantees, its
  cases and lita's needs, and the recommendation the maintainer decided on.

| branch | tip | what it holds |
|---|---|---|
| `research/ownership/main` | the hub | this folder; the experiment folders at `c6b5521` |
| `research/ownership/lithia` | `1727f03` | `survey/lithia.md` |
| `research/ownership/prior-art` | `4c6497d` | `survey/prior-art.md` |
| `research/ownership/options` | `ee2a0c9` | `design/options.md`, on both surveys |
| `research/ownership/counted-model` | `6ccd03d` | [counted-model](experiments/counted-model.md) |
| `research/ownership/counted-support` | `ee2c107` | [counted-support](experiments/counted-support.md) |
