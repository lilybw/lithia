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
