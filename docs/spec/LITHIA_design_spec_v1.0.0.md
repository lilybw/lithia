# LITHIA design spec v1.0.0

2026-12-31 · Lily

What changed in each version is in [`CHANGELOG.md`](https://github.com/lilybw/lithia/blob/nightly/CHANGELOG.md). This spec states the design as it
stands; the validation cases it names live in `crates/validation`, the details of how lithia is verified in
[`docs/VERIFICATION.md`](https://github.com/lilybw/lithia/blob/nightly/docs/VERIFICATION.md), the benchmark history in [`docs/BENCHMARKS.md`](https://github.com/lilybw/lithia/blob/nightly/docs/BENCHMARKS.md),
and what is known to be wrong or missing in [`docs/known_bugs.md`](https://github.com/lilybw/lithia/blob/nightly/docs/known_bugs.md).

## 1. Overview and scope

lithia is a thread-safe, fine-grained reactive engine for Rust on tokio. It brings the core of Solid 2.0's signal model to Rust through one primitive, the `node!` proc macro.

### Goals

- One primitive for signals, memos and effects.
- Parallel by default: node bodies run on tokio's multi-threaded runtime.
- All reactivity is explicit: a dependency is named, listed as a closure parameter.
- Cycles are allowed, and every cycle lithia can attribute terminates. Consistency is an eventuality and the graph may never settle.
- Async only: every node is a stream of values, and a synchronous body is one that resolves at once. A pending node never blocks the graph, and values are eventually consistent.
- Lifetime without declarations: reference counting, plus run generations and support, so a node with a body lives while something outside lithia can still make it run; no owner hierarchy (10).
- Effortless captures: bodies use outer values without manual clones.

### Design philosophy

- **Illusion of Control:** plan for chaos and aim for eventual consistency; control is an illusion.
- **Usage Limitations:** hard restrictions on API usage are acceptable only where they prevent leaks, deadlocks or wrong results, or in favour of separation of concerns, such as a read-only view.
- **Behavioural Consistency:** no special rules or special cases: the same rule holds in every context.
- **Principles over Performance:** computational overhead is acceptable when it serves the principles above; optimisation comes later, within them.
- **Loud Failures:** a mistake surfaces as a compile error, a panic or a warning, never as silent misbehaviour, wherever lithia can detect the mistake. What it cannot detect is listed below and documented where it occurs.
- **Familiar Surface:** recognisable to Solid users, and idiomatic in Rust through ownership, RAII and traits.
- **Explicit First, Shorthand Second:** every behaviour has an explicit, mildly verbose form, and a shorthand that reads like ordinary Rust may stand in for the common case, meaning exactly the explicit form: a value a body returns is `emit { node: value }` as its last act (3.6).
- **Effectively Monochrome:** the public API is indifferent towards whether a provided node body is sync or async (monochrome as in function colouring, where sync and async are a function's two colours): a body that awaits is async without being marked, and a future a body gives is awaited by the node it is given to (3.1).

lithia is the general-purpose core of a family of engines: what only a restricted domain could make stricter, such as borrowing scopes, belongs in a variant built on it, and the core states it as a rule rather than an exception.

What Loud Failures cannot see, since no check can tell these mistakes from intent:

- a value cycle, a source node whose value holds a handle to one of its own subscribers, which only `lithia::testing::live_nodes` catches (10.1, Case AF);
- self-support, a top-level node holding an outside handle to a node upstream of it, which `live_nodes` and the growth warning catch (10.1, Case AW);
- interior mutability that changes a value behind lithia's back (6.1);
- an epsilon `equals` that swallows a series of small changes (6.4);
- an automatic capture whose clone behaves differently from the original, such as an `mpsc::Sender` keeping its channel open (4.2);
- a capture whose `PartialEq` ignores something a keyed body uses, which then keeps a stale result (4.7).

### Out of scope

- Devtools and hot reload.
- Merging functionally equivalent nodes.
- Stores: lithia has none. The store form, `node!(x: 2, y: 3)`, is a convenient way to declare nodes (3.7).
- Projections, transitions and lazy memos.
- Nodes whose values are not `Send + Sync`.
- Writable derived nodes, such as Solid's writable memos (16).

### Where lithia departs from Solid 2.0

| Solid 2.0 | lithia |
| --- | --- |
| Dependencies tracked automatically | Dependencies listed explicitly |
| Writes inside reactive scope are errors | Writes inside bodies are allowed |
| Effects split into compute and effect phases | One body; the dependency list acts as the compute phase |
| Owner tree disposes children | Reference counting and support, no hierarchy; a body's children are rebuilt on every run unless keyed, and `.scoped()` or `dispose` stops a node early |
| `mapArray` keeps rows by identity | `key` on any `node!` in a body reclaims that node by key, site and parents; a keyed collection is on the roadmap (16) |
| Reading a pending value suspends the computation | Children run optimistically on the prior value |
| Promises cannot be cancelled | Asynchronous work may go on until it is superseded, or until the time limit for culling its node is exceeded |

Solid 2.0 behaviour as described in RFC 01: reactivity, batching and effects.

## 2. Terminology

| Term | Meaning |
| --- | --- |
| Node | A unit of reactive state created by `node!`. Always holds exactly one value. |
| Source node | A node with no dependencies: `node!` of a value, or of a block that runs once. Reached through a `SourceHandle<K>`, by which it is written. Each write to it starts a new run whose only item is the written value. |
| Derived node | A node with one or more dependencies, whose body runs whenever one of them changes. Reached through a `DerivedHandle<K>`. Covers memos, and effects when `K = ()`. |
| Parent | A node listed as a dependency of another node. |
| Child (subscriber) | A node that lists another node as a dependency. |
| Sub-node | A node declared in another node's `node!`: an output, or a field (3.7). Not a child: hosting is not depending. |
| Host-node | The node a sub-node is declared in. Not a parent of its sub-nodes: it writes its outputs through `emit` and helps to keep them alive (3.7, 10.1). |
| Subtle | A sub-node, seen among the other sub-nodes of its host-node; `SubGraphType::SUBTLE_NAMES` names a sub-graph's (4.3). |
| Creator | The node whose run created another node; its run's generation holds what it created (10.1). |
| Body | The code that feeds a node and its outputs: a derived node's, which runs again and again, or a source node's block, which runs once. |
| Run | One execution of a body, one write to a source node, the async block feeding one, or a load. Every run is a stream of items. |
| Load | A future given to a node, which the node awaits: it is `Pending` until the value arrives and is written (3.6). |
| Item | What a run publishes at once: an emitted value, the one a body returns, which is its last, or the value a write or a load gives (3.6, 7.3). A node's value is its latest item. |
| View | A restricted handle to a node: `Accessor<K>` can only read, `Setter<K>` can only write. |
| Handle | What stands for a node and reaches it, without being it: a `SourceHandle<K>`, a `DerivedHandle<K>` or a view. |
| `node` | Every handle's reserved sub-node: the node it stands for, a sub-graph's host-node, which holds everything about the node itself, its state, error, site, identity and own value (3.3), and by whose name a body emits that value (3.6). |
| State | Where a node stands: `Ready`, `Pending`, `Failed` or `Ghost` (3.4, 5.3). |
| Error | A node's latest failure, held whatever its state until the node's next success (3.4). |
| Reader | What `node.state()` or `node.error()` returns: read as a value, a dependency, a capture and a stream, as a handle is, without being a node (3.4). |
| Output | A node declared in another node's `node!` and written by its body's `emit`; an output of a source node is written from outside as well. A node to whoever uses it, held by a `DerivedHandle` or a `SourceHandle` (3.7). |
| Field | A node declared by name in the store form, given in any form `node!` takes (3.7). |
| Store form | `node!(name: …, …)`, a convenient way to declare nodes together: a field for each name, and a source node of `()` as their host-node (3.7). |
| Emit | `emit { name: value, … }` in a body: a write to each node it names, in order: the node itself, as `node`, and its outputs (3.6). |
| Sub-graph | What a `node!` with outputs or fields declares: the host-node and its sub-nodes. `node!` returns it as a `SubGraph<N, F>`, the host-node's handle with its sub-nodes as fields of a struct the macro defines (3.7). |
| Scope | A task started by `lithia::spawn`, `#[lithia::main]` or `#[lithia::test]`. It roots a subtree of propagation windows, which `flush()` waits for; any other task or thread acts as its own scope (11.3). |
| Batch | The writes, node creations, reflow calls and deferrals made between two batch boundaries. |
| Propagation window | The part of the graph the changes of one delivery can reach, which its framing marks out before anything runs in it (7, rule 2): an outside batch's, or one later delivery's from a run for one of the windows it serves. Propagation windows form a tree (7.1). |
| Causal chain | The sequence of runs and writes that led to a run, recorded as its writer set (7.4). |
| Site | Where a node was created: file, line, column, module, function and the macro's tokens, and the stable name and node path of that place. An output or a field has one of its own (4.3). |
| Node path | lithia's variant of a URL, for nodes: where a node's call stands: the Rust path of its code, `@` and the site, then `.` and each field below it, `app::shop::make@pos.size.w` (4.3). A site carries it, and `SubGraphType::PATH` gives a sub-graph's. |
| Ghost | A handle whose node was freed by `lithia::dispose` (10.4). |

### Lifetime terms

| Term | Meaning |
| --- | --- |
| Top-level node | A node created outside any run and outside blocking work a run started: at the top of `main`, in a task, a thread, a `Drop` or a `defer` closure (10.1). |
| Generation | The nodes a run created, held by it until its node's next run is decided (10.1). |
| Support | What holds a top-level node with parents: an anchor, or an edge from a supported node that is its child, its creator or its writer (10.1). |
| Anchor | A node that is not a ghost and has an outside handle, other than an `Accessor` to a plain source node (10.1). |
| Outside handle, internal handle | A handle held anywhere outside a body's captures; a handle a body captured, which holds its node but anchors nothing (4.2, 10.1). |
| Writer edge | From a node with a body to each node it captured through a handle other than an `Accessor`, unless the capture is read-only (4.2). |
| Capture mode | The thread-local mode under which an expansion's clones become internal handles and are recorded (4.2). |
| Read-only capture | A captured handle the body only reads; it gets no writer edge (4.2). |
| Field path | A captured name or `self` followed by named fields only, such as `self.theme` (4.2). |
| Scoped node | A node marked with `.scoped()`, or an output with `page.status.scope()`: it lives by its handles alone, and what depends on it needs it (10.2). |
| Settling | Bringing a node's support in line with its counts, under its own scheduling lock, and counting the change on every node its edges reach (10.1). |
| Let go | A holder dropping its reference; the node is freed only if nothing else holds it (10.1). |
| Operation context | The thread-local context in which an operation settles the nodes whose counts it changed, and drops what it let go of (10.1). |
| Closed | A disposed node, whose body creates under no creator from then on (10.4). |
| Key | The value of the `key` option of a node or a field, which names it among the nodes its creator makes at one site (3.2). |
| Keyed node | A node created with a key inside a body; its creator's next run can reclaim it (10.1, Keyed nodes). |
| Reclaim | A creation taking over a keyed node its creator's previous run made, instead of creating a new one (10.1, Keyed nodes). |
| Holdover | The keyed nodes of a creator's released generations, held until a run of the creator has had the chance to reclaim them (10.1, Keyed nodes). |
| Inputs | What a keyed node keeps of what it was made from, its maker's last value or its captures, to compare a later creation's against (4.7). |
| Change detector | A capture borrowed by a keyed creation, with the comparison its type allows, and compared against a node's inputs before anything is cloned; comparing them is change detection (4.7). |
| Policies | A node's `batches`, `resilience` and `disposed` options, which a reclaim must match (10.1, Keyed nodes). |
| Lease | The hold an expansion keeps on the handles a `move` body took over, until its block ends (4.2). |

### Scheduling terms

| Term | Meaning |
| --- | --- |
| Seed | What starts work in a propagation window, such as a written source node or a new node (7.1). |
| Unseeded | A new node whose creation has not been delivered yet. It links to its parents at once but does not run until its seed arrives (7.2). |
| Delivery | A batch handed to lithia: an outside batch, or a run's later poll, `flush()` or completed `spawn_blocking` (7.1). |
| Framing | Opening an entry on every node downstream of a delivery (7.2, 11.4). |
| Entry | What a node tracks for one propagation window it is framed in: the parents it waits on, a writer set, the newest change and the carry (7.2). |
| Obligation | A release a node still owes its children in one propagation window: an open entry, or a run holding the window unreleased. A node owes at most one per propagation window (7.2). |
| Release | A parent telling a waiting child that it has settled a propagation window, with the stamp of its change in that window, if any. |
| Carry | The change stamp an obligation hands to the children when it is finally released (7.2). |
| Settle | To close an entry, by running or by settling unchanged (7.2). |
| In flight, active, suspended | A run between its start and its end; being polled; or waiting, at an `.await` (7.1). |
| Supersede | Replace a run in flight by a new one: the old run is aborted at its next poll boundary and its propagation windows are handed over (7.3). |
| Handover | The propagation windows a superseded run served, kept on the node until the next run starts and takes them over (7.3). |
| Version | The clock stamp of a node's last change or reflow (7.2, 11.4). |
| Change stamp | The clock stamp of the last change of one of a node's sub-nodes: its own value, its state, its error, or an output or part; the node's version is the newest change of its values (7.6). |
| Flicker suppression | Readers of a node's state and error see the *stabilized* state and error, those the node last released to its children, never one it passes through between releases (3.4, 7.6). |
| State stamp, error stamp | The clock stamps of the last change of a node's stabilized state, and of its stabilized error; only the children that read one see its change (7.6). |
| Writer, writer set | A node that wrote to another node or called `reflow` on a chain; the writers on the chains that led to a run (7.4). |
| Cut | The writer check refusing a node that already wrote on the chain (7.4). A cut writer reruns once its propagation window has settled. |
| Lineage | The identity a node a run creates writes under, shared by the same creation in the creator's next run (7.4). |
| Creator order | A node its creator holds waits to run while the creator may still replace or keep it (7.2). |
| Protected run | A run that took over a superseded run's propagation windows, which new input does not supersede before its first item (7.3). |
| Waiting input | Input that came due while a protected run, or for a reflow any run, was in flight and had released. Its propagation window settles at once, and the node reruns on it once that run has emitted or ended (7.2). |

## 3. Public API

`node!` declares every node. A node holds a value of some type `K`. A *source* node takes its value from outside, or from a block that runs once. A *derived* node has a body that runs again whenever a node it names as a dependency changes. A body may feed further nodes, its *outputs*. An output is a node like any other.

These four are the root declarations. Every other form is short for one of them:

```rust
let user = node!({ emit { node: fetch_user(7) } }, { init: User::guest() });        // a source node
let total = node!(|price, count| { emit { node: price.get() * count.get() } });     // a derived node
let feed = node!((last, seen) { emit { last: load_last(), seen: 0 } });             // a source node with outputs
let page = node!(|id| (status) { emit { node: load(*id.get()), status: 200 } });    // a derived node with an output
```

1. **An emit is a write.** `emit { x: a, y: b }` writes `x`, then `y`. `node` is the node's own value, any other name an output. A body emits any number of times, or never (3.6).
2. **What can be awaited is handed over.** Emit a future, and the node it is for awaits it: that node is `Pending` until the value arrives, and the body goes on. Write `.await`, and the body waits instead. A value in parentheses is kept as it is (3.1).
3. **The latest write stands.** It drops what the node was still awaiting, and touches no other node. One write reaches further: written from outside, a source node's own value also stops the block that feeds it.
4. **What happens to a node is its own.** It has its own state, error, options and lifetime. A body that waits or panics does so for the node it belongs to. Its failure reaches an output only where that output's own `resilience` lets it (3.7).
5. **All reactivity is explicit.** A dependency is named, between the bars, `|price, count|`. Nothing follows a node only because it reads it.
6. **A handle stands for a node.** `total.get()` reads it and `price.set(5)` writes it. With outputs or fields, each is a field of what `node!` returns, `page.status`, and the node itself is `page.node`.

A shorthand means exactly what it stands for:

| Written | Stands for |
| --- | --- |
| `node!(5)`, any value | `node!({ emit { node: 5 } })` |
| `node!(\|a\| a.get() + 1)`, any expression as a body | `node!(\|a\| { emit { node: a.get() + 1 } })` |
| a body that ends in a value, `{ …; value }` | the same body ending in `emit { node: value }` |
| `node!(x: 2, y: 3)`, fields | `node!(2)` as `x` and `node!(3)` as `y`, held beside a node of `()`; each may be any form of node, and may name the fields before it (3.7) |
| `node!(compute)`, the name of a function without parameters | `node!(compute())`, in an emit and in a body too |
| `\|a\| out { … }` | `\|a\| (out) { … }` |
| `count.get() + 1` in a body | `*count.get() + 1` (3.1) |
| `node!(count.clone())`, a value that is a node | that node: nothing is made |

The whole surface is:

- `node!` and `types!`, two node types and two views (3.3), and `SubGraph`, which `node!` returns for a node with outputs or fields (3.7);
- the `Ref`, `NodeId`, `NodeOf`, `State`, `Failure`, `Site`, `DisposedError`, `SetError` and `Unsettable` types, the `Changes` stream, and the `StateReader` and `ErrorReader` readers;
- `SubGraphType`, which tells a sub-graph's name, node path and subtles, and `Views`, which links a named type's views (4.3);
- typed option constants (3.2);
- eight free functions, the `JoinHandle` and `JoinError` types of the two that spawn, and `lithia::task::scope`, which runs a future in place as a lithia task, a `Task` (3.5);
- the `#[lithia::main]` and `#[lithia::test]` attributes;
- the `emit!` macro, which exists to give a clear error where `emit` stands outside a body (4.6);
- the `lithia::testing` module, built only with the `test-util` feature (3.5).

A node with outputs or fields comes as a sub-graph of its handle and its outputs' (3.7). Six sealed traits state what a handle may do and reach: four its capabilities, `Identified` its node's identity and `Metadata` its node's state, error and site (3.3); and `NodeValue` bounds every value (11.1). The validation cases of section 13 live in the `lithia-validation` crate, not in a public module.

The crate root holds all of it, and public modules group it by what it is: `lithia::options`, the option values and `eq` (3.2); `lithia::node`, `NodeOf`, the readers, `Site`, `Changes`, `Identified` and `Metadata`; `lithia::graph`, `SubGraph`, `Unsettable`, `SubGraphType` and a named type's `Views` (3.7, 4.3); `lithia::traits`, the six traits and `NodeValue`; `lithia::error`, `Failure`, `DisposedError`, `SetError` and `JoinError`; `lithia::task`, `spawn`, `spawn_blocking`, `scope`, `JoinHandle`, `JoinError` and `Task`; and `lithia::prelude`, the macros `node!` and `types!`, the four handles, the six traits, `Ref` and `State`, for `use lithia::prelude::*;`. A path at the root and its path in a module name one item. `use lithia::node;` imports the module beside the macro, as they share the name in different namespaces.

### 3.1 node!

A closure with parameters declares a derived node; anything else a source node, or a node of fields. Annotations are optional: `let count = node!(0);` infers `SourceHandle<i32>`.

```rust
let count: SourceHandle<u32> = node!(0);                                          // a value
let answer: SourceHandle<u32> = node!(compute);                                   // calls `fn compute() -> u32`
let loaded: SourceHandle<User> = node!(fetch_user(7), { init: User::guest() });   // awaits the future
let handler: SourceHandle<fn() -> u32> = node!((compute));                        // parentheses keep the function
let ticks: SourceHandle<u32> = node!(async { for i in 1..=3 { emit { node: i }; sleep(SECOND).await; } }); // emits as it goes
let doubled: DerivedHandle<u32> = node!(|count| count.get() * 2);                 // a derived node
let log: DerivedHandle<()> = node!(|count| println!("count = {}", count.get())); // an effect
let large: DerivedHandle<u32> = node!(|count| if count.get() > 9 { emit { node: *count.get() } }); // a filter (3.6)
let user: DerivedHandle<User> = node!(|id| fetch_user(*id.get()), { init: User::guest() }); // awaits the future
let same_user: DerivedHandle<User> = node!(|id| fetch_user(*id.get()).await);     // the body awaits it
let kept: DerivedHandle<Ready<u32>> = node!(|id| (ready(*id.get())), { init: ready(0) }); // parentheses keep the future
let view: DerivedHandle<Vec<DerivedHandle<String>>> = node!(|rows| rows.get().iter()
    .map(|row: &Row| node!(|suffix| format!("{}{}", row.title, suffix.get()), { key: row.id }))
    .collect::<Vec<DerivedHandle<String>>>());                                    // nodes kept by key (3.2)
let same: SourceHandle<u32> = node!(count.clone());                               // the same node
let held: SourceHandle<SourceHandle<u32>> = node!((count.clone()));               // a node that holds a handle
let sums = node!(|count| (double, square) {                                       // outputs (3.7)
    emit { double: count.get() * 2, square: count.get() * count.get() };
});
let rect = node!(w: 2, h: 3, area: |w, h| w.get() * h.get());                     // fields (3.7)
```

**Grammar.** In ISO/IEC 14977 EBNF:

```ebnf
visibility = ? Rust visibility ? ;
identifier = ? Rust identifier ? ;
type       = ? Rust type ? ;
expression = ? Rust expression; a struct literal goes in parentheses ? ;
statement  = ? Rust statement ? ;

option     = identifier, [ ":", expression ] ;
options    = "{", [ option, { ",", option }, [ "," ] ], "}" ;
call shape = "node!(", ( source | derived ), [ ",", options ], ")" ;

emit  = "emit", "{", identifier, ":", expression, { ",", identifier, ":", expression }, [ "," ], "}" ;
block = "{", { statement | emit }, [ expression ], "}" ;
body  = [ "async", [ "move" ] ], block ;

output  = [ visibility ], identifier, [ ":", type ], [ options ] ;
outputs = "(", [ output, { ",", output }, [ "," ] ], ")" ;

field value = expression | [ outputs ], body | derived ;
field       = [ visibility ], identifier, ":", [ type, "=" ], field value, [ options ] ;
source      = expression | [ outputs ], body | field, { ",", field }, [ "," ] ;

path    = identifier, { ".", identifier }, [ ".node.", ( "state()" | "error()" ) ] ;
input   = ( path, [ "as", identifier ] | identifier, ":", type ), [ options ] ;     (* options: later *)
inputs  = "|", input, { ",", input }, [ "," ], "|" ;
derived = [ "async" ], [ "move" ], inputs,
          ( expression | [ "->", type ], [ outputs | output ], body ) ;
```

**Dependencies.**

- A parameter names a readable handle in scope: a node, an `Accessor`, an output or a field by its path, `b.c`, or a node's state or error, `b.node.state()` (3.4). `as` renames it for the body, `|b.c as color|` or `|count as n|`. Inside the body the name is the same handle.
- A path goes as deep as the sub-graph does, `|a.b.c|`. A dependency takes no options yet.
- A parameter may carry a type, which the macro checks: `|count: SourceHandle<i32>|` fails to compile where `count` is another handle. A path takes none, since it has its sub-node's.
- Each dependency stands once. A pattern, `ref`, `mut` or `_`, or a visibility is a compile error (4.6).

**Values.** What follows holds wherever a value is given to a node: a source node's value, a field's, an emitted one and the one a body ends in.

- *Evaluated in place.* A value is an ordinary expression, so `node!(my_vec)` moves `my_vec`. `node!(1, 2)` reads `2` as an option: a tuple is `node!((1, 2))`.
- *Called.* A bare name or path of something callable without arguments, a function or a closure bound to a name, is called. A closure written out as a value, `node!(|| x)`, is a compile error (4.6).
- *Awaited.* Whatever `.await` takes (`IntoFuture`) is awaited: a future, an async function, an `async` block. The node takes `init` and is `Pending` until the value arrives (section 8). The future outlives the call that made it, so it owns what it uses, `Send + 'static`; to borrow, write `.await` in the body. Two places at a body's end are not looked into where the body is async or its type is written: `loop { break … }`, and a macro called with braces. Emit such a future, or bind it first.
- *The same node.* As a source node's or a field's value, what reads as a node (a node, an `Accessor`, a sub-graph or a reference to one) is that node (Case CE). A `Setter` does not read, so `node!(count.setter())` is a node that holds it.
- *Typed bodies.* A body whose node's type is written, `|…| -> T { … }` (3.7), gives a `T`: a future of a `T` that it returns is awaited, a value that is itself a `T` is kept, and a future of another type is rustc's "type mismatch resolving" error (4.6). A plain body that also returns a value, or leaves by `?`, awaits the future itself, `fetch(id).await`, or is written `async |id|`.
- *Kept.* A value in parentheses is kept as it is: `(compute)` is the function, `(|| 0)` the closure, `(future)` the future and `(count)` the handle.
- *Of a known type.* The value's type decides which of these applies, so it must be known where the value stands. `node!(iter.collect())` fails with rustc's "type annotations needed": write `collect::<Vec<u32>>()`, or the node's type, `|v| -> Vec<u32> { … }` or `v: Vec<u32> = iter.collect()` (3.7), or parentheses. In generic code a value of a type parameter is kept, unless its bounds make it callable or a future (Case BY).

**Bodies.**

- A source node's block runs once, as the node is made. A block that emits is a body: its `return` and `?` leave the block, and it may `.await`. A block that emits nothing is a value like any other, and a value cannot leave the function around `node!`: compute it before, `let value = load()?; node!(value)` (4.6).
- A body is async by what it does, never by how it is marked (Effectively Monochrome, 1). One with an `.await` of its own is async, a macro's arguments included, and so is one with a `select!`, `join!` or `try_join!`, which await by themselves (a `crossbeam` path's `select!` blocks instead, and does not count). An `async { … }` block is an async body too, `|id| async move { … }` as well. Writing `async |…|` is never needed.
- An async body runs in a task of its own, is `Pending` while it waits, and is replaced by newer input (section 8). A body without an `.await` runs at once, borrows what it likes, and hands over what is to be awaited.
- `|x| name { … }` is an output with a body (3.7), so a struct literal as a body goes in parentheses, `|x| (Point { x: 1, y: 2 })` (Case CF).
- A `yield` in the body's own code is a compile error; one in a macro call, a closure, an async block or an item the body holds is that code's own (4.6).

**Reads.** `get()` returns a `Ref<K>`, which shares the value without copying it, so values need no `Clone` (3.3).

- In a body, the macro adds the `*` to a dependency's read where a `Ref` may not stand, since a `Ref<K>` has only the operators `&K` has. So `|count| count.get() + 1` is `|count| *count.get() + 1`, and code that compiles as plain Rust means the same inside `node!` (Case CI). Those places are an operand of an arithmetic, bitwise, logical or comparison operator, of unary `-` or `!` or of `as`; the right side of a compound assignment; an `if` or `while` condition or a match guard; and a range's end beside an end that is not a read, `0..count.get()`. A comparison takes its operands by reference, so `name.get() == "lithia"` moves nothing.
- Elsewhere a read is the `Ref` it is outside `node!`, and the body writes the `*` where it wants the value, `fetch_user(*id.get())`; without it rustc reports mismatched types at the read (4.6).
- A read is `name.get()` for a name the parameters bring in, or `b.c.get()` for `|b.c|`, while the name still means the parameter. Reads in a macro's arguments are dereferenced where the macro parses them for captures (4.2). A nested `node!` dereferences its own dependencies' reads. Other handles' reads and `try_get()` are left alone.

### 3.2 Options

Options are written `name: value`, or a bare name for a flag, separated by commas in one group in braces. Where the group stands says whose they are:

```rust
let total: DerivedHandle<i32> = node!(|a, b| a.get() + b.get(),
    { init: 0, equals: lithia::eq, resilience: NONE, disposed: MASK });      // after the last comma: the node's
let form = node!(at: 5 { no_equals }, half: |at| at.get() / 2 { init: 1 },   // after a field's value, no comma: the field's
    { disposed: MASK });                                                     // after the last comma: the host-node's
let feed = node!(|a| (low { init: 9 }, high) { emit { high: *a.get() } });   // after an output's name and type: the output's
```

A field that is a `node!` of its own takes its options there, `x: node!(5, { no_equals })`; a second group after it is a compile error. A struct literal as a field's value goes in parentheses, since braces after a value hold its options, and its own options follow them: `at: (Point { x: 1 }) { no_equals }`. Braces that hold nothing but options are options after a name and after parentheses alike, `at: start { no_equals }` and `at: (start) { no_equals }`.

| Option | Values | Default | Applies to |
| --- | --- | --- | --- |
| `init` | an expression of type `K` | `K::default()` | a node or output that may be without a value at first |
| `equals` | a comparator taking `(&K, &K)` and returning `bool`, or `lithia::eq` | `PartialEq` where `K` implements it, except for `()`; otherwise none (6.4) | all nodes |
| `no_equals` | none: a flag, which leaves the node without a comparator, so every write propagates | off | all nodes |
| `key` | an expression whose type is `Hash + Eq + Send + Sync + 'static`, or a closure `\|a, b\| expr` whose parameters name variables in scope | none: every run makes a new node | all nodes and fields, not an output; it finds something only for a node made in a body |
| `batches` | `WHOLE`: run once every batch that reached the node is ready at it; `PARTIAL`: run on each batch as it is ready (8) | `PARTIAL` | derived nodes |
| `resilience` | `COMPLETE`: never fail because of others; `PARTIAL`: fail once all parents are failed; `NONE`: fail once any parent is (9.2). An output withstands its host-node's failure by it too (3.7) | `COMPLETE` | derived nodes and outputs |
| `disposed` | `FAIL`, `MASK`, `PEND`: what readers and children see once the node is disposed (10.5) | `FAIL` | all nodes |

**`init`** is what a node shows until its first value. A node may be without one when it awaits its value, when its body may end without emitting it, and always when it is derived. Where the value is surely there as the node is made, `node!(1)` or `node!({ emit { node: 1 } })`, nothing could show it, and `init` is a compile error (4.6).

**`key`** keeps a node that a body makes. Without one, each run of the body makes the node anew. With one, a run that gives the same key at the same place finds the node of the run before, with the value, the readers and the handles it has.

```rust
let editor = node!(|user, name| {
    let id: u32 = *user.get();
    // The table is kept through every run, and so is the `size` a reader has set.
    let table = node!(title: (*name.get()).clone(), size: 20, { key: "table" });
    // Only the draft is kept, for as long as the user is the same. `title` is made anew.
    let form = node!(title: (*name.get()).clone(), draft: String::new() { key: id });
    // The list is kept, and its `page` starts over with each user.
    let list = node!(rows: 20, page: 1 { key: id }, { key: "list" });
});
```

- *A value* is evaluated in every run, and compared with the one the run just before gave. The same value leaves the node alone, so what `set` wrote from outside stays. Another value is a write, and so is any value after a run that gave none. With `no_equals`, or a type that cannot be compared, every run writes.
- *A derived body or an `async` block* runs again only if something it captured changed. A captured node counts as the same while it is the same node, whatever it holds: read what the block should follow in the body around it, `let id = *user.get();`, and let the block use `id`.
- *A future* made in the body, `node!(fetch(*user.get()), { key: 0 })`, loads again when a value its expression reads changed; `n.update(…)` hands the value on, and counts as reading it.
- *A block that emits* is evaluated in every run. Each value it emits is compared for itself, as above, but its loads go by the block: every one starts again if anything the block uses changed. In `node!((b, c) { emit { b: load(*x.get()) }; emit { c: load(*z.get()) } }, { key: 0 })`, a change of `x` loads `b` and `c` again, and what `set` wrote to either is replaced.
- *A field* follows its host-node's key. A key of its own decides for that field alone. Where the host-node has no key, it keeps that field while the rest is made anew. Where it has one, it makes that field start over while the rest is kept. Use it at your own risk: a field that outlives its host-node is easy to lose track of.
- *An output* that the new run does not emit keeps the value it has. Once an `async` block is replaced nothing further of it lands, except what a node was already awaiting from it.
- Two nodes made at the same place in one run need keys that differ. Outside a body there is nothing to find: the node is made as usual, with a debug event (12).

`key` is evaluated once, before the value and before any capture is taken. In the closure form, `{ key: |row| row.id }`, each parameter is bound by reference to the variable of that name in scope and the body is evaluated at once, so it takes no `async` or `move` (4.6). The key's type must implement the private trait `NodeKey`, which every `Hash + Eq + Send + Sync + 'static` type does. A key is hashed together with its site and its type, so keys of different places, or of different types, never meet (4.7, 10.1).

Each option appears once. These are compile errors (4.6): options outside braces; a group that is not last, or a second one; `=` in place of `:`; an unknown name; a repeated option; `equals` together with `no_equals`; a value given to `no_equals`, or none to another option; `init` where the value is there at once; and `batches` or `resilience` on a source node that is no output.

Each option's constants live in a module of its name, at the crate root and in `lithia::options` beside `eq`: `batches` takes a `lithia::batches::Batches`, `resilience` a `lithia::resilience::Resilience` and `disposed` a `lithia::disposed::Disposed`. The types are opaque, so their constants are their only values, and each prints as its path, such as `resilience::NONE`. Inside an option, that option's constants resolve without an import and no other option's do, so `{ resilience: WHOLE }` does not compile; any other expression of the right type works too, such as `{ resilience: my_policy }` (Case BM).

`node!` also takes a hidden `__layer` option, for crates built on lithia (7.6), which is not part of this API. The options an outer `node!` gives the `node!`s it writes for its fields, `__lithia_type`, `__lithia_name` and `__lithia_holds` (4.3), pass only where an expansion writes them: written in code or by a `macro_rules!`, each is refused as every name starting with `__lithia` is (4.6).

### 3.3 Nodes and views

Each node is created with a handle that stands for it, a `SourceHandle<K>` or a `DerivedHandle<K>`, and so is each output (3.7): a source output's is a `SourceHandle`, a derived output's a `DerivedHandle`. A handle is not its node: every clone of it reaches the same node. Views are thin, zero-cost shells over the same node that expose fewer operations, like a view in a database. Every handle is `Clone`, `Send`, `Sync` and `Debug`, and every handle that reads is `Display` when its value is.

```rust
/// Handle to a node with no dependencies whose value is set directly; cheap to clone, `Send + Sync`.
/// `let count: SourceHandle<u32> = node!(0); count.set(3);`
#[non_exhaustive]
pub struct SourceHandle<K: NodeValue> { pub node: NodeOf<SourceHandle<K>>, … }

/// Handle to a node whose body produces its value from its dependencies, an effect where the value is `()`.
/// `let doubled: DerivedHandle<u32> = node!(|count| count.get() * 2);`
#[non_exhaustive]
pub struct DerivedHandle<K: NodeValue> { pub node: NodeOf<DerivedHandle<K>>, … }

/// Read-only view of a node, as a named sub-graph's `PosAccessor` is of its nodes (4.3).
/// `let reader: Accessor<u32> = count.accessor(); let view: PosAccessor = pos.accessor();`
#[non_exhaustive]
pub struct Accessor<K: NodeValue> { pub node: NodeOf<Accessor<K>>, … }

/// Write-only view of a source node, without `Display`, since printing the value would read it, as a named
/// sub-graph's `PosSetter` is of its nodes. `let writer: Setter<u32> = count.setter(); let view: PosSetter = pos.setter();`
pub struct Setter<K: NodeValue> { … }

/// The views of a named type, which each of them implements alike: `<PosAccessor as Views>::Dto` is `PosDto`
/// (4.3). `fn blank<V: Views<Dto: Default>>() -> V::Dto { V::Dto::default() }`
pub trait Views {
    type Own;
    type Accessor;
    type Setter;
    type Dto;
}

/// A host-node's handle `N`, held by its `node`, and its sub-nodes `F`, a struct `node!` defines, reached by `Deref` (3.7).
/// `let rect = node!(w: 2u32, h: 3u32); rect.w.set(4); rect.node.set(()); let w: &SourceHandle<u32> = &rect.w;`
pub struct SubGraph<N, F> { pub node: NodeOf<SubGraph<N, F>>, … }

/// The node a handle of type `T` stands for, its reserved sub-node `node`: a host-node's for a sub-graph.
/// `let count: SourceHandle<u32> = node!(3); assert_eq!(count.node.state().get(), State::Ready);`
pub struct NodeOf<T> { … }

impl<T> NodeOf<T> {   // where `T` reads: `SourceHandle`, `DerivedHandle`, `Accessor`, a sub-graph, a named type's `Pos`, `PosAccessor`
    /// The node's state, as a reader that reruns a child only when it changes.
    #[must_use = "a reader does nothing unless it is read, depended on or polled"]
    pub fn state(&self) -> StateReader;
    /// The node's error, its latest failure until its next success, as a reader as `state()` gives.
    #[must_use = "a reader does nothing unless it is read, depended on or polled"]
    pub fn error(&self) -> ErrorReader;
    /// Where the node was created, with its name and node path; an output has its own, at the same call (4.3).
    pub fn site(&self) -> &'static Site;
    /// The node's current value. Panics if it is a ghost under `disposed: FAIL`.
    pub fn get(&self) -> Ref<K>;
    /// The node's current value, or `Err(DisposedError)` where `get` would panic.
    #[must_use = "a read has no effect; use the value or drop the call"]
    pub fn try_get(&self) -> Result<Ref<K>, DisposedError>;
    /// Calls `f` with the current value, borrowed; `f` may not write nodes. Panics like `get`.
    pub fn with<R>(&self, f: impl FnOnce(&K) -> R) -> R;
    /// Stream of the node's values from now on, as a handle's `changes()` gives it (3.6).
    #[must_use = "a stream does nothing unless polled"]
    pub fn changes(&self) -> Changes<K>;
}

impl<T> NodeOf<T> {   // every `node`: a handle's that reads, and the set-only view's of a sub-graph or a named type
    /// The node's identity, as its handles' `id()` gives it; an output has its own (5.1).
    pub fn id(&self) -> NodeId;
}

impl<T> NodeOf<T> {   // where `T` writes: `SourceHandle`, a sub-graph or `Pos` of a source host-node, its `setter()` or `PosSetter`
    /// Replaces the node's value; every read sees it immediately. Panics on a ghost.
    pub fn set(&self, value: K);
    /// Like `set`, but hands the value back in `Err(SetError(value))` instead of panicking.
    pub fn try_set(&self, value: K) -> Result<(), SetError<K>>;
    /// Sets the value `future` gives once it is there; a later write drops it. Panics on a ghost or without a tokio
    /// runtime. `page.node.load(fetch(url));`
    pub fn load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>);
    /// Like `load`, but returns `Err(DisposedError)`, dropping the future, on a ghost; it too needs a tokio runtime.
    pub fn try_load(&self, future: impl IntoFuture<Output = K, IntoFuture: Send + 'static>) -> Result<(), DisposedError>;
}

impl<T> NodeOf<T> {   // where `T` holds a source node itself: `SourceHandle`, a sub-graph or `Pos` of a source host-node
    /// Replaces the value with `f(&old)` under the node's write lock. Panics on a ghost.
    pub fn update(&self, f: impl FnOnce(&K) -> K);   // and `try_update`, `modify` and `try_modify`, as `SourceHandle`'s
}

impl<T> NodeOf<T> {   // where `T` holds a node itself: `SourceHandle`, `DerivedHandle`, a sub-graph or `Pos` of either
    /// Lets the node live by its handles alone, borrowing it; marks the node for every holder, for good (10.2).
    pub fn scope(&self);
}

impl<T> Reflow for NodeOf<T> { … }    // where its handle is: `lithia::reflow(&count.node)`, `lithia::reflow(&rect.node)`
impl<T> Dispose for NodeOf<T> { … }   // where its handle is: `lithia::dispose(&count.node)`

impl<T> NodeOf<T> {   // where `T` is a sub-graph, its views and a named type's `Pos`, `PosAccessor` and `PosSetter`
    /// The host-node's handle, which this node holds: a `&DerivedHandle<u32>` for `node!(|n| -> u32 (low) { … })`.
    pub fn handle(&self) -> &N;
    /// The names of the sub-graph's subtles, in the order they are declared: `SubGraphType::SUBTLE_NAMES` (4.3).
    pub fn subtle_names(&self) -> &'static [&'static str];
}

/// Stands in a sub-graph's `setter()` for a sub-node that cannot be set, a derived node or an accessor:
/// `node!(w: 2u32, area: |w| *w.get() * 2).setter().area` is an `Unsettable<u32>` (3.7).
pub struct Unsettable<K> { … }

impl<K: NodeValue> SourceHandle<K> {
    /// Replaces the value with `f(&old)` under the node's write lock. Panics on a ghost.
    pub fn update(&self, f: impl FnOnce(&K) -> K);
    /// Like `update`, but returns `Err(DisposedError)` instead of panicking.
    pub fn try_update(&self, f: impl FnOnce(&K) -> K) -> Result<(), DisposedError>;
    /// Mutates a copy of the value in place and publishes it; requires `K: Clone` only here.
    /// `history.modify(|v: &mut Vec<u32>| v.push(1));`
    pub fn modify(&self, f: impl FnOnce(&mut K)) where K: Clone;
    /// Like `modify`, but returns `Err(DisposedError)` instead of panicking.
    pub fn try_modify(&self, f: impl FnOnce(&mut K)) -> Result<(), DisposedError> where K: Clone;
    /// Read-only view of this node.
    #[must_use = "an accessor dropped at once anchors and lets go of the node for nothing"]
    pub fn accessor(&self) -> Accessor<K>;
    /// Write-only view of this node.
    #[must_use = "a setter dropped at once anchors and lets go of the node for nothing"]
    pub fn setter(&self) -> Setter<K>;
    /// Lets this node live by its handles alone; nodes hanging off it stop with it.
    /// Marks the node for every holder, for good. `let input: SourceHandle<Req> = node!(req).scoped();`
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self;
}

impl<K: NodeValue> DerivedHandle<K> {
    /// Read-only view of this node.
    #[must_use = "an accessor dropped at once anchors and lets go of the node for nothing"]
    pub fn accessor(&self) -> Accessor<K>;
    /// Lets this node live by its handles alone; nodes hanging off it stop with it.
    /// Marks the node for every holder, for good. `let price: DerivedHandle<f64> = node!(|input| calc(&input.get())).scoped();`
    #[must_use = "a scoped node lives only while its handles do; bind this one"]
    pub fn scoped(self) -> Self;
}

impl<K: NodeValue> Accessor<K> {   // and `SourceHandle`, `DerivedHandle`, `Setter` and `Unsettable` alike
    /// The node's identity, the same through every handle and view of it; an output has its own (5.1).
    /// `assert_eq!(count.accessor().id(), count.id());`
    pub fn id(&self) -> NodeId;
}

/// A node's process-unique identity, as its handles' `id()` gives it; displays as its number (5.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(…);

impl<K: NodeValue> From<SourceHandle<K>> for Accessor<K> { … }  // and from `&SourceHandle<K>`, `DerivedHandle<K>`, `&DerivedHandle<K>`
impl<K: NodeValue> From<SourceHandle<K>> for Setter<K> { … }    // and from `&SourceHandle<K>`

/// Read access, required of every dependency; implemented by `SourceHandle`, `DerivedHandle`, `Accessor`, `StateReader`,
/// `ErrorReader`, a `SubGraph` or a view of a named type whose host-node reads, and `&T` for any `T` that does.
/// `fn show(n: &impl Readable<Value = u32>) { println!("{}", n.get()); }`
pub trait Readable: Sealed + Send + Sync {
    type Value: NodeValue;
    /// Current value. Panics if the node is a ghost under `disposed: FAIL`.
    fn get(&self) -> Ref<Self::Value>;
    /// Current value, or `Err(DisposedError)` where the node's `disposed` option would make `get` panic.
    fn try_get(&self) -> Result<Ref<Self::Value>, DisposedError>;
    /// Stream of this node's values from now on; like `tokio::sync::watch`, it may skip values.
    fn changes(&self) -> Changes<Self::Value>;
    /// Calls `f` with the current value, borrowed; `f` may not write nodes. Panics like `get`.
    fn with<R>(&self, f: impl FnOnce(&Self::Value) -> R) -> R where Self: Sized;
}

/// Write access; implemented by `SourceHandle`, `Setter`, and a `SubGraph` or a view of a named type whose host-node's
/// handle is one of them.
/// `fn reset(n: &impl Writable<Value = u32>) { n.set(0); }`
pub trait Writable: Sealed + Send + Sync {
    type Value: NodeValue;
    /// Replaces the value; every read sees it immediately. Panics on a ghost.
    fn set(&self, value: Self::Value);
    /// Like `set`, but hands the value back in `Err(SetError(value))` instead of panicking.
    fn try_set(&self, value: Self::Value) -> Result<(), SetError<Self::Value>>;
    /// Sets the value `future` gives once it is there; a later write drops it. Panics on a ghost or without a tokio runtime.
    /// `fn refresh(user: &impl Writable<Value = User>) { user.load(fetch_user(7)); }`
    fn load(&self, future: impl IntoFuture<Output = Self::Value, IntoFuture: Send + 'static>) where Self: Sized;
    /// Like `load`, but returns `Err(DisposedError)`, dropping the future, on a ghost; it too needs a tokio runtime.
    fn try_load(&self, future: impl IntoFuture<Output = Self::Value, IntoFuture: Send + 'static>) -> Result<(), DisposedError>
    where Self: Sized;
}

/// May be passed to `lithia::reflow`; implemented by `SourceHandle`, `DerivedHandle`, `Setter`, the `node` of a handle that
/// is one of them, and a `SubGraph` or a view of a named type whose host-node's handle is one.
pub trait Reflow: Sealed + Send + Sync { … }

/// May be passed to `lithia::dispose`; implemented by `SourceHandle`, `DerivedHandle`, the `node` of a handle that is one of
/// them, and a `SubGraph` or a named type's `Pos` whose host-node's handle is one.
pub trait Dispose: Sealed + Send + Sync { … }

/// The node's identity, through any handle, view, reader or sub-graph of it (5.1); implemented by every handle and
/// view, `Setter` and `Unsettable` included, the readers, every sub-graph and a named type and its views.
/// `fn same<A: Identified, B: Identified>(a: &A, b: &B) -> bool { a.id() == b.id() }`
pub trait Identified: Sealed {
    /// The node's identity, the same through every handle and view of it; an output has its own.
    fn id(&self) -> NodeId;
}

/// A readable node's state, error and site, for code generic over handles; implemented by every `Readable` (3.4).
/// `fn failed(n: &impl Metadata) -> bool { n.state().get() == State::Failed }`
pub trait Metadata: Readable {
    /// The node's state, as a reader that reruns a child only when it changes.
    #[must_use = "a reader does nothing unless it is read, depended on or polled"]
    fn state(&self) -> StateReader;
    /// The node's error, its latest failure until its next success, as a reader as `state()` gives.
    #[must_use = "a reader does nothing unless it is read, depended on or polled"]
    fn error(&self) -> ErrorReader;
    /// Where the node was created, with its name and node path; an output has its own, at the same call (4.3).
    fn site(&self) -> &'static Site;
}

/// Error returned by the `try_` operations on a node freed by `lithia::dispose`; implements `Error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisposedError;

/// Error returned by `try_set` on a node freed by `lithia::dispose`, holding the value it was not given.
/// `if let Err(lithia::SetError(order)) = queue.try_set(order) { retry.push(order); }`
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SetError<K>(pub K);
impl<K> SetError<K> {
    /// The value that was not written.
    /// `if let Err(order) = queue.try_set(order).map_err(SetError::into_inner) { retry.push(order); }`
    pub fn into_inner(self) -> K;
}
impl<K> Debug for SetError<K> { … }                 // prints `SetError { .. }`, never the value
impl<K> Display for SetError<K> { … }               // "the node was disposed, so the value was not written"
impl<K> Error for SetError<K> {}
impl<K> From<SetError<K>> for DisposedError { … }

/// `Unpin` `Stream<Item = Ref<K>>` of a node's values, current value first; holds the node weakly.
/// `while let Some(v) = changes.next().await { println!("{v}"); }`
pub struct Changes<K: NodeValue> { … }
impl<K: NodeValue> FusedStream for Changes<K> { … }  // futures-core's: ended once it has returned `None`

/// A node's value as one read saw it: it derefs to the value, and later writes leave it as it is.
/// `let seen: Ref<u32> = count.get(); let doubled: u32 = *seen * 2;`
pub struct Ref<K> { … }
impl<K: 'static> Ref<K> {
    /// True if both hold the same value, or for a primitive the same bits; called as `Ref::ptr_eq(&a, &b)`.
    pub fn ptr_eq(this: &Ref<K>, other: &Ref<K>) -> bool;
}
impl<K: 'static> From<K> for Ref<K> { … }
impl<K: 'static> From<Arc<K>> for Ref<K> { … }
impl<'a, K: 'static> IntoIterator for &'a Ref<K> where &'a K: IntoIterator { … }
impl<K: 'static, O> Add<K> for Ref<K> where for<'a> &'a K: Add<K, Output = O> { … }  // and the others below
```

A `Ref` is lithia's own read type, 16 bytes. For the 14 primitive types of at most eight bytes (`u8`, `u16`, `u32`, `u64`, `usize`, `i8`, `i16`, `i32`, `i64`, `isize`, `f32`, `f64`, `bool` and `char`) it holds the value itself, which a read copies without a lock (11); for any other type it holds the value's `Arc`, which a read clones. It gives out no `Arc`: a holder that needs one makes it from the value. Cloning it copies the primitive or clones the `Arc`. Like `Arc`, it implements `Deref`, `AsRef`, `Borrow`, `Debug`, `Display`, `Pointer`, `PartialEq`, `Eq`, `PartialOrd`, `Ord` and `Hash` through the value; its impls ask `K: 'static`, which every node value meets (11.1).

A `Ref` also compares with a bare value: `Ref<K>` implements `PartialEq<K>` and `PartialOrd<K>`, and the primitive types, `String`, `Option<T>` and `Vec<T>` implement them for their `Ref`, so `3 == count.get()` and `count.get() < 4` compile outside a body too; the orphan rule allows no such impl for a generic `K` on the left. A `Ref<String>` equals a `str` or `&str`, on either side. `ptr_eq` compares a primitive's bits, so two reads of equal primitives are `ptr_eq` even when written apart. As on `Arc`, its own methods are called through the type, so none hides a method of the value.

A `Ref` has the arithmetic and bitwise operators, binary `+`, `-`, `*`, `/`, `%`, `&`, `|`, `^`, `<<` and `>>` and unary `-` and `!`, where a reference to its value has them, and applies the reference's, so it clones nothing: `count.get() + 1` and `a.get() * b.get()`, on a `Ref<K>` or a `&Ref<K>`, with a `K`, a `&K`, a `Ref<K>` or a `&Ref<K>` on the right. A `Ref<String>` adds no number, since `&String` does not, and a value on the left takes no `Ref`, `1 + count.get()`, since the orphan rule allows that impl only type by type. A `Ref` is built from a value or its `Arc` with `From`, holding a primitive itself as a read does, so `Ref::from(3)` and a read of 3 are `ptr_eq`; and `&Ref<K>` iterates the value in place where `&K` iterates, `for row in &rows.get()`.

A named sub-graph's type, `Pos`, holds its nodes, and comes with three more structs, its views (4.3): `PosAccessor` and `PosSetter`, which its `accessor()` and `setter()` give, and `PosDto`, which holds no handle but each `pub` sub-node's value. `Views` links the four: each implements it with the same four types, so code generic over a view reaches the others, `<V as Views>::Dto`. What each view holds of a sub-node follows from the role the sub-node takes, and a field that holds a named sub-graph, nested or another site's, holds that type's view of the same name, `pos::SizeAccessor` in `PosAccessor`. The read-only view holds every node by its `Accessor`, a derived one too, so no view upgrades: it reads, and neither disposes, reflows nor scopes what it holds:

| Role | `Pos` | `PosAccessor` | `PosSetter` | `PosDto` |
| --- | --- | --- | --- | --- |
| Source | `SourceHandle<T>` | `Accessor<T>` | `Setter<T>` | `T` |
| Derived | `DerivedHandle<T>` | `Accessor<T>` | `Unsettable<T>` | `T` |
| Accessor | `Accessor<T>` | `Accessor<T>` | `Unsettable<T>` | `T` |

**The node.** Every handle that reads has a reserved sub-node, `node`: a public field holding the node the handle stands for. It holds everything about the node itself, its state and error (3.4), its site, its identity and its own value: `count.node.state()`, `count.node.error()`, `count.node.site()`, `count.node.id()`, `count.node.get()` and, where the handle writes, `count.node.set(4)`. A `SourceHandle`, a `DerivedHandle` and an `Accessor` hold their node in it, at no cost beyond what the handle held already. A sub-graph holds its host-node's handle in it, so its `node` is its host-node (3.7), and so do a named type's `Pos`, `PosAccessor` and `PosSetter` (4.3).

`node` is a `NodeOf<T>`, `T` the handle's type, which decides which of its methods it has. Everything on it is a method, and it is neither `Clone` nor built outside lithia: it is borrowed, and moving it out of a handle fails to compile, as handles implement `Drop` (E0509). Its reads and writes are the node's own value's, as the handle's are: `get`, `try_get`, `with` and `changes`, `set`, `load` and their `try_` forms, a source node's `update`, `modify` and their `try_` forms, and `scope()`, which marks the node in place, borrowing it (10.2). It is reflowed and disposed of as its handle is, `lithia::reflow(&count.node)` and `lithia::dispose(&rect.node)`. One impl declares all of these, each method bounded by what the handle it holds can do, and `NodeOf`'s page tabulates which each handle's `node` has. A sub-graph's and a named type's are its host-node's, whose handle `node.handle()` lends, and `node.subtle_names()` names the sub-graph's subtles (4.3).

A plain node's handle, a `SourceHandle`, a `DerivedHandle` or an `Accessor`, keeps these as its own methods too: `count.get()` beside `count.node.get()`. A sub-graph and a named type keep none of them, as a node with sub-nodes keeps its own names for its subtles. Everything about its host-node is its `node`'s, and the sub-graph's own methods, `accessor()`, `setter()` and `into_parts()`, concern all its nodes (3.7, 4.3), so a subtle named `get`, `name` or `id` is never hidden.

A `Setter`, which reads nothing, an `Unsettable` and a named type's `PosDto` have no `node`, so a `Setter` and an `Unsettable` keep their own `id()`, and a `Setter` its `set`, `load` and their `try_` forms. The set-only view of a node with sub-nodes, a sub-graph's `setter()` view and a named type's `PosSetter`, has a `node` that only sets and names, as the view does: `set`, `load` and their `try_` forms where its host-node is a source, `id()`, `handle()`, which lends the host-node's `Setter` or `Unsettable`, and `subtle_names()`, so `pos.setter().node.set(())`. Like every view of a node with sub-nodes, it keeps none of them as its own.

`node` is the only reserved name: a field or an output named `node` or `r#node`, in every form that declares one, is a compile error (4.6). Rust keeps a struct's fields apart from its methods, so neither the methods of a sub-graph or a view, `accessor()`, `setter()` and `into_parts()` included, nor those of the traits it implements, `Readable`, `Writable`, `Reflow`, `Dispose`, `Identified` and `Metadata`, take a name from its subtles. A subtle may be called `get`, `set`, `id` or `setter`, and `rect.get` is that subtle where `Readable::get(&rect)` reads the host-node. Only a named type's getters share names with methods, as `PosFields` names each by its `pub` subtle: one named like a trait's method is called through its trait's path where both traits are in scope, `PosFields::get(&pos)` beside `Readable::get(&pos)` (4.3).

Handles state how a node is reached, not how long it lives: a node with a body needs no handle to keep running (10.1), and `.scoped()` makes one live by its handles alone (10.2). `get`, `set` and the other trait methods are also inherent on each plain node's handle and on every `node`, so calling them needs no trait import; a sub-graph's are its `node`'s (3.7). `Changes` likewise has an inherent `async fn next`, so a loop over it needs no `StreamExt`. The inherent `try_get` is `#[must_use]` ("a read has no effect; use the value or drop the call") and so is `changes` ("a stream does nothing unless polled"), a `node`'s too; so are `accessor()` and `setter()`, since a view dropped at once anchors and lets go of its node for nothing, and a sub-graph's carry the same attributes (3.7). The traits are sealed: only lithia's types implement them, which keeps the capability table below closed.

Generic code reaches a node's identity through `Identified` and its state, error and site through `Metadata`, `fn failed(n: &impl Metadata) -> bool`. Every handle, view, reader and sub-graph is `Identified`, a `Setter` and an `Unsettable` too, and whatever is `Readable` implements `Metadata`, a reader included, whose metadata is that of the node it reads. Their methods are the `node`'s (above): a sub-graph's are its host-node's. Imported, as the prelude imports them, they reach a sub-graph's host-node from the sub-graph itself, `rect.id()` and `rect.site()`, though it keeps no such method of its own; a subtle's field of the same name is still the field. `DisposedError` displays as "the node was disposed".

Handles have no `==`; `id()` tells whether two reach one node. Every handle and view has it, inherent or through its `node`, the same through each (5.1); an `Unsettable`'s is the node it stands for, though it holds no handle of it. `NodeId` is `Copy`, `Eq`, `Ord` and `Hash`, so ids are map keys, and displays as its number. A view converts from the handle that grants it, by value or by reference, as its `accessor()` or `setter()` makes it: `Accessor<K>` from a `SourceHandle<K>` or a `DerivedHandle<K>`, and `Setter<K>` from a `SourceHandle<K>`, so `let reader: Accessor<u32> = (&count).into();`; a named type's views convert from a reference to it, `PosAccessor::from(&pos)` and `PosSetter::from(&pos)`, and an unnamed sub-graph's read-only view from a reference to it, `let view: SubGraph<_, _> = (&rect).into();`, whose set-only view, a type rustc cannot tell apart from it, has no such conversion. No conversion runs the other way (No upgrades, below).

A handle's `Debug` names its node, by its id and site, and for a handle that reads its creator and state too, never by its value; a `NodeOf`'s is its handle's. `Display` prints the value: `SourceHandle`, `DerivedHandle`, `Accessor` and a sub-graph whose host-node's handle reads (3.7) implement it when `K` does, reading once as `try_get` does and handing the formatter on, so `println!("{count}")` prints the count and `{count:>4}` pads it. A ghost under `disposed: FAIL` prints `DisposedError`'s message instead, since formatting must not panic (10.5); under `MASK` and `PEND` it prints the last value.

**Writing.** `set` replaces a node's value now, and `load` replaces it once a future gives the next one: `user.load(fetch_user(7))` is `user.set(fetch_user(7).await)` in a task of its own, which nobody waits for. Whatever has `set` has `load`, an output of a source node too, and whatever can be awaited can be loaded (3.6). Until the value lands the node keeps the one it has and is `Pending`, which shows once the future's first poll has ended (7.6), so one that is there at once shows no `Pending`. The value lands as a `set` would. Whatever writes the node first drops the load, a later `load` too, and so does the node's disposal; a panic in the future fails the node (9.1). A load keeps no node alive. `load` needs a tokio runtime, and panics without one.

**Capabilities**

| Handle | `get`, `try_get`, `node.state()`, `node.error()` | `set`, `load` and their `try_` forms | `update`, `modify` and their `try_` forms | Usable as a dependency | `reflow` | `dispose` |
| --- | --- | --- | --- | --- | --- | --- |
| `SourceHandle<K>` | yes | yes | yes | yes | yes | yes |
| `DerivedHandle<K>` | yes | no | no | yes | yes | yes |
| `Accessor<K>` | yes | no | no | yes | no | no |
| `Setter<K>` | no | yes | no | no | yes | no |
| `StateReader`, `ErrorReader` | yes, of the node's state or error | no | no | yes | no | no |
| `SubGraph<N, F>` | as `N`, through its `node` | as `N` | as `N` | as `N` | as `N` | as `N` |
| `Pos`, `PosAccessor`, `PosSetter` | as the handle each holds its host-node by | as that handle | as that handle | as that handle | as that handle | as that handle |
| `Unsettable<K>` | no | no | no | no | no | no |

- A reader reads the node's stabilized state or error, not its value, and has no `node`: it is a `Readable`, so it is a dependency and a `Metadata`, and it keeps no node alive by being read (3.4).
- A sub-graph holds its host-node's handle `N` in its `node`, and a named type's `Pos` holds it by the node's own handle, `PosAccessor` by an `Accessor` and `PosSetter` by a `Setter`, or by an `Unsettable` where the host-node is derived: each has the row of the handle it holds, as its `node` has (3.7, 4.3). An `Unsettable` stands for a node that cannot be set and has only `id()`.
- `Setter` has no `update` or `modify`. Their closures see the old value, so a holder could read it, and the view would not be write-only.
- `Setter` has no `Display`. Printing the value is reading it.
- `Setter` cannot be a dependency. Being notified on every change is itself a way of reading the value.
- `Setter` can `reflow`. It reveals nothing and acts like a write.
- Only nodes can `dispose`. Disposal is destructive, so a view must not be able to free the node it was handed.
- Views are full references. A view keeps its node alive like any other handle, and is cheap to clone. An `Accessor` to a plain source node anchors nothing, since only a writer can change that node (10.1).
- No upgrades. A view cannot be turned back into a node or into the other view.
- Enforced by the compiler. Passing a `Setter` as a dependency, e.g. `node!(|writer| …)`, fails to compile with a message naming `Readable` (4.6).

### 3.4 State and error

```rust
/// A node's state, as its readers and children see it; its failure is its `node.error()`.
/// `if parent.node.state().get() == State::Failed { eprintln!("{:?}", parent.node.error().get()); }`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum State { Ready, Pending, Failed, Ghost }

/// A node's state, from its `node.state()`: read by `get`, a dependency that reruns its child only when the state
/// changes, and a stream of its states. `node!(|count.node.state() as state| *state.get() == State::Ready)`
pub struct StateReader { … }

/// A node's error, its latest failure until its next success, from its `node.error()`: read, depended on and
/// streamed as a `StateReader` is. `node!(|user.node.error() as error| error.get().is_some())`
pub struct ErrorReader { … }

impl StateReader {   // and `ErrorReader` alike, of `Option<Arc<Failure>>`
    /// The stabilized one, current once the node's children are released; an output has its own (3.7).
    pub fn get(&self) -> Ref<State>;
    /// The identity of the node it reads, as its handle's `id()` gives it (5.1).
    pub fn id(&self) -> NodeId;
    /// The next one: the current one first, then each change; `None` once the node is disposed.
    pub async fn next(&mut self) -> Option<Ref<State>>;
}
impl Readable for StateReader { type Value = State; … }          // and `ErrorReader`, of `Option<Arc<Failure>>`
impl Stream for StateReader { type Item = Ref<State>; }          // and `FusedStream`, `Clone`, `Debug`

/// Why a node failed: its own panic, or its parents' failures under `resilience`; displays as `message (site)`.
/// An `Error` whose source is its first cause.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Failure { pub message: String, pub site: Site, pub causes: Vec<Arc<Failure>> }

/// Where a node was created, recorded at compile time; displays as `file:line:column in function`.
/// `eprintln!("{}:{} in {}", site.file, site.line, site.function());`
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct Site {
    pub file: &'static str, pub line: u32, pub column: u32, pub module: &'static str,
    pub tokens: &'static str, pub name: &'static str, pub path: &'static str, …
}

impl Site {
    /// Path of the function the `node!` call stands in, resolved on first call.
    pub fn function(&self) -> &'static str;
    /// Whether the node path is the fallback's, `app::shop@L3C9`, given where the call's site could not be read
    /// from its file, which holds only while nothing above the call moves (4.3).
    pub fn is_positional(&self) -> bool;
}
```

A node's state and its error are apart. The state says where the node stands, by its phase (5.3): `Ready`, `Pending`, `Failed` or, once disposed, what its `disposed` option names (10.5). The error is the node's latest failure, `Option<Arc<Failure>>`. A failure sets it, and the node's next success clears it, whether or not the value then changes. A success is an item of a run, a run that ends without one, as a run that filters may, a write to a source node's own value (6.1), or a restore after its parents recover (9.2). An async source block that a write or a keyed refresh stopped did not end: it was replaced, and its stop is no success (7.3 item 4, 8). So a node rerunning after a failure is `Pending` with its error still set, once the rerun's `Pending` is stabilized (7.6), until it succeeds or fails anew; while `Failed`, a node holds its error, and while `Ready`, none.

`node.state()` and `node.error()` (3.3) each return a reader: a handle of the node's state or error, as an `Accessor` is of its value. A reader reads and anchors as an `Accessor` does (10.1), without being a node, once it is kept: polled, cloned, or moved into a `move` body. One that is only read counts nothing, so `count.node.state().get()` takes no count and gives none back; and one taken while a body's captures are recorded is a capture from the start (4.2). Cloning a reader keeps both, it and the clone. The clone a body captures is a capture like any other: it alone keeps the node, for as long as the body's node holds it (10.1), and the reader it was cloned from counts no more than before. A reader that is only ever read and outlives every other handle of its node does not keep the node running; kept or captured later, it brings the run the node declined meanwhile (7.2, Creator order).

`get()` returns the stabilized one, the one the node last released to its children, in a `Ref`, as a read of a value does (3.3): `*state.get() == State::Ready` or `state.get() == State::Ready`, and `error.get().is_some()`. That is the current one once the node has released its children, by a write's delivery (which in a batch comes at its end), a run's release or end, or its disposal. This is flicker suppression: it is never one the node passes through between releases, such as a synchronous rerun's `Pending`, so a body that read one is rerun whenever what it read changes. A child's resilience reads its parents' state and error the same way (9.2). A value is read as it is written (6.1), so a write's change of state or error shows only once delivered, while its value shows at once; the two rules differ, which is tolerated for now (14).

A reader is a dependency (4.1), written as in Rust, `node!(|count.node.state()| …)` and `|count.node.error() as error|`, or given by a name bound to it. Its child reruns only when what it reads changes, the state's when the state does and the error's when the error does, as each is stabilized (7.6); a reader of the node's value reruns for neither. A reader is also a capture, which a body reads as a captured handle (4.2), and a stream of what it reads: current first, then each change, never a repeat, as `changes()` is (3.6). Its stream ends once the node is disposed, after the ghost's state. An output has a state and an error of its own, as every node has (3.7).

`State` is `Copy`, `Eq` and `Hash`, and non-exhaustive: a match needs a wildcard arm, so a later version can add a state, such as one for children waiting on pending parents (16), without breaking it. A reader's `Debug` names its node and what it reads; `Clone` gives a reader whose stream starts anew.

`Site::function()` resolves the enclosing function's path when first called, and `Site`'s `Debug` output shows that path rather than a pointer (4.3). Two sites are equal, and hash alike, where their calls are: by `file`, `line`, `column`, `name` and `path`, not by the function, which a site holds as a pointer one build may hold copies of, so a site is a map key, as in `HashMap<Site, u32>` counting failures by where their nodes were created.

### 3.5 Free functions

```rust
/// Delivers the pending batch, then waits until every run in the caller's scope has ended or suspended.
/// `lithia::flush().await;` never waits for async results; tests use `lithia::testing::settled`.
pub async fn flush();

/// Raises the node's version and reruns it after any run in flight; its children rerun even on an equal value.
/// `lithia::reflow(&doubled);` from the node's own body, or of an output, reruns only the children.
pub fn reflow<N: Reflow>(node: &N);

/// Like `reflow`, but returns `Err(DisposedError)` instead of panicking on a ghost.
/// `assert_eq!(lithia::try_reflow(&disposed), Err(lithia::DisposedError));`
pub fn try_reflow<N: Reflow>(node: &N) -> Result<(), DisposedError>;

/// Stops the node, or the output, and its current run, regardless of handles; its children keep their values, and rerun
/// only for a change made before. ⚠ Use-after-free hazard: remaining handles become ghosts. `lithia::dispose(&cache);`
pub fn dispose<N: Dispose>(node: &N);

/// Runs `f` once the current batch's propagation window has settled (7.1).
/// `lithia::defer(move || done.set(true));`
pub fn defer(f: impl FnOnce() + Send + 'static);

/// Comparator for the `equals` option, using `PartialEq`.
/// `let n: SourceHandle<i32> = node!(0, { equals: lithia::eq });`
pub fn eq<K: PartialEq>(old: &K, new: &K) -> bool;

/// Spawns a task that roots its own scope and whose polls form batches; it starts with an empty writer set.
/// `let total: u64 = lithia::spawn(async move { count.set(1); sum().await }).await?;`
pub fn spawn<F>(fut: F) -> JoinHandle<F::Output> where F: Future + Send + 'static, F::Output: Send + 'static;

/// Runs blocking work on the runtime's blocking pool in the caller's scope; from a body, its writes count as the run's.
/// `lithia::spawn_blocking(move || count.set(heavy())).await?;`
pub fn spawn_blocking<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> JoinHandle<R>;

/// A task `lithia::spawn` or `lithia::spawn_blocking` started; awaiting it gives the task's output.
/// Dropping it lets the task run on.
/// `let total: u64 = lithia::spawn_blocking(move || sum(&rows)).await?;`
pub struct JoinHandle<T> { … }
impl<T> JoinHandle<T> {
    /// Cancels the task at its next await; blocking work that has started runs to its end.
    pub fn abort(&self);
    /// True once the task has ended: finished, panicked or cancelled.
    pub fn is_finished(&self) -> bool;
}
impl<T> Future for JoinHandle<T> { type Output = Result<T, JoinError>; }

/// Why a task gave no output: it panicked, or it was cancelled by `abort` or by its runtime shutting down.
pub struct JoinError { … }
impl JoinError {
    pub fn is_cancelled(&self) -> bool;
    pub fn is_panic(&self) -> bool;
    /// The task's panic payload, for `std::panic::resume_unwind`, or the error back if it was cancelled.
    pub fn try_into_panic(self) -> Result<Box<dyn Any + Send + 'static>, JoinError>;
}

/// Runs `future` in place as a lithia task, in a scope of its own whose polls form batches, as `#[lithia::main]`
/// runs its body; for code already inside a runtime. `lithia::task::scope(async { count.set(1); }).await;`
pub fn task::scope<F: Future>(future: F) -> Task<F>;

/// A future run as a lithia task, rooting a scope of its own: each poll is a batch (6.2).
pub struct Task<F> { … }
impl<F: Future> Future for Task<F> { type Output = F::Output; }   // and `Unpin`, `Debug`

/// What tests wait on and count, with lithia's `test-util` feature; unstable, and exempt from stability guarantees.
pub mod testing {
    /// Delivers the pending batch, then waits until no write is on its way to the node's subtree and every run started in it has ended.
    /// Unstable: may change in any release. `lithia::testing::settled(&user).await;`
    pub async fn settled<N: Readable>(node: &N);
    /// Number of live nodes created in the caller's scope, once pending payload drops have run.
    /// Exact once the scope has settled. `assert_eq!(lithia::testing::live_nodes().await, before);`
    pub async fn live_nodes() -> usize;
}
```

`#[lithia::main]` and `#[lithia::test]` are optional, and wrap `#[tokio::main]` and `#[tokio::test]`: each takes the attribute that starts the runtime as its argument and runs the function's body as a lithia task under it, so the entry task forms batches and `flush()` is scoped to it. Without them everything works, but the entry task's writes are batched one by one (6.2). Code already running in a runtime gets the same with `lithia::task::scope(future)`, which runs the future in place as a lithia task, rooting a scope of its own (11.3), and gives its output when awaited; `lithia::spawn` runs one as a task of its own and gives its output through its `JoinHandle`.

`lithia::testing` exists only with lithia's `test-util` feature, which also turns on tokio's. The trace of what runs created and wrote that `settled` follows, the count of the run tasks holding a node that it waits for, the live-node counts `live_nodes` reads and the count of payload drops not yet run exist only with it too, so a build without the feature pays for none of them on any node.

Both require an `async fn`. The attribute given goes on the function as written, arguments and all, and only the body is wrapped: `#[lithia::test(tokio::test(flavor = "current_thread", start_paused = true))]` is `#[tokio::test(flavor = "current_thread", start_paused = true)]` around a lithia task. So every argument tokio has or adds, such as `name`, `crate` or `unhandled_panic`, works unchanged and tokio checks it, and the defaults of the attribute given hold: `tokio::main`'s runtime is multi-threaded, `tokio::test`'s current-thread. Any path to the attribute works, such as a re-export, `#[lithia::main(my::rt::main)]`; it must name an attribute that starts a tokio runtime and blocks on the function's body. Bare, `#[lithia::main]` is `#[lithia::main(tokio::main)]` and `#[lithia::test]` is `#[lithia::test(tokio::test(flavor = "multi_thread"))]`, since lithia is a thread-safe engine whose tests run threaded unless they say otherwise. Bare, both reach tokio through lithia's own dependency, so a crate need not depend on tokio to use them. A crate that names tokio's attribute depends on tokio, and lithia's dependency turns on the features both attributes need. `start_paused = true` needs tokio's `test-util` feature, which lithia's `test-util` feature turns on; where it is off, the error names lithia's feature.

Arguments written as lithia's own, `#[lithia::test(flavor = "current_thread")]`, are a compile error that spells them inside tokio's attribute, `#[lithia::test(tokio::test(flavor = "current_thread"))]`. tokio's attribute written beside lithia's, above or below it, is a compile error that says to pass it inside. Every error is reported, and the function is emitted beside them, under tokio's attribute where only the arguments are wrong, so it still exists for the rest of the crate. A test may return what a `#[test]` may, such as `Result<(), E>`. `#[lithia::test]` fails a test that runs longer than `LITHIA_TEST_TIMEOUT_MS` milliseconds of real time, whatever its runtime's clock does, panicking with the test's name; unset or 0 means no limit, and the workspace sets 20 000 in .cargo/config.toml.

`flush()` never waits for async results, but a loop that never settles, like Case S, keeps it waiting; a test that needs an async result uses `lithia::testing::settled`, ideally inside `tokio::time::timeout`.

`JoinHandle` and `JoinError` are lithia's own, so no tokio type is part of the API and the runtime under lithia can change without breaking it. `JoinError` displays as "the task was cancelled" or "the task panicked" and implements `Error`.

### 3.6 Bodies, items and changes()

Any node body of any chroma may or may not emit to any amount of outputs any amount of times. Every body is an async iterator: a run is a stream of items, and every node a stream of its own, whose latest item is its value. A run that emits nothing is no failure but a filter, which decides whether a change goes any further. Ordinary async code observes a node with `changes()`.

```rust
let page = node!(|url| (fetch { init: Fetch::Loading }) {
    emit { fetch: Fetch::Loading };                        // seen at once, while the body awaits below
    let body: String = load(*url.get()).await;
    emit { fetch: Fetch::Done(body) };
});
let mut updates: Changes<Fetch> = page.fetch.changes();
while let Some(state) = updates.next().await { render(&state); } // may skip values, never blocks the graph

let admitted: DerivedHandle<u32> = node!(|id| {            // a filter: a run may emit nothing
    if known(*id.get()).await { emit { node: *id.get() } }
});
let level: SourceHandle<u32> = node!(async move {          // a feed: a stream's items are the node's
    while let Some(x) = stream.next().await { emit { node: x } }
});
let quote: DerivedHandle<u32> = node!(|order| {            // both: an estimate, then the value it returns
    emit { node: estimate(*order.get()) };
    offer(*order.get()).await
});
```

**Emits.**

- An emit is a write (6.1). It is there for every read at once, and the reruns it causes wait for a batch boundary, as any write's do (6.2). It is compared by the `equals` of the node it writes (6.4), and it clears that node's failure.
- `emit { a: x, b: y }` evaluates and writes the names in the order they stand. Each is a write of its own, and a reader of both sees them together. What separate emits write may stand apart, if the body waits, panics or is replaced between them. Use one `emit` for what belongs together.
- `node` is the node's own value, in every body. A returned value is short for `emit { node: value }` as the body's last act, so a body may do both: `{ emit { node: 1 }; work().await; 2 }` gives 1, then 2. A body that emits `node` itself and returns `()` writes nothing more at its end. A body that never names `node` writes what it returns, so an effect writes its `()` once each run. A returned value is awaited or kept by its type, as an emitted one is (3.1); where the value is itself an `.await` that gives a future, the return keeps that future, and an emit awaits it too.
- The node's type is the one written, `|x| -> T`, or else that of what the body emits as `node` and returns, all of which must agree (4.6).
- What a run does not write keeps its value: the node's own, and each output's. A run that emits nothing ends like any other, and leaves its node `Ready` with the value it had (Case CS).
- An emit belongs to the body it is written in. A closure, a macro or an async block that the body holds emits for that body, while the run that made it goes on, and a nested `node!` has emits of its own. Called anywhere else, in another body, a later run or a task the body spawned, it panics, and names the body it was written in and the place it ran (Case CU). Written with `move`, such a block owns what it emits, as any other.
- A run that newer input has replaced writes nothing more (7.3). What it wrote before stands.

**Loads.** A node may be given a value that is still to come:

```rust
let profile = node!(|id| (user { init: User::guest() }, visits) {
    emit { user: fetch_user(*id.get()) };                  // `user` awaits it
    emit { visits: count_visits(*id.get()) };              // `visits` awaits this, at the same time
});
let last: SourceHandle<u32> = node!(0);
last.load(count_visits(7));                                // the same from outside
last.set(3);                                               // the latest write: drops the load
```

- The future runs in a task of its own, and the body goes on. The node it is for is `Pending` with the value it has, until the value arrives and is written as any value is. It is `Pending` for its readers once the future's first poll has ended, so one that is there at once shows no `Pending` (7.6).
- The latest write stands, and a load counts from where it was handed over, not from where it lands. Another value or another load for the same node drops it. So does a write of the value the node already has, which is how to cancel one: `last.set(*last.get())` (6.4).
- A load belongs to the node it is for. A load for an output goes on when the body ends, panics or is replaced, by newer input or by a keyed refresh, until that output is written again. A load of the node's own value belongs to the run that gave it: it ends when the body panics, runs again or is refreshed, unless a keyed refresh gives that load again (4.7).
- So a load that never ends holds up its own node and no other. How long a future may take is up to its author.
- A future that panics fails the node that awaits it, and no other (9.1). One that ends as its runtime shuts down does too, with "runtime shut down".
- A load's own code may emit, with `async move`: `emit { user: async move { let u = fetch_user(id).await; emit { visits: u.visits }; u } }`. What it emits lands while the load is still awaited and no newer run of the body has begun, or that run gave the same load again.
- A placeholder for the same output, `emit { user: User::guest() }; emit { user: fetch_user(id) }`, is written in every run. While input changes faster than the fetch, readers see only the guest. Leave it out to keep the last user on show.

Prefer `emit { user: fetch_user(id) }` to awaiting in the body. lithia then knows what `user` awaits, shows it as `Pending`, and lets the rest of the body go on. Awaiting in the body is no error: it is the node itself that waits then, and its outputs keep what they have.

**Streams.**

- A `Stream` becomes a node by a loop in an `async move` block, as `level` above. The block's own emits never stop it. A write to the node's own value from outside does (8; Case CT).
- `changes()` behaves like `tokio::sync::watch`: a slow consumer sees the latest value, not every value. A source node's reflow sends nothing to it, since the value did not change (8).
- `Changes` is a `FusedStream` (futures-core): once it has returned `None` it says it has ended, so `futures::select!` polls it without `fuse()`.

### 3.7 Outputs and fields

An output is a node, and so is a field. Whoever holds one reads it, depends on it, writes it if it is a source node, disposes of it and streams it as any other, and need not know where it was made. This section says how they are declared, and what the node they are declared in has to do with them.

```rust
// A derived node with two outputs and a value of its own.
let derived = node!(|input| (out_a, out_b) {
    emit { out_a: input.get() + 5, out_b: input.get() + 3 };
    "hi"
});
let a: &DerivedHandle<i32> = &derived.out_a;               // `derived.node.get()` reads "hi"

// A source node whose block runs when it is created. Its outputs are source nodes.
let source = node!((low, high { init: 9 }) {
    emit { low: 3 };
    if early { emit { high: 4 } }
});
source.low.set(5);

// The store form: each field any form of node, and free to name the fields before it.
let rect = node!(w: 2, h: 3, area: |w, h| w.get() * h.get(), label: fetch_label() { init: String::new() });
rect.w.set(4);

// An output or a field as a dependency, renamed for the body.
let twice: DerivedHandle<i32> = node!(|rect.area as area| area.get() * 2);
```

The node whose body feeds an output, or whose list holds a field, is its *host-node*, and they are its *sub-nodes*. A host-node is not a parent. A parent's change always reruns its child, while a host-node's body need not write an output when it runs. The host-node writes an output through its body, and helps to keep it alive (10.1). Its failure is its own.

An output has a `resilience` of its own, `COMPLETE` unless it says otherwise. That alone decides whether a failure of its host-node reaches it, and the host-node's own options never do. Under `NONE` or `PARTIAL` it fails with its host-node, as a child does with a parent, and stays failed as long as its host-node is, whatever is written to it. So with `node!((a, b { resilience: NONE }) { … })`, a panic of the body leaves `a` as it is and fails `b`; after `b.set(2)`, `b` reads 2 and is still `Failed`. A field fails with no host-node: its `resilience` is about its own parents, as any derived node's is (9.2).

**Outputs.**

- `|p…| (o₁, …, oₘ) { … }` declares a derived node with outputs, each held by a `DerivedHandle`. `(o₁, …, oₘ) { … }` declares a source node with outputs, each held by a `SourceHandle`; its block runs once, as the node is made, and a synchronous one has run before `node!` returns. Either body may be async.
- One output needs no parentheses in a derived node: `|x| out { … }`. Without a block, `|x| out` and `|x| (a, b)` return `out` and a tuple. An empty list, `|x| () { … }`, declares nothing, as if it were left out.
- An output may have a visibility, a type and options, in that order: `pub high: u32 { init: 9, no_equals }`. Without a type, it is inferred from its emits, its `init` or its `equals`; where none says it, the output is refused (4.6).
- The node's own type follows its parameters, `|x| -> T (o₁, …) { … }`. Without a value of its own it is a `DerivedHandle<()>` or a `SourceHandle<()>`.

An output takes these options, each its own and none taken over from its host-node:

| Option | For an output |
| --- | --- |
| `init` | its value until it is first written, or its type's default (4.4) |
| `equals`, `no_equals` | as for any node (6.4); its first emit is compared with that first value |
| `disposed` | what is seen once the output itself is disposed of (10.5) |
| `resilience` | whether its host-node's failure reaches it (above) |

**Fields.**

- `node!(name₁: form₁, …, nameₘ: formₘ)`, the store form, is a convenient way to declare nodes: a field for each name, and a source node of `()` as their host-node. A field is the node that `node!(form)` would make: from a value, a function, a future, a block, a closure, `outputs` and a body, or a node that is there already, which it holds as it is. No nested `node!` is needed: `split: |n| (low, high) { … }`.
- Everything in the store form is evaluated and made in the order it is written. A field may name the fields before it, as a later `let` sees an earlier one, and a name that is no field yet is the one outside. So in `node!(limit: 10, half: |limit| limit.get() / 2)` the closure depends on the field, and fields cannot form a cycle.
- A field may have a visibility, a type and options: `pub size: u32 = 20 { no_equals }`. The type is the one its node holds. A value whose own type is open takes it, `tags: Vec<u8> = vec![]`, and so does a closure's body, `v: Vec<u32> = |n| n.get().iter().copied().collect()`. A future gives it once awaited.
- `name: a = b` is typed and `name: a == b` is not: the type is read where one parses and a single `=` follows.
- Options right after a field's value are the field's. Those after the last comma are the host-node's (3.2). A field takes the options its form takes alone in `node!`, and `key`: a plain value takes no `resilience` and no `init`.

**Visibility.** `pub`, `pub(crate)`, `pub(super)` or `pub(in path)` before the name of an output or a field goes on the field of the struct that `node!` defines. Without one it is private, as a struct's field is: it can be used where the call stands, and, once the sub-graph is named (4.3), in that module and below it.

**The sub-graph.** A `node!` with outputs or fields returns a `lithia::SubGraph<N, F>`: its own handle `N`, which the reserved field `node` holds, and `F`, a struct the macro defines at the call site, with one field for each sub-node, holding its handle.

A sub-graph keeps its own names for its subtles, so everything about the node itself lives on `node` (3.3): `derived.node.get()`, `rect.node.state()`, `rect.node.id()`, `rect.node.handle()`. The sub-graph has only what concerns all its nodes: `accessor()`, `setter()`, and `into_parts()`, which takes its handle and its sub-nodes apart.

`accessor()` and `setter()` give views of the whole sub-graph, the same nodes with other handles. `accessor()` holds each node by its `Accessor`, `node` and nested sub-graphs included. `setter()` holds each source node by its `Setter` and every other by an `Unsettable<K>`, which keeps the field and says it cannot be set. So `let view = rect.accessor();` hands out `rect` read-only, and `rect.setter().w.set(4)` writes `rect.w`.

A sub-graph is a dependency, a capture and a `Readable` as its host-node is, and `Writable`, `Reflow` and `Dispose` where its host-node's handle is. Those traits' methods are called with the trait in scope, `Readable::get(&rect)`. It displays as its host-node does. Its `Debug` shows its name and each node's id, never a value: `MakeRect { node: NodeId(3), w: NodeId(4), h: NodeId(5) }`. Its struct implements `lithia::SubGraphType`, which gives the sub-graph's name, node path and subtles' names (4.3). A function takes the nodes it needs, the sub-graph as a generic or `impl` type, or its named type.

**Rules**

1. An output is a node to whoever uses it, with its own value, state, error, `id()`, site and handle, and its own readers. `lithia::dispose`, `lithia::reflow` and `scope()` on an output concern that output alone, and on `derived.node` the host-node alone.
2. An emit is a write to each node it names, in order, made when it is reached (3.6). The names of one `emit` reach a reader together. A run that read some of an output's writes before the body had gone on is run again, so a reader's last run has seen them all (8).
3. An output that a run does not emit keeps its value, and its readers do not run. Nor do they where the emitted value is equal, by the output's `equals` (6.4). A derived output is thus a memo. An `emit` inside an `update`, `modify` or `equals` closure panics, as any write there does (6.1).
4. A write to a source output from outside and an emit of the block are the same write. Neither stops the block, and the later one stands (Case CB). A block that runs at once has run before `node!` returns, so a write after that replaces what it emitted.
5. What the body's run does is the host-node's: its wait, its panic, its end. It reaches an output only by what the body emits, and by that output's `resilience`:

   | What happens | The output |
   | --- | --- |
   | nothing was written to it yet | is `Pending` until something writes it, though the body has ended, panicked or been disposed of, unless its `resilience` fails it |
   | the body awaits | stays as it is: `Ready`, if it awaits nothing itself |
   | the body runs and does not emit it | keeps its value, and its readers do not run |
   | the body panics, or a parent fails the host-node | stays as it is; under a `NONE` or `PARTIAL` of its own it is `Failed`, as long as its host-node is |
   | it fails so while it awaits a load | still gets the value, which can be read, and stays `Failed` as long as its host-node is |
   | its own load panics | is `Failed` until its next write; its host-node and its siblings do not notice |
   | it is written, by an emit or from outside | takes the value and is `Ready`; the write clears its own failure, and no other node's. One its host-node has failed stays `Failed` as long as that is, with the new value to read |
   | the host-node's own value is written from outside | keeps its value, and still gets what it awaits; the block stops, and writes it no more (8; Case CT) |
   | the host-node is disposed of | stays, with its value, and still gets what it awaits; the body writes it no more; under the host-node's `disposed: FAIL`, one with `NONE` or `PARTIAL` fails for good, with "host disposed" (10.4) |

   Where the macro sees that a synchronous block always emits an output, or its own `node`, the value is there as the node is made. An output of a source node then needs neither `init` nor a default, and refuses an `init`, which nothing could show (4.6). The macro sees it where the `emit` is a statement of the block itself, its value is no future, and no `return`, `?`, `break`, `continue` or macro that could hold one stands before it; the standard library's and `tracing`'s macros that never leave do not count (Case CG). An output of a derived node starts with its `init` or its type's default in any case, until the first run.
6. A node may have any number of outputs. A reader of one runs for its changes alone (Case CH).
7. `|b.c|` depends on `c` alone: the body reruns when `c` changes, not when `b`'s own value does. `|b|` depends on `b`'s own value alone. The body reads the first as `b.c.get()`. `|b.c as color|` brings `color` into the body in place of `b.c`, as an import's `as` does in a JavaScript module (Case CD), and `|b as rest|` brings `rest` in place of `b`. `|b.c.node.state()|` depends on the state of `c`, and `|b.c.node.error()|` on its error (3.4).

## 4. Macro expansion

`node!` resolves everything it can at compile time: the dependency list, the captures, the site and the initial value. The runtime only receives a ready-made registration.

### 4.1 Dependencies

- Each parameter must implement `Readable` and contributes its node id to the subscription list. Mixed value types need no tuple trait. A `Setter` does not read, so it fails to compile here.
- An annotated parameter becomes a type check: `let _: &SourceHandle<i32> = &count;`.
- A path, `|b.c|` or `|a.b.c|`, subscribes to the sub-node it names. Without `as` the body reads it as written, `b.c.get()`, and `b` still means the sub-graph; with it, `|b.c as x|`, the body has `x`. A plain name is renamed alike, `|count as n|`. A struct's field that is no output or field of a `node!` is bound to a local first.
- A node's state or error, `|count.node.state()|` or `|b.c.node.error()|` (3.4), subscribes to that alone (7.6). It is read as written too, `count.node.state().get()`, or by the name `as` gives it. A handle's `node` itself, and any other method of it, is no dependency (4.6).
- Naming one node twice, through two handles, gives one dependency; repeating a name is a compile error.
- A parameter the body never mentions is still a dependency, but it is not captured: only the handles the body uses are cloned into it.

### 4.2 Automatic capture

A body, or an async source block, captures a clone of everything it references. The clones are internal handles (10.1), recorded with whether the body may write them.

- The macro walks the body with a scope-aware `syn` visitor and collects free identifiers: lowercase, in expression position, not bound inside the body by a `let`, a pattern, a closure parameter or an item, a `use` included. A name is lowercase when its first character after any leading underscores is a lowercase letter or a digit, so `_LIMIT` is a constant and `_count` a variable. A macro call that stands as a statement binds for the statements after it, as `tokio::pin!` does; anywhere else, a `let` in its arguments binds inside them alone. Arguments that start with a `let` are read as statements, unless that `let` can be none, its pattern one no `bool` matches and its value an `a && b`, as in `m!(let Some(x) = v && x > 1; x)`: it opens a let-chain, whose bindings the rest of the chain and of the arguments see. It is read so among expressions between commas, and before a `;` and one expression; before more statements, or a second `;`, the arguments are read as statements still, and a name the chain binds is captured from outside. Each is cloned once, inside the expansion, before a `move` closure, so the outer handles stay usable; a capture of a capture, as in a nested `node!` inside an async body, clones the value, not the reference.
- Left alone: uppercase names (constants, statics, types, variants), path segments, method and field names, macro names, and identifiers in call position, such as `max` in `max(a, b)`: functions never need capturing, and a local closure called that way is moved instead, which fails loudly if it is used afterwards. `self` is captured as `__self`, and each use of it in the body is renamed, `{self}` in a format string included; `self::` paths, and nested items and `use` declarations, which have their own `self`, are left alone. The expansion's own names start with `__lithia` and resolve at the macro's definition (mixed-site hygiene), so a body cannot see them, and an input that names one is an error; a body passed in through a `macro_rules!` macro resolves as it does written out.
- Formatting macros (`print!`, `format!`, `write!`, `panic!`, the `assert!` family, `anyhow!`, `bail!` and their kin) get their format string, and only that, scanned for `{name}`, `{name:…}` and width and precision arguments, and their arguments count as reads; a named argument, `format!("{x}", x = 1)`, is not captured, its right-hand side is. A macro lithia does not know whose arguments are expressions gets its first string literal scanned the same way; one it knows to format nothing (`vec!`, `dbg!`, `concat!`, `stringify!`, `env!`, `include_str!` and their kin) keeps its strings as they are written. Nested `node!` calls are parsed: their parameters and free identifiers are captured by the outer body, and an `emit` inside one belongs to the nested node only. `matches!` and `select!` are parsed with their patterns, which bind for their guards and handlers, and `tracing`'s event and span macros with their fields, whose `%` and `?` values count as reads.
- Inside any other macro, every identifier is a use that may write, and when its arguments parse as neither expressions nor statements, every lowercase name in its tokens that is not a field, method, path segment, label or keyword is taken for one. A wrong guess is then a capture too many, which fails to compile if no such variable exists, rather than a missed write.
- Captured values must be `Clone + Send + Sync`, by the bounds rule below; one that is not `Clone` is a compile error (4.6). The fix is to wrap the part that is not `Clone` in an `Arc` and capture node handles beside it, or to write `move`. Handles inside an `Arc` are not cloned, so they stay outside handles and anchor their nodes for as long as the body lives (10.1, Self-support). lithia never wraps a value in `Arc` on its own.
- A wrong guess is usually caught: a missed identifier is moved, so later outer use fails to compile, and a wrongly captured one is cloned or fails to compile. A clone can still change behaviour unnoticed; a cloned `mpsc::Sender` keeps its channel open. Such values belong outside the body, or inside one written with `move`.
- Every body form sees each capture by reference, a `&T`, rebound at the top of every run; an async body keeps its captures in one `Arc` that each run clones, so the run's future owns what it uses. The same code therefore reads the same in every form: an integer capture needs `*`, as in `Duration::from_millis(*ms)`, and moving a handle out of a body, into `tokio::spawn`, a channel or a struct, takes a `.clone()`, which is an outside handle. A handle seen by reference is itself `Readable`, so it can be a dependency of a node the body creates.

**Bounds follow from what a form does with its captures.** Cloning a capture needs `Clone`. A body that runs more than once shares its captures between runs that may be on different threads, so it needs `Sync`. Every body is spawned on tokio, so it needs `Send + 'static`. `move` drops `Clone`, and a `move` async source block, which runs once and owns what it moved in, needs only `Send + 'static` (11.1).

**Capture mode.** The expansion clones inside a capture session, a thread-local flag under which `Clone` on the four handle types and the two readers (3.4) returns an internal handle and records its node; a reader, which only reads, records no writer edge, as an `Accessor` does. The mode reaches handles wherever `Clone` does: in captured structs, `Vec`s and `Option`s, through `self`, and in generic code such as `fn watch(n: &impl Readable<Value = u32>)`. Cloning an internal handle outside the mode, or calling `.accessor()` or `.setter()` on it, gives an outside handle, so a body that copies a captured handle out into the world makes it count. The runtime adds a writer edge to each node captured through a handle other than an `Accessor`, unless the capture is read-only.

**Read-only captures.** A capture is read-only when it is a handle and the body only reads it.

- It is a handle when it is a dependency, checked through `Readable` so that generic code works too, or when it is a name or field path whose type at the capture site is a concrete handle type.
- The body only reads it when every use is a call of `get`, `try_get`, `changes` or `accessor` on it, a call of `get`, `try_get`, `changes`, `site`, `state`, `error`, `id` or `subtle_names` on its `node`, as `count.node.state()`, the bare name or such a call as an argument of a formatting macro, or a dependency of a nested `node!` whose body only reads it. Any other call on its `node` may write it, as `set`, `update` and `load` do, and `handle()`, which lends the host-node's handle; the `node` itself, used otherwise, is no handle, so its capture may be written through it.
- Every other use counts as a possible write: passing it to a function, any other expression inside a formatting macro, and every use inside a macro other than the formatting macros, `vec!` and `dbg!`. Every node reached through a container, such as `items.get(0)` on a captured `Vec`, a value captured whole or generic code that is not a dependency, counts as possibly written too. This errs on the safe side: a missed write would free watchers that a living writer still feeds.

**Field paths classify; they do not split.** A captured value is still captured whole. A field path is a captured name, or `self`, followed by named fields only, as in `self.theme` or `app.user`. When every use of a name is such a path and every path's value is a handle, each handle is classified by its own uses, and a handle no path reaches gets no edge; a dependency is classified the same way, so `node!(|user.id| user.name.set(*user.id.get()))` may write `name` alone. Any other use of the name, such as `self.notify(…)`, `&pair`, a field that is not a handle or passing it whole, makes every handle inside it a possible write. To stay precise, bind the fields the body needs before the `node!`: `let (total, theme, tx) = (&self.total, &self.theme, &self.tx);` and then `notify(&tx, …)` in the body (Case AY).

**`move`** means one thing in every form, `node!(move |a| …)`, `node!(async move |a| …)` and `node!(async move { … })`: the outer values a body names are moved into it instead of cloned. It opts out of cloning, not out of the analysis:

- A body that runs more than once still sees what it moved by reference. An async source block runs once, so a `move` block owns what it moved in and can consume it: send a `oneshot::Sender`, own a stream that is neither `Clone` nor `Sync`.
- Each moved handle of a concrete handle type, or dependency, is flagged internal and classified as above; the value is then moved as written, so a binding keeps the `mut` it may need. The handle keeps its count until the creation has registered the node's edges, so the node cannot fall between the two.
- Each handle flagged this way is leased to the expansion. When an async source block ends, by completing, by being dropped, or by its node being written, disposed, freed or refreshed, it ends its lease: every leased handle still alive counts as an outside handle from then on, before the support that changes with it (10.1). A handle a block moves out, into a channel, a task or its result, therefore anchors its node once the block has ended (Case BP).
- Classification works by name and by concrete type, so a handle inside a moved container, a handle reached only through a reference, or a non-dependency of generic type stays an outside handle: the node can hold itself through it (10.1, Self-support).

**The type of an async body's value** is inferred from its tail. A body that ends in a `loop` it can never leave has the type `()`, so `node!(async |cfg| loop { … })` gives a `DerivedHandle<()>`. The loop is left by a `return`, a `?` or a `break` out of it, in it or before it, outside the closures, async blocks and items it holds, and these are looked for inside macros as an emit's way out is (3.7 rule 5): a `select!`'s arms are read as the loop's code, so `node!(async |cfg| loop { tokio::select! { v = rx.recv() => break v.unwrap_or(0u32), _ = tick.tick() => {} } })` gives a `DerivedHandle<u32>`, and a macro other than those that never leave is taken to leave it.

### 4.3 Site

`Site` is defined in 3.4.

- `file!()`, `line!()` and `column!()` emitted by the proc macro report the user's `node!` call, since they resolve to the outermost macro invocation.
- `function` comes from the type name of a marker function declared inside the expansion, resolved when `function` is called; inside closures the path contains `{{closure}}`.
- `tokens` is the start of the macro input, stringified at compile time and cut at 80 characters; it is empty in builds without debug assertions, so a release binary holds no body source. `Site` is `#[non_exhaustive]`: only `node!` builds one.
- `name` and `path` are the call's name and node path by the naming below: every call has them, a leaf's as a sub-graph's, and a sub-graph's are its struct's `NAME` and `PATH` (Sub-graph types), a named one's its type's. They hold when code moves, as `file`, `line` and `column` do not. A field's node is made by a `node!` its outer one writes, at no call of the file, which gives it its outer's name with its field's in PascalCase and its outer's node path with `.` and its field's: `MakeRectW` and `app::shop::make@rect.w` for the `w` of `let rect` in `fn make` of `app::shop`, `PosX` and `app::shop::make@pos.x` in a named `Pos`. A field written as a `node!`, `x: node!(5u32)`, is read as the field's form, so its node is named so too, and the call takes no ordinal of its item (below); a field's nested sub-graph is named as its struct is (below). An output has a site of its own, named as a field's is, `MainPageOut` and `app::main@page.out` for the `out` of `let page` in `fn main`; its `file`, `line` and `column` are its call's.
- `Site` implements `Debug` by hand, so the function path is printed rather than a function pointer, and `Display` as `file:line:column in function`.

**Sub-graph types.** The struct a `node!` with outputs or fields declares (3.7) implements `lithia::SubGraphType`, beside it in the call's block. Its constants:

- `NAME`, the stable name below.
- `PATH`, the node path below, `app::shop::make@pos`.
- `SUBTLE_NAMES`, the names of its subtles, the sub-nodes, in the order they are declared, without `r#`; a named type's values, `PosDto`, name only the `pub` ones they hold (Named types).

A sub-graph's `node` answers them without its type being named (3.3): its host-node's site holds `NAME` and `PATH`, `rect.node.site().name` and `rect.node.site().path`, beside where the call is written, its `file`, `line` and `column`, which move with the code, and `rect.node.subtle_names()` gives `SUBTLE_NAMES`; so do its views' `node`s, a `setter()` view's, which reads nothing, `subtle_names()` alone. Only the site says where the call is written: no constant repeats it. `SubGraph<N, F>` implements `SubGraphType` by `F`'s constants, so `fn node_path<G: SubGraphType>(_: &G) -> &'static str { G::PATH }` takes an unnamed sub-graph, its views and a named type (below) alike: `node_path(&rect)` and `node_path(&pos)`. A node with no outputs or fields is a leaf, and has none.

*The name and the node path.* Both are read from where the call stands in its file, so that they stay the same when code moves and when lines are inserted above it:

- The name is the enclosing item's path in PascalCase, then the binding: `let todos = node!(…)` in `fn make_store` is `MakeStoreTodos`. Inline modules belong to the module path, not to the item.
- The node path is lithia's variant of a URL, for nodes: the Rust path of the code, `module_path!()` then the enclosing item's path in Rust's own syntax, then `@` and the site, then `.` and a field for each field's node or nested sub-graph below it. `let todos = node!(…)` in `fn make_store` of `app::store` is `app::store::make_store@todos`, and a field `w` of its `size` is `app::store::make_store@todos.size.w`. `@` stands once in a path, `::` only before it and `.` only after it, so the code's path, the site and a field never run into each other. The grammar, with run-time forms reserved:

  ```text
  path   = module ("::" item)* "@" site ("." field | "[" key "]")*
  site   = binding ("-" ordinal)? | ordinal | "return" | "L" line "C" column
  ```

  `[key]` is reserved for paths a crate built on lithia forms at run time, as linbo's of a keyed node, `app::shop::make@todo[42].done`; no path lithia gives carries one.
- The items are `fn`s, nested ones a path of `fn`s, `outer::inner`, and `const`s and `static`s. A method takes its impl's self type first, `Shop::cart`, and a trait's impl writes its self type as the trait's, `<Shop as From<u32>>::from`, a self type with generic arguments or of another kind `<Wrap<T>>::get`, and a trait's own method its trait, `Store::make`; the types are written as the code writes them, generic arguments and all, so two impls part where Rust keeps them apart. The name spells the same items in PascalCase: `fn from` in `impl From<u32> for Shop` is `Shop`, `FromU32`, `from`.
- A type is spelled as PascalCase identifiers in the order written, lifetimes left out: `&T` is `RefT`, `&mut T` `RefMutT`, `[T]` `SliceT`, `[T; 4]` `Array4T`, `(A, B)` `TupleAB`, `()` `Unit`, `*const T` `ConstPtrT`, `dyn Tr` `DynTr`, `impl Tr` `ImplTr`, `fn(A) -> B` `FnAB` and `!` `Never`; a path is its last identifier and its generic arguments, so `Vec<u8>` is `VecU8`, `Fn(A) -> B` is `FnAB` and `<T as Tr>::Item` is `TTrItem`.
- Closures are transparent: a call inside one is named as the item around the closure would name it.
- A call not bound by a plain `let name = node!(…)`, or `let mut name`, nor written as a field's whole form, nor its function's value (below), takes `Node` and its ordinal among the item's such calls, from 1: `MakeStoreNode1`, node path `make_store@1`. A binding the item repeats takes an ordinal from its second, `MakeStoreTodos2`, node path `make_store@todos-2`; ordinals follow the order written. A call's ordinal is one more than the greatest of the earlier ones built together with it (below), so alternatives under `#[cfg(p)]` and `#[cfg(not(p))]` take one ordinal and a name is the same on every platform.
- A `let` annotated with a bare identifier names its node's type (Named types, below): `let pos: Pos = node!(…)` a sub-graph's struct `Pos`, its node path unchanged, `make@pos`, and `let n: Count = node!(0u32)` a leaf's alias `Count`. A raw identifier names it raw, `let p: r#match = node!(…)` the struct `r#match`, whose `NAME` is `match` and whose views are `matchAccessor`, `matchSetter` and `matchDto`; `Self`, `self`, `super` and `crate` name no type.
- Such a `let` binds each `node!` its value may end with, as well as one it is: the branches of an `if`, the arms of a `match` and the value a block ends with. `let pos: Pos = if c { node!(…) } else { node!(…) };` names both calls `Pos`, with one node path, `make@pos`, and they build one type, defined from the first of them, so they make one alike: the same fields or outputs, of the same names, visibilities, types and roles, nested alike, and the same host-node and host type. Where they differ, the later `node!` is an error naming both and the first difference (4.6). An unannotated `let` binds only a call it is.
- A function whose return type is a bare identifier, `fn make() -> Pos`, names the `node!`s its value may be, as such a `let` names those of its value. Its value is the value its body ends with and that of each `return` in it, each followed into branches, arms and blocks, but not the `return`s of the closures, async blocks and items in its body, which are their own. Methods, associated functions and a trait's methods with a body name theirs too. Its calls are one site, which takes a named `let`'s rules: one type, defined from the first call and made alike by the others, its values' types written, and the same errors. Calls that differ say "the values one function may return" there, and only making them alike mends them (4.6). Its node path is the function's with `@return`, `app::shop::make_pos@return`, for all the calls it returns, and it takes no ordinal; a field of it is `make_pos@return.size`. A path, a generic, `Self` or `impl Trait` names nothing, as at a `let`, nor is a value returned through a binding, `p` in `let p = node!(…); p`, or inside another macro's call, named by the return type: a binding is named by its own `let`, `let p: Pos = node!(…); p`. A `let` in the function that names the same type is a site of its own, so the later of it and the function's value takes a name already taken, an error (4.6).
- Every call takes a name and a node path, which its site carries (above), a leaf's as a sub-graph's: `let n = node!(0u32)` in `fn make` is `MakeN`, node path `make@n`, and counts among the item's bindings and ordinals as any call does. Only a sub-graph's name and node path are its struct's, and a leaf's name is a type only where its `let` names one; a leaf's node path is compared with no other, so the unnamed leaves of a module never collide.
- Two sub-graph calls of one module that take one node path, two calls named by their annotations or their functions' return types that take one name, or a named call and a type, module or import the module declares of its name, are reported as a collision naming both places, at `types!()` (below) and, for a named call, at its `node!`. An unnamed call's name is no type, only its struct's `NAME`, so unnamed calls are compared by node path, which keeps apart what names joined in PascalCase may not: `make_store@todos` and `make@store_todos` are both `MakeStoreTodos`, and `todos-2` and `todos2` both end in `Todos2`. Two places are built together, and so may collide, unless one carries `#[cfg(p)]` and the other `#[cfg(not(p))]`, `p` written alike; `cfg(unix)` and `cfg(test)` are built together.
- Only `node!`, `lithia::node!` and `::lithia::node!` are sites, and only `types!`, `lithia::types!` and `::lithia::types!` are calls of `types!()`, and the same paths under each other name the crate reaches lithia by (4.5), `reactive::node!` where it depends on `reactive = { package = "lithia-core" }`. These paths alone are lithia's `node!` anywhere: as a field's form, which then makes a sub-graph or a node of the field's own, and as a call inside a body, whose emits and reads are its own. Another macro whose path ends in `node`, as `other::node!(…)`, is none of lithia's: as a field's form it makes a source node of the macro's value, and a body reads into it as into any other macro.
- A field's nested sub-graph is read by a `node!` its outer one writes, at no call of the file: in an unnamed sub-graph it takes its outer's name and node path with its field's, `MakeRectSplit` and `make@rect.split` for the `split` of `let rect` in `fn make`, and in a named one a type of its own (below).

*The fallback.* A call whose site cannot be found in its file is named by where it stands: `NodeL{line}C{column}`, and its node path, which has no item, is the module path then `@L{line}C{column}`, `app::shop@L3C9`, a leaf as a sub-graph, and its site carries both; a field's node takes the fallback's with its field's, `NodeL3C9W` and `app::shop@L3C9.w`. A site is found by the position of the macro path, and taken when its tokens are the call's own input; a doc comment, which rustc prints as written and the file's reading as `#[doc = "…"]`, and `self`, which a `node!` body around the call renames, compare as written. The fallback applies where the compiler's file cannot be read or parsed, as under rust-analyzer's default protocol, or where syn cannot read a file rustc accepts, as one with syntax newer than syn's, which names every call of the file by its position and which `types!()` reports with syn's reason and its place; where the position starts no call of the file, as in a call `macro_rules!` writes; and where the tokens differ, as where a macro around the call rewrites them. It fails no build but two: a named call whose tokens differ from its site's, and one a `macro_rules!` body writes under a `let` that names a type, are errors (4.6), since the `let` names a type a fallback would not build. It holds only while nothing above the call moves, and `Site::is_positional()` (3.4) says whether a node path is the fallback's, so a crate that keys state by node paths, as linbo does, can refuse one. The compiler expands each call afresh: a file is read again when its length or modification time changes, and while that time is within a few seconds of the file's last read, when a later write might keep both, and parsed again whenever its content changes. rust-analyzer does not: it expands a macro again only when the call's own tokens change or the server reloads, and `types!()` has no tokens to change. So in the editor a type a new `let pos: Pos = node!(…)` names stays unresolved, and the names and node paths a hover shows stay as they were, until the call is edited or the server restarts (in VS Code, "rust-analyzer: Restart server"). Builds are unaffected.

*Included files and doctests.* A call in a file `include!`d into a module, a build script's output among them, stands where that file has it, and is named as that file's sites are, by its item path and binding, below the including module's path: `app::generated::make@made` for `let made = node!(…)` in `fn make` of a file `mod generated` of `app` includes. A standalone doctest is compiled from a text of its own, which rustdoc says comes from a doc comment of its file, by `UNSTABLE_RUSTDOC_TEST_PATH` and `UNSTABLE_RUSTDOC_TEST_LINE` in the compiler's environment; its calls are found in that comment's code, read as rustdoc takes it out, hidden lines included and wrapped in `fn main` unless it parses as a file with a function `main` among its items, as rustdoc reads it, its block ending at the first fence of its opening fence's character at least as long, so they are named as any file's: `rust_out::main@made`, below the doctest's crate, `rust_out`. A merged doctest is compiled from a file rustdoc writes, in which each doctest is a module of its own, numbered in the order rustdoc finds them, `__doctest_2`: its calls are named from that file, so its names and node paths are its own, but its module path, and so its node path, holds that number and moves when a doctest is added before it.

**Named types.** A sub-graph or a leaf is unnamed unless its `let` names a type, or its function's return type where it is the function's value (above). `lithia::types!();` defines the types of the sites that do:

```rust
lithia::types!();

fn make(start: u32) -> Pos {
    let pos: Pos = node!(pub x: u32 = start, y: u32 = |x| *x.get() * 2, size: node!(pub w: u32 = 3));
    pos
}

fn count(start: u64) -> Count {
    let count: Count = node!(start as u32);
    count
}
```

- `types!()` stands once in a module, among its items, and takes only its types' visibility and attributes, which it puts on its types (*Visibility* and *Attributes*, below); one inside a function, impl, trait or `const`, and a second one in the module, define nothing and are errors (4.6). It reads its module's own file, as the naming does, and defines a type for each site of that module, a function's body included, whose `let` is annotated with a bare identifier or whose function, returning it, is: a struct for a sub-graph, with its views and its trait, and an alias for a leaf, with its views'. It reads too each file its module `include!`s among its items, named by a string literal or by `concat!(env!("OUT_DIR"), "…")`, `OUT_DIR` read from its environment as rustc's, and the files those include in turn, and defines the types of their files' own named sites, unless a file calls `types!()` itself, which then defines them. A site whose module has no `types!()` among its items is an error (4.6), unless it stands in a file's own items, outside its inline modules, and a module that includes the file calls `types!()`: its `node!` finds that module among the package's files below `CARGO_MANIFEST_DIR`, in the order of their paths, leaving out the package's `tests`, `examples` and `benches`, other packages below it and Cargo's target folders. Where one includes the file without `types!()`, its error names it, and beside it one that includes the file with `types!()`, if any.
- A named leaf's type is an alias of its handle, beside an alias of each of its views and of its value: `let a: Bar = node!(5u32)` defines `pub type Bar = SourceHandle<u32>;`, `BarAccessor`, `Accessor<u32>`, `BarSetter`, `Setter<u32>`, and `BarDto`, `u32`, so `fn read(n: BarAccessor)` takes `a.accessor()`. A derived leaf's handle is a `DerivedHandle`, its read-only view an `Accessor` and its set-only view an `Unsettable`; a leaf of an accessor, `node!(x.accessor())`, is an `Accessor`, read-only too, and set-only an `Unsettable`; and a leaf of a named sub-graph given by name, `node!(pos)`, is `Pos`, `PosAccessor`, `PosSetter` and `PosDto`. Its value's type is the one its value says, as a field's is (below): a literal's suffix, a cast, the closure's type written after its arrow, a typed `init`, or the binding of a name, followed as for fields. A keyed leaf is typed by its value as any other, and an async source block by its `init`. A leaf whose value says no type, as `node!(5)`, `node!(|n| …)` or `node!(make())`, is an error at the value naming the fix, as `5u32` or `5 as u32` (4.6). An alias takes none of the attributes `types!(…)` is given or the ecosystem adds (below): it names a type defined elsewhere, on which neither a derive nor a derive's helper attribute can stand.
- Each sub-graph's type is a struct, `pub` unless `types!(…)` gives another visibility (below), one per site, named as the annotation says, `Pos`, the sub-graph itself, with three structs beside it, its views: `PosAccessor` and `PosSetter`, which `accessor()` and `setter()` of a `Pos` give (3.7), and `PosDto`, its `pub` sub-nodes' values. Each field of each holds what its role takes in that view (3.3), spelled out, `x: SourceHandle<u32>` in `Pos`, `x: Accessor<u32>` in `PosAccessor` and `x: u32` in `PosDto`, with the sub-node's name, its visibility as written (private where none is) and its type as written. The three views of handles hold every sub-node, and the host-node as their reserved sub-node `node` (3.3), by the host-node's handle in each: `PosSetter`'s by its `Setter`, or an `Unsettable` where it cannot be set. Each holds them in a hidden struct of its nodes, `Pos__lithia_Nodes`, that it derefs to, so `pos.x` and `pos.node` read as fields and `|pos.x|` names a sub-node as on an unnamed sub-graph, while no struct literal, record update, pattern, assignment or swap reaches them: only `node!` builds a view of handles, and a sub-node stays with its host-node. A sub-node is taken out by `clone()`, as `pos.size.clone()`. rustc's messages name the struct of nodes, as `field `y` of struct `Pos__lithia_Nodes` is private`. Getters alone were not taken: they would need the trait in scope, cover only `pub` sub-nodes and make `pos.x()` of every read, where `Deref` keeps the reads an unnamed sub-graph has. `PosDto` holds its fields itself. `PosDto` holds only the `pub` sub-nodes, since what is not public is never networked: a private, `pub(crate)`, `pub(super)` or `pub(in …)` sub-node is left out, a field of a nested sub-graph that is not `pub` with all it holds, and so is the host-node's value, which has no visibility of its own; a type with no `pub` sub-node has values with no field. `PosDto` is plain data, which a struct literal writes wherever the type is seen, `PosDto { x: 1, size: pos::SizeDto { w: 3 } }`. `pos.values()` and `pos.accessor().values()` fill one from the sub-graph, each `pub` sub-node's value cloned, a nested and another named type's by their own `values()`; the method is there only where every such value is `Clone`, by bounds that bind a lifetime, so a type whose values are not still compiles without it. `pos.setter().set_values(dto)` writes it back: each `pub` source sub-node takes its value, nested and named types' alike, and a derived sub-node's or an accessor's value is left out, as it cannot be set; the writes form one batch, the current one in a lithia task or body and else one of their own, delivered when the call returns (6.2).
- Each sub-graph's type has a trait of its name, `PosFields`, which its four views implement, each with what it holds: an associated type and a getter for each `pub` sub-node, the type in PascalCase and the getter by the sub-node's name, `type X;` and `fn x(&self) -> &Self::X`, a nested sub-graph's and another named type's bound by that type's trait, `type Size: pos::SizeFields;`, under the supertraits `Views` and `SubGraphType`. So code generic over a view reads any of them: `fn width<V: PosFields>(pos: &V) -> &V::X { pos.x() }` takes a `Pos`, its views and a `PosDto`. A sub-node that is not `pub` has no getter, since the trait is as visible as the type and would read the sub-node wherever the type is seen. A `pub` sub-node whose name in PascalCase is empty or `Self`, and two whose names are one in PascalCase, as `a_b` and `a__b`, are errors (4.6). A view's own inherent methods are few, as everything about its host-node is its `node`'s (3.3): `accessor()` and `setter()` of the type itself, `values()` of it and its read-only view, and `set_values()` of its set-only view; so `pos.name()`, `pos.id()` and `set.set()` call the getters of sub-nodes so named, where the trait is in scope. A getter named like one of those methods is called by the trait's path, `PosFields::setter(&pos)`, where `pos.setter()` calls the method, and so is one named like a method of a trait the view implements, `get` of `Readable` or `set` of `Writable`, where both traits are in scope; an associated type named like one of `Views`', `Own`, `Accessor`, `Setter` or `Dto`, is written `<V as PosFields>::Own`, as `V::Own` is ambiguous.
- A field's role is the handle its node is held by. A handle's type written at the field gives it and the value's type: `y: DerivedHandle<u32> = d`, and likewise `SourceHandle<T>` and `Accessor<T>`, read by the path's last segment; `DerivedHandle<_>` leaves the type to be found. Otherwise its form decides: a closure, async included, is Derived; `x.accessor()` is Accessor; a nested host-node form or `node!` of one is a sub-graph, its own type below; a value given by name, `d`, `&d`, `d.clone()` or `node!(d)`, is what the name's binding says it is (Bindings, below); anything else, a value, a function or a future, is Source. An output takes the role of its host-node: Source for a source host-node, Derived for a derived one. The host-node's handle is Derived for a derived host-node and Source for any other, a node of fields included.
- The host-node's own type is the one written, `|ins| -> T`, and `()` where none is, so a named derived host-node's body ends with a value of `()`, and a source host-node's block does too; a body that ends with another value is an error at that value, saying to write the type (4.6). A body that never completes, as one ending in `loop {}` or `todo!()`, holds `()` too.
- Every sub-node's value type is known, since the struct is written before the sites are expanded: spelled at the sub-node, `y: u32 = …` and `high: bool`, or said by its field's form or found by following its value to its binding (below). A literal says its type: a suffixed number its suffix's, `true` and `false` `bool`, a character `char`, a byte `u8`, a string `&'static str` and a byte string `&'static [u8; N]`; an unsuffixed number says none, since rustc may infer another. A cast says the type it names, whatever its operand's: `start as u32` and `5 as u32` are `u32`. A closure says the type written after its arrow, `|x| -> T { … }`; one that writes none, and an async source block, say their `init`'s where it is a literal or a cast that says it, `{ init: 0u32 }`, as `init` is of the node's type. A sub-node whose type is not known is an error at it, saying which and where (4.6). A field that is a nested sub-graph needs no type of its own; its sub-nodes have theirs.
- A nested sub-graph, a field whose form makes one, is a type of its own, named in a module of its outer type's name in snake_case: `pos::Size` for the `size` of `Pos`, which may nest in turn, `pos::size::Inner`. Its struct is defined beside the outer one under a hidden name, `__lithia_Pos__Size`, which the module re-exports as `Size`, and so are its views and trait, `pos::SizeAccessor`, `pos::SizeSetter`, `pos::SizeDto` and `pos::SizeFields`, so the types it spells resolve as the site's do and no nested type hides a type of the module: a field `label` whose own type is the module's `Label` keeps it beside `pos::Label`. rustc's messages about the struct name it by its hidden name. The outer's field is `size: pos::Size`, and its views' `pos::SizeAccessor`, `pos::SizeSetter` and, where the field is `pub`, `pos::SizeDto` (3.3), the nested type's `NAME` is `pos::Size`, and its node path is the outer's with the field's name, `make@pos.size`; the module, and its re-exports, are as visible as the types. A field's visibility is as written at the site's module, however deep the type is. A field whose name in PascalCase is empty or `Self`, as `self_`, has no type, and two whose names are one in PascalCase, as `a_b` and `a__b` or `_x` and `x`, would define one, and so would a field whose name is another's with a view's or the trait's, as `size` and `size_dto`, which both define `pos::SizeDto`: each is an error (4.6).
- A named sub-graph offers what an unnamed one does. Its views of handles hold their host-node as `node` (3.3), which has everything about it, as an unnamed sub-graph's does: `get`, `try_get`, `with`, `changes` and `scope`, for a source host-node `set`, `load`, their `try_` forms, `update`, `try_update`, `modify` and `try_modify`, its state and error, `id()`, `handle()`, `subtle_names()` and `site()`, whose `name` and `path` are `SubGraphType`'s constants above (`NAME` is the annotation, every view's). Each view's `node` has those its host-node's handle has. So a `PosAccessor`'s reads, by its host-node's `Accessor`, derived or not, and neither writes, reflows, disposes nor scopes it. A `PosSetter`'s, as an unnamed sub-graph's `setter()` view's, only sets and names: `set`, `load` and their `try_` forms where the host-node is a source, `id()`, `handle()` and `subtle_names()`. `Pos` has `accessor()` and `setter()`, inherent, so no import is needed. The views of handles are `Clone` and `Debug` (its name, and its host-node's id and each subtle's, as an unnamed sub-graph's, and no value), convert from a reference to the type, `PosAccessor::from(&pos)` and `PosSetter::from(&pos)`, as every handle is, and `Display`, `Readable`, `Writable`, `Reflow` and `Dispose` where their host-node's handle is, so a `Pos` is a dependency (`|pos|`, `|pos.x|`), a capture and an argument to `lithia::reflow` and `lithia::dispose` as an unnamed sub-graph is. None has `DerefMut` or `into_parts()`: each derefs to its nodes, and only reads them. `Display` is implemented only where the host-node's type is written and not `()`. A handle of `()` is never `Display`, and an impl that never applied would still conflict with a user's own (E0119). So a type whose host-node holds `()`, as every node of fields does, takes the user's `Display`, and one whose host-node's type is written conflicts with it. The impl holds only where the host-node's value is `Display`, and a type whose value is not still compiles. `Clone`, `Debug` and the inherent methods above are always the views of handles' own, so a user's own of them conflict, and a derive of them given to `types!(…)` is left out (below); any other trait and inherent method is the user's to add. `PosDto` implements `Views`, `SubGraphType` and `PosFields` and nothing else: no `Clone`, `Debug` or inherent method of lithia's, so it holds values that are neither, and its traits and methods are the user's to derive or write.
- A site's `#[cfg]`s carry over to its type, its nested types and their impls, so a type exists where its site is built; sites whose `cfg`s differ may share a name (above).
- *Visibility.* `types!(…)` takes first the visibility of the types it defines, as written for its module, then a comma before any attribute: `lithia::types!(pub(crate), Dto: #[derive(PartialEq)]);`. Its structs, their traits, the aliases of its leaves, the modules of its nested types and the re-exports in them, and the glob that brings them into its module, `pub(crate) use self::lithia_types::*;`, take it, each spelled for the module it stands in, so `pub(super)` is `pub(in super::super)` in the types' module, and `pub(self)` keeps them in the module. Without one they are `pub`, so a library's own named sub-graph is no part of its API only where it says so; a field keeps its own visibility (above). A visibility after an attribute, or attributes after a visibility with no comma between, are errors at them (4.6).
- *Attributes.* After the visibility, if any, `types!(…)` takes groups of outer attributes, each but the first after a comma, a trailing comma allowed, and each labelled by the view it goes on, `Own:`, `Accessor:`, `Setter:` or `Dto:`, or by none for every view: `lithia::types!(#[doc(hidden)], Dto: #[derive(Clone, Debug, PartialEq, Default)], Accessor: #[must_use]);`. Each view's structs, nested ones too, carry the attributes of the unlabelled groups and of its label's, after their own and in the order written, then the ecosystem's for that view (below); an alias takes none (above). A derive goes on a struct as written, so it asks its trait of each field's type: on `Dto:` each value's type, a nested type's values and another named type's included, needs the trait, and labelled for a view of handles, `Own: #[derive(Hash)]`, a trait no handle has is rustc's error at it. An unlabelled derive of a trait no handle can have, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash` or `Default`, by any of the standard library's paths, or serde's `Serialize` or `Deserialize` by any path, is lithia's error at the trait instead, "handles can't derive `PartialEq`; put it on the values: `Dto: #[derive(PartialEq)]`", which rustc's at every handle would hide, and goes on the values still. `Clone` and `Debug` are the views of handles' own already (above), so on them a derive of either, written `Clone`, `clone::Clone`, `std::clone::Clone` or `core::clone::Clone` and alike for `fmt::Debug`, is left out, the rest of its derive kept, in a `cfg_attr` too; the values keep it, so an unlabelled `#[derive(Clone, Debug)]` gives `PosDto` both. A derive of `Default` labelled for a view of handles is an error at it too, since no handle has a default, and so is `#[cfg]` anywhere, whose types' impls `types!()` writes apart from them; `#[cfg(p)] lithia::types!(…);` puts the whole call under it. A label that names no view, a label with no attribute after it, a label after attributes with no comma between them, and anything else that is no outer attribute are errors at it (4.6). Any other attribute is put as written, for rustc to check: a derive's helper attribute, `#[repr(C)]`, `#[non_exhaustive]`, or a `#[doc]`, which adds to the types' own.
- *The ecosystem.* lithia-ecosystem lists the crates of lithia's ecosystem and the attributes each puts on the generated types of a crate that depends on it, each on the view it names or on every view: linbo `#[derive(linbo::Schema)]` on a named type's values, `PosDto`, and lita none yet. `types!()` puts them on its structs of their views, after those it is given, and `node!` those for every view on the struct of an unnamed sub-graph, which stands for its own views (4.5), so linbo's on none. Which apply is read from the compiled crate's `Cargo.toml`, by `CARGO_MANIFEST_DIR`: each dependency in `[dependencies]` or `[target.'cfg(p)'.dependencies]` on one of them, by its `package` where it is renamed and through the workspace root's `[workspace.dependencies]` where it is `workspace = true`, the root found by `package.workspace` or as the nearest manifest above with a `[workspace]`. An attribute names the crate by the dependency's key, `::schema::Schema` for `schema = { package = "linbo", … }`. A dependency not always built puts its attributes under `cfg_attr`: an optional one under its own feature, `cfg_attr(feature = "linbo", …)`, unless a feature names it `dep:linbo`, and then under any of the features that name it so or enable a feature of it, `linbo/x`; a target table's under its `cfg`, and both under `all(…)`. A dependency of several tables puts them once, under `any(…)` of their `cfg`s, or under none where a table builds it always. Dev- and build-dependencies add none, and nor does a target table named by its triple, which no `cfg` names. Without `CARGO_MANIFEST_DIR` or a manifest that can be read, as in some editors, none apply and none is reported. The manifests are read again only when they change. A member that re-exports lithia's macros is a facade too, listed with the path it re-exports lithia-core at, which the expansions of a crate that depends on it and not on lithia-core name (4.5); neither linbo nor lita is one yet.
- *The ecosystem's hook.* Each view of handles of a named type, `Pos`, `PosAccessor` and `PosSetter` and their nested types', implements a trait, `Subtles`, through which linbo reaches the type without knowing it. The trait and the rest of the hook live in linbo's access module (7.6, Access), `lithia::__linbo_access_<hash>`, compiled only with lithia's feature `linbo-access`, which linbo turns on and imports by `lithia::__linbo_access!("<hash>")`, so a change to the hook fails linbo's build until it names the new hash. `types!()` writes each impl as a call of a hidden macro of lithia's, `__private::linbo_subtles!`, which lithia defines twice under `cfg(feature = "linbo-access")`: with the feature it expands to the impl, by a path `__private` names only then; without it, to nothing. lithia-macro cannot see lithia's features, but the macro is lithia's own, so a crate's named types implement the hook exactly when the lithia it builds with has the feature, which Cargo turns on for every crate of a build once linbo depends on it, and still compile where it is off. `visit_subtles` shows each `pub` subtle to a `SubtleVisitor` with three things: its path of names from the type down, `["size", "w"]` for a nested sub-graph's; its role, `SubtleRole::Source`, `Derived` or `Accessor`, the handle the type itself holds it by; and its handle in the view visited. The handle goes to a method for each handle a view holds, `source`, `derived`, `accessor`, `setter` and `unsettable`, each generic over the value's type and doing nothing unless written. The `pub` subtles are those `PosDto` holds, a nested sub-graph that is not `pub` left out with all it holds, and another named type's held at a field are shown as its own. So such a crate reads a `Pos` into a `PosDto`, each value as `&dyn Any` to a field its derive knows, writes a `PosDto` back to the sources by the setters of `PosSetter`, and subscribes to each subtle by its handle's `changes()`. It is an internal interface for linbo, with no promise of stability beyond the hash that names it.
- Without a file, which is what rust-analyzer gives a macro under its default protocol, `types!()` defines nothing and gives one error, naming the setting that gives it one: "lithia::types!() reads its module's file for the sub-graphs it names, and was given no file: rust-analyzer gives a macro its file only under its postcard protocol, with `RUST_ANALYZER_USE_POSTCARD=1` in its environment (in VS Code, `"rust-analyzer.server.extraEnv": { "RUST_ANALYZER_USE_POSTCARD": "1" }`); rustc always gives it, so builds are unaffected". The variable and the toolchain floor were read from rust-analyzer's `proc_macro_api` source, which checks that the variable is set, whatever its value, and that the project's toolchain is 1.93 or newer; that the bidirectional protocol gives a macro its file, and so that this setting cures the error, has not been verified by running it. A named site then builds a struct of its own, as an unnamed one does, and its annotation resolves to nothing. Every site, its leaves' too, then carries the fallback's name and node path, as no file says where it stands.
- *Where the types are defined.* `types!()` defines every type in a module of its own, `lithia_types`, private to the site's module, and brings them in by a glob, `pub use self::lithia_types::*;`, so `shop::Pos`, `shop::Bar` and `shop::pos::Size` name them from other modules. The module glob-imports the site's, `use super::*;`, so the types a site spells resolve there as at the site, and a path that starts with `self::` or `super::` and a field's visibility are written one module up, so `super::Label`, a private field and `pub(super)` mean there what they mean where they are written. A named site's `node!` builds its type by that path, `self::lithia_types::Pos`. rustc names the type `Pos`, and `lithia_types::Pos` where it tells two apart. A module that declares `lithia_types` itself is an error at `types!()` (4.6).
- *Clashes.* A generated type never hides a type of its module, and is never hidden by one. A named site's types take their names in its module: its own, `Pos`, its views', `PosAccessor`, `PosSetter` and `PosDto`, and a sub-graph's trait's, `PosFields`, so a site named `PosDto` and one named `Pos` take one name. An item the module declares of one of these names, a struct, enum, union, trait, type alias or module, or a name it imports by name, `use x::Bar;`, `use x::{Bar}` or `use x::Foo as Bar;`, is a collision, which `types!()` and the `node!` report naming both places, saying that lithia generates the type for the annotated `node!` and that one of the two is to be renamed (4.6). Only lithia defines a named site's type: a type alias or an import may hold and refer to a handle, but a site named by one is an error, whether or not the module calls `types!()`. Where the alias or import is of the site's own name, the message says which it is, the alias with the type it names and the import as written. It says to write the handle in the name's place, as `let count: SourceHandle<u32> = …` or `-> SourceHandle<u32>`, or to remove the alias, or to give the `node!` a name of its own (4.6). A glob import cannot be read in the file, and an item or an import by name would silently hide the name it brings in. The types' own glob meets it instead, and rustc reports the name as ambiguous, E0659, wherever it is used, the site's own annotation included, naming both imports, the types' at `types!()`. So does a child module's `use super::*;` that brings in a type its own `types!()` defines a name of too.
- A collision is reported where `types!()` stands, naming both places as `file:line:column`. The collisions are: two sub-graphs that take one node path; two named sites that take one of their types' names; a named site and an item or import by name of its module that takes one of its types' names; a nested type's module and an item of that name; and two names the types define among the module's items, as the modules of `HttpServer` and `HTTPServer`, both `http_server`, or `Pos`'s module and a site named `pos`. A named site's `node!` reports the first three too. Of the sites that take a name, the first gets its type, unless an item or import of the module has the name; the colliding ones get none.

*Bindings.* A field whose value is a name, as `y` in `node!(x: start, y: doubled)`, is what the file says that name is bound to, read with the file's sites (the name, above), so an existing node, accessor or named sub-graph keeps its handle at the field and need not spell its type:

```rust
fn make(start: u32, n: SourceHandle<u32>) -> Pos {
    let doubled: DerivedHandle<u32> = node!(|n| *n.get() * 2);
    let size: Size = node!(pub w: 3u8);
    let pos: Pos = node!(pub x: start, pub y: doubled, pub seen: x.accessor(), pub size: size);
    pos
}
```

- The binding is the latest one before the use in the scopes around it: a `let` in an enclosing block, which shadows the ones before it and is not seen outside its block or in its own initializer; a parameter of the enclosing function or closure; or a field before it in a `node!` of fields, which holds that field's node. A `node!` closure's parameters name its dependencies, the names around it (3.1); a renamed one, `|b.c as color|`, binds `color`.
- A binding's written type decides first. `SourceHandle<T>`, `DerivedHandle<T>` and `Accessor<T>`, under any number of `&`, give their role and `T`. The bare name of a sub-graph type of the module, `Size` in `let s: Size = node!(…)` or `s: &Size`, gives the field that type, so `PosAccessor` holds a `SizeAccessor`; the bare name of a named leaf's type, `b: &Bar`, gives the leaf's handle and value's type. So does a named type's path through the inline modules of the site's file, from the site's module, `other::Size`, `self::other::Size` or `super::other::Bar`: the field holds that type, and each view its view, `other::SizeAccessor`, as it holds a nested type. A primitive scalar or `&'static str` is a value, of which the field makes a source node of that type. Any other type says nothing, a type of a module in another file included.
- A named type written at the field, `m: other::Size = made` or `b: Bar = make()`, is what it holds, as its binding's written type would be: the sub-graph, or the leaf's handle of its value's type.
- Its value decides next. A literal is a value of the type it says, and so is a cast, `x as T`. `d`, `d.clone()` and `&d` are what `d` is, and `d.accessor()` is an Accessor of `d`'s value type. A `node!` makes what its form makes: a derived node of the type its closure says, an async source node, a source node of a literal's type or of a value in parentheses, the node `d` itself for `node!(d)`, or a sub-graph, of its `let`'s type where one names it. A `node!` written out, of a name whose binding's type is written and is no handle, as `node!(v.clone())` or `node!(v)` for `v: Vec<u8>`, is a source node of that type; a reference's clone is a source node of what it refers to. Given to a field by name, without `node!`, such a binding says nothing. A field is what that field holds, its type the one spelled there; one that holds a sub-graph, written bare or in a `node!`, cannot be held by another field.
- Following stops at a binding that says nothing, and after eight bindings. It never goes through a function's result, into another file, or into a call of another macro than `node!`: a name used inside one, such as `select!` or `vec!`, is not resolved, since the macro may bind it. A name a pattern binds, in a tuple, a `match` arm, `if let`, `while let` or `for`, says nothing, and so does a name bound nowhere before the use in its item, such as a `const`, a `static`, a function or an import.
- Where the binding says nothing of the node and the field spells its value's type, as in `y: u32 = made` with `let made = make();`, the field is a source node, as any value given is: given another node, rustc refuses it at the field's value, "expected `SourceHandle<u32>`, found `DerivedHandle<u32>`", and the fix is to write its handle, `y: DerivedHandle<u32> = made`. Where the field spells neither, or its type is still not known, it is an error at the field that says where the name is bound and how to write the type (4.6); so is a field given an unnamed sub-graph, whose type has no name to hold, saying to name it by its `let`.
- A named type's fields own their handles, since it is a struct of its module with no lifetime to borrow for, so a field given a reference to a handle holds a clone of it, as `d.clone()` would: `&d`, a parameter `d: &DerivedHandle<u32>` or `d: &&DerivedHandle<u32>`, an earlier field `&x`, or a named sub-graph `s: &Size`. A reference could never stand at the field, so a clone is the only thing it can mean. The value's type decides, not how it is written: a handle is kept and a reference to one cloned, and a reference to anything else is no handle. So a reference to a value, `x: &start` for `start: u32`, makes a source node of the reference, which rustc refuses at the field's value, and a reference to a readable value that is no handle, `&dyn Readable<Value = u32>`, is an error at the value (4.6). An earlier field's name is its handle: a later field given it, `y: x`, moves it out of its own field, which rustc refuses, and `y: &x` holds a clone.
- Only a named site clones. An unnamed sub-graph's struct is local to its call and generic over its fields' types, and a reference reads as its node (3.1), so a field there holds a reference as given: one that lives for `'static`, as a leaked handle's, is valid, and any other is rustc's error that it does not live long enough.

*Limitations.* Types written at a named site, in its sub-nodes and its own type, and those found where its fields' values are bound, are resolved in the module's scope, through the types' module's glob of it, so they must resolve at module level. A generic parameter of an enclosing item, `Self`, or a type an enclosing item's body declares or a `use` in it imports does not; `types!()` reports it, with its item and the site, instead of defining the type (4.6). A `node!` a `macro_rules!` body writes stands where its file has the macro's body, which no `types!()` reads, so a `let` there cannot name its type (4.6); the `let` and its `node!` are named where the macro is called, among its input. Nor can a function's return type there name its value, whose `node!` falls back and builds a struct of its own, which rustc refuses as that type. A handle's type is known by its last segment's name, so a type of another crate named `DerivedHandle<T>` is taken for lithia's. A `self::` or `super::` path inside a macro call in a type is not written one module up. A leaf's value of a type no literal or cast can say, as a `String` from a call, cannot be named; its handle's type is written at its `let` instead. `PosAccessor` and `PosSetter` have no `accessor()` or `setter()` of their own. `PosDto` holds neither the host-node's value nor a sub-node that is not `pub`; a value meant for it is written as a `pub` field or output.

### 4.4 Initial value

- A source node whose value is there as it is made starts with it: the value given, the result of the function named, or the last one its block emitted or returned by then.
- Any other node starts with `init` if given, otherwise with `K::default()`, and is `Pending` until its first value arrives or its first run ends without one. So start a derived node, a node that awaits its value, and one whose block may end without giving it one. A body that neither returns nor emits a value has `K = ()`.
- An output starts as a node of its own does, with its own `init` or its type's default, and is `Pending` until it is first written, whatever its host-node does (3.7, rule 5). That first value is what its first emit is compared with (6.4).
- Nothing could show the `init` of a node, output or field whose value is surely there, so giving one is a compile error. What the macro takes as sure in a block that emits is said in 3.7, rule 5.
- `init` is required only when `K` has no `Default`; leaving it out then is a compile error (4.6), raised through the private trait `InitDefault`.
- A field starts as `node!` of its form starts.

### 4.5 Expansion

An expansion names lithia by the path the compiled crate reaches it by, read from its `Cargo.toml` by `CARGO_MANIFEST_DIR` as the ecosystem's attributes are (4.3): a dependency on `lithia-core`, in `[dependencies]`, `[dev-dependencies]` or a target's table, by its key, `::reactive` for `reactive = { package = "lithia-core" }`, inherited through `[workspace.dependencies]` too, and `::lithia` where it is not renamed, as `lithia-core = "1"` names the library `lithia`; lithia-core's own tests and doctests name it `::lithia`. A crate that depends on no `lithia-core` reaches lithia through a facade, a crate that re-exports lithia's macros and lithia-core whole, `pub use lithia;` at its root: lithia-ecosystem lists each facade with the path it re-exports lithia-core at, `$crate::lithia`, and a crate that depends on one names lithia by it, `::lita::lithia`, and takes `lita::node!` as lithia's (4.3). A facade is added to lithia-ecosystem's table, which is not pinned exactly, and no release of lithia-macro is needed. Where the manifest cannot be read, or names neither, the path is `::lithia`. `#[lithia::main]` and `#[lithia::test]` name tokio through the same path.

`node!` expands into a block that does the following, in this order:

1. It declares the call site's `Site` static, and one for each output (4.3).
2. For a keyed node, it looks the key up (4.7).
3. It takes the dependencies through `Readable`, and each capture inside a capture session (4.2).
4. It builds the options, and declares the outputs.
5. It makes the node, by one call.

There are two calls, one for each kind of root declaration (section 3), and every form of `node!` ends in one of them, short or long, keyed or not, with outputs or without:

```rust
source(site, captures, start, block, options, default_comparator, outputs)               // gives a SourceHandle<K>
derived(site, dependencies, captures, init, body, options, default_comparator, outputs)  // gives a DerivedHandle<K>
```

Both are private to the expansion. `cargo expand` shows the whole of any call.

**A source node's block** is what feeds it beyond the value it starts with, and there are four:

| `block` | Written as |
| --- | --- |
| nothing | a value, a function's result, or a value in parentheses |
| a future to await | a future, an async function, or an async block that emits nothing |
| an async block that emits, or whose node has outputs | `node!(async { … emit … })`, or a block with an `.await` |
| a block that runs in the call | any other block that emits, or whose node has outputs |

A value is bound once, and its type is probed through layered references, as for comparators (6.4), to call it, await it, take it for the node it is, or keep it (3.1). A value in parentheses is passed on without the probe. Where the value turns out to be a node, that node is the result and no call is made.

**A derived node's body** is a `move` closure that rebinds each capture by reference at the top of every run. An async body gathers its captures into one `Arc` that each run clones. The body's syntax says whether it is async: an `.await` of its own, an awaiting macro, or an async block as the body, whose block it takes (3.1). A plain body whose type is not written is bound as its closure, and the type of its value is probed as a source node's is: a future is awaited, any other value is the run's own. A plain body costs nothing at run time for the probe. With a type written, the values the body returns are probed one by one, so that each takes the type where it is no future (3.1).

**An emit.** A body that emits binds the run polling it as it starts, `let run = run_of_this_body();`, an async body inside its future. Each name in an `emit { … }` becomes one call, in the order written, which names that run and writes the value to its node. The value's type says, by the same probe, whether it is called first and whether it is written or handed over for the node to await (3.6). Before the body stands a token for the node's own value and one for each output, of the type written if one is. The emits write through them, and so give the open ones their types.

**A returned value** is the run's last item, `emit { node: value }` at the body's end. A body that emits `node` and ends in no value, as a statement, an `emit`, a `while` or a branch without `else` does, plainly returns nothing. Otherwise the type it returns, or its future gives, is probed beside the node's: `()` makes no last item, the node's type makes the value the last item, and any other fails the bound of a hidden trait, at the value, with the message of 4.6.

**Options.** `batches`, `resilience` and `disposed` build the node's `Policies`. Each value is wrapped in a block that glob-imports its own option's module (3.2), and `equals` is added to the options after it. The `default_comparator` argument is a closure that picks the default comparator, or `no_implicit` when `equals` or `no_equals` is given. Closures are type-checked after a call's other arguments, so the closure sees the value type the body or value fixed (6.4).

**Outputs** are declared after the body, once its emits have fixed their types, each with its own site, first value and options. The node comes back as a sub-graph type declared inside the expansion, generic over the outputs' types. The type carries the attributes for every view that the ecosystem's crates the crate depends on add (4.3).

**Fields** expand into one `node!` per field, in order, each binding its name for the fields after it, and one for their host-node. A field written as a `node!`, `x: node!(5u32)`, gives that call's input as the field's, so its node is built and named as the field's own (4.3).

A named site (4.3) builds the named type `types!()` defines in place of that local type. The sub-graph is a struct literal of it, by its path in the types' module, `self::lithia_types::Pos { … }`, which no import of the site's module can make ambiguous. Its fields are the handles the site makes, each placed at its field's form, so a field of another handle than its role takes is rustc's mismatch at the field's value. A named leaf expands as an unnamed one; its `node!` reads its file only to check what 4.3 asks of it, and an unnamed leaf's at the cost of a lookup.

`types!()` writes each named type's structs, its trait, and what differs field by field, its trait's impls, its values and the hook (4.3); the impls every view shares, its link to the other views, `Deref`, `Clone`, `Debug`, `Readable`, `Writable`, `Reflow`, `Dispose`, `Display` and the type's `accessor()` and `setter()`, are one call each of a hidden macro of lithia's, `__private::named_view!`, by the paths it names lithia by (`$crate`), so its expansion stays small and its impls follow lithia's version. At a named site each field's node passes through the hidden function `owned`, by the hidden trait `HasHandle`, which keeps a handle and clones the one a reference refers to. It is implemented for `SourceHandle`, `DerivedHandle`, `Accessor` and `SubGraph`, for each named type by `types!()`, and for `&H` of any `H` it is implemented for. None of the others is a reference, so no two overlap, and `Readable`'s impl for `&T` plays no part. An unnamed site binds each field's node as it is. The nested sub-graphs of a named site's fields are built as the types nested in it, which the hidden option `__lithia_type: path`, `self::lithia_types::pos::Size`, tells each one's `node!`. In an unnamed sub-graph, the hidden option `__lithia_name: (name, path)` gives each its name and node path (4.3), and a typed field's `__lithia_holds` its value's type (3.2). The site's own `node!` checks every field, its nested sub-graphs' included, by what the file says of it, so the `node!` of a nested one does not. A field whose written type is a handle's binds its node with that type, `let y: DerivedHandle<u32> = …`, and its argument is checked as a typed field's value type is.

### 4.6 Compile errors

Each of these inputs gets a dedicated message instead of a generic parse or trait error, pointing at the token at fault. `node!` reports the first error it finds; where one check finds several of one kind, such as unknown or misplaced options, it reports them together (`every_error_reported.rs`). A compile-fail test in `lithia-validation` covers every row (`tests/compile_errors`, grouped by what the error is about, each beside the compiler output it expects); these tests also fixed which message rustc shows where the spec left it open. Two kinds of row are exceptions. `start_paused` without the `test-util` feature has no test, since those tests build lithia with that feature, which `lithia-test` turns on for them, and nor has a returned future of another type than the node's written one. Unit tests of the macro check the errors of `types!()` and `node!` that no compile-fail program shows: those for a node path, for names the types define that coincide, for a nested type's module and name, for a module that declares `lithia_types`, for a named site whose tokens are not its file's, for no file, for a file it cannot read and for a struct literal right after a node's own type. A pass test (`tests/compiles`) checks that a bare `node!(…);` statement compiles under `#![deny(warnings)]`.

| Input | Message |
| --- | --- |
| `node!(\|\| x)`, `node!(async \|\| x)`, `node!(move \|\| x)` | "a closure without parameters is no derived node; to store it as a source node's value, wrap it in parentheses: `node!((\|\| …))`" |
| `node!(1, 2)` | "expected options in braces, `{ name: value, … }`; wrap tuple values in parentheses" |
| `node!(a = 3)` | "an assignment is not a value; write `node!(3)`, or put options in braces after a comma" |
| `yield` in a body's own code, in any form: a derived, async or source body, an async block, a body with outputs or a field's; one inside a macro call, such as `async_stream::stream! { yield x; }`, or in a closure, async block or item the body holds is that code's own | "node! does not support `yield`: to publish values as a body goes, write `emit { node: value }`, or name the node's outputs in it; the value a body returns is its last item", at the `yield` |
| A value type that is not `Send + Sync + 'static`, given, emitted, returned or awaited | "`T` cannot be a node value: values must be `Send + Sync + 'static`", noting to replace `Rc` with `Arc`, and `RefCell` or `Cell` with `Mutex`, `RwLock` or an atomic (11.1), and that a boxed future is awaited once it is pinned, by `Box::pin` or `Box::into_pin`. rustc shows this `NodeValue` message, once even when both `Send` and `Sync` are missing. |
| A future that is not `Send` where its value is awaited | rustc's "future cannot be sent between threads safely", naming what it holds across an `.await` |
| A future that borrows a local of the function around `node!` | rustc's "`name` does not live long enough", at the borrow |
| A `?`, `return`, `break` or `continue` in a source node's value that would leave the function or loop around `node!`, as `node!(load().await?)` | "this value is the node's to compute, so nothing in it can leave the function around `node!`; compute it before: `let value = …; node!(value)`", at it (3.1) |
| An unknown option | "unknown option `x`; expected one of init, equals, no_equals, key, batches, resilience, disposed" |
| A repeated option | "option `x` is given twice" |
| Options written `name = value` or as a bare name outside braces, as in `node!(0, equals = lithia::eq)` | "write options in braces: `{ equals: lithia::eq }`", listing every such option in braces |
| `=` inside the braces, as in `node!(0, { equals = lithia::eq })` | "options in braces are written `name: value`, as `equals: lithia::eq`" |
| A group of options that is not the last argument, a second group, after a field's value too, or an argument after it | "options come last, in one group in braces" |
| Options after a field's own `node!`, as `x: node!(5u32) { no_equals }` | "this node is made by its own `node!`, which takes its options: `node!(…, { … })`" |
| A struct literal as a field's value, as `p: Point { x: 1 }` | "braces after a field's value hold its options; write a struct literal in parentheses: `(Point { … })`" |
| Options on a dependency, `\|n { … }\|` | "a dependency takes no options yet; the node's own go in braces after its body" |
| `equals` together with `no_equals` | "`no_equals` and `equals` exclude each other" |
| `{ no_equals: … }` | "`no_equals` takes no value" |
| Any other option without a value, such as `node!(0, { equals })` | "`x` needs a value: `x: …`" |
| A value type fixed only after the creation, as in `node!(None)`, that lacks `PartialEq` | rustc's "can't compare `T` with `T`", noting that `EqualsByDefault` is required, with its suggestion to derive `PartialEq` (6.4) |
| `init` where the value is there as the node is made, and the macro can see so: a literal, array, struct, range or repetition, or a value in parentheses | "`init` applies to nodes and outputs that may be pending; this one has its value when it is created", at the option |
| `init` where only the value's type says so, as with a function's result | the same message, labelled "this value is ready when the node is created", noting that an async function or a future given to `node!` makes an async source node, which takes `init`. rustc shows this `HasNoInitGiven` message. |
| `init` on an output, or for the node's own value, that a block running in the call emits on every path (3.7, rule 5) | the same message, labelled "the block emits this value at once on every path", noting that a value is pending where the block awaits it, as in `emit { node: load() }`, or may leave it unemitted. rustc shows this `TakesInitBefore` message. |
| `batches` or `resilience` on a source node, a plain value in a field included; an output of one takes `resilience` (3.7) | "`x` applies to derived nodes only; a source node has no parents" |
| Another option's constant, or a value of another option's type | rustc's "cannot find value" or mismatched-types error at the value |
| A parameter that is neither a plain identifier, an output's path nor a node's `.node.state()` or `.node.error()`, or one named twice | "dependencies are named by plain identifiers, outputs' paths, and a node's `.node.state()` or `.node.error()`, each once" |
| A handle's `node` itself as a dependency, `\|count.node\|`, or another method of it, `\|count.node.get()\|` | "a handle's `node` is the node itself: depend on the handle for its value, or on `.node.state()` or `.node.error()` after it for its state or its error" |
| A path that names no output | rustc's "no field `c`" at the path |
| `init` missing where `K` has no `Default` and the node may be read before its first value (4.4) | "`T` has no `Default`, so this node needs an initial value", labelled "add `init: …` to the node! options", noting that derived nodes and async source nodes start with `init`, or `K::default()` when it is left out. rustc shows this `InitDefault` message. |
| A `Setter` as a dependency | "`Setter<K>` cannot be read: it is not `Readable`", noting that a dependency must be `Readable`, as nodes, `Accessor`s and a node's `node.state()` or `node.error()` are |
| An operator on a `Ref` that a reference to its value lacks, as `name.get() + 1` for a `Ref<String>` or `-count.get()` for a `Ref<u32>` | rustc's "cannot add `{integer}` to `Ref<String>`" or "cannot apply unary operator `-`" at the operator (3.3) |
| A view converted from a handle that does not grant it, as `Setter::from(&doubled)` for a derived node, or a node's handle from a view | rustc's "the trait bound `Setter<_>: From<&DerivedHandle<u32>>` is not satisfied", listing the handles it converts from, or its mismatched-types error (3.3) |
| A `Setter`, or a handle whose value has no `Display`, formatted with `{}` | rustc's "`T` doesn't implement `std::fmt::Display`" at the argument, `T` being the `Setter` or the value's type (3.3) |
| A captured value that is not `Clone` | "`T` is captured by a node! body but is not `Clone`", labelled "captured here", with the fix as a note: wrap the part that is not `Clone` in `Arc` and capture node handles beside it, or write `move` (4.2) |
| An annotated parameter of the wrong type | rustc's mismatched-types error at the annotation |
| A bare `node!(…).scoped();` | the `#[must_use]` lint: "a scoped node lives only while its handles do; bind this one" |
| A bare `x.accessor();`, `x.setter();`, `x.try_get();` or `x.changes();` | the `#[must_use]` lint: "an accessor dropped at once anchors and lets go of the node for nothing", "a setter dropped at once anchors and lets go of the node for nothing", "a read has no effect; use the value or drop the call" or "a stream does nothing unless polled" |
| Moving a captured handle out of an async source block | rustc's mismatched-types error, `&SourceHandle<K>` found, with its suggestion to clone (4.2) |
| A dependency's read taken as the value where a `Ref` can stand, as in `let n: u32 = count.get();` or `double(count.get())` | rustc's mismatched-types error at the read, `Ref<u32>` found, with its suggestion to dereference it, as outside `node!` (3.1) |
| A key whose type is not `Hash + Eq + Send + Sync + 'static` | "`T` cannot be a node key", labelled "used as `key` here" on the key expression or the closure's body, noting that a key must be `Hash + Eq + Send + Sync + 'static`, like a `HashMap` key shared across threads. rustc shows this `NodeKey` message once per key. |
| An `async` or `move` key closure | "a `key` closure names variables in scope and runs at once; write it without `async` or `move`" |
| A key-closure parameter that is not a plain identifier, or one named twice | "`key` parameters name variables in scope by plain identifiers, each once" |
| `#[lithia::main]` or `#[lithia::test]` on a non-`async` fn | "#\[lithia::main\] needs an `async fn`; the async keyword is missing" |
| Arguments written as lithia's own, `name = value` or `start_paused`, as in `#[lithia::test(flavor = "current_thread")]` | "`#[lithia::test]` takes tokio's attribute, arguments and all: write `#[lithia::test(tokio::test(flavor = "current_thread"))]`", spelling the arguments given |
| An argument that is not one attribute, as `#[lithia::main(1 + 2)]` or two attributes | "`#[lithia::main]` takes one attribute that starts a tokio runtime, as `tokio::main` or `tokio::main(flavor = "current_thread")`" |
| tokio's `main` or `test` written below lithia's attribute, by any path through `tokio` | at it, "`#[lithia::main]` takes tokio's attribute inside it, not beside it: write `#[lithia::main(tokio::main(flavor = "current_thread"))]`", spelling it as written |
| tokio's attribute written above lithia's, which then sees the plain function tokio made of it | "`#[lithia::main]` takes tokio's attribute inside it, not beside it: write `#[lithia::main(tokio::main(…))]` in place of both" |
| `start_paused = true` in tokio's attribute without tokio's `test-util` feature | "`start_paused` needs lithia's `test-util` feature" |
| A derived body whose value's type only the annotation fixes, as `node!(\|v\| v.get().iter().copied().collect())` under `let doubled: DerivedHandle<Vec<u32>>` | rustc's "type annotations needed" at the expression, with its suggestion to name the type, as `collect::<Vec<_>>()` (3.1) |
| A future a body returns that borrows what the body captures, as `node!(\|id\| client.fetch(*id.get()))` for `async fn fetch(&self, …)` | rustc's "lifetime may not live long enough", noting that a closure that implements `Fn` cannot let references to captured variables escape; await it in the body instead (3.1) |
| A returned future of another type than the node's written one, as `node!(\|id\| -> u64 { fetch(*id.get()) })` for a `fetch` of `u32` | rustc's "type mismatch resolving `<impl Future<Output = u32> as IntoFuture>::Output == u64`" at the value (3.1) |
| An attribute on the body's closure or async block | "node! does not carry attributes on its closure or block over; put them on the enclosing statement" |
| A name starting with `__lithia`, a hidden option an outer `node!` gives its fields' nodes included (3.2), as `node!(5u32, { __lithia_name: ("X", "app@x") })` | "names starting with `__lithia` are node!'s own" |
| `emit` of a name that is not one of the node's outputs, nor `node` | "`x` is not an output of this node", noting the outputs it has, or that it "declares none; `emit { node: value }` writes its own value" |
| `emit` in a source node's value that is no block, so no body, as in `node!(if c { emit { node: 1 } })`, or is in parentheses, or `lithia::emit!` anywhere | "`emit` writes a node's own value, `node`, and its outputs, and works only in the body of its node!"; `emit { … }` written outside any `node!` is rustc's "cannot find struct" |
| A body that emits `node` and returns a value of neither the node's type nor `()` | "this body emits its node's value as `u32`, and returns `&str`", at the value, labelled "expected `u32` or `()`, found `&str`" |
| `emit { node: … }` of two types in one body, or of another than the type written | rustc's mismatched-types error at the value, "expected `u32`, found `&str`", as for a returned value of another than the type written |
| An emit of a future whose value is of another type than the output's or the node's, as `emit { n: name() }` with `(n: i32)` | rustc's "type mismatch resolving `<… as IntoFuture>::Output == i32`" at the value, "expected `i32`, found `String`" |
| `emit { node: … }` where nothing says the node's type, as `emit { node: Default::default() }` alone, or beside a returned `()` | rustc's "cannot call associated function on trait without specifying the corresponding `impl` type", at the value |
| `emit { node: … }` in a named sub-graph whose host-node's type is not written (4.3) | "a named sub-graph's host-node holds `()` unless its type is written: write it after the parameters, as `\|n\| -> T (…)`, to emit `node`"; for a source host-node, "a named sub-graph's source host-node holds `()`, so its body emits no `node`; give the value an output of its own, or leave the `let` unannotated" |
| An output named twice in its list, or twice in one `emit` | "output `x` is named twice", and "`node` is named twice" for the node's own value |
| Braces after `\|x\| name` that hold what only a struct literal can | "a struct literal returned from a body is written in parentheses: `\|x\| (name { … })`" |
| An output without `init` whose type has no `Default`, unless a block that runs in the call is seen to emit it on every path (3.7, rule 5) | "this output may be read before it is emitted, and `T` has no `Default`", at the output, labelled "add `init: …` to its options", noting that an output is pending with `init`, or its type's default, until its body first emits it |
| Options given with a node as the value | "options apply to a node `node!` makes; a node given as the value is that node, with its own options", noting that a node in parentheses is stored as a value, `node!((handle), …)` |
| A node of fields given a body | "a node of fields has no body of its own; declare outputs to give it one: `node!((a, b) { … })`" |
| A field naming a field after it | rustc's "cannot find value" at the name: a field sees only the fields before it |
| A capture that is not `Send + Sync + 'static` | "`T` is captured by a node! body but is not `Send + Sync + 'static`", labelled "captured here", noting `Arc` for `Rc` and `Mutex`, `RwLock` or an atomic for `RefCell` and `Cell`. rustc shows only this message. |
| A field named twice | "field `x` is named twice" |
| A field or an output named `node` or `r#node`, which every handle reserves for its node, in every form that declares one: a node of fields and its nested sub-graphs, an output list, a host-node's one output written bare, `\|x\| node { … }`, with a visibility or a type, or after its own type, a source host-node's, an async one's and a named sub-graph's (3.3) | "lithia reserves `node` for access to a node's state, error and value: rename this field", or "… rename this output" for an output |
| A host-node's method called on a sub-graph or a named type, which its `node` has, as `rect.get()`, `rect.set(())`, `rect.id()` or `pos.path()` (3.7) | rustc's "no method named `get` found for struct `SubGraph<…>`", with its help "one of the expressions' fields has a method of the same name": `rect.node.get()` |
| A visibility on a dependency, a node option or an output option, as in `\|pub n\|`, `{ pub equals: … }` or `(low { pub init: 0 })` | "only fields and outputs take a visibility" |
| A type on an output's path, as in `\|b.c: T\|` | "a dependency on an output takes no type; it has the output's" |
| An output with a name and `:` but no type, as in `(low: 2)` | "expected the output's type after `:`: `name: Type { init: … }`" |
| An emit of an output of another type, as in `(low: u32, …)` with `emit { low: 0.5 }` | rustc's mismatched-types error at the value, "expected `u32`, found floating-point number", with the output's type "expected due to this" |
| An `init` of another type, as in `(low: u32 { init: "none" })` | rustc's mismatched-types error at the value, "expected `u32`, found `&str`", with the output's type "expected due to this" |
| A typed field whose form holds another type, as in `w: u32 = 2.5` | rustc's "type mismatch resolving `<SourceHandle<{float}> as Readable>::Value == u32`" at the form, "expected `u32`, found floating-point number" |
| A visibility that names no ancestor module, as in `pub(in crate::shapes)` or `pub(super)` at the crate root | rustc's "visibilities can only be restricted to ancestor modules" or "too many leading `super` keywords" |
| A field of a named sub-graph whose type is neither written nor said by its form, its value no name, as in `y: \|x\| …` | "a named sub-graph's fields spell their types: `y: Type = …`" |
| A field of a named sub-graph given by name, its type not written, where the name's binding says nothing of its node, as `y: made` with `let made = make();` | "`made` does not say which node the field `y` holds: `made`, at `file:line:column`, is bound to a value lithia does not read; write its handle's type, as `y: DerivedHandle<T> = made`, or for a source node its value's, `y: T = made`", the reason after the colon saying where the name is bound: "… is bound by a pattern", "… is a parameter whose type is not written", "… is of type `Count`, which is no handle lithia knows", "no `let`, parameter or field before it binds `made` in its item", "`made` is used inside `vec!`, whose bindings lithia does not read" or "`made` is followed through more than 8 bindings", naming the field's value; for an earlier field that holds a sub-graph, "… is a field that holds a sub-graph, which no other field can hold; name the sub-graph by a `let` before this `node!`, as `let inner: Name = node!(…)`, and give it to each field that holds it"; and for a view of a named sub-graph, `v: size.accessor()`, "the sub-graph of type `Size` gives its `accessor()` view, which no field holds; give the sub-graph itself, as `v: size`, whose view this type's view holds" |
| A field of a named sub-graph given by name, its type not written, where the name's binding says its node but not its value's type, as `y: doubled` with `let doubled = node!(\|n\| …)` | "`doubled` does not say the type of the field `y`'s value: `doubled`, at `file:line:column`, is a derived node whose value's type is not written; write it, as `y: T = doubled`", or "… is an async source node whose value's type is not written" or "… is a number without a suffix, whose type rustc infers"; under a handle written `DerivedHandle<_>`, "write it, as `y: DerivedHandle<T> = doubled`" |
| A field of a named sub-graph given an unnamed sub-graph by name, as `p: plain` with `let plain = node!(a: 1u32)` | "the field `p` holds `plain`, the sub-graph at `file:line:column`, whose type has no name; name it by its `let`, as `let plain: Name = node!(…)`" |
| A handle's type written at a field whose form makes another node, as `x: DerivedHandle<u32> = n` for a source node `n` | rustc's mismatched-types error at the value, "expected `DerivedHandle<u32>`, found `SourceHandle<u32>`", with the written type "expected due to this" |
| An output of a named sub-graph without its type, as in `(low: u32, high)` | "a named sub-graph's outputs spell their types: `high: Type`" |
| A named site in a module with no `lithia::types!()`, where the module neither declares nor imports its name | "`Pos` names this sub-graph's type, which `lithia::types!()` defines for its module; add `lithia::types!();` among this module's items", and for a leaf "`Count` names this node's type, …; add `lithia::types!();` among this module's items, or write the handle in place of `Count`, as `let count: SourceHandle<u32> = …`", or "as `-> SourceHandle<u32>`" for a function's value, the handle as its file says it, beside rustc's "cannot find type `Pos`"; in a file another includes from a module without one, "`Pos` names this sub-graph's type, which `lithia::types!()` defines for the module that includes this file, at `file:line:column`; add `lithia::types!();` to that module", in a build script's file no file of the package includes, "… defines for the module that includes this file; add `lithia::types!();` to that module, or to this file", and in a file two modules include, one with `types!()` and one without, "`Pos` names this sub-graph's type, and two modules include this file: the one at `file:line:column`, whose `lithia::types!()` defines it, and the one at `file:line:column`, which calls no `lithia::types!()`; add `lithia::types!();` to that module" |
| The `node!`s one named `let` may take, as the branches of an `if` or the arms of a `match`, that do not make one type | at the later `node!`, "`Pos` names the `node!`s at `file:line:column` and at `file:line:column`, the values one `let` may take, which make one type, but they differ: the field `w` holds `u32` in one and `u64` in the other; make them alike, or bind them by `let`s that name two types", the difference after the colon the first of: "one makes a node and the other a sub-graph", "one has fields and the other outputs", "one's host-node is a source node and the other's a derived node", "one's host-node holds `u8` and the other's `()`", "one's field `w` stands where the other has `v`", "only one has the field `h`", "the field `w` is `pub` in one and private in the other", "the field `s` holds a sub-graph in one and a node in the other", "the field `w` holds a source node in one and a derived node in the other", a nested field as `s.a`, and for leaves "one is a source node and the other a derived node" or "one holds `u8` and the other `u16`"; for the values one function returns, `fn pick(…) -> Pick`, "… the values one function may return, which make one type, but they differ: …; make them alike" |
| A named site a `macro_rules!` body writes, `let pos: Written = node!(…)` | "`Written` cannot name this sub-graph: it stands in the body of `macro_rules! make_pos`, which `lithia::types!()` does not read; write the `let` that names the type, and its `node!`, where the macro is called, among its input, or leave the `let` unannotated", or "… this node: …" for a leaf, beside rustc's "cannot find type `Written`" |
| Two sites of one module named `Pos`, sub-graphs or leaves | at `types!()`, "`Pos` names two `node!`s of this module, at `file:line:column` and at `file:line:column`"; at the later `node!`, "`Pos` already names the `node!` at `file:line:column`; name this one apart" |
| A sub-graph or leaf named like a struct, enum, union, trait or module its module declares | at `types!()`, "lithia::types!() generates the type `Pos` for the `node!` at `file:line:column`, whose `let` names it, and this module declares the struct `Pos` at `file:line:column`; rename one of the two"; at the `node!`, "lithia generates the type `Pos` for this `node!`, whose `let` names it, and this module declares the struct `Pos` at `file:line:column`; rename one of the two"; for a function's value, "whose function's return type names it" in place of "whose `let` names it", here and in the rows below |
| A sub-graph or leaf named like a type alias its module declares, `type Count = SourceHandle<u32>;`, with or without `types!()` in the module | at the `node!`, "`Count` is this module's own type alias of `SourceHandle<u32>`, at `file:line:column`, and the `let` of this `node!` names it: lithia defines the types of nodes itself, so write the handle in place of `Count`, as `let count: SourceHandle<u32> = …`, or remove the alias, and `lithia::types!()` defines `Count`", for a function's value "… and the return type of the function whose value is this `node!` names it: … as `-> SourceHandle<u32>` …", and without `types!()` "… or remove the alias and add `lithia::types!();` among this module's items, which defines `Count`"; at `types!()` alike, "the `node!` at `file:line:column`" for "this `node!`" |
| A sub-graph or leaf named like a name its module imports by name, `use x::Bar;` or `use x::Point as Spot;`, with or without `types!()` in the module | at the `node!`, "`Bar` is a name this module imports, `x::Bar`, at `file:line:column`, and the `let` of this `node!` names it: lithia defines the types of nodes itself, so write the handle in place of `Bar`, as `let bar: SourceHandle<u32> = …`, or give the `node!` a name of its own, and `lithia::types!()` defines its type"; for a sub-graph, which no handle spells, "… lithia defines a sub-graph's type only where its `node!` names it, so make `Spot` by the `node!` that names it and call that, or …"; without `types!()`, "… and add `lithia::types!();` among this module's items, which defines its type"; at `types!()` alike |
| A named site one of whose types' names another named site's types take, as `Pos` and `PosDto`, which both define `PosDto` | at `types!()`, "lithia::types!() generates the type `PosDto` for two `node!`s of this module: at `file:line:column`, whose `let` names `Pos`, and at `file:line:column`, whose `let` names it; name one of the two apart"; at the later `node!`, "lithia generates the type `PosDto` for this `node!`, whose `let` names it, and for the `node!` at `file:line:column`, whose `let` names `Pos`; name one of the two apart" |
| A named site one of whose views or trait is named like an item or import of its module, as `struct RectFields;` beside `let rect: Rect = …` | as for its own name, naming the view or trait, "lithia::types!() generates the type `RectFields` for the `node!` at `file:line:column`, whose `let` names `Rect`, and this module declares `RectFields` at `file:line:column`; rename one of the two", and at the `node!` alike |
| A sub-graph or leaf named like a type a glob import of its module brings in, `use other::*;` | rustc's "`Pos` is ambiguous" (E0659) at each use of the name, the site's annotation included, noting that it "could refer to the struct imported here" at the glob and "could also refer to the struct imported here", or "the type alias", at `types!()` |
| A module that declares `lithia_types` and calls `types!()` | at `types!()`, "this module declares `lithia_types` at `file:line:column`, the module in which lithia::types!() defines its types; rename it" |
| A named leaf whose value says no type: a number without a suffix, a closure or an async block with no type written, a name whose binding says none, or another value | at the value, "`5` does not say the type of `Number`'s value: it is a number without a suffix, whose type rustc infers; write it, as `5u32` or `5 as u32`" (`-2.5f64` and `-2.5 as f64` for a negative float); at the closure's parameters, "this closure does not say the type of `Closure`'s value; write it after its arrow, as `\|n\| -> T { … }`"; at `async`, "this async block does not say the type of `Fetched`'s value; give it an `init` that says it, as `{ init: 0u32 }`, or write the node's handle in place of `Fetched`, as `let fetched: SourceHandle<T> = …`"; "`made` does not say the type of `Bound`'s value: `made`, at `file:line:column`, is bound to a value lithia does not read; write its type where `made` is bound, as `let made: u32 = …` for a value or `let made: DerivedHandle<u32> = …` for a node", the reason as a field's (above); "`plain` is the sub-graph at `file:line:column`, whose type has no name for `Bar` to name; name it by its `let`, as `let plain: Name = node!(…)`"; and "this value does not say the type of `Called`'s value, as a literal with a suffix, a cast or a typed closure does; write one, as `5u32` or `x as u32`, or the node's handle in place of `Called`, as `let called: SourceHandle<T> = …`"; for a leaf its function returns, the handle is written in place of the return type, "as `-> SourceHandle<T>`" |
| A sub-graph that holds sub-graphs, where its module declares the module their types go in, as `Rect` and `mod rect` (4.3) | at `types!()`, "`Rect` at `file:line:column` holds sub-graphs, whose types go in the module `rect`, and this module declares `rect` at `file:line:column`" |
| Two sub-graphs of one module that take one node path, as two impls of one trait for one type | at `types!()`, "two sub-graphs of this module take the node path `<Shop as From<u32>>::from@stock`, at `file:line:column` and at `file:line:column`; bind one by another name"; at a named one's `node!`, "the sub-graph at `file:line:column` takes this one's node path, `make@pos`; bind one by another name" |
| Two names the types of a module define among its items that coincide, as the modules of `HttpServer` and `HTTPServer`, or `Pos`'s module and a sub-graph named `pos` | at `types!()`, "`http_server` is defined twice in this module: as the module of the types nested in `HttpServer` at `file:line:column` and as the module of the types nested in `HTTPServer` at `file:line:column`; name one apart" |
| Two nested sub-graphs whose names are one in PascalCase, as `a_b` and `a__b`, or one whose name is another's with a view's or the trait's, as `size` and `size_dto` | at `types!()`, "`pos::AB` is defined twice in `Pos` at `file:line:column`: as the type of the sub-graph `a_b` and as the type of the sub-graph `a__b`; name one of the fields apart", or "`pos::SizeDto` is defined twice in `Pos` at `file:line:column`: as the values of the sub-graph `size` and as the type of the sub-graph `size_dto`; …" |
| A `pub` sub-node of a named sub-graph whose name in PascalCase is `Self` or empty, or two whose names are one in PascalCase, which its trait cannot name apart | at `types!()`, "the `pub` sub-node `self_` of `Pos` at `file:line:column` has no associated type in `PosFields`: `self_` is `Self` in PascalCase, which Rust reserves; name the field apart", or "`PosFields` takes the associated type `AB` twice in `Pos` at `file:line:column`: for the `pub` sub-nodes `a_b` and `a__b`; name one of the fields apart"; the type is not defined |
| A nested sub-graph whose name in PascalCase is `Self` or empty, as `self_` or `__` | at `types!()`, "the sub-graph `self_` of `Pos` at `file:line:column` has no type of its own: `self_` is `Self` in PascalCase, which Rust reserves; name the field apart"; at the `node!`, "this sub-graph has no type of its own: …; name the field apart" |
| A type at a named site that names a generic parameter, `Self`, or a type declared or imported in an enclosing item's body | at `types!()`, "`T` is a parameter of `fn make`, which `Pos` at `file:line:column` cannot name: lithia::types!() defines it among its module's items", or "the self type of", "declared inside" or "imported inside" in place of "a parameter of" |
| A `Display` of the user's for a named type whose host-node's type is written, as `Till` of `\|n\| -> u32 (coins: u32) { … }` | rustc's "conflicting implementations of trait `std::fmt::Display` for type `lithia_types::Till`" (E0119) at `types!()`; a type whose host-node holds `()` has no `Display` of its own, and takes the user's |
| A named sub-graph's body that ends with a value of another type than `()`, its own type not written, as `\|n\| (coins: u32) { …; *n.get() + 1 }` | "a named sub-graph's host-node holds `()` unless its type is written: `\|n\| -> T (…)`", at the value, labelled "this value is not `()`", noting "write the host-node's type after its parameters, as `\|n\| -> u32 (a, b) { … }`, or end the body with `;`". rustc shows this `HasUnitHost` message. |
| A named site whose tokens are not its file's, as where a macro around the call rewrites them | "`Pos` cannot name this sub-graph: its tokens are not those its file has here, as where a macro around the call rewrites them, so `lithia::types!()` cannot define its type; write the call where no macro rewrites it, or leave its `let` unannotated", the last clause left out for a function's value |
| `lithia::types!()` inside a function, impl, trait or `const` | "lithia::types!() stands among its module's items, not inside a function, impl, trait or `const`: the types it defines are its module's" |
| A second `lithia::types!()` in a module | "lithia::types!() stands once in a module, and this module calls it at `file:line:column` already, which defines the types of all its named sub-graphs" |
| A typed field of a named sub-graph given a node by a name whose binding says nothing of it, as `y: u32 = made` with `let made = make();` | rustc's mismatched-types error at the value, "expected `SourceHandle<u32>`, found `DerivedHandle<u32>`" |
| A field of a named sub-graph given a reference to a value, as `x: &start` for `start: u32`, of which it makes a source node | rustc's mismatched-types error at the value, "expected `SourceHandle<u32>`, found `SourceHandle<&u32>`" |
| A field of a named sub-graph given a reference to a readable value that is no handle, as `y: u32 = read` for `read: &dyn Readable<Value = u32>` | "a named sub-graph's field holds a node's handle, and `&dyn Readable<Value = u32>` is neither a handle nor a reference to one", at the value, labelled "not a handle", noting "a field takes a `SourceHandle`, a `DerivedHandle`, an `Accessor` or a sub-graph, or a reference to one, which it clones". rustc shows this `HasHandle` message. |
| `lithia::types!(…)` with input that is not a visibility then outer attributes, an inner attribute and a visibility after an attribute included | at it, "lithia::types!() takes its types' visibility first, as `pub(crate)`, then only attributes, which it puts on every type it defines, as `#[doc(hidden)]`, or on one view's where a label names it, as `Dto: #[derive(PartialEq)]`; it reads the module it stands in" |
| `lithia::types!(pub(crate) #[doc(hidden)])`, a visibility no comma ends | at the attribute, "lithia::types!() takes a comma after its types' visibility, before their attributes, as `pub(crate), #[doc(hidden)]`" |
| A label in `types!(…)` that names no view, as `Values:` | at it, "`Values` names no view of the types lithia::types!() defines; label attributes `Own:`, `Accessor:`, `Setter:` or `Dto:`, or none for every view" |
| A label in `types!(…)` with no attribute after it, as `Dto:` before a comma or the end | at it, "`Dto:` labels no attribute; write those of that view after it, as `Dto: #[derive(PartialEq)]`" |
| A label in `types!(…)` after attributes with no comma between, as `#[doc(hidden)] Dto: …` | at it, "lithia::types!() takes a comma before a label, which starts a group of attributes of its own, as `#[doc(hidden)], Dto: #[derive(PartialEq)]`" |
| `#[cfg]` among the attributes `types!(…)` is given, in a `cfg_attr` too | at `cfg`, "lithia::types!() puts no `#[cfg]` on its types, whose impls it writes apart from them; put it on the call, `#[cfg(…)] lithia::types!(…);`" |
| A derive `types!(…)` is given for every view, unlabelled, of a trait no handle can have: `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash` or `Default` by any of the standard library's paths, or serde's `Serialize` or `Deserialize` by any path | at the trait, "handles can't derive `PartialEq`; put it on the values: `Dto: #[derive(PartialEq)]`", the trait as written; the derive's other traits are derived, and the values take all of it |
| A derive of `Default` that `types!(…)` is given labelled `Own:`, `Accessor:` or `Setter:` | at `Default`, "the views of handles lithia::types!() defines cannot derive `Default`, as no handle has a default; label it for the values' view, `Dto: #[derive(Default)]`"; the derive's other traits are derived |
| A trait `types!(…)` derives for a view whose fields' types lack it, as `Hash` labelled `Own:`, which no handle has, or on `Dto:` with a value that lacks it | rustc's error at the derive, as "the trait bound `SourceHandle<u32>: Hash` is not satisfied" or "binary operation `==` cannot be applied to type `Opaque`" |
| A getter of a named type's trait for a sub-node that is not `pub` | rustc's "cannot find method or associated constant `y` in trait `PosFields`" |
| `types!()` given no file, as under rust-analyzer's default protocol | the one error of 4.3, naming `RUST_ANALYZER_USE_POSTCARD` |
| `types!()` whose file cannot be read or parsed, or that stands where its file has no call | "lithia::types!() could not read its file, `file`", "lithia::types!() could not parse its file, `file`, to find the sub-graphs it names: at `file:line:column`, " and syn's reason, as "expected `,`", or "lithia::types!() is not where its file has it: it stands in a module's own source, at item position, not in what another macro writes" |
| A field of a named sub-graph read from another module where it is private | rustc's "field `y` of struct `lithia_types::Pos` is private" |
| In an output's braces, an unknown option, a repeated one, `equals` beside `no_equals`, or an option given a value of the wrong form | "`x` is not an output's option here; an output takes `init: …`, `resilience: …`, `disposed: …`, and `equals: …` or `no_equals`, once each" |
| An output that is never emitted and has no type, `init` or `equals`, as `node!(p: (n) {})` | "`n` is read as an output here, and the braces after it as the body, which never emits it, so it has no type: emit it, `emit { n: … }`, or write its type, `n: T`; options after a value are `{ name: value }`" |
| Where an output's name is expected, anything but a name | "expected an output's name, its options in braces: `name { init: … }`" |
| After a node's own type, anything but outputs and a block, or a block, as in `\|n\| -> u32 *n.get() + 1` | "after the node's own type come its outputs and a block, or a block: `\|x\| -> T (a, b) { … }`, `\|x\| -> T { … }`" |
| After a node's own type, a name or a block whose braces hold what only a struct literal can | "a struct literal returned from a body is written in its block: `\|x\| -> T { Name { … } }`" |
| A body whose value is not the node's own type, as in `\|n\| -> u32 (low) { …; "hi" }` | rustc's mismatched-types error at the body's value, "expected `u32`, found `&str`", with the type "expected `u32` because of return type" |
| A parameter list never closed by `\|` | "expected `\|` after the dependencies" |
| `emit` with `..` | "`emit` names the outputs it writes; it takes no `..`" |
| `emit` with a tuple member | "`emit` names outputs" |

### 4.7 Keyed creation

A keyed `node!` looks its key up before it creates anything, and compares what it would create with what the run just before gave the node it finds. Reclaiming a node for which both are equal costs a lookup and a comparison: no clone, no body and no run.

- *Lookup.* The creation asks the creator's holdover for a node that meets the conditions of 10.1, Keyed nodes, its policies included. Candidates are chosen by key hash, site, which decides every part of the node (5), value type, policies and edges, the parents and the sub-nodes read of each, under the creator's scheduling lock. Their keys, which run the key type's `PartialEq`, are compared after it is released, and a candidate taken meanwhile is looked for again. The answer is `CreateFresh` when no node was found, `ReclaimUnchanged` when nothing the node was made from has changed, and `ReclaimChanged` otherwise. A key is evaluated before the value it is given for.
- *What is compared* follows from what feeds the node (3.2):

  | Fed by | Compared |
  | --- | --- |
  | a value | the new value with the one the maker's run just before gave, by the node's comparator (6.4); not with what the node holds, so a `set` from outside stays. A run that gives the node nothing leaves nothing to compare with, and the next value is written |
  | a derived body, or an async block | what it captures, `self` and each dependency included |
  | a future | what the expression that makes it captures |
  | a block that emits and runs in the call | nothing for the block, which runs each time; each value it emits for itself, as above; its loads, which cannot be compared, by all that the block captures: every one starts again if any capture changed since the run just before |

- *Captures* are borrowed into change detectors before anything is cloned or moved, and autoref specialization picks the first comparison that applies to the capture's type:
  - a handle compares by its `id()`, so two outputs of one host-node are two inputs (3.3). Where the maker's own run evaluates the expression, as for a future or a block that runs in the call, a node it reads or passes on also counts as changed once it was written since, `update` and `modify` reading what they write; one it only writes, by `set` or `try_set`, counts by its `id()` alone;
  - a `PartialEq + Clone` value compares by value and keeps a clone;
  - an `Arc` whose target has no `PartialEq` compares by pointer and keeps the `Arc`;
  - a function's name, or another value that holds nothing, is the same while its type is;
  - anything else is opaque, keeps nothing and always counts as changed, so a keyed node that captures one reruns whenever its creator does, as an unkeyed child is rebuilt (Case BK).
- *What follows.* `ReclaimUnchanged` returns a new handle to the node as it is, which takes the creation's comparator. `ReclaimChanged` and `CreateFresh` go on to create as in 4.5, with the lookup's result, the key and what the change detectors kept. Creation then refreshes a `ReclaimChanged` node in place (10.1): a derived node reruns with its new body, an async block restarts (8), and an emit that changed is a write. A load that starts again replaces what a `set` wrote to its node, a `set` on another output of the block included. What a `macro_rules!` of the block names is no capture, so a load through it starts again only as what the block itself names changes. A load that is not compared as changed goes on, or its result stays. An emit to the node's own value from the code of such a load is the later write, and takes the place of a load the block has not started yet for that value. `CreateFresh` makes a new node that keeps the key.
- *The key of a node with fields* is given to each of them. A field's own key takes its place for that field, and where the host-node has none it stands for that field alone. Fields are looked up one by one, in the order written.
- Only the key's constructor requires `NodeKey`, so a key of the wrong type gets one error, on the key (4.6). A closure key `|row| row.id` is applied to the row's reference.

## 5. Node model

Every node holds exactly one value, plus a unique id, a phase word its state derives from, and its graph edges. The record (`Node<Chroma, Inputs, Outputs, Body, Keyed>`, `crates/lithia/src/engine/graph/node.rs`, its parts in `parts.rs`) takes one type parameter per part of `node!`'s syntax (3.1): the body's chroma, `Sync` or `Async`; its inputs, or none; its named outputs (3.7), or none; its body, `BodyAndValue<K>` with a derived node's code, `AsyncBlock<K>` with an async source's block, or `NoBody<K>`, which gives the value type; and its key (10.1, Keyed nodes), or none. What a node is follows from which parts it has, and no kind is stored: inputs make it derived, no body a plain source, a block an async source, outputs a host-node, and the value type `()` an effect. A part a node lacks takes no bytes, nor do the fields that follow it: only a node with a body has targets its body may write, only a node with inputs its parents, only an async source its block, only a keyed node its key. What every node shares comes first in the record, one struct per domain of responsibility, each a field of its own; the parts of the syntax follow, the body first, which holds the value, the comparator and the code or the block. The fields stand in the order written, so the shared ones and the value are at the same place in every record, whatever its parts: the scheduler, which holds nodes type-erased, reads the shared fields in place, a handle reads its node's value in place, and the other parts are reached by a call. Only a node with a body has a run state, an allocation of its own made with the node, which the node's scheduling lock guards with the rest of the scheduler record; a node without a body keeps an empty pointer in its place. The value sits in a cell behind a reader-writer lock, held only to clone or swap the `Arc`, so a write costs the same however many threads have read. A value of one of the 14 primitive types lives in an atomic word instead, and a value of at most 1 KiB that no reader holds is replaced or overwritten in place (11). A plain source has no code, and a derived node's is taken at disposal. An async source's block is one record: its code, which the run that starts it takes, as a block runs once; the propagation windows whose writes it leaves alone, where it was refused (7.4); and the lease of its captures (4.2). A write (7.3, item 5), a keyed refresh (8) and disposal replace the record whole, the first and the last with no block. The replacement alone moves the node's run id, under the same lock, so the id names the block in place from when it is brought, and what is kept for a block goes with it. Every node holds, by domain:

- identity, fixed as it is made: the `NodeId`, the writer identity it writes under (its id, or its lineage if a run created it, 7.4), its site, its policies (`batches`, `resilience`, `disposed`), its scope and its runtime;
- visible state: the stamp of its last change or reflow, the phase bits (`PENDING`, `FAILED`, `GHOST`, and `ERRORED` while it holds an error), its error, its change stamps and its state and error stamps, every node's (7.6), and its `changes()` channel;
- scheduling: the id of its current run, which a run's start moves, or an async source's block has from when it is brought; a write lock that serialises writers, and the scheduling lock (11.4) with the scheduler record it guards;
- lifetime: its anchor and capture counts, what keeps it until it comes to rest, support's self-reference and counts, the scoped flag, the writers that may write it, weakly, whether its creator has yet to decide it, the loads being polled and whether it can change no more (10.1, 10.5); for a node a run created, its creator, for diagnostics, its lineage (7.4), and the generation that holds it, by its creator, weakly;
- diagnostics: whether its first run has got under way (12).

The parts hold the rest: a node with inputs its parents, strongly, once each, and its edges, each a parent and the sub-node it reads of it, in a sorted list that numbers them (7.6); a node with a body the targets it may write, weakly; and a keyed node its key and value type.

The scheduling lock guards the node's scheduler record:

- entries: one per propagation window the node is framed in and no run has taken, in window order, each with its waiting set (the releases each edge still owes it, counted per edge), the writer set of the chains that reached it (7.4), the newest change stamp a release carried, the stamp to hand on when it settles, and its flags: a first run, a reflow or a forced run is due, the writer check cut it, it is runnable; whether its children were counted for its release (framed, or opened by an uncounted release, 7.2), and the written node at the head of the chain it came by (origin);
- the run slot: the run in flight and each propagation window it serves, with that window's writer set, its open tokens, whether the children were released, and the stamp to hand on; whether the run must restart once it has stopped, and whether it is a replacement still protected (7.3);
- the propagation windows a superseded run served, handed to the next run; whether a run task is queued; whether the node is still unseeded (7.1); the stamp when its last run started;
- its subscribers: the edges its children have to its sub-nodes, each child weakly and by id; what its runs created, held strongly as the generation, with its keyed nodes and the holdover apart (10.1), and weakly for `settled`; the nodes it wrote without an edge, for `settled` (11.3);
- the creations it gates (7.2), the propagation windows whose writes a derived node's next run leaves alone (7.4), and the flags `disposed` (10.4), releasing a stopped run's generation, and failed through its parents (9.2);
- its rerun-rate window (12); the count of propagation windows that became ready while it waited under `batches: WHOLE` (7.2); on the root of a chain, whether it is solo and the waves of its unframed writes (7.2, Framing); whether it owes a run it declined, what it keeps for parents it lost and the first polls of loads yet to end (7.2, 7.6, 10.5); and whether it has registered as a writer on its targets (10.1).

Each handle is a strong reference to its node, plus a count saying whether it is internal (4.2) and, for a handle a `move` body took over, the expansion's lease. Outside handles count in `anchors` and internal ones in `captured`; a leased one counts in `captured` until its lease ends and in `anchors` after. Only a drop of the last anchoring handle may settle the node (10.1). Each propagation window also records the writes runs delivered into it, as writer and written node, for cut reruns (7.4).

A starting run takes every runnable entry into its run slot. An entry may open for a propagation window a run still owes (7.2, Framing); when it settles, the run takes over its release, so at any time a node owes its children at most one release per window (7.3).

### 5.1 Identity and site

A node is identified by its `NodeId`, a process-unique number larger than its parents' and its creator's. Ids come from one process-wide counter: a node's creation happens after its parents' and its creator's, so its id comes later in the counter's order, which ids handed out in blocks per thread would not keep. Ids promise no other order: of two nodes that neither depend on nor created one another, either may have the smaller id, even when one task created both. `NodeId` order is therefore topological, and scheduling ties use it (7.2). Every node is unique: nodes created by a rerun are new nodes, except keyed nodes, which a rerun can reclaim whole, `NodeId` included (10.1, Keyed nodes). A reclaimed node has the parents it was created with, so `NodeId` order stays topological. Every handle gives its node's id as `id()` (3.3). An output, a node to whoever uses it (3.7), has an id of its own, taken when it is declared, before its host-node's; its readers' edges name it within its host-node, which is what runs (7.6).

For diagnostics, a node also points at its `Site`, one static per macro call site, shared by every node created there (4.3), and records its creator, the node whose body created it, if any.

### 5.2 Value

A value is never missing. A node whose value is there as it is made starts with it. Any other, an output not yet written included, holds its `init` or `K::default()` until its first value (4.4). `()` is a real, zero-sized value, so an effect without a return value can still be a parent.

### 5.3 State

The state derives from the phase bits in priority order: `GHOST`, then `FAILED`, then `PENDING`, else `Ready`. A ghost reports `Ghost` under `disposed: FAIL`, and masks as `Ready` under `MASK` and as `Pending` under `PEND` (10.5).

| State | `get()` returns | Entered when | Left when |
| --- | --- | --- | --- |
| `Ready` | the latest item | a source node is created with its value, a run produces an item or ends without one while nothing the node awaits is outstanding, the node is restored after its parents recover (9.2), or the node is disposed under `disposed: MASK`, for good | a new run starts, a run panics, its parents fail it (9.2), its runtime shuts down (11.3), or the node is disposed |
| `Pending` | the latest item | a derived node, one that awaits its value or an output not yet written is created, a run starts, including on a failed node, the node is given a load, once its first poll has ended (7.6), or the node is disposed under `disposed: PEND`, for good | the run produces an item, ends or panics, the value it awaits arrives or its load fails, or the node is disposed |
| `Failed` | the latest item before the failure | a run or a load of its own panics, its parents, or an output's host-node, fail it (9.2), or the node's runtime has shut down (11.3) | a new run starts, a write to a source node clears it (6.1), its parents recover without a run (9.2), or the node is disposed |
| `Ghost` | panics; `try_get` returns `Err(DisposedError)` | the node is disposed under `disposed: FAIL` | never |

An output has a state of its own. A run of its host-node's body is no run of the output: the output is `Pending` until it is first written, whether that value is equal to its `init` or not, and after that only while it awaits a load (3.7, rule 5).

The error is apart from the state (3.4). A failure stores it and sets `ERRORED` with `FAILED`. A run's start leaves `Failed` for `Pending` and keeps the error. A success clears it with `ERRORED`, unless the node stays `Failed`. The successes are an item, equal or not, a run that ends without one, a write to the node's own value, and a restore after its parents recover. The error and its bit change together under the error's lock, so a failure landing beside a success keeps both. A ghost keeps the error it had.

## 6. Writes and batching

A write is visible to every read immediately; only the reruns it causes wait for a batch boundary. The rule is the same in ordinary code and inside bodies.

### 6.1 Writes

- `set`, `update` and `modify` take the node's write lock, store the new value and record the node as changed in the current batch. A write to a source node is a run whose only item is the new value, so it supersedes, and is superseded, like any other run (7.3). It also clears a failure the node carried, such as one left by a panicked async block, and its error with it (3.4).
- `emit` does the same from a node's body, for the node's own value and its outputs, one name after the other (3.6). What it writes to its own node is an item of its run, not a run of its own, so a block's emits do not stop the block, as a write from outside does (7.3 item 5).
- A write to an output changes that output alone, and drops what it was awaiting. The host-node's body keeps running, and of a write and an emit the later to commit is kept (3.7).
- `load` hands a node a future, as an emit of one does. It is a write from where it is called: it drops what the node awaited, and its value is written when it arrives (3.6).
- `update(|old: &K| -> K)` runs its closure synchronously on the caller's thread, so the closure needs neither `'static` nor `move`.
- `modify(|v: &mut K|)` does the same through a mutable reference: it clones the current value, runs the closure on the copy and publishes the copy. Reads may begin at any moment, so the copy cannot be skipped; for large values a persistent collection (such as the `im` crate) makes it cheap.
- Any lithia write inside an `update` or `modify` closure, or inside an `equals` comparator, panics, through a thread-local flag, and so do `lithia::reflow` and `lithia::dispose`. Otherwise two threads updating A and B in opposite nesting order would deadlock on each other's locks. Reading nodes and creating nodes are allowed there, a source host-node whose body emits as it is created included (3.7 rule 4): its outputs are out of every other thread's reach until `node!` returns, so those emits take no lock.
- Only `modify` requires `K: Clone`, and only where it is called. `update` builds the new value from a reference to the old one, which readers may still hold.
- Values are replaced, never mutated where readers can see them. Interior mutability inside a value (a `Mutex` or atomic field) compiles, but bypasses lithia: such changes trigger no reflow.
- By default a value equal to the current one, by `PartialEq`, changes nothing; `equals` and `no_equals` change what counts as equal (6.4).
- Creating a node and calling `lithia::reflow` are recorded in the batch the same way. A node links to its parents the moment it is created (11.4); only its scheduling waits for the batch.

### 6.2 Batch boundaries

1. The end of a poll. In tasks started by `lithia::spawn`, `#[lithia::main]` or `#[lithia::test]`, on whatever runtime the tokio attribute they take starts, everything done during one poll forms a batch, delivered when the poll returns. A batch is everything between two `.await`s that suspend.
2. Bodies. Bodies run as lithia tasks, so the same rule applies. A body is polled until it suspends at an `.await`, and each suspension delivers a batch. A run's first poll therefore delivers into the propagation windows that started the run, and every later poll opens child windows (7.1). The batch is delivered after the poll returns, including when the poll wrapper caught a panic (9.1), so a body that panics still propagates the writes it made (Case AE).
3. `lithia::flush()`. Delivers the current batch at once; inside a body, as one child window per propagation window the run serves (11.3).
4. Blocking work. A `lithia::spawn_blocking` closure collects its own batch, delivered when it returns: inside a body whose run is still in flight, as child windows of the propagation windows the run serves, with the run's writer set; otherwise as an outside batch in the caller's scope. Nodes it creates go into its run's generation while the run's node lives, and get no creator once the node is closed or gone (10.1).

Tasks that lithia did not start, such as a plain `tokio::spawn` or a `#[tokio::main]` entry task, have no poll boundary lithia can see. There, each write forms its own batch: still correct, less batched. A node creation made inside an `update` or `modify` closure or an `equals` comparator is delivered when the closure returns, never while the write lock is held. Guarantees that rely on one batch, such as the single run in Case A, then need `lithia::spawn` or the lithia attributes. Writes made this way from inside a body also carry no writer set (7.4).

### 6.3 Explicit postponement

`lithia::defer(f)` runs `f` once the current batch's propagation window has settled. Called from a body serving several propagation windows, it waits for all of them. Child windows started by later polls are not waited for, so it never waits on async work. So `f`, like the code after a `flush()` (11.3), may run before a node whose input waits for an async run has started on the write (7.2). It needs no engine support of its own: it is a thin helper over the propagation window tree (7.1).

- `f` runs as a lithia task on the caller's runtime, or, when there is none, on lithia's defer thread, a single-threaded runtime started on first use, and starts a fresh propagation window with an empty writer set (7.4). It is therefore also the way to feed a value back into a cycle on purpose; a loop through it is unattributed and triggers the rerun-rate warning (12).
- A pending `defer` holds a token on the caller's scope until its task has delivered, so `flush()` in that scope also waits for deferred work (Case X). The token is returned however `f` ends: a panic is caught and logged at warn (12), and the writes made before it still land, as in a body (9.1); a function whose runtime shut down before it ran returns its token unrun.
- In a task lithia did not start, each write is its own batch, so `defer` attaches to the scope's most recent propagation window and fires after it settles, or at once when the scope has no open window.

Use it when a write must deliberately happen after the current propagation, instead of being visible to it.

### 6.4 Equality (`equals`)

By default a node compares each new value with its current one by `PartialEq`, when its value type has it, so an equal value changes nothing. The `equals` option replaces the comparator, and `no_equals` removes it:

```rust
let name: SourceHandle<String> = node!(String::new()); // compared by PartialEq
let user: SourceHandle<User> = node!(User::guest(),
    { equals: |a: &User, b: &User| a.id == b.id && a.version == b.version });
let tick: SourceHandle<u64> = node!(0, { no_equals }); // every write propagates
```

- The default is chosen where the node is created, from what the compiler knows of `K` there: `PartialEq` if `K` implements it, otherwise none. `()` is never compared, so an effect's runs keep reaching its children. In generic code, a `K` compares only if the function's bounds include `PartialEq`; `equals: lithia::eq` asks for it where the bounds don't show it.
- Where `K` is not yet known at the creation, as in `node!(None)` whose type a later `set` fixes, the default assumes `PartialEq`, and a type that turns out to lack it fails to compile, naming `EqualsByDefault`. Naming the type, as in `let conn: SourceHandle<Option<Conn>> = node!(None)`, or `no_equals`, avoids it.
- A comparison costs what `PartialEq` costs: a long `Vec` or `String` is compared in full on every write, which `no_equals` or a cheaper `equals` avoids. Floating-point values follow `PartialEq`: `-0.0` equals `0.0`, and a `NaN` never equals anything, so it always propagates.
- `lithia::reflow` reruns a node's children even when its value is equal (7.2), which is how a node with a comparator signals a change that `PartialEq` cannot see.
- `equals` takes `|old: &K, new: &K| -> bool`, where `true` means equal.
- `lithia::eq` is a ready-made comparator for `K: PartialEq` that requires the trait only where it is used.
- When a new value equals the current one, the node keeps its old value, `changes()` skips the new one, and nothing propagates. This holds for `set`, `update` and `modify` on source nodes, and for return values and emits on derived nodes.
- Because an equal value is discarded, a comparator that tolerates small differences (an epsilon) also swallows a series of small changes for good; compare identities or versions instead.
- An equal write is still a write. It clears the node's failure, drops what the node was awaiting and stops the block that feeds it, and the node is `Ready`. It only reaches no reader of the value. So `last.set(*last.get())` cancels what `last` is loading.
- If the comparator panics, a write panics in its caller and leaves the value unchanged, and an item from a run fails that run (9.1).

With a comparator, most write cycles converge on their own; the writer-only cut (7.4) remains the backstop.

## 7. Propagation

Six rules sum up how lithia runs. The rest of this section builds on them, and says which rule each part serves.

1. Every node is a stream of items; its value is its latest item.
2. Every write (`set`, `update`, `modify`, `emit`) is framed: before anything runs in it, its frame marks out its propagation window, the part of the graph the change can reach. Writes in one batch share a window.
3. A node runs at most once per propagation window it is framed in, and only once every parent framed in that window has settled.
4. An item equal to the node's latest item does not propagate.\*
5. A node's newer run supersedes its run still in flight; the older run's items are discarded.
6. Within a propagation window, a node that has already written on a chain settles unchanged rather than running again, so a write cycle ends where it began.

\* What counts as equal is the node's options' to set: `equals`, `no_equals` (6.4).

lithia propagates each batch through the graph: every affected node waits until its affected parents have settled, then runs only if one of them changed. Diamonds therefore run once with consistent inputs (rule 3), equal values stop propagating (rule 4), and a write cycle stops at the first writer that would run twice on one chain (rule 6).

### 7.1 Seeds and propagation windows

A batch's frame marks out its propagation window (rule 2). The batch seeds the window with:

- written source nodes, which propagate to their subscribers;
- new derived nodes and new async source nodes, which get their first run;
- `lithia::reflow` targets, which take a new version at once and run again (7.2);
- surviving children of a disposed node, which rerun (10.4);
- refreshed keyed derived nodes, which rerun with their new body and the writer set their creation carried (10.1, Keyed nodes);
- cut writers, which rerun once the propagation window they were cut in has settled, in a child window of it (7.4);
- nodes with input that waited for a run, which rerun once that run has emitted or ended, in a child window of the newest one the input settled in its scope (7.2);
- nodes that declined a run, which run once something reaches them again (7.2, Creator order).

A node seeded several ways runs once.

A new node does not run until the batch that records its creation is delivered: until then it is unseeded. It links to its parents at once (11.4), and may already open entries in propagation windows a parent still owes, but those entries wait for the seed. If a write is still under way at a parent's source without having been framed (7.2), the link frames it first. A node created mid-propagation therefore runs once, with its parents settled (Case N).

Propagation windows form a tree. An outside batch starts a root window. A run's first poll delivers into the propagation windows that started it, and every other delivery from the run opens one child window per window the run serves: a later poll, a `flush()` inside its body, or a `lithia::spawn_blocking` from its body completing while the run is in flight. A propagation window settles when it has no open entries left (7.2). `flush` waits for the caller's subtree to settle (11.3), `defer` for its own windows alone (6.3), and `lithia::testing::settled` until every run in a node's subtree, which follows its runs' creations and writes, has ended and let go of its node, and no write that can reach the subtree is still on its way to it (11.3).

A run is in flight from the moment it starts until it ends or is superseded. While in flight it is either active, meaning it is being polled, or suspended, meaning it is pending at an `.await`, another node's `changes()` included. A run releases its children at the end of its first poll, where it first suspends or ends (7.3), and closes its entries once it has ended or is suspended.

### 7.2 Scheduling

Dependencies must exist before the node that uses them, so the dependency graph is acyclic, and a node's `NodeId` is larger than its parents' (5.1), so `NodeId` order is a topological order. Every cycle is a write cycle, handled in 7.4.

Each node has a phase word, which says among other things whether a run is in flight, and a version: the stamp, from one process-wide clock (11.4), of its last changed item or of its last `lithia::reflow`, taken when reflow is called. `equals` therefore decides what counts as a change (6.4). A node also holds one entry per propagation window it is framed in, open from the moment framing reaches it until it settles that window or a run takes it over.

One obligation per propagation window (rule 3). A node owes its children at most one release per propagation window for its runs: an open entry, or a run holding that window unreleased; an entry opened while the run still owes the window hands its release to the run. This is what keeps a join glitch-free when a writer is framed again in a propagation window its run already serves (Case T). A source node owes one release per delivery that writes it. A release is under way from the moment it is gathered until each child has it, and the node may be framed again in the propagation window meanwhile, so a child counts in its entry the releases each parent owes it and is ready once it has them all, keeping the newest change any carried. A counted release reaches exactly the children its framing counted (11.4); an uncounted one is described under Framing.

- Framing (rule 2). When a node changes, each edge to it opens its child's entry for that propagation window, waiting on that edge, and so on downstream, so a diamond's join waits for both paths. When framing reaches a node that already has an entry for the propagation window, it sets that edge's bit and stops: the node's subtree is framed already. A node whose run still owes the propagation window opens an entry but frames no further, since its children already wait on it. The whole downstream region of a batch is framed before anything in it is released, except below a solo source, one with no node below it that has two edges or `batches: WHOLE`. An outside batch that only writes (no reflow, creation, rerun or keyed refresh in it) does not frame its writes to solo sources. Each such write records a wave on its source, and its release is uncounted, since no entry counts on it. The releases alone order the region, because each of its nodes has one edge and none can be reached except through the source. A framing walk that meets an entry or a run opened by an uncounted release frames on below it and decides that entry again. A seed (7.1) opens its node's entry, then frames the node's children: no step decides that entry until the seed has framed them, so a run that another delivery or a cut writer's rerun starts on the node never releases a child before the child waits on it, which would leave the propagation window, and `flush`, waiting for ever. A node linked under a source whose write is still under way, or a seed landing in the region in that propagation window, frames the write again from the source first (Case N), and the write then stands as if it had been framed. The wave stays recorded on its source until its propagation window settles. A node with two edges, two parents or two sub-nodes of one, or with `batches: WHOLE`, ends the cut-off of its parents' sources for later writes.
- Releasing (rules 3 and 4). Every release names the propagation window it serves and carries a change stamp: the parent's version if it changed, the stamp of a reflow, or 0. A counted release reaching a child with no entry in that propagation window, or owed nothing by that parent there, is ignored. An uncounted release opens a child's entry in three cases. The change it carries is newer than the start of the child's last run. Or the change is older than that start, so that run read it, and either a run of the child still owes a propagation window or the child's version is newer than the change. Or the child's resilience sees its parents' failures (9.2). In every other case the release is ignored. So an equal value stops at the first node, and so does a child whose last run read the change and kept its value. A release reaches each edge to the node, and an edge takes only the change of the sub-node it reads (7.6).
- Running (rule 3). When an entry's waiting set empties, the node becomes runnable for that propagation window if a release in it carried a change stamped later than the start of the node's last run; anything stamped earlier was already visible to that run (11.4, step 5). A new node's first run, a reflow and a forced rerun (a disposed parent, a cut writer's rerun, a node recovering from failed parents after a change) are runnable whatever the stamps say. All entries runnable at once coalesce into one run, which takes over their entries (7.3). Every release, and every seeding of a first run or a refresh, first applies the writer check (7.4): a node whose writer identity already wrote on the chain in that propagation window is not released to run (Case P).
- Settling unchanged (rules 4 and 6) is the only other way an entry closes: the node closes it and releases its subscribers for that propagation window, passing on any stamp it carries, with its own version unchanged. If the node's run still owes that propagation window, the entry instead hands its writer set and stamp to the run, which releases once (7.3). An entry whose change is older than the start of the node's last run, which therefore read it, is not settled while that run has not released: it joins the run, which releases its propagation window with its first item or when it ends, so `flush` and `defer` wait for the value that includes the change. If that run was superseded and has handed its propagation windows over, the entry joins the handover, and the successor releases it. Once the run has released, the entry settles with the node's current version as its stamp, so its subscribers test the change in turn. A body reads its parents while it runs, so a run may read a change stamped after it started. An entry that a run takes over or joins, and whose change is older than the node's version, therefore releases with at least that version. A rerun that computes an equal value then still reaches the subscribers that have not run on the value that read the change. An entry settles unchanged in four situations:
  - no release in the entry carried a newer change, so equal values and runs that produced nothing stop there (Case R);
  - the writer check refuses the node (Case T): the node is a cut writer, and reruns once the propagation window has settled, leaving alone what it wrote there (7.4);
  - the node can no longer run, because it was freed or disposed, its weak reference cannot be upgraded at release, or its runtime has shut down, including when its run is aborted for one of these reasons;
  - the node is due, but waits for a run that has released (During a run): it reruns in a child window once that run has emitted or ended.
- During a run (rule 5). Framing never disturbs a run in flight: a later propagation window opens its own entry. Only when an entry becomes runnable with a change, a first run or a forced rerun while a run is in flight is that run superseded (7.3, item 4), and the new run serves the runnable entries together with the old run's, so a restart never reads a half-propagated join. This holds whichever propagation window the entry belongs to. An entry runnable only for a reflow does not supersede: it waits for the run in flight to end. Nor does any entry while the run in flight is a replacement that has produced no item yet (7.3, item 4). A run has released once its own first poll has, and with it every propagation window it took over; one that took over only windows its predecessor had released has released nothing until then. What waits for a run that has released waits for what the body awaits, which `flush` never does (11.3), so its entry settles at once, unchanged, or as the run releases if it came due before. The run keeps the input, as one record for each scope: the newest propagation window it settled there, the writer sets of all its entries, the newest change stamp they carried, and what they were due for besides. Once the run has emitted or ended, whichever lets it go (7.3, item 4), the node is seeded for a rerun in a child window of that propagation window, on the chains the input came by, with that stamp and those reasons. So a run that started after the change meanwhile absorbs it, as it would have the entry's, and a parent's failure treats the rerun as it would have treated the entry (9.2). If the run is superseded first, its successor starts after that input, so it serves it: it takes that propagation window over as one released already, with those writer sets, which join those of every propagation window it takes over in the scope, as the input may have come in any of them. An entry that waits for a run that has not released, or that is being stopped, stays open, as the run's first poll, its successor's or its end comes without waiting for any result; settling it would let a join of synchronous nodes run on half its inputs.
- Resilience. A parent entering `Failed` fails each child whose resilience now gives way, without running it. A parent leaving `Failed` is a change of state that only children under `resilience: PARTIAL` or `NONE` see: each such child whose parents no longer fail it reruns if its last value no longer matches its inputs, or for a `lithia::reflow` asked of it, and is otherwise restored, unchanged, to that value; its own such children recover the same way (9.2, Case BT).
- Creator order. A node its creator holds (10.1) does not start a run while the creator may still replace or keep it: while the creator has an entry it has not decided, a run it is about to start or restart, or a run under way that has not yet reclaimed the node. The node waits, registered with its creator, and starts again once the creator has settled, started, ended or let go of it. A node its creator or support (10.1) let go of, and that no anchor, capture or child reaches, declines a run: all that keeps it alive is a task still running it, or ending its run, or a reader not kept yet (3.4), and it is freed with the last of those (Case AT). If an anchor, a capture, a child or support reaches it again first, its last value no longer matches its inputs, so it owes the run it declined. It runs on the values of that moment, unless a run that started since has served it, and in the scope where it was reached, whose `flush` waits for it; where support reaches it as another thread's trial (10.1) holds it, in the scope of that thread, which settles it. So an old child never runs once more on the input that replaces it, a superseded run's creations wait for the restart that lets go of them, and a keyed child runs only with the captures its creator gives it (Case BR). The order holds for every creator the propagation window has reached when the child's run would start; a creator reached only later, through a write made during the window, cannot stop a run already under way. A run under way does not hold back what it created or reclaimed, so a body can await its own creations.
- `batches: WHOLE`. Such a node starts no run while one of its entries waits: the last propagation window that reached it to become ready, to settle or to join a handover starts one run that serves them all (8, Case BV). Once 64 propagation windows have become ready while it waits, it runs on them as under `batches: PARTIAL`, and warns once per site (12); the count restarts with each run, and when the node has no entries.
- `lithia::reflow` raises the node's version when it is called and starts one more run after any run in flight, without superseding it. A derived node reruns; a source node has no body, so it re-emits its value: its children are released with the reflow's stamp. A reflow that waits for a run which has released settles meanwhile (During a run), so its children rerun at once, on the value the node has, and again if the later run changes it. In both cases the node's children rerun even when `equals` judges the new item equal; a source node's reflow sends nothing to `changes()`.
- Generations. Deciding a node's next run with no run in flight releases its generation (10.1); the release's settling, then its drops, happen after the step's releases and before its spawns, so an idle old child decided in the same step is freed before its task exists.
- Ties are broken in `NodeId` order.

### 7.3 Runs and items

1. A node released to run (7.2) starts a run on the runtime where it was created (11.3), taking over its runnable entries, together with any propagation windows a superseded run handed over, and recording them as the windows it serves (5). The start releases whatever its node's generation still holds (10.1). Every run is a stream of items (rule 1): a body produces its emits, of its node's own value and its outputs', each a write committed when it is made, and the value it returns, if any, as its last item (3.6, 3.7). An async body may suspend at any `.await`.
2. Items produced in a run's first poll, before its first suspension or its end, belong to the propagation windows it serves. At that moment the worker running it delivers the poll's batch into those propagation windows, framing the downstream region of its writes (7.4, 11.4), and releases every node waiting on it, except in a window where the node has meanwhile opened an entry: that entry then owes the release and inherits the run's stamp and writers (7.2). A changed item raised the node's version; a run that produced nothing, or only values `equals` judged equal, leaves the version unchanged, so its children see no change. The run closes its entries once it has ended or is suspended (7.1), and keeps their writer sets until it ends (7.4). A run that ends at its first poll ends before the releases its poll gathered are carried out (11.4, step 6), so another thread may find its node idle, with no run in flight, while its release is on the way. Its propagation window stays open until the release has reached the children, so `flush` does not return meanwhile.
3. Items produced later arrive in a later delivery, which opens child windows (7.1). The node's own new item is framed and released there like a write, with the writer set of the propagation window each child descends from, which does not include the node itself.
4. Supersession (rule 5). When a new run of a node is due while one is in flight, because an entry became runnable (7.2) or a source node was written (item 5), the old run is superseded: lithia sets its cancel flag and wakes it. An async run is aborted when its current poll returns; a synchronous one is left to return and its result is discarded. Every item, an emit or the value a body returns, checks the cancel flag and the run counter under the write lock before its comparators run, and again before it lands, then under the lock a keyed refresh replaces a block under too (8). So a superseded run can never publish an item, and neither can a block replaced while its value was compared. Each run has a control of its own, which holds its cancel flag, so a superseded run's flag reaches no other run. An item published before the run was superseded keeps its stamp: the run that takes over the propagation windows releases with it, so the children see the change even if the new item is equal, and a later item is delivered as usual. So does the stamp of a state or error the superseded run's first poll stabilized, having published an item (7.6), whichever is newer. The batch of the old run's last poll is still delivered, so writes it made stay applied, as after a panic (9.1). A superseded run's stop is not its end, so it is no success (3.4): an async source block a write stopped leaves its node to the write's success, and one a keyed refresh stopped is superseded as any run is, whether it had suspended or was still in its first poll. Nothing shows until its successor decides: a `Pending` node stays `Pending`, error and all, until the new block's item, and a `Ready` or `Failed` one stays so, with its last value, until the new block's run suspends (7.6, 8). The propagation windows the old run served pass to the new run, which starts once the old one has stopped; what the old run created stays in its generation until then, and is released before the new run is spawned. A new run that took over a superseded run's propagation windows is protected until it has landed and released an item: an entry that becomes runnable meanwhile does not supersede it, but waits, coalescing with any later ones, and runs after it ends or, for a body that emits, its node's own value or outputs (3.6), supersedes it at the end of the first poll that emitted, after that poll's release (item 2) and whether or not the values it emitted changed (3.7 rule 3). Once the run's first poll has released, such input holds no propagation window open while it waits (7.2, During a run), so neither `flush` nor `defer` waits for what the body awaits. An emit commits at once all the same, and every later emit of the poll, and the value it may return, lands too, whether the input came before the poll's first emit or after it. A node under input faster than its body therefore still reaches its children, a whole poll at a time and at most one input behind, and a body that never ends is supersedable again once a poll of it has emitted (Case BS). While a protected run finishes, its creations run on newer input like any node, and the run after it decides them: holding them back could deadlock a body that awaits its own creation.
5. A write to a source node is a run that produces the written value as its only item and finishes at once; an equal write is no run at all (6.4). An async block feeding a source node is a run like any other, so a later write supersedes it by item 4 (section 8), and its generation is released once it has stopped (Case AQ). The write replaces the block with none and succeeds in one step, under the block's lock, and a run takes its block and enters `Pending` in one step under that lock too. So a write comes before the start, which then finds no block, or after it, and the write's success clears that `Pending`: a stopped block never leaves its node `Pending` after a write. A write stops the block it overtook alone: the writer stops the running block once its write has landed, and leaves alone one a keyed refresh has started since, as the node's run id, which the write moved past the old block's run, tells. A write to an output of a host-node is no run of the node: it changes that output alone and stops nothing (3.7 rule 4).

### 7.4 Writes during propagation

Every run carries a writer set: the nodes that wrote to another node, or called `reflow`, on the causal chains that led to it. Producing its own items never makes a node a writer. A write from body W to a source node T is always applied, and T's subscribers are routed against C, that writer set plus W itself (diagram below).

![write routing · 2 decisions, 4 outcomes](write-routing-v0.4.0.png)

A subscriber already in C settles unchanged (rule 6); any other subscriber runs, joins the entry it already holds in that propagation window, or supersedes its run in flight.

Only nodes that already wrote on the chain are skipped. A pure node inside a loop reruns and ends up consistent (Case M), and so does a sibling outside it (Case H). The same check applies at every later step, not only to T's direct subscribers, so an unconditional write-back through a memo stops too (Case P).

- A subscriber of T sees T's new version (7.2) and carries C into its run, including when it runs again after finishing.
- Creating a node is not a write, but it continues the chain: a new node's first run carries its creator's writer set, without the creator, so that a child can feed its creator, as a loader filling a cache its creator renders does (Case U). A node a run creates writes under its lineage rather than its id: an identity named by its creator's writer identity, its site, and its key, or else its place among that site's creations in the run. The same creation in the creator's next run has the same lineage, and the writer check also applies when a first run or a refresh is seeded, so a loop that returns through node creation is cut like any other (Case S). Siblings made at one site, the same site under another creator, and other keys all stay apart. Lineages are exact, never hashed: each lineage records which lineage every place or key at every site was given by the last run that ended without a successor, under any node writing under it, and by the runs since; a creation found there takes that lineage, and any other gets a new one from a counter that never repeats. Keys are compared by equality, with no lock held, so keys that hash alike stay apart. A recorded lineage lives while a node writes under it or its creator's lineage records it, so the next run finds it even after the node itself was freed, as a released generation is before that run starts.
- Disposal is not a write either: the survivors of a disposal rerun with an empty writer set, so nothing can cut them (10.4).
- Writer sets accumulate per node within one propagation window, in the node's entry for it (7.2), and close with the entry. Within a propagation window a node's set only grows, as the union of every set that reaches it in that window. Meshes such as n-way bindings therefore cost about n² runs instead of one per path, and a writer from an earlier item is never cut on a later one (Case Q).
- A run serving several propagation windows keeps each entry's writer set apart: its writes are routed once per window, and a subscriber is cut only in the windows where it already wrote. Input that waited for a run (7.2, During a run) is the exception: its writer sets are joined within each scope, and a run that replaces the one it waited for adds them to every propagation window it takes over in that scope. A subscriber may then be cut in a window where it did not write; like any cut writer it reruns once that window has settled.
- A run keeps its entries' writer sets until it ends, even after closing the entries, and each child window it opens inherits the writer set of the propagation window it descends from. A superseded run hands its writer sets to the run that replaces it. Propagation windows therefore stay a tree, and loops through async nodes terminate.
- `lithia::reflow(&node)` counts as a write: called from the node's own body, the node itself is in C and does not rerun, but its children do (Case W).
- Writer sets follow a run's own work, meaning its deliveries (7.1). Detached work starts fresh: `lithia::spawn`, `lithia::defer`, `Drop` code that lithia runs (10.3), a plain `tokio::spawn`, a thread or a channel all deliver outside batches with an empty writer set, so a loop through them is unattributed. So does a `lithia::spawn_blocking` that completes after its run has ended or been superseded; blocking work cannot be aborted.
- Every cycle passes through a write, and each writer identity appears at most once per chain within a propagation window, so attributed loops terminate. Unattributed loops, through detached work, may run indefinitely; a node rerunning faster than a configurable rate gets a warning (12), never a failure.
- A cut writer reruns once the propagation window it was cut in has settled, in a child window, seeded on the cut entry's chain without itself. Its run leaves alone every node its lineage wrote, or reflowed, in that propagation window or a window it descends from: such a write or reflow returns as if equal. What to leave alone is read when that run starts, not when the cut is decided: a write from the writer's own `spawn_blocking` can be cut, and its window settle, while the poll that spawned it still holds earlier writes it records only when it ends (Case AA). It therefore ends on its settled inputs whichever writer of a cycle was cut, and a rerun that is cut again reruns once more with more left alone, so the reruns end (Cases T, BU). An async source block runs once (8): one refused in a propagation window has no rerun if it has started from another window by the time that one settles, or if a write has overtaken it or a keyed refresh replaced it. What a block's rerun leaves alone is kept with that block and goes with it: a block that replaces the one refused is not rerun for it and writes as any first run does. A rerun its node's parents fail instead (9.2) never runs, and what it was to leave alone is dropped: the node's next run, once its parents recover, writes as any other. The rerun is also due for whatever reflow or forced rerun the refused entry was due for, so those outlast such a failure as they do uncut. Cuts are logged (12): at warn when the writer holds a value, at debug for an effect, naming the written node at the head of the chain.
- With `equals` (6.4), most loops converge before the cut is needed.

### 7.5 Determinism

Scheduling ties are broken in `NodeId` order, which is topological; between nodes that neither depend on nor created one another, that order is unspecified (5.1). Whether a write joins, restarts or reruns a subscriber depends on timing. Concurrent runs may also observe each other's writes, from the moment they are made (8). Which writer of a cycle is cut may depend on timing, but every cut writer reruns on the settled values (7.4), so a cycle's final values do not. Outside lithia tasks, how far a top-level node's first run gets before support frees an unreachable node depends on timing; the first-run warning reports one that had not got under way (10.1, 12). All of this is accepted.

Consistency is an eventuality and the graph may never settle. A graph may loop for as long as the program likes, but a loop is explicit: it comes from dependencies the body names, as all reactivity is explicit (3).

### 7.6 Outputs and sub-nodes

Nodes are nodes, and so are sub-nodes. Every node has sub-nodes: its own value, its state and its error, and a host-node's outputs (3.7) or the parts a crate gives a node (Access, below). Each has a change stamp of its own, the stamp of the last change that named it (11.4, step 5), and subscribers of its own: a child's edge names the node and the sub-node it reads, as it names any parent, so a node reading three outputs of one host-node has three edges to it, and one reading a node's state an edge to that state. A child does not discern what a parent's sub-graph is: it reads a host-node's output, or any node's state or error, as it reads any other parent. The host-node stays one record, which holds its outputs: each output's value sits in a cell of its own beside its change stamp, and an output's handle is the host-node's with the output's index. The node's version is the newest change of its values, its own value or a part; a node with neither outputs nor parts has its own value alone, whose change stamp its version is. An `emit`, or a write to a source output, names the outputs it writes, and only those are compared, each by its output's `equals` (6.4). A write of the whole value of a node a crate gives parts is compared by a diff that names the parts in which it differs, and naming none means equal; a part it names past the node's changes nothing. A node may have any number of outputs (3.7 rule 6), each with its own change stamp, and a diff tells at most 64 parts apart. Crates built on lithia also reach sub-nodes directly, through `node!`'s hidden `__layer` option and an access module (below).

- Edges. A child's edges are its dependencies, each to one sub-node: a node's own value where it names the node itself, an output it names (3.7), a node's state or error where it depends on its `node.state()` or `node.error()` (3.4), or each sub-node its crate names for that dependency. Two dependencies on one sub-node are one edge. A part a crate names of a node without it is that node's own value, as is a dependency a crate names nothing for.
- Releases. Framing and releases reach edges (7.2): a child with several edges to one parent waits on each, is released on each, and runs once, as with several parents. A run may change any of its node's sub-nodes, so its release, framed, counted and owed as in 7.2, reaches every edge to the node. A write to a source node that no async block feeds goes further: it frames and releases only the edges to the sub-nodes it changed, when it is first framed and when it is framed again (7.2), so a reader of other sub-nodes is not visited at all. A write to a plain source node, which has its value alone, reaches the edges to its value alone, and an output's first write the edges to its host-node's state too (3.7 rule 5). A write to any other node stabilizes its state and error (State and error stamps) and reaches every edge. An edge takes the change stamp of the sub-node it reads, capped at the release's stamp, or nothing if that change came before those the release brings and the child's last run started after it, which therefore read it. So a child runs for a change of a sub-node it reads and for no other. A release brings what its poll or its batch changed, which may be several changes, each with a stamp of its own: a poll's emits commit one by one (3.7), so a child's run may start on the first before the last commits. That change is handed to the child all the same, and its entry closes as any whose change was absorbed (7.2, Settling unchanged): it joins the run that read the change while that run has not released. A node thus runs only once every parent framed in the propagation window has settled, and a join of readers of different sub-nodes stays glitch-free. A release that hands on the changes of a superseded run, or of a run that ended before the entry closed, names only the newest of them, so any sub-node's last change counts as one it brings. An entry whose releases carried only changes of other sub-nodes settles unchanged, so `flush` and `defer` do not wait for the readers of sub-nodes a batch left unchanged. A child recovering from failed parents (9.2) tests the change stamps of the sub-nodes it reads the same way.
- Reflow. `lithia::reflow` moves every change stamp, so every reader of the node's values reruns; a reader of its state or error reruns only if the reflow's run changes it.
- State and error stamps. Every node's state and error are sub-nodes of it: their change stamps, the state stamp and the error stamp, mark the last changes of the state (5.3) and the error (3.4) it stabilized for its children. This is flicker suppression: whenever the node releases its children, for a write, an entry settling, a run releasing its propagation windows or ending, or its disposal, it stabilizes its state and error, comparing them with those last stabilized, and its readers see only what is stabilized (3.4). An output's first emit or write moves the state stamp too, with the output's own stamp and after the output is marked emitted, though nothing stabilized changes: it ends the output's own `Pending` (3.7 rule 5). A source node that no async block feeds is `Ready`, with no error, until its disposal, so its writes compare nothing. A state of the kind last stabilized, with no error now or then, is found unchanged without taking the lock that keeps what was stabilized (11.4, step 1). An error, which may change while the state's kind stays, as when a node fails anew or a rerun keeps its error while `Pending`, is compared under that lock. Under it the state and the error are read again: a stabilization that read them before another's change and recorded them after it would leave stabilized what the node no longer holds, and the node's return to what was recorded would never be stabilized. While a stabilization holds the lock, the copy compared without it is marked busy, so a stabilization whose change the one under way may have missed takes the lock after it and stabilizes its change. What is stabilized is stored before its stamp is taken, as a value is before its version, so a run whose `ran_at` is at or above the stamp reads it (11.4, step 5); the copy stays busy until the stamp is set, so a stabilization that finds the state stabilized already finds its stamp too. A write's release carries the newest stabilized stamp, not only the one its own stabilization took: a run of the node ending on another thread with nothing left to release may stabilize the write's change first, and a child that read the state before that stabilization takes the change from the write's release. Readers read what was stabilized (3.4), where a value is read as written, a difference tolerated for now (14). Each stamp moves alone, for a change of what it stamps: a rerun after a failure moves the state stamp, failing anew from `Failed` the error stamp, and a failure or a success both; the release carries at least the newer. Only edges to a stamp's sub-node see its change: a reader of the state reruns for no change of the error, a reader of the error for none of the state, and every other edge reads a value, so a change of state or error reruns no reader of the value. A child recovering from failed parents tests those stamps as it tests change stamps. A node's `Pending` is stabilized from its creation until its first item, and after that once a poll leaves a run that nothing has superseded suspended or between items, until an item, a failure or the run's end clears it, a restart that takes the run's windows over included. Until then a run's `Pending` passes, and the node, which holds neither what it last stabilized nor `Ready`, stabilizes nothing, whatever it releases meanwhile; so a synchronous run's `Pending`, which no poll leaves, is never stabilized. A run superseded within its first poll before it published anything leaves its `Pending` passing whether that poll ends or suspends, a block a keyed refresh replaced among them (8): its node shows what it last stabilized until its successor suspends, publishes, ends or fails. Whether a `Pending` is stabilized is a bit of the node's phase beside `PENDING`, set under the scheduling lock and cleared with `PENDING`, so every stabilization decides what it stabilizes from the phase alone. A ghost's stabilized state is what its state reports (10.5). A reader of a state or error stamp is still failed through its parents under `resilience: PARTIAL` or `NONE` (9.2), like any child.
- Access. A crate built on lithia reaches sub-nodes through a module of its own: lita's gives a node parts told apart by a diff, and names the sub-nodes each dependency reads, each an edge. Each module is named `__<crate>_access_<hash>`, compiled only with lithia's Cargo feature `<crate>-access` and hidden from the documentation. The hash is that of the outline of the module's surface: its public items, their doc comments and the values of its constants. Any change to that surface renames the module, so a crate that names the old one fails to compile; `lithia::__<crate>_access!("<hash>")` imports the module as `lithia_access`, or fails naming both hashes. The modules are lita's, behind `lita-access`: lita, the signal-processing variant (16), may need sub-nodes beyond outputs; and linbo's, behind `linbo-access`, which holds the hook its named types implement (4.3). Each stays while its crate built on lithia does. Sub-nodes beyond outputs and these modules are exempt from semantic versioning (README); outputs are not.

## 8. Pending and async

Every run is asynchronous; a synchronous body is one that resolves at once. A pending node never blocks the graph: it keeps its latest item, its children run on that item, and its next item starts a child window (7.1).

- A node is `Pending` from the start of a run until the run produces an item or ends. Readers and children keep using the latest item meanwhile.
- A run releases its children at the end of its first poll, where it first suspends or ends, so they run optimistically on the latest item (7.1, 7.3).
- A write cycle stops at the first writer that would run twice on one chain. An async node that does not write is not a writer, so it reruns once and its value catches up.
- Supersession works as in 7.3, item 4, so a node whose input outpaces its body still makes progress: the run that replaced another finishes, publishes its first item or emits in a poll that suspends, before new input replaces it (Case BS).
- A derived body is async when it awaits, is an async block, has a future for its value or is written `async |…|` (3.1), and these run alike: each run in a task of its own, `Pending` from its start until its item, shown so to readers of the state once the run suspends (7.6), superseded by new input, the node starting with `init` or `K::default()`, its outputs pending until emitted (Case CN).

**Async source nodes (`node!(async { … })`, `node!(fetch_user(7))`)**

- An async block is the source node's first run (3.1), and so is the future of an async function named by `node!`, or a future given as the value (3.1). Such a future is built at the call site as an ordinary value: it gets no automatic capture and owns what it uses. The run is registered when the node is created, so the node is `Pending` from that moment, with `init` or `K::default()`, until the run produces an item; a panic marks it `Failed`.
- Every write starts a new run (7.3, item 5), so a write supersedes the block by the ordinary rule, even before the block has started: the block is aborted, or never starts, and any late items are discarded (Case G). A single write therefore stops the block for good. An equal write is no run, so it leaves the block running (6.4).
- A block that emits its node's own value, `emit { node: value }`, feeds it: each emit is an item of its run, which ends `Pending` at the first and stops nothing, and a write from outside stops the block as it stops any (3.6, Case CT), one that feeds outputs too, which keep the values they have (3.7 rule 4).
- The block gets the same automatic capture as closure bodies, and sees its captures by reference (4.2). Its task holds the node only weakly, like every run, so the block lives by its handles, children and captures, like a plain source node (10.1); a discarded one is freed before it runs (Case AN). What the block creates is held by its run's generation, and released once a write has superseded the block and it has stopped (Case AQ).
- A keyed async source block reclaimed with a changed capture restarts in place: its running block is aborted, late items are discarded, and the new block runs as the node's next run (10.1, Keyed nodes; Case BH). The refresh puts the new block in the old one's place and moves the node's run id to it in one step (5), and a run takes the block it finds, with that id, in one step as it starts. So the new block runs once and delivers whenever its run starts: a run queued for the old block, which had not started, runs the new one. An item of the old block lands only while its run is still the node's under that lock (7.3 item 4), so none lands once the refresh has returned. The aborted block was replaced, as the advanced run id says, not ended, so its stop clears neither `Pending` nor the error, and shows nothing, as any superseded run's (7.3 item 4). A node that was `Pending` stays `Pending` until the new block's item, even while the new block waits for its creator's run to deliver the refresh, and no reader sees it `Ready` with a value the old block never emitted. One that was `Ready`, or that the old block had emitted to, stays `Ready` with its last value, and one that was `Failed` stays `Failed`, until the new block's run suspends, as at any rerun. The new block comes however its creator's run ends: a run that panics, or whose node is disposed meanwhile, delivers its batch all the same (9.1).
- `reflow` on a source node re-emits its current value and raises its version, so its children rerun; it sends nothing to `changes()`, since the value did not change. Unlike a write, it does not supersede an async block that is still running.
- Because a write is a run, writable derived nodes (Solid's writable memos) would need no new machinery; they remain out of scope and are on the roadmap (16).

**Emits**

- A body publishes its emits as items (3.6, 3.7 rule 2), each a write committed when it is made, as it goes. The node is `Pending` from a run's start until its first item, and an output also until it is first emitted; from then on it is `Ready` even while the run continues, since the `State` describes the current value, not whether work is in flight (Case L).
- A source node with outputs whose body is an `async` block runs that block as its first run, as an async source node does; a write to one of its outputs supersedes nothing, unlike a write to the node's own value, which stops the block as it stops any, so the block keeps feeding the other outputs and its next emit of the written one replaces the written value (6.1).
- A `Stream` given or returned as a value is an ordinary value; most streams are not `Sync`, so storing one needs a wrapper such as `Mutex<Option<S>>`. A loop that emits each of its items makes a node of it (3.6).

**Eventual consistency**

- Once outside changes stop and every run has ended or suspended for good, every value matches what its body computes from its inputs. That includes a cut writer's, since it reruns once its propagation window settles (7.4). The exception is a failed node, which keeps its last successful value, with the children its failure fails (9).
- Reads see the newest value from the moment it is written, before the write's batch is delivered as a propagation window, in every context. Within one propagation window, synchronous diamonds stay glitch-free (Case B): a join waits for each of its parents that the window reached. Writes guarantee only final values: a sibling may briefly see a value before a clamp lands (Case H).
- Across propagation windows, a join can combine one window's change with another window's half-propagated state, and nodes downstream of later items run again. With `batches: WHOLE`, a node starts no run while a window that has reached it is still on its way to it, so it reads every such window whole; a write made but not yet delivered is still readable early, as everywhere, and its window then reruns the node (7.2, Case BV). Under input that never pauses, such a node waits for at most 64 propagation windows, then runs as under `batches: PARTIAL`, and warns (7.2).
- Intermediate items may be skipped: children and `changes()` see the latest item, not necessarily every item.
- Repetition such as polling cannot be expressed as a cycle in the graph; write it as an async source block that loops, awaiting a timer and emitting each result, `emit { node: result }` (3.6), or drive it from outside.

## 9. Failure

A panicking body puts its node into `Failed`, which behaves like `Pending`: the node keeps its last successful value, children keep running on it, and its next run takes it back to `Pending` until that run produces an item or fails again (5.3). The failure is the node's error, which it holds until its next success, `Pending` or not (3.4).

### 9.1 Panics

- Every run is polled through a wrapper that catches panics (`catch_unwind`) and marks the node `Failed`, with its error the panic message and the node's site.
- A warning is emitted through `tracing`, with the site and the panic message (12).
- Only the current run fails its node, as only it publishes (6.4): a run that panics after it was superseded, or after a write stopped its block (7.3), leaves the node as its successor or the write left it.
- A failed node reruns when a dependency changes or on `lithia::reflow`. A new run leaves `Failed`: the node is `Pending`, its error kept, until the run produces an item, which clears the error whether or not it changed the value, or fails anew; its children rerun only if that item changed (7.2).
- No rollback. Writes the body made before panicking stay applied and still propagate, because the batch is delivered after the panic is caught (6.2, Case AE). Nodes it created follow the normal lifetime rules.
- Panics inside `update` or `modify` happen on the caller's thread and propagate to the caller. The value is unchanged: `update` only reads the old value, and `modify` works on a copy that is discarded. Inside a body, the panic fails that body's node as usual. The write lock does not poison itself (`parking_lot`).
- Builds with `panic = "abort"` cannot catch panics; the process aborts.

### 9.2 Resilience

By default, a child does not fail when a parent fails: it keeps running on the parent's last successful value. The `resilience` option says how many failed parents it withstands:

| `resilience: …` | The child fails when |
| --- | --- |
| `COMPLETE` (default) | never because of a parent |
| `PARTIAL` | all parents are failed |
| `NONE` | any parent is failed |

- A child failing through its parents does not run its body. Its `Failure` names each failed parent's failure in its `causes`. While its parents keep failing it with the same failures, it keeps that failure: a propagation window that finds it so changes nothing, so the readers of its error do not rerun and it is logged once. A ghost parent contributes the same failure each time.
- The condition is checked when the child's entry in a propagation window becomes ready, and again when a run of it is about to start, so a run decided before a parent failed does not start, and a run in flight is superseded. It reads each parent's stabilized state and error, as readers do (3.4); a parent stabilizes a failure before the release that brings it to its children, so a child names in its causes only failures its parents' error readers see. A parent entering `Failed` therefore fails the children whose resilience now gives way, without running them (Cases E, AB). A run that fails after it released its propagation windows, in a later poll of an async body, after its emits too, or because its runtime shut down while its task was suspended, tells its children through child windows, as an item that changed nothing would. A shutdown is no success: the node fails before its run's end stabilizes, so nothing sees it `Ready` first.
- A parent leaving `Failed` is a change of state, which only children under `PARTIAL` or `NONE` see. Whether such a child, once its parents no longer fail it, runs is one question: does its last value still match its inputs? A failed parent leaves it owed nothing, as a run then would only read that parent's last successful value. So a child whose value still matches is restored to it, `Ready`, its error cleared, without running (Case BT). The value does not match if the child never ran; if the failure stopped a run of it, one in flight or one still to take over from a run it superseded; if it had failed by its own panic when the failure came; if a parent of it was disposed, or its creator refreshed it, and it has yet to run for that; or if one of its parents changed, as it reads that parent, after its last run started. A cut writer's rerun that the failure prevented means nothing by itself: the versions tell whether an input changed (7.4). A `lithia::reflow` the failure prevented, or one asked for while the child is failed, still runs once its parents recover, as it was asked for outright. Its own such children recover the same way, and its other children rerun only if an item changed (7.2).
- A pending parent does not count as failed. A ghost parent under `disposed: FAIL` does; one under `MASK` or `PEND` does not (Case AD). A child failed through its parents gets the message "parent failed", with its failed parents' failures as causes; a ghost parent contributes a failure with the message "parent disposed" and its own site. A node whose runtime has shut down gets "runtime shut down".
- A failure through a node's parents is logged at debug, naming the first cause (12).

## 10. Lifetime and disposal

A node lives while anything holds it. Handles, children and captures hold nodes as plain references, and there are two more holders:

> A node created by a run is held by that run until its creator's next run is decided. A node with parents created anywhere else is held by support: while something outside lithia can still make it run.

There is no owner hierarchy, no declaration and no process-wide owner. Outside any run, the graph is the implicit root: support starts where something outside lithia holds the graph and flows the way changes flow. One opt-in, `.scoped()`, returns a node to the plain reference-counting rule (10.2).

```rust
let parent: SourceHandle<i32> = node!(5);
node!(|parent| println!("Value is: {}", parent.get())); // runs for as long as `parent` can change
```

### 10.1 Reference counting

**Strong references**

- Every handle held anywhere, node or view, other than the internal handles below: locals, collections, other nodes' values, tasks, handles inside an `Arc`, and clones made inside bodies. These are outside handles.
- The handles a body captured (4.2). These are internal handles: they hold their node like any other reference, but they do not anchor it. A handle a `move` async source block took over is internal until the block's lease ends, and an outside handle from then on.
- A child's dependency on each of its parents.
- A run's generation: the nodes the run created (10.1, Generations), and a creator's holdover: the keyed nodes of its released generations (10.1, Keyed nodes).
- Support's self-reference on a top-level node with parents (10.1, Support).

**Weak references**

- A parent's list of subscribers.
- Scheduled, queued and running runs, which hold their node weakly, so an unused node can be freed before its first run. A run task upgrades its reference only while it polls or updates the node, and drops every strong reference before it closes its propagation window tokens, so once a scope has settled no node is kept alive by lithia's own bookkeeping (Case J).
- The nodes a run created, recorded beside the generation for `lithia::testing::settled` (11.3), so `settled` still sees a released node that something else holds.
- A node's writer and target lists: the nodes whose bodies may write it, and the nodes its own body may write (10.1, Support).

#### Which nodes have which holder

- Created while a run is being polled, or by blocking work that a run started: that run's generation, whatever kind of node it is, plain source nodes included.
- Created anywhere else, such as the top of `main`, a lithia task, a plain tokio task, a thread, a `Drop` or a `defer` closure. This spec calls these nodes top-level.
  - With parents, that is a closure form of `node!`: support.
  - Without parents, a plain source node or an async source block: neither. It lives by its handles, children and captures alone, so the two kinds of source node behave alike everywhere.
- Created by a run whose node has been disposed, or by blocking work whose run's node is gone: neither (Generations, below).
- Scoped with `.scoped()`: neither, from then on (10.2).

The line is drawn by syntax, so neither a trailing semicolon nor a generic `K` changes how long a node lives. A closure form of `node!` always has parents: `node!(|| …)` is a compile error (4.6).

| Holder | Lets go of a node when |
| --- | --- |
| A run's generation | the creator's next run is decided, the creator is freed or disposed, or the node is scoped; a keyed node then goes to the holdover instead |
| A creator's holdover | a run of the creator reclaims the node into its generation, a run ends without being superseded, the creator is freed or disposed, or the node is scoped |
| Support | settling finds that no anchor reaches the node, until an anchor's return holds it again (Counted support, below), and it then runs if it declined a run meanwhile (7.2, Creator order), or the node is scoped |

Letting go drops one reference. The node is freed only if nothing else holds it: it is never stopped and never made a ghost. `lithia::dispose` stays the one way to stop a node that something still holds.

#### Generations

A node's runs list what they create in its scheduler record. Held strongly, that list is the generation; a weak list beside it serves `lithia::testing::settled`. The generation's keyed nodes are kept apart, by key, and a release hands them to the holdover instead of letting go of them (Keyed nodes, below). A new node is seeded with the delivering run's writer set minus that run's node (7.4); top-level nodes are seeded from an outside batch.

A generation is released:

- when the node's next run is decided and no run is in flight, after the step's releases and before its spawns, so an idle old child decided in the same step as its creator is freed before its task exists (Case AO);
- when a superseded run has stopped, before its follow-up run is spawned, and once an async block superseded by a write has stopped (Case AQ). A run in flight never loses a node it created while it is still running;
- at every run start, for whatever the generation still holds; an entry that waits for the run in flight, a reflow, releases nothing;
- at disposal, which closes the node under its scheduling lock and releases the generation during teardown, and when the creator is freed.

A release takes back each member's creation edge under the creator's lock, drops the generation's references and settles the members once (Counted support, below), before the step's spawns; it never warns. A node releasing a stopped run's generation counts as busy until the release is done, so `settled` and `live_nodes` see its result.

Blocking work started with `lithia::spawn_blocking` keeps a weak reference to its run's node and creates into that node's current generation. A creation whose creator is closed or already freed has no creator: neither a generation nor support holds it, and it lives by its handles. If a handle holds it, it is seeded normally, so its propagation window tokens close and `flush` returns; if nothing does, it is freed at once and never runs, with the first-run warning (12) when its creator was freed. A disposed node's body, still running, therefore creates nothing that runs afterwards unless it hands the node to a holder (Case AR).

A body's children are rebuilt on every run unless they are keyed: each run of `node!(|a| node!(|b| …))` creates new nodes, and the previous run's are released (Case AL). Creator order (7.2) keeps the previous run's children from running on the input that replaces them, and a superseded run's creations wait for the restart, which lets go of them (Case BR).

#### Keyed nodes

A node created inside a body with `key` (3.2) is a keyed node. Its creator holds it like any node it created, but when the generation is released, a keyed node goes to the creator's holdover instead:

- The holdover is let go of when a run of the creator ends and no follow-up run takes over from it, however it ended, so the keyed nodes that run did not reclaim are released with its other releases (Case BD). A superseded run's keyed nodes, reclaimed or new, join the holdover when it stops and wait for its follow-up run (Case BI).
- Disposal and the creator's freeing release the generation, its keyed nodes and the holdover together (10.4). Scoping a keyed node takes it out of wherever its creator holds it, so a scoped node is never reclaimed.
- Support treats the holdover like the generation: a creation edge runs from the creator to each node in it.

A keyed creation reclaims a node from its creator's holdover when both of these hold:

- the creation runs in a body whose node is not closed, during a run's poll or in blocking work the run started;
- the node was created at the same site with an equal key of the same type (3.2), is of the same kind (source, derived or async source) and value type, has the same policies (`batches`, `resilience` and `disposed`, Case BN) and the same edges, the same parents read for the same sub-nodes (7.6), and is not a ghost (Case BF).

Outside any body a key has nothing to reclaim, and the node is created as usual, with a debug event (12, Case BJ). Nodes that share a key at one site are matched in creation order, and a key created twice at one site in one run warns (12, Case BG); two rows that swap places each refresh the other's node. A reclaimed node joins the current run's generation at once, so one run never reclaims a node twice.

The lookup then compares the creation's change detectors against the node's inputs (4.7):

- All equal: the creation returns a new handle to the node as it is. Nothing is cloned, nothing runs, and no edge changes.
- One differs, on a derived node or an async source block: the node is refreshed in place, its body and inputs replaced, the old body dropped off the creating thread (10.3). A derived node is seeded to rerun in the batch that records the creation, with the writer set a creation carries (7.1, 7.4); an async source block restarts (8, Case BH).
- A source node of a value is written when the value its creator gives differs from the one the run just before gave, by the node's `equals` (Case BE); the same value leaves the node alone. A write from elsewhere therefore stays until the creator gives another value (4.7).
- When the new body would write a node the old body could not, or no longer write one it could, the creator lets go of the reclaimed node and a new node takes the key; a handle to the old node keeps it as it was.
- What a crate names for each dependency (7.6, Access) is part of the edges compared: a keyed node's layer is called for it before the lookup, so it is `Fn`, and a node a crate told to read other sub-nodes is not found, even with equal captures, so the creation makes a new node that takes the key. What a crate names for one key's node may change from run to run without a capture changing with it.

A reclaimed node keeps its `NodeId`, subscribers, handles and value: a handle taken before a refresh follows the refreshed node. A comparator cannot be compared, so the node takes the reclaiming creation's `equals`; `init` applies only before a first run, so a reclaimed node keeps its value (Case BN). Reclaiming requires the same parents because a reclaimed node keeps its `NodeId`, and with parents whose ids are smaller than its own, `NodeId` order stays topological (5.1); rewiring to a parent with a larger id would need a dynamic topological order (16). It requires the same edges because each is an entry in the subscribers of the sub-node it reads, which a refresh would have to relink: a dependency moved to another output of one host-node makes a new node.

A derived node's run under way when the node is refreshed finishes with the body and the comparator it started with, as each run takes both together when it starts (11.4 step 1); the rerun the refresh records, or the held-back run that takes its place (Case BR), runs the new ones. An async source block's running block stops instead, and the node shows what it did until the new block decides (8, Case BH). A reclaim that leaves the node as it is still hands it the creation's comparator, which its next run compares with.

Creator order (7.2) applies to keyed nodes too: a keyed child on its creator's parent does not run on the new input until its creator's run has reclaimed it, refreshed if need be, or let go of it. A refreshed node whose held-back run is still due runs its new body in that run, so it runs once (Case BR). An async source block runs once whatever seeds it: one that has started, for the seed an earlier run of the creator left, by the time the creator's run delivers the refresh is not started again, and that propagation window waits for the item of the run under way as for a change the run absorbed (7.2).

#### Support

An anchor is a node that is not a ghost and has an outside handle, other than an `Accessor` to a plain source node. A plain source node changes only when something writes it, and that writer keeps its watchers alive itself, so a reader of one supports nothing; a node with a body can change by itself, through its body or an async block, so an `Accessor` to it anchors (Case AZ). Whether an `Accessor` anchors therefore depends on whether its node can change by itself, which its type does not show. What a user sees is the same for both kinds of source node: their watchers keep running exactly while the source can still change.

Support flows along three kinds of edge:

- from a parent to each of its children;
- from a run's node to each node in its generation or its holdover, until that holder lets go of it;
- from a node with a body to each node it captured through a `SourceHandle`, `Setter` or `DerivedHandle` handle, unless that capture is read-only (4.2), whether or not a run writes it.

A node is supported when an anchor reaches it along these edges, with two exceptions for scoped nodes: a scoped node is supported only while it is an anchor itself, and a node that depends on a scoped node with no outside handles, directly or through nodes that have none either, is not supported (10.2). Support is the least fixpoint of this rule, so a cycle that no anchor reaches supports nothing. Support holds every top-level node with parents through a self-reference from its creation until settling finds it unsupported. Nodes without parents are never held by support, but they pass it on whenever an anchor reaches them.

For example:

- In the example above, `parent`'s handle is the anchor, so the effect keeps printing for as long as that handle lives, under `#[lithia::main]`, `#[tokio::main]` or any thread that has entered a tokio runtime (Case AI).
- Support flows only downstream, so nothing a body writes extends its own life. `node!(|local| hits.update(…))` is freed with `local`, however long `hits` lives (Case J), and an effect that only reads `temp` beside a long-lived `clock` gives `temp`'s other watchers nothing (Case AK). A handle a body hands out, into its value, an `Arc`, a task or a channel, is an outside handle and anchors its node like any other (Case AV).
- A writer keeps its targets' watchers alive while it lives: while an effect on a held `a` writes `x`, a handle-less watcher of `x` lives, whether or not anything still holds `x` (Case AJ), unless `x` is scoped.
- An async source block lives by its handles, like a plain source node. A discarded one is freed before it runs, with the first-run warning (Case AN). A loop or loader meant to last without a binding takes the state it serves as a parent, as in `node!(async |cfg| loop { … })`, which lives while `cfg` can change and restarts when it does; otherwise it is bound, emits into outputs of its own, or goes to `tokio::spawn`, whose handles are outside handles.
- A node that support does not reach, such as an effect whose parents' handles are all gone, is freed when its own handles go, with the first-run warning if its first run had not got under way (Case AU). Outside lithia tasks, how far it got depends on timing, and the warning reports when it had not.
- A top-level node on long-lived state lives as long as that state: a per-request memo or a per-connection effect runs until it is scoped, disposed or its state goes (Case AT). The unread-memo and growth warnings (12) flag such nodes.

#### Counted support

- Each node counts its in-edges from supported nodes in `support_edges`: one for each supported parent, one for its creator while the creator holds it in its generation or holdover and is supported, and one for each supported writer that has registered. A second count, `blocking_parents`, counts the parents that block it: those that are scoped or blocked and have no outside handles. A node is supported when it is not a ghost and is an anchor, or is not scoped, not blocked and has an edge; it blocks its children when it is not an anchor and is scoped or blocked. Anchors are counted by an atomic beside the node's `Arc`. Counts are signed, so a decrement that lands before the increment it undoes is harmless.
- Settling. Whether a node is supported and blocks changes only under its own scheduling lock. Under it, settling reads the counts after a sequentially consistent fence, sets the two flags, takes or drops support's self-reference, and adds ±1 to the counts of every node its edges reach: its children, the creations its generation and holdover hold, and the nodes it may write once it is registered. Then it releases the lock. The nodes whose counts it changed are settled after it, one lock at a time, from a worklist in the thread's operation context, so no thread holds two such locks and freeing never recurses. Settling brings the flags in line with the counts it reads, so two threads settling one node do no harm.
- A change that could change a node's support settles it: its anchor count falling to zero, a release of the generation or holdover that holds it, a scope, a disposal, a freed writer. A last-handle drop on a node that stays supported and lies on no loop costs its atomic and a few loads. It takes a lock only to check whether support is left running a memo nothing reads (12), under the node's support lock, and only for a node support can hold that nothing else anchors, captures or writes through; a drop of a helper's `&x.accessor()`, of a source or of a node a body captures takes none. A child reads its parent's flags under the parent's lock as it subscribes (11.4, step 7), a creation its creator's as it joins the generation, and a writer counts on each target once it has registered under its own lock. A release of a generation or holdover, a scope, a reclaim that lets go and a disposal take back the creation edge under the creator's lock, and settle the member afterwards.
- Loops. Counts alone cannot let go of a support loop that no anchor reaches, such as a two-way binding (Case AS): its nodes count each other. Two marks find the nodes that may lie on one. *Written above* is set on a writer's targets and spread down children and creations; *writes below* is set on the writer and spread up parents and creator. Both are set before the writer's edges count, are set once and never cleared. Only *written above* passes to new nodes, from their parents and creator at creation; *writes below* never does. Each has a second bit saying its spread below the node is done, so a spread that meets another under way walks on instead of trusting it. Only a node with both marks can lie on a support loop.
- Trials. A fall that leaves a node with both marks supported, and not an anchor, makes it a candidate. At the end of the operation, a candidate that nothing outside every loop counts (an anchor, or a supported parent, creator or writer without both marks) starts a trial deletion: Bacon and Rajan's synchronous cycle collection, run on support edges. The trial claims each supported node with both marks that it reaches along out-edges, under that node's scheduling lock, and reads its counts there; while a node is claimed, its settling is left to the trial, which records it. Edges between claimed nodes are taken off their counts; the claimed nodes left above zero, or anchored, and what they reach, are kept, and the rest are let go of as a fall lets go of them, each under its own lock with its ±1s made before the lock is released. A creator the trial claimed that lets go of one of its creations flags the trial as an increment does, and the trial tries its candidates again. The trial then releases its claims and settles every node it claimed. When two trials meet, the younger releases its claims and hands its candidates to the older, which tries them once it is done; the older waits for the younger's claims to go.
- Rises. An anchor count that rises from zero, a block's lease as it ends and a writer's registration settle the nodes they raised. Then they walk from those nodes, settling every node they meet whose flags lag its count (a crossing another thread has counted and not yet made), and go on below a node only while it is supported and marked with a cascade in flight. They walk again until a pass settles nothing, and only then is the handle, or the new node, the caller's. A rise marks the anchor count while it is under way, and a handle another thread adds onto a count still marked waits for the rise to finish. An increment that reaches a node a trial has claimed does not settle it: after a fence it flags the trial, which then lets go of nothing more, settles every node it claimed as it releases it, and tries its candidates again, and the rise waits for that. So once an operation has returned a handle, every node its anchor reaches is held, and a fall on another thread cannot free a node below it. Without the walk, a rise whose settling another thread's crossing made first would return while that thread still had a node below it to settle, and a fall in between could free that node; TLA+ finds this (11.4, step 8).
- Cascade marks. A crossing up that leaves a node its edges reach still down, which it then settles from its worklist, marks its own node, with one atomic OR under its lock. A child of a supported node can lag only if that node's own crossing up left it behind, since the child's count includes the node's edge, so a walk that stops at unmarked nodes misses no lagging node it could reach. A mark is lifted, under its node's lock, once nothing the node's edges reach lags or is marked. The thread that set it lifts it once its operation has nothing left to settle, the latest first. A mark that waits for one below it is lifted by the thread that lifts that one, which then looks at the marked nodes with edges into it. A walk lifts the marks it finds in that state. A rise with no cascade in flight below what it raised visits those nodes alone: a helper's `&x.accessor()` on a supported node visits `x`, however much lies below it.
- Operation context. Every operation that changes counts or drops references, whether a release, a let-go, a disposal or a plain drop, runs in a thread-local operation context. On every pass it first drops what it let go of, then settles the nodes on its worklist; it runs its trials at its end. A node's `Drop` adds to the context instead of recursing, and the drops the context gathers run once it ends (10.3). An operation emits a trace event with the falls it counted, its candidates, and its rises with the nodes their walks visited, and each trial one with the nodes it claimed and let go of (12).
- A block's leased handles count as outside handles before its lease ends, under the lease's lock, so a leased handle another thread drops as an outside handle takes off an anchor that is there.

#### Cycles and self-support

- Write cycles, such as clamps and two-way bindings, live while an anchor reaches them and are freed once none does (Case AS). So are a creator and a child that may write the creator's input (Case AX), since a generation is an edge, not an anchor.
- Self-support: a top-level node whose own value, or an `Arc` its body captured, holds an outside handle to a node upstream of it supports itself until it is scoped or disposed. Two patterns hit it: a selector memo that returns one of its parents' handles, such as `node!(|a, b| if a.get() > 0 { a.clone() } else { b.clone() })`, and a captured `Arc` of a struct that holds the effect's parent, such as a connection. `.scoped()` on the node avoids it; `lithia::testing::live_nodes` and the growth warning catch it (Case AW). A task or channel a body hands a handle to holds only while it lives.
- Value cycles: a source node whose value holds a handle to one of its own subscribers is a leak that only `lithia::testing::live_nodes` catches (Case AF).

**Consequences**

- Freeing runs bottom-up: a node is freed when its last strong reference goes, which may in turn free its parents. Strong references are plain `Arc`s and weak ones `Weak`s, so the count is `Arc`'s own. A node's `Drop` moves its parents onto a thread-local worklist instead of dropping them recursively, so dropping the end of a long chain cannot overflow the stack. A freed node also removes itself from each parent's subscriber list, so creating nodes on every run does not grow those lists. `lithia::dispose` still frees top-down (10.4).
- A body holds the handles it captured, so they are released when the body is dropped, which happens once the thread that let it go holds no lithia lock (10.3). A node held only by another node's body is therefore freed at the end of the operation or step that freed that body, not at the same instant.
- Dropping the last handle of a top-level node with parents does not stop it while support holds it. To stop it with its handle, scope it; to stop it whatever holds it, dispose it (10.2).
- A node created in a body is held by the run's generation until the creator's next run is decided, and is freed then unless a handle escapes: into a collection, another node's value or a return value. A keyed node waits in the holdover until that run ends instead, unless the run reclaims it. Nothing accumulates across reruns unless a handle is kept (Case AM).
- A function can return a derived node: the node keeps its parents alive (Case I).

### 10.2 Keeping effects alive, and stopping them early

An effect needs no handle. It runs for as long as something outside lithia can still make it run: while its parents can change, or while a living writer feeds them.

```rust
let count: SourceHandle<u32> = node!(0);
node!(|count| println!("{}", count.get())); // for as long as `count` can change

let rows: SourceHandle<Vec<SourceHandle<String>>> = node!(Vec::new());
node!(|rows| {
    for row in rows.get().iter() {
        let row: SourceHandle<String> = row.clone();
        node!(|row| println!("{}", row.get())); // rebuilt on every run of the outer effect
    }
});
```

- For as long as its state can change: write the effect and let it go. Nested effects are rebuilt on every run of their creator, and the previous ones are freed (10.1). With a `key`, a rerun reclaims them instead and runs only those whose captures changed (10.1, Keyed nodes).
- For the life of a value: return the effects as part of a derived node's value, or store them in a node, a struct field or a collection. They live at least as long as that value. When the next run replaces the value and nothing else holds the old one, the old effects are dropped (10.3); created by a run, they are also released with its generation.
- Loops and loaders: an async block that should run without a binding takes the state it serves as a parent, `node!(async |cfg| loop { … })`, and restarts when that state changes (Case AN). A discarded async source block is freed before it runs.
- Precise captures: a body that uses a value through field paths only, such as `self.total` and `self.theme`, gets an edge only to the handles it may write. Calling a method on the value whole, such as `self.notify(…)`, makes every handle in it a possible write; binding the fields first, `let (total, theme, tx) = (&self.total, &self.theme, &self.tx);`, keeps it precise (Case AY). A helper that only reads takes `&x.accessor()`.

**`.scoped()`.** `SourceHandle::scoped` and `DerivedHandle::scoped` take the handle and return it, `fn scoped(self) -> Self`, marked `#[must_use]` with "a scoped node lives only while its handles do; bind this one", since `node!(…).scoped();` frees the node at once. A node's `node.scope()` (3.3) marks it in place, borrowing the handle, `fn scope(&self)`, and is named apart from the form that takes the handle. It is the form for a node already bound, and for a sub-graph or a named type, which has no `scoped` of its own: `rect.node.scope()` scopes the host-node and so its sub-nodes. As it borrows, nothing warns where it scopes a temporary: `node!(w: 2u32).node.scope();` frees the node at the end of the statement, so a node to be scoped is kept in a binding first, `let rect = node!(w: 2u32); rect.node.scope();`. A form that takes the sub-graph and returns it would take one more name from its subtles, so there is none. From then on:

- the node lives by its handles, children and captures alone: support, any run's generation and any holdover let go of it at once;
- support from upstream stops at it: it is supported only while it has outside handles itself;
- what depends on it needs it: while it has no outside handles, a node that depends on it, directly or through nodes that have none either, is not supported, so a dependent with a second, long-lived parent cannot keep it alive and computing;
- clones of the handle are ordinary handles, and nothing is disposed, so no ghost appears (Case BB);
- scoping marks the node for every holder and cannot be undone, so a library that scopes a handle it was given changes the node for its caller too;
- the call runs as an operation that settles the node, which changes nothing while the node still has outside handles. Scoping a node that support already let go of does nothing more.

```rust
async fn quote(State(app): State<App>, Query(req): Query<Req>) -> String {
    let rates: &SourceHandle<f64> = &app.rates;
    let input: SourceHandle<Req> = node!(req);
    let price: DerivedHandle<f64> = node!(|input, rates| calc(&input.get(), *rates.get())).scoped();
    node!(|price, rates| metrics::record(*price.get(), *rates.get())); // hangs off `price`
    lithia::flush().await;
    format!("{:.2}", price.get())
} // returning, or a cancelled future, frees `price`, `input` and the metrics effect
```

It serves per-request memos, effects owned by a struct field, selector memos that would otherwise hold themselves (10.1), and nodes created in a body whose handles the run's value keeps, which then live exactly as long as that value (Case BA). It is not for effects meant to live as long as the state they watch, nor for plain nested effects, which runs rebuild anyway.

**`lithia::dispose`** stops a node whatever holds it (10.4); its other handles become ghosts.

Overlapping generations. Effects held in a replaced value live exactly as long as the old value does. The value's drop (10.3) runs once the step or write that replaced it ends, and a reader that kept the replaced value holds it longer, such as a `changes()` consumer holding an item across an `.await`. Until then the old and new effects both react, which can duplicate side effects. Children that depend on the node never cause this, because a change restarts them.

### 10.3 RAII cleanup

- When a new item replaces a node's value, the previous value is dropped. When a node is freed, its value, body, comparator, key and kept inputs are dropped.
- Drops never run inside the scheduling protocol (11.4) or under any lithia lock. The thread that let a payload go drops it at the first point where it holds no lithia lock, each under `catch_unwind` and inside the node's runtime context, so a `Drop` may spawn tasks, block or write nodes. The payloads are replaced values, values discarded by `equals` or by a superseded run, the values, bodies, comparators that own data, keys and kept inputs of freed or disposed nodes, and the inputs a reclaimed keyed node replaces. Its writes are detached work: an outside batch with an empty writer set (7.4). A panicking `Drop` is logged at warn (12).
- A value whose type has no drop glue (`!needs_drop::<K>()`) is dropped where it is let go, since dropping it can run no user code; so are strings and byte buffers (`String`, `Box<str>`, `Arc<str>`, `Vec<u8>`, `Box<[u8]>`, `Arc<[u8]>`), whether they are replaced or discarded.
- The drops one protocol step, one operation (10.1), or one poll of a task or `flush` that runs bodies causes are gathered and run when it ends, grouped by runtime. Gathers nest, so the runs a host runs on the fast path (11.4, step 4) drop theirs when the host's poll ends. The drops those drops cause in turn, such as nodes whose last handle a dropped value held, run in the same loop, so drops never recurse. Drops outside a step and an operation, such as a value replaced by a write from a task, run at once, after the write's lock is released.
- A `Drop` that blocks therefore blocks the thread that let its value go, and no other; one `Drop` must not wait for another that the same thread has still to run. A node whose runtime has shut down, or that has none, drops the same way, in the context of its runtime if it had one.
- An old value is dropped only after the node's write lock is released, as are the value of a write whose comparator panics and a write's copy of the comparator, the last one if a keyed refresh replaced it meanwhile, and what an `update`, `modify`, `equals` or read closure lets go of drops once the closure has returned and its lock or borrow is gone, so a `Drop` that writes nodes cannot deadlock.
- If a reader still holds the previous value in a `Ref<K>`, the drop happens on that reader's thread when it lets go. `Drop` cannot be async, so graceful async cleanup spawns a task.
- A freed node wakes its run if one is parked. The run then finds its node gone and drops its future, and with it the captures inside, such as a handle a `move` block took over (Case AN).

### 10.4 Manual disposal

`lithia::dispose(&node)` frees the node and every descendant that has no live parent outside the freed branch, regardless of outstanding handles. Disposing twice does nothing. The API docs carry a use-after-free warning.

- Descendants are examined in `NodeId` order, which is topological, so a node's parents are decided before it is. A parent that is already a ghost does not count as live.
- Every freed node first becomes a ghost under its write lock, so no write can land afterwards; then each is torn down: its entries and run settle (7.2), it leaves its parents' subscriber lists, its `changes()` streams end, and its payload is released (10.5). A framing walk opens no entry below a ghost, whose release may have gone by already; its survivors rerun instead.
- Disposal also closes each freed node, so its body creates under no creator from then on (10.1, Generations), releases its generation, keyed nodes and holdover, and drops its support. All of this runs as one operation, which settles what it reaches: a ghost is never an anchor, so support may be lost downstream of it, through its targets, its generation and its surviving children.
- The surviving children of freed nodes rerun in an outside batch with an empty writer set (7.4), so resilience and the `disposed` option take effect at once (Case AC).
- `dispose` panics inside an `update`, `modify` or `equals` closure (6.1).

### 10.5 Ghosts

A ghost arises only through `lithia::dispose` (10.4); otherwise every handle keeps its node alive. A ghost is never an anchor (10.1).

The `disposed` option of the freed node decides what readers and children see:

| `disposed: …` | `get()` | Children see | Value memory |
| --- | --- | --- | --- |
| `FAIL` (default) | panics; `try_get` returns `Err(DisposedError)` | a failed parent | dropped at disposal |
| `MASK` | the last value | a ready parent, frozen | kept until the last handle drops |
| `PEND` | the last value | a parent pending forever | kept until the last handle drops |

`node.state()` reports what the option names: `Ghost` under `FAIL`, `Ready` under `MASK` and `Pending` under `PEND`; a write still fails under all three. A ghost keeps the error it held; its state's and error's streams end once it is torn down (3.4). Neither `MASK` nor `PEND` fails a child, whatever its resilience (Case AD). Children keep using a pending parent's latest item (8), so the scheduler treats `MASK` and `PEND` alike until a child can wait for pending parents (16).

Writes always fail on a ghost, whatever its `disposed` option. `set`, `update`, `modify` and `reflow` panic, and their `try_` forms return an error: `try_set` returns `Err(SetError(value))` with the value it was given, which moves into the write and could not otherwise come back, and the others `Err(DisposedError)`. `SetError` implements `Error` whatever `K`, prints no value in `Debug`, and converts into `DisposedError`, so `?` works where `DisposedError` is the error. Inside a body, any of these panics puts that body's node into `Failed`. A ghost's body is dropped at disposal under all three.

When a node becomes a ghost, its surviving children rerun, so resilience and the `disposed` option take effect at once (Case F). A node created later with a ghost among its parents behaves as such a surviving child: it is linked to every parent and sees each ghost through that ghost's `disposed` option, at its first run and after. A node created with only ghosts for parents is disposed at once, as disposal would have done to it, and is a ghost under its own `disposed` option (Case BO). Creation and disposal may race: disposal hands back the children linked by the time each disposed node closes, and handles them as it handles the rest, while a child linked later finds the node closed and handles itself. A node disposed of while it is still being created is let go of before its creation returns; support may hold it for a moment first.

A node's `changes()` streams end when it is freed or disposed, whatever its `disposed` option, and `changes()` on an existing ghost returns a stream that ends at once. A read of a ghost is logged at debug (12).

## 11. Concurrency and runtime

lithia runs on tokio's multi-threaded runtime: values live in per-node cells, and scheduling is a protocol on per-node state, with no central thread (11.4).

- Reads: a value of one of the primitive types `Ref` holds itself (3.3) lives in one atomic word under a sequence count. `get()` copies it without a lock, from any thread, and retries only while a write's store and stamp are under way. Any other value lives in an `Arc`, which `get()` clones under its cell's read lock, from any thread. No write holds the cell for longer than a pointer swap, or a copy in place of a value of at most 1 KiB that no reader holds, and its stamp. Reads take the lock recursively, so a read never waits behind a queued write. `with(|v| …)` reads the value in place, without the clone, under a closure guard, so `f` cannot write. Up to v0.5.0 a lock-free cell (`arc-swap`) was measured instead: its writes walked a list kept by every thread that had ever read, so a run in a chain cost 1.4 µs with no reader threads and 2.1 µs with 64.
- Writes: applied on the caller's thread under the node's write lock, then recorded in the caller's batch.
- No coordinator: whichever worker finishes a run or delivers a batch carries out the scheduling, under per-node locks (11.4). There is no central thread to bottleneck on, and none that user code must be kept away from.
- Bodies: every run runs on the tokio runtime where its node was created. An async body runs in a task of its own. A synchronous body runs in a task of its own, in the task or on the thread whose run or `flush` delivered the write that readied it, or in a runner task with others (11.4, step 4). So the runs one step readies may wait in one task while one of them polls, and run once it returns. A body must not rely on which task or thread runs it: `tokio::task::id()` in it is the host's, or panics where there is no task, as under `block_on`, and it sees the host's `task_local!` values.
- Bodies never wait on each other outside the graph. Two bodies that must coordinate do it through nodes, which lithia orders: a reader runs after what it reads has settled, so reading a node never waits. A body that waits for another body through a channel, a lock, a condition variable or a barrier may wait for good, since the other body's run may be held behind it.
- A synchronous body may block on something outside the graph that completes without it, such as file I/O, a timer or a lock held briefly. That delays the runs held behind it until it returns, and never deadlocks. A wait completes without the body only if it waits for no run and not for the task whose `flush` runs the body: a branch joined with that `flush`, as in `join!(flush(), open_gate())`, cannot run while the body blocks its task. Long or blocking work belongs in `lithia::spawn_blocking`, whose writes stay part of the run (7.1), or in an async body; neither delays other runs. A body that must block where it runs uses `tokio::task::block_in_place`, so that tokio hands the worker's own queue on.
- One run per node: at most one run of a node is in flight; supersession follows 7.3, item 4.

### 11.1 Type bounds

| Item | Bound | Why |
| --- | --- | --- |
| Node value `K` | `NodeValue`, i.e. `Send + Sync + 'static` | shared across worker threads |
| Synchronous body | `Fn() -> K + Send + Sync + 'static` | stored in the node and rerun from any worker |
| Closure that starts each async run | `Fn() -> F + Send + Sync + 'static`, with `F` the future below | stored in the node and rerun from any worker |
| Async body's future or async source block | `Send + 'static` | spawned on the multi-threaded runtime |
| `equals` comparator | `Fn(&K, &K) -> bool + Send + Sync + 'static` | stored in the node and called from any worker |
| Captured values | `Clone + Send + Sync + 'static` | automatic capture clones them into a body that shares them across runs (4.2) |
| Values a `move` body moves in | `Send + Sync + 'static`; a `move` async source block's, `Send + 'static` | moved, not cloned; a body that runs once owns them (4.2) |

`Send` and `Sync` are auto traits: the compiler implements them for every type whose fields have them. `String`, `Vec`, numbers, `HashMap`, `Arc`, `Mutex` and plain structs built from them qualify with no attributes, and `'static` only means the value owns its data. The exceptions are `Rc` (use `Arc`), `RefCell` and `Cell` (use `Mutex`, `RwLock` or an atomic), raw pointers and borrowed references. Node values never need `Clone`.

```rust
/// Bound on every node value; blanket-implemented so that the compile error names the fix.
/// `fn store<K: NodeValue>(v: K) -> SourceHandle<K> { node!(v) }`
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a node value: values must be `Send + Sync + 'static`",
    note = "replace `Rc` with `Arc`, and `RefCell` or `Cell` with `Mutex`, `RwLock` or an atomic")]
pub trait NodeValue: Send + Sync + 'static {}
#[diagnostic::do_not_recommend]
impl<T: Send + Sync + 'static> NodeValue for T {}
```

An async body cannot hold a non-`Send` value, such as a std `MutexGuard`, across an `.await`.

### 11.2 Performance note

Spawning a run as a task costs more than running a body like `a + b`: about 4 µs against about 1 ns inline (15). The fast path (11.4, step 4) therefore runs ready synchronous runs back to back, on the same runtime, in the task of the run that readied them or on the thread of the `flush` that delivered the write. It spreads a wide or heavy step's ready runs over a few runner tasks instead of one task each. It changes no API and no result, only which task or thread polls a body; a run on it costs about 0.5 µs (15).

lithia allocates for every node it creates and frees, so the program's allocator shows on many cores, in freeing most. On a 16-core desktop with 32 threads at once, freeing a plain source node took 3.6 µs with Windows' default heap and 0.9 µs with mimalloc as the program's global allocator, against 0.3 and 0.16 µs on one thread. Creating one took 3.3 and 4.5 µs against 0.45 µs on one thread, so there the threads wait for each other whatever the allocator (`docs/BENCHMARKS.md`). lithia leaves the allocator to the program, which chooses it with one declaration: `#[global_allocator] static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;`.

### 11.3 Scopes

- There is no graph object and no central scheduler: nodes link to each other directly, so nodes created anywhere can depend on each other without any declaration.
- A task started by `#[lithia::main]`, `#[lithia::test]` or `lithia::spawn`, including one spawned from a body, roots a scope: the subtree of propagation windows its batches start (7.1).
- Any other task acts as its own scope, keyed by its tokio task id; a thread outside any task does the same, one scope per thread. Their propagation windows come from their writes, one batch per write (6.2).
- Bodies need no scope of their own, since their polls already sit in the tree.
- A write from one part of the program into another stays in the writer's subtree, because the propagation window it lands in is the writer's window or a child of it.
- `flush()` returns once every run in the caller's scope has finished or suspended, and every `defer` it issued has delivered (6.3). While it waits for the write it delivered, it runs the synchronous runs that write readies on its own thread, within tokio's cooperative budget; once the budget is spent it yields and keeps them (11.4, step 4). Called from a body, it delivers the body's pending batch as one child window per propagation window the run serves and waits for those subtrees, which hold exactly what the body has caused so far. It never waits for async results. A node whose input waits for an async run to emit or end (7.2) may therefore start on a write only after the `flush()` that delivered it has returned. A suspended run holds no open entry, so `flush()` ignores runs suspended in `flush()` themselves, and two bodies flushing at once cannot deadlock.
- `lithia::testing::settled(&node)`, with the `test-util` feature (3.5), delivers the pending batch, then waits until the node, its descendants, every node their runs created and every node their runs write hold no open entry and no run, queued or in flight (Case U), and while none of them is a cut writer still owed its rerun, which comes once the propagation window it was cut in settles (7.4), or held by a run task that has yet to let go of it (10.1): once it returns, a node a test lets go of is freed at once. It also waits while an unframed write (7.2) may still reach one of those nodes, that is, while the source its chain of single parents begins at holds a wave whose propagation window has not settled. That propagation window keeps a token open from the write's delivery until the last release the write causes has opened its child's entry (11.4, step 6), so `settled` waits for a node the write has yet to reach as if the write had been framed. It checks nodes parents first, in `NodeId` order, so a parent found idle has already delivered everything its children will see, and repeats the check whenever the scheduler signals progress. The subtree follows writes: it holds the nodes a body may write (its write edges), the nodes its runs wrote or reflowed without an edge, which each run notes, and everything downstream of them (Case BW). It may wait forever on an endless run, and is exempt from stability guarantees.
- `lithia::testing::live_nodes().await`, with the same feature, counts the live nodes created in the caller's scope; a node leaves the count when it is freed or disposed. It first waits until the payload drops raised so far, and the drops they cause, have run, so the count is exact once the scope has settled; call it after `flush`. A `Drop` that blocks on the test itself can stall it.
- Bodies run on the runtime where their node was created, in the tasks and threads section 11 lists, so a body's `tokio::task::id()` may be another run's. A run whose runtime has shut down marks its node `Failed` with "runtime shut down", whichever task it waited in.
- Creating a derived node or an async source block with no runtime at all panics, as `tokio::spawn` itself would, so a thread outside tokio enters a runtime first (`Handle::enter`). A plain source node needs no runtime.

### 11.4 Scheduling protocol

lithia's scheduler is derived from MV-RP, the thread-safe propagation algorithm of REScala (Drechsler, Mogk, Salvaneschi and Mezini, OOPSLA 2018). It keeps MV-RP's framing phase, exclusive runs per node and pipelining. It leaves out what MV-RP uses to make concurrent updates strictly serializable: per-node version histories, a serialization graph and retroactive repair. lithia promises only eventual consistency between concurrent propagation windows (8), so it needs none of these, and its bodies write to arbitrary nodes mid-propagation, which MV-RP's up-front framing could not predict anyway.

1. Locks. One short scheduling lock per node guards its entries, its run slot and the propagation windows it serves, the stamp of its last run, and its subscriber list. Its version and phase are atomics, so others read them without a second lock. A thread holds at most one scheduling lock at a time, except while creating a node (step 7) or starting a run. It never runs user code while holding one: releases, spawns, wakes, diagnostics and token closes are gathered under the lock and carried out after it is released. A write lock may already be held when a scheduling lock is taken, as when a panicking run fails its node, but no thread takes a write lock while holding a scheduling lock, and the protocol takes one only before its own node's scheduling lock, so this single order rules out deadlock. A lease's lock comes before the scheduling locks: ending a lease holds it while the anchors it counts are settled, which takes scheduling locks one at a time (10.1). A value cell's lock, or the sequence count of a primitive's word (11), is taken last. It is held only for a clone, or for a swap, a store or a copy in place of a value of at most 1 KiB that no reader holds, and for the stamp that follows (step 5), so it adds no order. Under a scheduling lock, a node creation also takes its creator's scheduling lock and then the new node's `held_by` cell. Deciding whether its parents fail a node takes its parent list and then each parent's failure cell. A change takes its node's stream sender once the node's write lock is released, and that of an async source's block; it clones the sender under the sender's lock and wakes the streams' tasks once that is released as well, as an output's change and a stabilization do, so a stream's waker runs with no lock of the node held and may make a stream of the node or write it. Flicker suppression (7.6) has a lock of its own, the stabilization lock, taken with or without the node's scheduling lock. It is held only to read the node's state and error, compare them with what was stabilized and move the stamps of what changed; it wakes no stream. A stabilization under a scheduling lock hands the streams of the node's state and error to its step, whose drain wakes them with the runs it wakes, and a stabilization under none wakes them itself; their sender's lock is a leaf. The error's lock and the cell of the stabilized error, read without the stabilization lock, are the only ones taken inside it, and while it is held, the copy of what was stabilized that compares without it is marked busy (7.6). A node's error and the phase bit that says it holds one change together under the error's own lock, a leaf. A node's body and comparator share one lock. A derived node's is a leaf: a run takes copies of both under it as it starts, with its run id, and compares its items with that comparator, and a keyed refresh and disposal replace them. An async source's holds its block in place (5). A run start, under the scheduling lock, takes the block and enters `Pending` under it, a seed looks whether the block has yet to start, and a cut rerun that it is the one refused. Inside the node's write lock, a write replaces the block and succeeds under it, and a run's item or failure lands under it once it has found its run still the node's, so that nothing replaces the block between that test and the landing. The value's cell, an output's cell and the error's lock are taken there, each a leaf, and no user code runs, as the comparators have run by then. A refresh, which may be made in the node's own `update`, takes this lock and not the write lock, and a comparator may make one, so the two stay apart. An output's comparator that owns data has a leaf lock of its own, so that freeing its host-node can take it: a comparison copies it under that lock, inside the write lock where it holds one, and compares once it has let go. Every other lock is a leaf taken under no other lithia lock: a keyed node's kept inputs, a trial's handed roots, a run's waker and its record of creations (which it lets go of before taking its creator's scheduling lock), a propagation window's settle hooks, a scope's newest window, the functions deferred over several windows, the scopes of plain tasks, and the diagnostics' sets of sites warned about. `docs/design/locks.md` tabulates every lock with what may be held around it. Debug builds check a scheduling lock's invariants each time it is released: entries in propagation window order, no runnable entry still waiting on a parent, every unreleased obligation holding a token, and no handover beside a run in flight.
   - Support takes no lock of its own (10.1). Settling a node takes its scheduling lock, and under it the leaf lock of support's self-reference. A writer registers under its own scheduling lock, adding itself to each target's writer list, a leaf. A rise's walk takes one scheduling lock at a time. So does lifting a cascade mark, which reads the parent list, creator and writers of a node whose mark it lifted, each under its own lock and outside any scheduling lock. A trial claims one node at a time under its scheduling lock, recording itself in a leaf lock beside it, and releases that lock before it waits for another trial's claim. It reads a candidate's parent list, creator and writers each under its own lock and outside any scheduling lock. Settling drops the strong references it took, and the self-references it let go of, only after releasing the lock, and emits its warnings then, so no node's teardown runs under it; inside an operation, those drops wait for the operation's end. Settling may run inside an `update`, `modify` or `equals` closure, with that node's write lock held.
   - At a run start a node takes its creator's scheduling lock inside its own, to see whether the creator still decides it (7.2, Creator order), as a new node takes its parents' inside its own (step 7): creators and parents have smaller `NodeId`s than the node (5.1), so every nested pair runs from a larger id to a smaller one and the order stays acyclic. A propagation window's record of writes is a leaf: nothing is locked inside it. So is a lineage's record of its creations (7.4), which a run's end takes inside its node's scheduling lock and a creation takes under no other lock, comparing keys only once it has let go of it.
2. Framing. The thread that delivers a batch frames its whole downstream region, opening an entry on every reachable node (7.2), before it releases any run, except a solo region written by an outside batch of writes alone (7.2), so a join never runs before its second path reaches it. A body's writes are framed when its poll delivers them, before its own subscribers are released. Framing is a graph walk with no user code in it.
3. Pipelining. Entries are per propagation window (7.2), so a later window can run a node as soon as an earlier run of it finishes, even while the earlier window is still busy further downstream. A release for one propagation window never touches another's entry, one scope's `flush` never waits on another scope's traffic through a shared node, and parents in different windows cannot starve a join. The protected replacement of 7.3, item 4, does the same for async nodes: a node whose input outpaces its body still publishes.
4. Release. The worker that finishes a run updates each child under that child's lock (7.2) and hands every ready child to the child's runtime. A release is gathered under its node's lock with the node's subscribers at that moment, and reaches exactly those; a write's release, which no entry holds, reaches the subscribers its framing walked, or, for a write left unframed, those it read as it recorded its wave (7.2). A framing walk goes on through the subscribers a node had when its entry opened, so a child is counted once, by a walk or a link, for each release that will reach it. Strong references taken from weak subscriber lists are dropped only after every lock is released. A ready async run gets a task of its own; for a ready synchronous run, the fast path decides (11.2):
   - Three hosts run the fast path: a run task, a runner task, and a `flush` waiting for a write it delivered itself, which runs on its own thread. While its fast path is open for a runtime, a host keeps every ready synchronous run of that runtime that its steps hand on, with no cap, and runs them after its own run. It runs them each as its task would have, with its own `catch_unwind` and no lock held while its body runs, in a loop rather than by recursion, and calls each body as a plain function rather than polling it as a future. The fast path is closed while a body polls, so a body that blocks until runs finish never waits for a run only its own poll's end would start; the runs the host holds wait where they are, in the closed fast path, until the body returns (11). A step that hands on from a closed fast path, such as an async run's poll or a run of another runtime, puts its runs into one runner task.
   - A host spreads what it holds only when that is worth a hand-off to another worker. It reads the clock after its first run and then every fourth run, and estimates the work it holds as the mean time of its runs so far times the runs held. When the runtime has two or more workers, at least two runs are held and the estimate reaches 50 µs, it ends its poll and splits the held runs evenly into runner tasks, at most one per worker, which each measure again. A node also records whether its last timed run took 20 µs or more. A step of at most 16 runs that readies a run of such a node spreads at once: about one runner task per worker, at most 16 runs each, the host keeping the first share. These times decide only where runs go, never what they do.
   - A run or runner task runs at most 32 runs this way, and stops after 50 µs, so it may overshoot by three cheap runs. What is left then goes on as above: split over runner tasks if it is worth spreading, else in one runner task, so a heavy body keeps tokio's own fairness and parallelism, and a task in tokio's LIFO slot, which other workers cannot steal from, waits at most that long.
   - A waiting `flush` has no time slice and no run limit of its own: each run it takes spends one unit of tokio's cooperative budget, the one a task has for each poll, and once the budget is spent it yields. It keeps the runs it holds in its future once it has yielded, and goes on with them when it is next polled, on whichever thread polls it. Under `block_on`, as in `#[lithia::main]`, the budget is the same and yielding only refills it. If the `flush` is dropped once it has yielded, each run it kept gets a task of its own, so the write still settles.
   - A run on the fast path closes its tokens when the task's poll ends, after its node's references are gone (10.1), and holds the runs it keeps by weak reference until it polls them. A runner task dropped before it runs, as a runtime that shuts down drops it, hands each run to a task of its own, which ends that run as a shutdown does (11.3).
5. Clock. Versions and run stamps come from one `AtomicU64`. A node puts its new value in its cell first, then takes its stamp with a `fetch_add` and stores it as its version, all before it releases the cell's lock, or before a primitive's sequence count shows the write done. An output's value is stamped the same way under its own cell, so an item that changes several outputs takes a stamp for each, and its release carries the newest. A run reads the clock for its `ran_at` before its body's first read. Both use `SeqCst` in v0, so a stamp at or below `ran_at` belongs to a value published before the run read anything, and a node is runnable only for a stamp strictly greater than `ran_at` (7.2). What a node stabilizes is stored the same way before the stamp that stabilizes it (7.6). Since no reader sees a value before its stamp is taken, a run that read a change publishes under a newer stamp than the change's, which is how a settling entry tells that the run absorbed it (7.2).
6. Propagation window accounting. Each propagation window counts its open entries atomically, whether a node or the run serving it holds them, and links to its parent window, which counts its open child windows; the root's count is the scope's. A run opens its children's entries before it closes its own, so the count never reaches zero while work remains, and always reaches it once work stops (7.2). A run task drops every strong reference to its node before closing its tokens (10.1). A run that ends at its first poll ends in one scheduling-lock section, before the drain that carries out its releases; its tokens close only after that drain, so its children's entries are open before its own close. An uncounted release (7.2) likewise opens its child's entry before the parent's token closes, and a thread that frames an unframed write again holds a token of the propagation window, opened only while the window is still open. Tokens of one propagation window that close together close in one step; opens stay one at a time, since a disposal may close an entry's token while a framing walk is under way. This is a single-process form of the progress tracking in timely dataflow.
7. Creation mid-propagation. A new node holds its own lock while it takes each parent's lock in turn. For every propagation window a parent has a framed open entry in, or still owes a counted release in through its in-flight run or a handover (5), the new node opens an entry that waits on that parent; these entries wait for the node's seed (7.1). Then any write still under way at its parents' sources without having been framed is framed again, from the source (7.2). A node with two parents or `batches: WHOLE` ends its parents' sources' cut-off for later writes. It reads every other parent's settled value (Case N). This is deadlock-free: a thread that reaches the new node through a parent it has already linked to holds no scheduling lock at that moment, and the protocol never holds a parent's lock while taking a child's.
8. Verification. The protocol and lifetimes are specified in TLA+ (`docs/tla`), and TLC gates a release; the scheduling spec also follows the state each node last stabilized, which must be the state it holds once its work ends, and which its children's resilience reads. Only the rerun rate, a diagnostic that changes no step, is not modelled. Loom models race the engine's own code, flicker suppression's stabilizations and readers among it.
   - The scheduling half models a run's one-step end and the walk cut-off below solo sources as the engine always takes them. It covers framing, releases, runs, supersession and handover, input that settles while it waits for a run and reruns its node later, cuts and cut reruns (an async writer's among them), seeds of one node from two deliveries at once, the propagation window tree, `batches: WHOLE`, creator order, panics and resilience, reflows and disposal, creation and first runs, keyed reruns, async source blocks, `defer`, runtime shutdown, a commit whose value lands a step before its stamp, sub-nodes with their state and error stamps (each moving alone, and on plain nodes too), and outputs, with feeds a write to an output does not stop and one to the node's own value does, whose emits land as they are made, and async nodes whose emits, of their own value or their outputs, changed or not, end a replacement run's protection with the release of the poll that made them and may be followed by a returned value, a source block among them, which a write stops.
   - TLC checks it for token conservation; waits only on releases still owed; consistency whenever `flush` returns, which `AbsorbedReleased` also checks below a change a run absorbed; following a write down its chains of single synchronous parents; glitch freedom; resilience; first runs only after the seed; reruns after reflows; a node reflowed from its own body leaving the rerun to its children, uncut; keyed refreshes and disposal; blocks a write stopped publishing nothing; deferred functions only after their propagation window; runs of a sub-node's readers only for changes of the sub-nodes they read; a source's writes framed and released only to the readers of the sub-nodes they changed, unless their delivery stabilized a state or an error; a reader of the state or the error rerun only for a change of what it reads; a superseded run's emits never published; a reader of an output failed with its node; no reader's last run on part of an item; and termination.
   - The lifetimes half covers anchors, leases, generations, keyed nodes and holdovers, support counted per node with its marks, trials, the rises' walks and the cascade marks that bound them (`Counted`; the models of the sweeps it replaced stay as their record), disposal and ghosts, children linked during a disposal, and the strong reference a run's task holds. TLC checks it for exact anchor counts, counts that match the edges, a let-go only of what no anchor reaches, no node freed while an anchor reaches it, no cascade mark left that nothing can lift, no leak and no early let-go once lithia has nothing left to do, ghosts that hold nothing, no run of a node let go of that nothing else reaches, none it declined still owed once something reaches it again (7.2), and termination.
   - loom model-checks the engine itself. Built with `RUSTFLAGS="--cfg lithia_loom"`, the engine swaps every mutex, atomic, thread-local, value cell and the version clock for loom's through one shim module, and runs bodies on a small model executor whose wakers move a parked task back to its queue, so a lost wakeup leaves the task parked and fails the model. The cfg is `lithia_loom` rather than `loom` because tokio itself reacts to `loom`. A clippy rule keeps any other lock, atomic or lazy cell out of the engine, except where a use says why loom need not see it.
   - Trials and rises walk in an order the graph fixes, support's one process-wide counter orders trials by age and only the order of ages is compared, and tokens that close together close in window-id order, so models running side by side explore the same interleavings.
   - `Arc` and `Weak` counts and tokio's internals stay outside loom. Every refcount-sensitive path is bracketed by locks or atomics loom does see, and stress runs check the rest.
   - The validation cases (13), edge-case tests, a random differential test, fault-injection tests, stress runs and Miri complete the checks; `docs/VERIFICATION.md` says what each covers, where it lives and how it runs.

Unlike in MV-RP, concurrent outside batches are not ordered as if they ran one after another: a join may combine changes from two propagation windows, unless it has `batches: WHOLE` (8). Within one propagation window, everything in section 7 holds unchanged. MV-RP measured 20–25% single-threaded overhead for its full machinery (section 5.2 of the paper); lithia's subset is measured in section 15.

## 12. Diagnostics

Every node carries its `Site` (4.3): file, line, column, module, function and the macro's tokens as written, and its name and node path. Every event below includes the site of the node concerned, except a panicking drop, whose node may be gone, a panicking deferred function, and an operation's falls and a trial, which belong to no one node; ghost panics include it in their message. Events are emitted outside every scheduling lock (11.4, step 1). A subscriber that panics is caught where the event is emitted, so it cannot interrupt the protocol; that event is lost.

| Event | `tracing` level | Also includes |
| --- | --- | --- |
| Run panicked (body or async source block) | warn | panic message |
| Node reran faster than the configured rate | warn | observed rate and threshold |
| First run: a node freed before its first run got under way, meaning finished, emitted in a poll that suspended, or was polled a second time | warn | that nothing outside lithia held it or its parents |
| Growth: support holds 1 000, 10 000, … nodes created at one site | warn | the count, and `.scoped()` or `dispose` as the fix |
| Unread memo: a memo support keeps running though nothing reads it | warn | `.scoped()` or `dispose` as the fix |
| A cycle cut a writer that holds a value | warn | the writer's site and the written node's, at the head of the chain; for a cut decided as a node is seeded (a creation, a reflow, a rerun), the seeded node |
| A dropped value or body panicked | warn | panic message |
| A deferred function panicked | warn | panic message |
| A run created a key twice at one site | warn, once for the run | the site; the nodes are matched in creation order (10.1) |
| A `batches: WHOLE` node ran before every propagation window reached it whole, after 64 became ready while it waited | warn | the bound; once per site (7.2) |
| Node failed through its parents | debug | the first parent failure |
| A key outside any body, which has nothing to reclaim | debug | the site; the node is created as usual (3.2) |
| Ghost read under `disposed: MASK` or `PEND` | debug | the `disposed` value |
| A cycle cut an effect | debug | the writer's site and the written node's, as above; the effect reruns once the propagation window settles (7.4) |
| Run superseded or aborted | trace | run counter |
| An operation that counted falls or rises | trace | falls, candidates, rises, the nodes their walks visited and the most one visited (10.1) |
| A trial | trace | candidates, nodes claimed, nodes let go of, and whether an older trial stopped it (10.1) |

First run. Only a top-level node with a body, or a node created under a creator that is gone, can warn: an async source block nothing holds, or an effect whose parents nobody holds (Cases AN, AU). It does not warn when it is freed through its own disposal, an ancestor's disposal that freed it, or its creator's disposal (Case AR). Nodes created by runs never warn, since their generation holds them until their creator's next run is decided, so the check needs no knowledge of value drops. Outside lithia tasks, how far a first run got depends on timing, and the warning reports when it had not.

Growth. Each site counts the nodes support holds, and warns when the count reaches 1 000, then 10 000, and so on; a let-go lowers it. It names the site of a per-request memo or a per-connection effect that was meant to stop, and of a node that holds itself (10.1).

Unread memo. Once per site, when a top-level node whose value is not `()`, which support holds, has no outside handle, captured handle, child or `changes()` stream left, lithia warns. It checks when the node's last anchor falls and support keeps it, and when it loses its last child, its last captured handle or its last `changes()` stream. Nodes that may write are exempt, since their writes may be what they are for (Case AT). The value's type decides only this warning, never a lifetime.

Rerun rate. Each node counts its run starts, under the scheduling lock its run start holds, in one-second windows and warns once per window when the count passes the threshold; the clock is read as a window opens, every 1 024 runs and once past the threshold, so a window may close up to 1 023 runs late. The threshold is 50 000 runs per second by default, overridden by the `LITHIA_RERUN_RATE` environment variable, read once per process; a value of 0, or one that does not parse as a whole number, leaves the default, without notice. One node driven as fast as `flush` allows reruns about 780 000 times a second on the benchmark's machine (15), so the default flags a node long before it reaches that.

Devtools are out of scope and on the roadmap (16).

## 13. Validation cases

Case A is the agreed acceptance case. Cases B to CV pin down the rules above, and most rules cite the cases that pin them; Cases K and O pinned down generator bodies and are retired, their letters kept; where a case and the rules disagree, the rules win and the case is corrected.

Each case is a test in the `lithia-validation` crate (`crates/validation`), written as the rules require, in a file of its own in `tests/validation` named for its letter and subject; together they build one test binary, `tests/validation/main.rs`. `tests/compile.rs` compiles the programs of Cases AH and CI and Case CF's refused form, beside the compile errors of 4.6. Case CJ is a test binary of its own, `tests/named_types`, with its programs in `compiles` and `compile_errors/named_types`; the crate's library is the other crate whose types it names, with sites in files it includes, one its build script writes, and doctests of its own. Case CM is the crate `renamed` (`crates/validation/renamed`), which names lithia-core `reactive`.

All 98 cases pass on Linux (x86-64 and ARM), macOS and Windows, repeatedly, in debug and release builds and on one core. Every test of the cases but six runs under the test timeout of 3.5, so a `flush` or `settled` that never returns fails the case instead of stalling it. The six run without it on purpose: Case AG is a plain `#[test]`, `case_ai_under_a_plain_tokio_runtime`, `case_an_an_aborted_async_block_warns` and Case CJ's `set_values_writes_outside_a_lithia_task_too` are `#[tokio::test]`s, and Case CK's two tests of `#[lithia::main]` call it from plain `#[test]`s. Test utilities such as `settled` and `live_nodes` live in `lithia::testing`, which lithia's `test-util` feature builds; the edge-case tests, the random differential test and the loom models live in the `lithia-test` crate (`docs/VERIFICATION.md`).

| Case | What it pins down | File |
| --- | --- | --- |
| A | Nested creation and a write-back stop | `a_nested_creation.rs` |
| B | Diamond | `b_diamond.rs` |
| C | Clamping cycle | `c_clamp_cycle.rs` |
| D | Optimistic async | `d_optimistic_async.rs` |
| E | Panic, recovery and resilience | `e_panic_and_resilience.rs` |
| F | Ghosts | `f_ghosts_and_views.rs` |
| G | Async source node | `g_async_source.rs` |
| H | Sibling of a write cycle | `h_cycle_sibling.rs` |
| I | Returning a derived node | `i_returned_memo.rs` |
| J | An effect lives while its parent can change | `j_effect_lives_while_parent_can_change.rs` |
| K | Retired: generator bodies are gone | — |
| L | An emit before an await publishes as the poll suspends, and the output is `Ready` while its run goes on | `l_emit_before_await.rs` |
| M | Clamping through a memo | `m_clamp_through_memo.rs` |
| N | Node created mid-propagation | `n_created_mid_propagation.rs` |
| O | Retired with generator bodies: a run that published nothing | — |
| P | Unconditional write-back | `p_unconditional_writeback.rs` |
| Q | A cut scoped to its item | `q_cut_scoped_to_its_item.rs` |
| R | An equal parent stops propagation | `r_equal_parent_stops_propagation.rs` |
| S | A loop through node creation is cut | `s_loop_through_creation.rs` |
| T | A refused writer releases its children, and reruns once its propagation window settles | `t_cut_writer_releases_children.rs` |
| U | A loader feeds its creator | `u_loader_feeds_its_creator.rs` |
| V | Reflow reruns children on an equal value | `v_reflow.rs` |
| W | Reflow from a node's own body | `w_reflow_from_own_body.rs` |
| X | Defer feeds a value back on purpose | `x_defer_feeds_back.rs` |
| Y | Changes() yields the current value first and ends at disposal | `y_changes.rs` |
| Z | Modify publishes a changed copy | `z_modify.rs` |
| AA | Spawn\_blocking from a body | `aa_spawn_blocking.rs` |
| AB | `resilience: PARTIAL` fails only when every parent has failed | `ab_partial_resilience.rs` |
| AC | A ghost with a surviving child | `ac_ghost_with_surviving_child.rs` |
| AD | A ghost under `disposed: MASK` or `PEND` fails no child, whatever its resilience | `ad_kept_ghosts_fail_no_child.rs` |
| AE | A panicking body still propagates its writes | `ae_panic_still_propagates_writes.rs` |
| AF | Live\_nodes catches a value cycle | `af_live_nodes_catch_value_cycle.rs` |
| AG | A graph spanning two runtimes | `ag_graph_across_runtimes.rs` |
| AH | A bare effect compiles, and a bare scoped effect warns | `bare_effect.rs`, `must_use.rs` |
| AI | The motivating example | `ai_effect_needs_no_handle.rs` |
| AJ | A writer keeps its target's watchers alive | `aj_writer_keeps_watchers_alive.rs` |
| AK | A reader keeps nothing alive | `ak_reader_keeps_nothing_alive.rs` |
| AL | A body rebuilds its children on every run | `al_body_rebuilds_children.rs` |
| AM | A child stored in another node's value outlives its creator's rerun | `am_stored_child_outlives_rerun.rs` |
| AN | An async source block lives by its handles | `an_async_block_lives_by_handles.rs` |
| AO | An idle child on its creator's parent runs exactly once per change | `ao_idle_old_child_never_reruns.rs` |
| AP | Captures through a `Vec`, `self` and a generic helper are internal handles | `ap_captures_are_internal_handles.rs` |
| AQ | A write that supersedes an async block releases what the block created | `aq_superseding_write_releases_creations.rs` |
| AR | A node disposed while its body runs | `ar_creations_under_disposed_body.rs` |
| AS | A two-way binding of `move` bodies lives while an anchor reaches it | `as_move_bodies_take_internal_handles.rs` |
| AT | Per-request memos | `at_per_request_memos.rs` |
| AU | An effect whose parents nobody holds is freed before its first run, with the warning | `au_effect_on_nothing_held_never_runs.rs` |
| AV | Support returns through a handle a body sends out, and passes through a node let go of | `av_support_returns_through_sent_handle.rs` |
| AW | Self-support | `aw_self_support.rs` |
| AX | A creator and a child that may write the creator's parent are freed together | `ax_child_writing_creators_parent.rs` |
| AY | Field paths classify the handles of a value captured whole | `ay_field_paths.rs` |
| AZ | An `Accessor` to a plain source node anchors nothing | `az_escaping_accessor_anchors_nothing.rs` |
| BA | A scoped child kept by its run's value lives exactly as long as that value | `ba_scoped_child_lives_with_value.rs` |
| BB | An effect owned by a struct field through `.scoped()` | `bb_scoped_field.rs` |
| BC | A plain source node and an async source block behave alike | `bc_both_kinds_of_source_alike.rs` |
| BD | Rows keep their nodes by key; only a changed or new row runs, a removed one is freed | `bd_rows_keep_their_nodes.rs` |
| BE | A keyed source node takes the list's value when the list gives another, keeps what was written from elsewhere until then, and keeps its watchers | `be_keyed_source_takes_new_values.rs` |
| BF | A keyed node is reclaimed only with the same parents; otherwise a new one is created | `bf_new_parents_make_new_node.rs` |
| BG | Duplicate keys are matched in creation order and warned about | `bg_duplicate_keys.rs` |
| BH | Keyed async nodes keep running when their captures are equal and restart when not | `bh_keyed_async_nodes.rs` |
| BI | A superseded creator's keyed nodes wait for its follow-up run, which reclaims them | `bi_superseded_run_hands_keyed_nodes_on.rs` |
| BJ | A key outside any body has nothing to reclaim; the node is created as usual | `bj_key_outside_a_body.rs` |
| BK | An `Arc` capture compares by pointer; a capture without `PartialEq` always counts as changed | `bk_captures_without_partial_eq.rs` |
| BL | Every body form sees its captures by reference; a `move` block owns what it moved in | `bl_captures_by_reference.rs` |
| BM | An option's value may be any expression of its type | `bm_computed_option_values.rs` |
| BN | A reclaim needs the same policies, and takes the creation's comparator | `bn_reclaim_shape_and_comparator.rs` |
| BO | A new child of a ghost behaves as a surviving child; with only ghosts for parents, it is one | `bo_new_children_of_ghosts.rs` |
| BP | A handle a `move` block moves out counts once the block has ended | `bp_handle_moved_out_of_block.rs` |
| BQ | An anchor's return holds again what support let go of | `bq_anchor_returns.rs` |
| BR | A creator decides its children before they run | `br_creator_order.rs` |
| BS | An async node whose input outpaces its body still publishes, and one with outputs still reaches their readers | `bs_progress_under_fast_input.rs` |
| BT | A child failed through a parent that recovers is restored without running while its last value matches its inputs | `bt_resilience_recovers_by_state.rs` |
| BU | A cut writer reruns once its propagation window has settled | `bu_cut_writer_reruns.rs` |
| BV | A `batches: WHOLE` join waits for every propagation window that has reached it | `bv_batches_whole.rs` |
| BW | `lithia::testing::settled` follows the subtree's writes | `bw_settled_follows_writes.rs` |
| BX | A reader of one sub-node of a node reruns only when that sub-node changes, and a reader of its state stamp when its state does | `bx_sub_node_readers.rs` |
| BY | A function named by `node!` is called and an async one awaited, a future value is awaited, and a value in parentheses or of a generic type is kept | `by_functions_and_futures_make_sources.rs` |
| BZ | A derived node's `emit` changes only the outputs it names: readers of outputs not emitted do not run, and a reader of two outputs settles on each run whole | `bz_emit_changes_only_named_outputs.rs` |
| CA | A source node with outputs runs its body when it is created: emitted outputs start with their values, `Ready`, and the others with `init`, `Pending` until something gives them a value; a block without outputs gives its node what it emits | `ca_source_body_runs_at_creation.rs` |
| CB | A source output is a source node: a write to it never stops the body, the body's next emit replaces it, the later of the two is kept, and a write after creation replaces the creation run's emits | `cb_output_write_never_stops_body.rs` |
| CC | A node of fields: each field any `node!` form, written bare or in `node!(…)`, a field naming the fields before it, and `node!(node!(b: 5))` the same as `node!(b: 5)` | `cc_fields.rs` |
| CD | A dependency on an output, `\|b.c\|`, reruns only when that output changes, and one on `\|b\|` only when `b`'s own value does; `\|b.c as color\|` gives the body `color` alone | `cd_output_dependencies.rs` |
| CE | A node given as the value of `node!` is that node; in parentheses it is held as a value | `ce_node_as_value.rs` |
| CF | `\|x\| name { … }` declares an output with a body; a struct literal returned in parentheses; braces only a struct literal can hold are refused with a hint | `cf_named_output_with_body.rs`, `struct_literal_in_braces.rs` |
| CG | An output is pending with `init`, or its type's default, until its first value, whatever its body does; then no run changes its state but by an emit, and a panic fails those whose `resilience` says so | `cg_output_pending_until_emitted.rs` |
| CH | A node of 200 outputs: a write of one runs only that output's readers | `ch_any_number_of_outputs.rs` |
| CI | A dependency's read is dereferenced where a `Ref` cannot stand, in every body form, and a comparison of values that are not `Copy` moves neither, and a `Ref` compares with a read on either side; elsewhere it is the `Ref`, and taking it as the value fails as outside `node!` | `dereferenced_reads.rs`, `read_is_a_ref.rs` |
| CJ | A sub-graph named by its `let` is the type `types!()` defines: written in signatures in other modules and in another crate, which reads `SubGraphType` of it and of its nested types, with its views `PosAccessor` and `PosSetter` and its values `PosDto`, `pub` sub-nodes only, of every role, nested and named leaves' too, plain data written by a struct literal in other modules and in another crate, with no host-node's value, no field that is not `pub`, a nested sub-graph that is not `pub` left out with all it holds, and no field at all where none is `pub`, with no `Clone` of its own, all four linked by `Views` and read by the type's trait `PosFields`, `pub` sub-nodes only, nested ones by their own trait, its nodes' sites carrying its type's name and node path and a field's node its outer's with its field's, kept in collections and moved to tasks and threads, nested three deep, built by each branch of an `if` or arm of a `match` one named `let` takes, named by its function's return type where a function, method or associated function returns it by its tail or a `return`, a field written as a `node!` named by its outer and its field, named from their file in an `include!`d file and a build script's and typed by the including module, and named in merged and standalone doctests, nested sub-graphs in a module of the outer type's name, which hide no type of the module, fields private across modules, types and visibilities spelled with `self::` and `super::` as written, and every operation of an unnamed sub-graph; a leaf named by its `let` is its handle's type, `BarAccessor` and `BarSetter` taking `a.accessor()` and `a.setter()` and `BarDto` its value, named from another module, of the type a suffix, a cast, a typed closure, a typed `init` or a binding says; a field given a cast or a named leaf by name holds a source node of its type; code generic over `SubGraphType` takes a named sub-graph and an unnamed one alike; a crate built on lithia reads each `pub` subtle of each view of handles through the hidden hook, by its path, role and handle, reads them into the values, writes values back to the sources and subscribes to each; a field given by name an existing derived node, an accessor, a source node, a named sub-graph or an earlier field holds what its binding says, a named type of another module of the file held by its path in each view, of the type found there, given a reference to a handle it holds a clone of it, the same node, and a handle's type written at a field is its role; a name taken twice, taken by an item, by a type alias or an import by name, which says what it is and the handle to write in its place, in a module with `types!()` or without, a view's or trait's name taken by an item or another site's, or by no `types!()`, a name a glob import brings in too (E0659), a named leaf whose value says no type, a sub-node whose type is neither written nor found, a field given by name whose binding says too little or an unnamed sub-graph, a field given a reference to a value or to a readable value that is no handle, a handle written at a field that its node is not, a body whose value is not `()`, a generic parameter or a function's import in a type, `pub` sub-nodes alike in PascalCase, `node!`s of one named `let` or the values of one function that differ, a `let` naming the type its function's value is named by, a named site in a `macro_rules!` body, a `types!()` inside a function or twice in a module are errors, a user's `Display` beside one of a written host type conflicts while one for a host of `()` is the type's, and a typed field given a node by a name whose binding says nothing is taken for a source node; the attributes `types!(…)` is given go on the structs of the views they are labelled for, or of every view, nested ones too, and on no leaf's alias, the values deriving what their values' types have, a field of another module's values included, `Clone` and `Debug` left out of a derive on the views of handles and kept on the values, a user's `Clone`, `Debug`, `Display` and methods on the values, and `#[cfg]`, an unlabelled derive no handle can have, said to go on the values, a derive of `Default` labelled for a view of handles, a derive the fields lack and a label out of the grammar errors | `named_types/`, `compiles/named_types.rs`, `compiles/named_types_user_impls.rs`, `compiles/named_types_derives.rs`, `compiles/dto.rs`, `compile_errors/named_types/`, the library's own items and doctests (`src/lib.rs`, `src/included.rs`, `build.rs`) |
| CK | `#[lithia::main]` and `#[lithia::test]` take tokio's attribute, arguments and all: the entry task's writes of one poll form one batch on a multi-threaded runtime, a current-thread one and one tokio names, and the bare attributes reach tokio through lithia in a crate whose `tokio` is not tokio, a bare test on a multi-threaded runtime | `ck_entry_takes_tokios_attribute.rs` |
| CL | A node's state and error are read, depended on and streamed apart: a reader of either reruns only when it changes, a reader of the value for neither, and the error is kept while a rerun is pending | `cl_state_and_error.rs` |
| CM | A crate that depends on lithia-core as `reactive`, with no crate named `lithia`, builds every form, named types, outputs, keyed and async nodes and the entry attributes, through `::reactive`, and its calls written `reactive::node!` are sites named by their `let`s | `crates/validation/renamed` |
| CN | A derived body is async without being marked: one that awaits, one that is an async block and one whose value is a future run as an `async \|…\|` body does, pending while they wait and starting with `init`, and a future in parentheses is kept as the value | `cn_async_without_marking.rs` |
| CO | A keyed creation reclaims a node only if it reads the same sub-nodes of each parent: a dependency moved to another output of one host-node makes a new node, which reruns on the output it reads | `co_keyed_reclaim_by_read_masks.rs` |
| CP | A run its runtime drops while it waits ends as a failure, `Pending` then `Failed`, and never `Ready` first, to a reader on another runtime | `cp_runtime_shutdown_fails_its_runs.rs` |
| CQ | An output's first emit moves its state from `Pending` to `Ready`, whatever its host-node's state, and a reader of the output's state reruns then | `cq_first_emit_moves_state.rs` |
| CR | A node its parents keep failing keeps its failure while the causes stay the same failures: its error does not change and no reader of it reruns | `cr_failure_kept_while_causes_stay.rs` |
| CS | A run that emits nothing leaves its node's value and completes, so a body is a filter, and clears a failure as any success does | `cs_run_that_emits_nothing_is_a_filter.rs` |
| CT | An async block that emits its node's own value feeds it: `Ready` from the first emit, its own emits stopping nothing, until a write from outside stops it, with outputs or without | `ct_block_feeds_its_own_node.rs` |
| CU | An emit writes the node of the body it is written in: a closure of the body called there does, and one carried into another body panics, naming both, and changes neither node | `cu_emit_carried_out_of_its_body.rs` |
| CV | An `emit` takes a value or a future alike | `cv_emit_is_agnostic_to_chroma.rs` |

## 14. Temporarily tolerated behavioural inconsistencies

Each exception to Behavioural Consistency or Loud Failures (1) that is found is listed here, with where it applies and what to investigate, until it is fixed or turns out to be a rule, which is then stated where it applies. Known faults that are not exceptions to a rule, such as rare races, are in `docs/known_bugs.md`.

- A node's state and error readers see its stabilized state and error, by flicker suppression (3.4, 7.6). So a write's change of state or error, as a write that clears a source node's failure (6.1) or ends its `Pending` (8), shows only once the write is delivered, at the end of its batch, whereas the node's value follows its own rule and shows at once (6.1). Within one batch, `fed.set(4)` is read back as `4` while `fed.node.state()` still reads `Failed`. State and error are special, as they are stabilized for a node's children where those read its value, but in the end they should not follow a rule of their own. It needs a reader of a node's state or error that reads it in the batch that wrote the node. To investigate: one rule for both, readers of the state and the error that see a write's change as its value is seen, or values read as stabilized.
- A cut writer's rerun leaves alone every node its lineage wrote in the propagation window it was cut in (7.4), and a host-node's outputs count as written together. So a write to one output leaves alone every output of that host-node, and a rerun's write to another of them in that propagation window returns as if equal and is lost. It needs a writer whose rerun writes a different output of the same host-node than the one it wrote before. To investigate: leaving alone the outputs written, not the host-node's.

## 15. Benchmarks

The benchmarks live in the `lithia-bench` crate: `cargo bench -p lithia-bench` prints one table of results, and `cargo bench -p lithia-bench --bench allocs` counts heap allocations per run, per write and per node. `docs/BENCHMARKS.md` holds every recorded result, with the machine and the versions compared. On a 2-core shared cloud machine, in release mode, lithia 1.0.0-rc.4 (the figures against rc.3 are in `docs/BENCHMARKS.md`):

- runs a synchronous body on the fast path for about 0.6 µs, against about 4 µs as a task of its own (measured at v0.4.0); framing a 1 000-wide fan-out costs about 0.7 ms per write;
- clones and drops a handle in about 26 ns, against 13 ns for a bare `Arc`, and reads a `u64` in about 10 ns;
- creates a bound effect in about 1.0 µs, and one held by support in about 1.0 µs; dropping a hub's handle lets go of its 10 000 handle-less watchers and frees them on that thread in about 8 ms;
- reruns one node about 690 000 times a second when driven as fast as `flush` allows;
- makes under 0.05 allocations per run on a chain or a fan-out of synchronous runs, 3 per detached write with one child, and 10 per node it creates. A plain source node is two allocations, its record and its stamp record (7.6), 568 bytes in all on a 64-bit target, and 8 more with the `test-util` feature, for the pointer to what `settled` follows from it (11.3).

They show orders of magnitude and relative costs only. `cargo bench -p lithia-bench --bench scaling`, run only on request, measures letting go of hubs, creating nodes beside the same allocations made without lithia, the version clock, value cells and the scheduling locks at 1 to N threads. On a 16-core desktop (`docs/BENCHMARKS.md`), a last-handle drop on a supported node, which takes no lock (10.1), costs about 70 ns on each of one to eight threads at once and 150 ns on each of 32; a write to a node of each thread's own, which shares the version clock, about 270 ns and 690 ns. Letting go of nodes takes no process-wide lock either (10.1); how it scales on many cores is still to be measured (16). Creating nodes on 32 threads at once costs several times what it costs on one; on one thread, with the system allocator, half of a creation on a fresh heap is the first touch of the node's 1 136 bytes, and whether the many-core cost is that memory or state the creations share is still to be measured there. Letting go of a feedback mesh costs more than with the sweeps counted support replaced: on lithia-bench's `mesh-create` case, 49.7% more instructions (6.20 million against 4.14) and 1.49 times the time on one CPU, since each node let go of runs a trial of its own (10.1); this is being looked at for rc.4.

## 16. Roadmap

Expected changes, and what they replace. None changes the API or a behaviour this spec states; each lands in a minor or patch release:

- Letting go on many cores: support takes no process-wide lock (10.1), and measurements on 8–64 cores of letting go, the fast path and the padding of hot statics are still to run. All are internal.
- `Share` and precise captures. Handles will implement Rust's planned `Share` trait once it stabilizes, and captures of `Share` types will use it; the capture rule stays the same (4.2).
- Keyed collections. A keyed map over a collection node, which would let a list's rerun visit only the rows that changed instead of probing every row's captures; `key` covers the rows' own nodes (10.1, Keyed nodes).
- An option for waiting on pending parents, such as `parents: READY | ANY`, beside `batches`, whose default keeps today's behaviour; a ghost under `disposed: PEND` would keep a waiting child waiting (3.2, 8, 10.5).
- Writable derived nodes, derived outputs included. Because a write is a run, Solid-style writable memos need no new machinery (1, 8): a write overrides the value until the body's next run or emit replaces it, as for source outputs (3.7).
- Devtools (12), and further performance work guided by the benchmarks in section 15 (11.2).
- Views as associated types. Once Rust's inherent associated types stabilize (rust-lang/rust#8995, still unstable, and long blocked on lazy normalization, which the next-generation trait solver provides), each named type's views become reachable as its associated types too, `Pos::Accessor`, `Pos::Setter` and `Pos::Dto`, the generated names kept as they are; a trait cannot be an associated type, so `PosFields` keeps its name (4.3).
- Variants. lithia is the general-purpose core and takes no usage constraints, in `node!` or in a macro beside it; a variant can impose what the core cannot, such as borrowing scopes (1). lita, a signal-processing variant with GPU-backed, eagerly caching graphs, carries its constraints in `process!`, built on `node!`; a GUI variant is to come.

Three changes would alter stated behaviour after 1.0, so they come as options or in a major version:

- Removing `#[lithia::main]`, once tasks lithia did not start can form batches too (3.5, 6.2, 17).
- Rewiring a reclaimed node to new parents, which needs a dynamic topological order, such as Pearce and Kelly's, in place of `NodeId` order; new parents give a new node (10.1).
- Type-directed classification of captures inside containers, so a handle in a captured `Vec` can be read-only, once specialization or a stable equivalent allows it (4.2).

## 17. Open questions

These are additive, so each can come in a minor release:

- Nested outputs, such as `(pos { … } (x, y))`: one change stamp per leaf, with `pos` reading the leaves' stamps, or an output that is itself a sub-graph? Fields of a type declared elsewhere stay one output either way (3.7).
- Write cycles in rounds, as an option a node opts into, so that run counts are fixed? Run counts in an eight-way binding mesh vary with scheduling, from 16 to 49 (7.4, `docs/BENCHMARKS.md`).
- Keep `Site`'s tokens (4.3) in release builds, or only behind a diagnostics feature?
- Tasks lithia did not start get one batch per write. Offer a runtime hook to batch them too? Batching cuts the cost of 100 writes from 133 µs to 17 µs (`docs/BENCHMARKS.md`).
- The rerun-rate threshold is an environment variable (`LITHIA_RERUN_RATE`); should it also get an API (12)?
- An in-place `modify` would need reads to take a brief lock, which slows every read and lets cross-node reads inside closures deadlock. Worth it, as a method of its own, for large values?

Questions resolved in earlier versions are recorded in `CHANGELOG.md`.
