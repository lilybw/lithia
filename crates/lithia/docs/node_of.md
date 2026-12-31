<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

The node a handle of type `T` stands for, its reserved sub-node `node`: a host-node's for a sub-graph.

Every handle that reads, and every view of a node with sub-nodes, has a public field `node` of this type.
It holds the node itself, so it has everything about the node: its state, error, site, identity and own
value. It is borrowed, never cloned or built outside lithia. What `T` holds decides which methods it has
([spec §3.3](https://lilybw.com/lithia/spec/#33-nodes-and-views)):

| `T` | `get`, `try_get`, `with`, `changes`, `state`, `error`, `site` | `id` | `set`, `load` and their `try_` forms | `update`, `modify` and their `try_` forms | `scope` | `handle`, `subtle_names` | `lithia::reflow` | `lithia::dispose` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| [`SourceHandle<K>`](crate::SourceHandle) | yes | yes | yes | yes | yes | no | yes | yes |
| [`DerivedHandle<K>`](crate::DerivedHandle) | yes | yes | no | no | yes | no | yes | yes |
| [`Accessor<K>`](crate::Accessor) | yes | yes | no | no | no | no | no | no |
| a sub-graph or named type of a source host-node, `Pos` | yes | yes | yes | yes | yes | yes | yes | yes |
| a sub-graph or named type of a derived host-node | yes | yes | no | no | yes | yes | yes | yes |
| its `accessor()`, `PosAccessor` | yes | yes | no | no | no | yes | no | no |
| its `setter()`, `PosSetter`, of a source host-node | no | yes | yes | no | no | yes | yes | no |
| its `setter()`, `PosSetter`, of a derived host-node | no | yes | no | no | no | yes | no | no |

A [`Setter`](crate::Setter), which reads nothing, and an [`Unsettable`](crate::Unsettable) have no `node`;
each keeps its own `id()`. A plain node's handle keeps the reads and writes of its `node` as its own methods
too, `count.get()` beside `count.node.get()`; a sub-graph keeps none, so a subtle named `get` or `id` is
never hidden.

```rust
use lithia::{DerivedHandle, SourceHandle, State, node};

#[lithia::main]
async fn main() {
    let count: SourceHandle<u32> = node!(3);
    let doubled: DerivedHandle<u32> = node!(|count| *count.get() * 2);
    count.node.set(4);
    lithia::flush().await;
    assert_eq!(doubled.node.state().get(), State::Ready);
    assert_eq!((*doubled.node.get(), doubled.node.id()), (8, doubled.id()));
    lithia::reflow(&doubled.node);

    let rect = node!(w: 2u32, h: 3u32);
    rect.node.scope();
    assert_eq!(rect.node.subtle_names(), ["w", "h"]);
}
```
