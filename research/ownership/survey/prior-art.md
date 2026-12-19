<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Prior art: owning and freeing

Checked on 2026-12-05, against the versions in the first table. How other reactive libraries, Rust's own
patterns and reference-counted runtimes answer the round's two questions (`../README.md`): a scope a
host-node could open for its sub-nodes and what its body makes, and letting go that is deterministic and
cheap without a sweep under one lock or threads of lithia's own.

Every mechanism is judged on the round's loop:

```rust
let local_user = node!(id: -1, name: "guest", age: -1);   // global scope
let user_synchronizer = node!(|local_user.id| {             // elsewhere
    let user_data = fetch_user(local_user.id.get());
    local_user.name.set(user_data.name);
    user_data
});
```

Nothing holds `user_synchronizer` but `local_user`'s ability to change, and it writes `local_user`. For
it to live without a handle, something must hold it: an owner, lithia's support, or its parent
`local_user.id`. If its parent holds it, `local_user.id` and `user_synchronizer` hold each other and the
capture holds `local_user.name`: a reference cycle, formed by use, not by creation, between nodes made in
different places. Once `local_user`'s last outside hold goes, the loop must be found and freed with no
order to follow. For each mechanism: whether it frees the loop, how soon, how much it scans, on which
thread, and whether the user must declare anything.

Words. An *owner* frees what it owns when it ends, whatever else still refers to it; a *holder* drops
one reference. A *ghost* is a handle whose node was freed while the handle lived (spec §10.5). Edges are
named lithia's way: a parent feeds a child.

| Project | Version read | Released |
| --- | --- | --- |
| Leptos `reactive_graph` | 0.2.16 | 2026-10-14 |
| Sycamore `sycamore-reactive` | 0.9.4 (0.10.0-beta.1 compared) | 2026-10-06 (2026-11-09) |
| Dioxus `generational-box`, `dioxus-signals`, `dioxus-core` | 0.7.10 | 2026-07-30 |
| Solid `@solidjs/signals` | 2.0.4 | 2026-11-25 |
| Vue `@vue/reactivity` | 3.5.47 | 2026-12-03 |
| Svelte | 5.60.2 (docs on `main`) | 2026-12-04 |
| MobX | 7.1.8 (docs on `main`) | 2026-11-26 |
| Angular | 22.3.2 (docs and source on `main`) | 2026-12-01 |
| Salsa | 0.28.7 | 2026-11-28 |
| Nim | 2.4.2 tag; `devel` for `orc.nim` | |
| CPython | `main`, `InternalDocs/garbage_collector.md` | |
| crossbeam-epoch, basedrop, rtrb | 0.9.21, 0.1.3, 0.4.1 | 2026-09-05, 2025-10-29, 2026-10-25 |
| dumpster, bacon_rajan_cc, cactusref, gcmodule, gc | 2.1.0, 0.4.0, 0.5.0, 0.3.3, 0.5.1 | 2026-02-04, 2022-07-22, 2023-12-24, 2020-04-12, 2025-07-14 |
| tokio, tokio-util | 1.54.1, 0.7.20 | 2026-10-21, 2026-10-09 |
| bumpalo, typed-arena, slotmap, defer-drop | 3.20.4, 2.0.2, 1.1.1, 1.3.0 | 2026-11-13, 2023-01-09, 2025-12-06, 2022-11-02 |

## In short

- **Two families.** Owner trees (Leptos, Sycamore, Dioxus, Solid, Vue, Svelte, Angular) free by creation
  context: what was made while an owner was current dies with it, references or not. They never trace,
  and pay with declarations (a root, a scope, an injection context), ghosts for escaped handles, and
  leaks for anything made outside an owner. The JavaScript ones lean on the language's tracing collector
  for the rest. Reachability systems (MobX's rule, Angular's liveness, Incremental's necessity, lithia's
  support) free what nothing outside can still observe or change.
- **The loop is formed by use.** No creation scope sees it: owners, regions and a host-node scope free it
  only if the writer happens to be made inside the owner. What finds it is something that follows
  references: a weak edge chosen in advance, a tracing collector, or local cycle collection that subtracts
  the references a cluster gives itself (Bacon and Rajan's trial deletion from candidate roots, Nim's ORC,
  dumpster, cactusref; CPython over a whole generation).
- **Trial deletion is support's shape.** lithia's sweep, a search from the starting points and a least
  fixpoint over the region they reach, is a synchronous, local trial deletion whose external references
  are anchors. The prior art makes the same idea cheap by freeing at zero what cannot be in a cycle,
  skipping kinds that cannot close one, batching candidates, running per thread or concurrently without a
  global lock, and freeing a found cluster by breaking its internal edges so that each member is freed by
  its own count.
- **Drops need no thread of their own.** Libraries drop inline outside their locks, at a quiescent point
  the API exposes (Salsa), amortised over threads already working (crossbeam-epoch, dumpster, ORC), or
  where the value's own type says (basedrop).

## Reactive libraries

### Leptos (`reactive_graph` 0.2.16)

**What it does.** Every effect, memo and root has an `Owner`; while one runs it is its thread's current
owner, held in a thread-local. Arena types (`RwSignal`, `Memo`, `Effect`, `StoredValue`) are `Copy`
indices into one `SlotMap` of `Box<dyn Any + Send + Sync>` behind one process-wide `RwLock` (one per
root with the `sandboxed-arenas` feature); making one registers it with the current owner. Owners link to
parent and children through `Weak`s, and the graph's edges are `Weak` both ways (`AnySource`,
`AnySubscriber`), so a node is held strongly only by its arena entry, an `Arc` handle, or a closure that
captured one. The `Arc*` types (`ArcRwSignal`, `ArcMemo`) are plain reference counts outside the tree.

**How it frees.** `Owner::cleanup` cleans its children, runs its `on_cleanup` callbacks, then removes its
arena entries; the values are gathered under the arena's write lock and dropped after it is released. An
effect or memo cleans its owner before each rerun (`with_cleanup`), so what a run made dies at the next
run. An `Effect`'s task holds its state only through a `Weak`: removing the arena entry drops the state,
which wakes the task once more; it ends and drops the effect's own owner, which cleans what the effect
made. Freeing is inline, on whichever thread cleans or on the executor that polls the effect's task; it
walks what the owner holds and takes the shared arena's write lock.

**What it asks.** Make each signal under the owner that should end it. An arena item made with no current
owner is registered nowhere and lives until `dispose` (`arena_item.rs`). The book's example: a signal per
todo made higher up "is not automatically disposed when you remove the todo from the list, but must be
manually disposed, or it will 'leak' for as long as its owner is still alive". The Arc types "can safely
be used in situations in which the arena-allocated equivalents would either be leaked or used after being
disposed."

**Escapes and cycles.** A read after disposal panics, naming where the value was defined; `try_` forms
return `None`; a write does nothing (the book says it warns; in 0.2.16 `set` warns only when the value is
not disposed). Arena handles own nothing, so no value can form a reference cycle through one. Arc types
count like `Arc`: a cycle of them leaks.

**The loop.** At global scope there is no owner, so an `Effect`, always an arena item, is never freed,
whatever its signals are. A `RenderEffect` is instead "canceled when the `RenderEffect` itself is dropped,
rather than being stored in the reactive system": since graph edges are weak, the loop then holds nothing,
and without a handle of its own the effect stops at once and never runs. Under a declared root, cleaning
the root frees both at once: one walk of its list, on the cleaning thread.

### Sycamore (0.9.4)

**What it does.** `create_root` makes a `Root` holding every node in one `RefCell<SlotMap>`, with the
current root in a thread-local. Each node records its creator as `parent` and is listed in the parent's
`children`. Signals are `Copy` (an id and a `&'static Root`). The `Root` itself is leaked (`Box::leak`,
kept in a static list): "there should be no memory leak at all except for the `Root` itself". 0.10.0-beta.1
keeps the same ownership code.

**How it frees.** Before a node's update runs, `dispose_children` runs its cleanups and disposes the
children ("Destroy anything created in a previous update"); `dispose` frees children first, then unlinks
the node from its dependencies and dependents. `RootHandle::dispose` reinitialises the root, freeing its
slot map. Single-threaded, inline.

**What it asks; escapes; cycles.** Everything inside a root: `Root::global()` panics "no root found"
outside one. A disposed signal's access panics, "signal was disposed. Created at …"; `is_alive()` checks.
Updates follow a depth-first topological sort that panics on a cycle ("cyclic reactive dependency");
reference cycles cannot form through ids.

**The loop.** Outside a root it cannot be built. Inside one, both nodes go only when the root is disposed:
a declaration and a walk of the root's map, on its thread.

### Dioxus (0.7.10, `generational-box`)

**What it does.** Each component scope keeps an `Owner` as a context. `Signal`, `Memo` and `CopyValue`
are `Copy` `GenerationalBox`es: a `&'static` storage slot and a generation. Slots are leaked once and
recycled through a global free list behind a `parking_lot::Mutex` (`SYNC_RUNTIME`); recycling bumps the
generation, so old handles fail. `Owner::insert` owns a value; `insert_rc` counts references, and
`insert_reference` or `point_to` lets another owner hold one. Signals use `insert_rc` on the current
scope's owner.

**How it frees.** Removing a scope removes its tasks, drops its hooks in reverse order, then its contexts,
so its `Owner` drops and recycles each box: the value is dropped under the slot's write lock and the slot
returns to the free list. Inline on the thread that runs the virtual DOM; slot memory is reused, never
returned.

**What it asks; escapes; cycles.** A runtime: `Runtime::current()` panics "Must be called from inside a
Dioxus runtime". `leak_with_caller` "will leak memory if you don't manually drop it". A dropped value's
`try_read` returns `BorrowError::Dropped` ("Failed to borrow because the value was dropped."), `read`
panics, and a value used in a scope that is neither its origin nor a descendant logs `copy_value_hoisted`:
"It will be dropped when that scope is dropped, but it was used in … which is not a descendant of the
owning scope." Counted references are per owner, not per handle, so a value holding its own handle adds no
count.

**The loop.** Needs a runtime and a scope; both go when the scope is removed. Shared across scopes, each
scope that takes a reference keeps them until it goes.

### Solid (2.0.4)

**What it does.** Every computation and root is an owner linked into its parent's child list. A root made
inside an owner "is owned by it and is disposed when the parent is disposed"; "To create a root that
outlives its creator, detach explicitly: `runWithOwner(null, () => createRoot(...))`" (`owner.d.ts`; the
documentation page, last updated 2026-07-04, still calls it "a detached reactive root"). A rerun parks the
previous run's children, which "keep reacting until the node's commit disposes them" (`owner.js`): the
hold lithia's generation keeps until the creator's next run is decided. Memos made outside an owner, or
with `lazy: true`, autodispose: "once it has no remaining subscribers it is torn down and recomputed from
scratch on the next read"; "Non-lazy owned memos live for their owner's lifetime and never autodispose."

**How it frees.** Disposal walks children first, then runs cleanups "in unwind order: … later
registrations run before earlier ones", collecting a cleanup's error and rethrowing it after the teardown.
Memory goes to the JavaScript collector. A comment in `graph.js` names the trap autodisposal closes:
"without a teardown point a never-observed memo is retained by its sources forever".

**Escapes.** "Direct disposal is death, not dormancy": a later read "freezes at the last committed value";
`isDisposed(owner)` lets late callbacks bail out.

**The loop.** Under an owner, freed with it. At module scope the signal's subscriber list holds the effect
and the effect holds the signal; once the binding goes, the JavaScript collector finds the pair at a later
collection by tracing from its roots. No declaration; the engine's collector does the scan.

### Vue (3.5.47)

`effectScope(detached?)` collects "the reactive effects (i.e. computed and watchers) created within it so
that these effects can be disposed together"; a non-detached scope registers with the active one, and
`stop()` stops its effects, runs its cleanups and stops its child scopes. `onScopeDispose` warns without
an active scope ("In 3.5+, this warning can be suppressed by passing `true`") and, on a stopped scope, runs
the callback at once (`reactivity.cjs.js`). Since 3.5 a computed that loses its last subscriber
unsubscribes from its own dependencies (`removeSub`), so nothing upstream holds it; the release names
"significantly improved memory usage (**-56%**)" and a fix for "memory issues caused by hanging computeds
during SSR". **The loop:** a watcher made outside any scope is never stopped; it and its sources hold each
other until the JavaScript collector finds them unreachable.

### Svelte 5 (5.60.2)

Effects form a tree: "Effects can only be created while a parent effect is running" (`effect_orphan`), and
are destroyed "when its parent is destroyed (for example, a component is unmounted) or the parent effect
re-runs". `$effect.root` "creates a non-tracked scope that doesn't auto-cleanup" and returns its destroy
function. "Deriveds can normally be created anywhere, because they run _lazily_ and can be garbage
collected if nothing references them. Effects, by contrast, keep running eagerly whenever their
dependencies change, until they are destroyed", so effects get a tree "so that Svelte knows when to destroy
them". **The loop:** the effect cannot be made at module scope without `$effect.root`, which must be
destroyed by hand.

### MobX (7.1.8)

"The functions passed to `autorun`, `reaction` and `when` are only garbage collected if all objects they
observe are garbage collected themselves"; each returns a disposer, and "Failing to do so can lead to
memory leaks." Computeds "suspend entirely" when unobserved; `keepAlive` "Can potentially create memory
leaks". This is support's rule, an effect lives while what it observes can change, given by the language's
collector. **The loop:** freed by the JavaScript collector once `local_user` is unreachable, at its next
collection, with no declaration; or at once by the disposer.

### Angular (22.3.2)

Effects need an injection context (NG0203, "`inject()` must be called from an injection context"). "A
'View effect' is destroyed when the component is destroyed. A 'Root effect' is destroyed when the
application is destroyed." `manualCleanup` with `EffectRef.destroy()` opts out, and "Be careful to actually
destroy such effects". `DestroyRef.onDestroy` registers a callback on the component or injector; on a
destroyed view it throws "View has already been destroyed." The signal graph keeps edges only to live
consumers: "Producers only track dependencies from consumers which are considered 'live'"; effects are
always live, a computed only while a live consumer reads it, and "the effect cannot just be dropped and
must be manually destroyed". **The loop:** a root effect lives as long as the application unless destroyed
by hand.

### Elsewhere: Incremental and Salsa

**Incremental** (Jane Street, OCaml) keeps a node "necessary" while a path leads from it to an observed
node, and keeps edges to dependents only for necessary nodes: "This is essentially a form of
ref-counting, in which the counter is the number of parents that a node has. There is no problem with
cycles because the DAG requirement on the graph is enforced" (Incremental's "parents" are lithia's
children). Observers left unreachable are retired by a finalizer, but "finalizers may be called much later
than when an observer actually becomes unreachable", and "If an observer has on-update handlers, calling
[disallow_future_use] is the only way to have it removed." Nodes made by a `bind`'s right-hand side belong
to its scope and are invalidated when its left-hand side changes. **The loop:** its effect is an observer
with a handler, so only an explicit call removes it; and the counting it relies on needs the DAG it
enforces.

**Salsa** (0.28.7) gives each tracked struct to the query that produced it: "When it re-executes, any
previous tracked struct that is not recreated becomes stale; Salsa reclaims it and may reuse its storage".
Deleting one still in use panics ("value leaked across threads or user functions not deterministic"). A
tracked handle "carries a `'db` lifetime tied to an immutable database borrow, so it cannot be used across
the mutable borrow that starts a new revision": escape is a compile error. Memos replaced through `&self`
are queued and freed "only … when we have `&mut self`", a quiescent point the borrow checker proves.
**The loop** cannot be written: setters need "the mutable borrow required to call a setter", which a
running query does not have, and an input lives until the database is dropped.

### Summary

| Library | What owns | Freed when | On which thread | Escaped handle | Made outside an owner |
| --- | --- | --- | --- | --- | --- |
| Leptos arena types | current `Owner` | owner reruns or drops | cleaner, or the effect's task | panic; `try_` → `None` | lives until `dispose` |
| Leptos Arc types | nobody: counted | last `Arc` drops | dropping thread | lives on | normal |
| Sycamore 0.9 | creating node in a root | creator reruns; root disposed | root's thread | panic | panic |
| Dioxus | scope's `Owner`; counted per owner | scope removed | virtual DOM's thread | `Err`, panic, warning | panic, or `leak_with_caller` |
| Solid 2.0 | owner tree | owner disposed; unowned memos when unobserved | single-threaded | frozen last value | memos autodispose; rest to the JS collector |
| Vue | `effectScope` | `stop()` | single-threaded | stopped | never stopped |
| Svelte 5 | parent effect | parent destroyed or reruns | single-threaded | destroyed | error, or `$effect.root` |
| MobX | nobody | disposer, or JS collector | single-threaded | stopped | normal |
| Angular | injection context | view or application destroyed | single-threaded | destroyed | error, or `manualCleanup` |

## Rust's own patterns

### Ownership trees with weak back edges

`Rc` and `Arc`: "A cycle between `Rc` pointers will never be deallocated. For this reason, `Weak` is used
to break cycles. For example, a tree could have strong `Rc` pointers from parent nodes to children, and
`Weak` pointers from children back to their parents." The book is plain about the stance: "Preventing
memory leaks entirely is not one of Rust's guarantees, meaning memory leaks are memory safe in Rust", and
`mem::forget` "is not marked as `unsafe`". Freeing is at the last drop, inline, costing the drops it
cascades; nothing scans.

The direction of the weak edge picks the semantics. In a reactive graph, children holding parents (lithia
today, Angular's consumers, Leptos's closures) gives "a node lives while something reads it", and an
effect without a handle has no holder. Parents holding children (MobX's sources, JavaScript subscriber
lists) gives "a node lives while its inputs can change", but a child that must also hold its parent closes
a two-node cycle on every edge, which is the loop above in its smallest form. Making both directions strong
leaves every edge to a cycle collector; making one weak by rule drops one of the two meanings.

**The loop:** freed at once, scanning nothing, on the dropping thread, if the edge from `user_synchronizer`
back into `local_user` is weak. That needs a rule or a declaration saying which, and the weak capture then
fails, as a ghost, when `local_user` goes first.

### Arenas, regions and generational indices

- **typed-arena**: "Allocated objects are destroyed all at once, when the arena itself is destroyed. There
  is no deallocation of individual objects while the arena itself is still alive." Its references share
  one lifetime, so "you can safely create cycles between them".
- **bumpalo**: resetting the bump pointer "makes mass deallocation *extremely* fast, but allocated objects'
  `Drop` implementations are not invoked"; `Bump` is `!Sync`.
- **Counted regions** (Gay and Aiken, 1998): one reference count per region, not per object, and
  "deleteregion is a no-op when this reference count is nonzero"; regions are "competitive with
  malloc/free and sometimes substantially faster". One outside pointer keeps the whole region: memory
  waits on its neighbours.
- **slotmap**: versioned keys, so "once a key is removed, it stays removed, even if the physical storage
  inside the slotmap is reused"; a stale key reads `None`. Leptos, Sycamore and generational-box all build
  `Copy` handles on this idea, each with a shared lock or free list.

**The loop:** a region frees it only if both nodes were made in it; made in different files, they are not.

### Scoped lifetimes

`std::thread::scope`: "scoped threads can borrow non-`'static` data, as the scope guarantees all threads
will be joined at the end of the scope." Async has no sound equivalent that borrows: the scoped task
trilemma says an API can have at most two of concurrency, parallelism and borrowing, and the old scoped
threads "was unsound because every object in Rust can be leaked without running its destructor". tokio's
`JoinSet` aborts its tasks when dropped; `TaskTracker` waits for them and frees each as it exits;
`CancellationToken::child_token` cancels a tree of tokens without owning memory. These give a scope over
tasks, not over values held by `'static` handles.

### Deferred and batched freeing

- **crossbeam-epoch**: a deferred function goes into a thread-local bag of 64; full bags go to a global
  queue; every 128 pins a thread tries to advance the epoch and runs up to 8 expired bags. "There is no
  guarantee when exactly `f` will be executed … In theory, `f` might never run". No thread of its own: the
  threads that pin pay.
- **basedrop**: `Owned` and `Shared`, analogues of `Box` and `Arc`, "add their contents to a queue for
  deferred collection when dropped". Queueing is two atomic operations on an intrusive list and allocates
  nothing; `Collector::collect` runs where and when the user calls it. "If a `Collector` is dropped, it
  will leak all associated allocations".
- **rtrb**: a wait-free single-producer, single-consumer ring of fixed capacity; a push to a full ring
  returns an error. Audio code returns values to a non-real-time thread this way, and must decide what to
  do when it is full.
- **defer-drop**: "There is only one global worker thread", fed by an unbounded channel; dropping a large
  nested `Vec` took 178 µs deferred against 102.5 ms in place on its author's machine.
- **Salsa**: frees replaced memos at the next `&mut` revision, above.

### Choosing where a value drops by its type

basedrop puts the choice in the value's type: a value of type `Shared<T>` drops on the collector's thread,
a plain `T` where its last owner goes. Leptos's `Storage` parameter does the same for thread safety:
`LocalStorage` wraps values in `SendWrapper`, whose drop "panics if it is done from a different thread".
bumpalo's `Box` brings `Drop` back to arena values. lithia's `!needs_drop::<K>()` rule (§10.3) is the first
step of this: a value that runs no user code drops inline.

## Reference counting and cycles

What the maintainer expects to be the route: each node freed by its own count, an unreachable cluster torn
off and freed as a chunk, and no node waiting on its neighbours. These systems do exactly that, in
different places.

### Leak, or a weak edge by hand: Rust's `Rc`, Swift, Nim's ARC

Swift's ARC has no cycle collector: a cycle "prevents the `Person` and `Apartment` instances from ever
being deallocated, causing a memory leak in your app". The fix is declared per property: `weak` ("ARC automatically
sets a weak reference to `nil`") or `unowned` ("If you try to access the value of an unowned reference after
that instance has been deallocated, you'll get a runtime error"). Nim's `--mm:arc` "leaves out the cycle
collector"; its table lists reference cycles under ARC as "Leak", and "the default `async` implementation
produces cycles and leaks memory with `--mm:arc`". **The loop:** leaks unless one edge is declared weak.

### CPython

Reference counting frees at zero, inline. The cycle collector "only focuses on cleaning container objects"
and scans a candidate set: for each it copies the count into `gc_ref`, subtracts every reference from
inside the set, and treats those left above zero as reachable from outside, then everything they reach.
The rest is unreachable: weak references and finalizers are handled, resurrected objects are re-checked,
then `tp_clear` on each "so all internal links are broken and the reference counts fall to 0, triggering
the destruction of all unreachable objects". The cluster is found as a chunk; each object is freed by its
own count. The default build scans generations: a young collection when allocations minus deallocations
pass `threshold0` (thresholds `(2000, 10, 10)`), the oldest only when `long_lived_pending /
long_lived_total` is above 25%, for "amortized linear performance". The free-threaded build "pauses other
executing threads", "does not use generational collection" and first excludes objects reachable from
objects known to be alive. A tuple whose contents are all untracked can be untracked itself.

**The loop:** freed with no declaration, at the next collection of the generation the pair sits in; global
nodes are old, so that is a full collection. It scans the whole generation, on the allocating thread under
the global interpreter lock, or with every thread paused.

### Trial deletion: Bacon and Rajan

The synchronous algorithm (ECOOP 2001) frees at zero at once; an object whose count is decremented to a
non-zero value "is considered as a candidate root of a garbage cycle" and buffered. A collection runs
MarkGray from the candidates, subtracting the counts that internal pointers contribute; Scan colours black
again whatever still has a count, and everything it reaches; CollectWhite "recursively frees all white
objects". Lins' earlier lazy version was "quadratic in the size of the graph" in the worst case; the
synchronous algorithm's cost is "linear rather than quadratic" (PLDI 2001) and "competitive with tracing
garbage collectors". Objects whose class is acyclic are coloured green and never buffered, "usually
reducing the objects considered as roots of cycles by an order of magnitude". The concurrent version validates a candidate cycle before freeing it: a Σ-test
that "calculates the total number of external references to nodes in the cycle" and a Δ-test that its
nodes were not touched since, because the graph may change while it is examined; its abstract reports
"maximum mutator pause times of only 6 milliseconds". The Recycler that carries it in a JVM reports
"maximum measured mutator delay of only 2.6 milliseconds" with a collector running beside the program.
Paz, Bacon, Kolodner, Petrank and Rajan (2007) combine it with sliding views, which "drastically reduces
the number of cycle candidates", "imposing negligible pauses (of around 1ms) on a multiprocessor".

**The loop:** when `local_user`'s outside count drops, its count is still above zero, so it becomes a
candidate; at the next collection MarkGray subtracts the edges between the two nodes, both reach zero,
and both are freed. It scans what the candidates reach. Synchronous: on the collecting thread, when the
buffer is processed. Concurrent: on a collector thread, after validation an epoch later. No declaration.

### Nim's ORC and YRC

ORC, Nim's default, is "primarily based on reference counting. Reference cycles are handled by a cycle
collection mechanism based on 'trial deletion'. Since algorithms based on 'tracing' are not used, the
runtime behavior is oblivious to the involved heap and stack sizes." "Both ARC and ORC offer deterministic
performance for hard realtime systems". `orc.nim` cites Bacon and Rajan and Lins' "critical links". Roots
sit in a thread-local buffer; a decrement that leaves an object of a type not marked acyclic above zero
registers it, and the thread collects when its buffer holds 128 roots more than a threshold that starts at
0, falls by a third (to no less than 16) after a pass that freed at least half of what it touched, and
rises by half after one that did not. Within an epoch of 64 collections, a cell that has survived 3 trial
deletions is no longer traced, so "Garbage cycles that run through pruned cells float until the next
epoch". The `acyclic` pragma marks a type "to not consider
objects of this type as part of a cycle".

ORC is "not threadsafe if `ref` or other automatically managed types are accessed across thread
boundaries". YRC, in the 2.4.0 and 2.4.2 tags, is "Thread-safe ORC (concurrent cycle collector)", with the
warning "these are beasts to verify and to get correct". Reference writes are lock-free; the decrement of
an old value is deferred into striped queues; "Candidate roots are THREAD-LOCAL … the common path from
'suspicious dec' to 'freed' never crosses a thread"; "Up to one collection PER THREAD runs CONCURRENTLY",
each claiming a disjoint partition of the heap by compare-and-swap; "Destructors for refs run at collection
time, not immediately on the last decRef"; its header points to machine-checked Lean 4 proofs of its core
invariants.

**The loop:** ORC frees it on the thread whose decrement made `local_user` a candidate, when that thread's
buffer passes the threshold or on `GC_runOrc`, scanning what the buffered roots reach; if the pair has
survived earlier passes, it may wait for the next epoch. YRC does the same concurrently, with no stop.
No declaration; `acyclic` on these types would wrongly hide the loop.

### Rust crates

- **bacon_rajan_cc** (0.4.0): Bacon and Rajan's synchronous algorithm, "Currently only stop-the-world,
  not concurrent"; candidates in a thread-local buffer; the user calls `collect_cycles()`.
- **cactusref** (0.5.0): `Rc` plus "adoption APIs for tracking links in the object graph". When an `Rc`
  that adopted others drops, it "will trace the reachable object graph and detect if this `Rc` is part of an
  orphaned cycle"; "Cycles of CactusRefs are deterministically collected and deallocated when they are no
  longer reachable from outside of the cycle", and `Rc`s that adopt nothing pay nothing. Single-threaded.
- **dumpster** (2.1.0): "extends reference-counted garbage collection … with a cycle-detection algorithm".
  A `Gc` dropped with other references left goes into a thread's set of dirty allocations; a collection
  counts, for the dirty allocations' descendants, the references found inside against each count, and
  frees what is not referenced from outside, dropping it together with nested drops suppressed. The default
  collects when the drops since the last collection exceed the `Gc`s alive. The `sync` collector tags
  allocations so a concurrent change is seen, treats a mutex it cannot lock as proof of reachability, and
  moves each thread's dirty set to a shared one; its author: "being only 3x slower than Arc is a decent
  victory".
- **gcmodule** (0.3.3): CPython's algorithm over a thread-local object space, with `collect_thread_cycles()`
  and a slower `ThreadedObjectSpace`.
- **gc** (0.5.1): a tracing mark-and-sweep over a thread-local heap, run when allocation passes a threshold;
  for contrast.

**The loop:** cactusref frees it at the drop of `local_user`'s last outside `Rc`, inline and
deterministically, scanning everything reachable through adopted links, if each edge was adopted (lithia
knows its edges, so lithia, not its user, would adopt). dumpster frees it at the next amortised collection
on a dropping thread, scanning the dirty allocations' descendants. bacon_rajan_cc and gcmodule free it when
the user collects. All need `Trace` implementations, which lithia's own node type would provide.

### The loop, by mechanism

| Mechanism | Frees the loop | When | Scans | Thread | Declaration |
| --- | --- | --- | --- | --- | --- |
| Owner tree (Leptos, Sycamore, Dioxus, Svelte, Angular, scoped Vue and Solid) | only if both were made under one owner | when the owner ends | the owner's list | the disposing thread | a root or scope, and its end |
| JavaScript collector (MobX, unscoped Vue and Solid) | yes | its next collection | the heap from its roots | the engine's | none |
| Incremental | no: an observer with a handler | explicit `disallow_future_use` | | | the call |
| `Rc`, Swift, Nim ARC | no: leak | | | | |
| `Rc` with a weak edge in the loop | yes | at the last outside drop | nothing | dropping thread | which edge is weak |
| Region or host-node scope | only if both were made in it | when it ends | its members | the ending thread | the scope |
| CPython | yes | the next collection of its generation; full for old objects | the generation | allocating thread, or all paused | none |
| Bacon and Rajan, synchronous | yes | when candidates are processed | reachable from candidates | collecting thread | none |
| Bacon and Rajan, concurrent | yes | after validation, an epoch later | reachable from candidates | collector thread | none |
| Nim ORC | yes | thread's buffer past threshold; may float an epoch | reachable from that thread's candidates | the thread that buffered it | none |
| Nim YRC | yes | at that thread's collection | its claimed partition | any thread, concurrently | none |
| cactusref | yes | at the last outside drop | reachable through adopted links | dropping thread | adoption, which lithia could do |
| dumpster | yes | amortised collection | descendants of dirty allocations | a dropping thread | `Trace` |
| lithia today | yes | end of the operation that drops the last anchor | backward searches and the region downstream | dropping thread, under the sweep lock; values on drop threads | none |

## Cycles in the reactive libraries

| Shape | Owner trees with `Copy` handles | Counted handles (Leptos Arc, `Rc`) | JavaScript libraries | Incremental |
| --- | --- | --- | --- | --- |
| A node writes a source it reads (the loop) | no reference cycle: handles own nothing; freed with the owner | cycle if the source holds the writer | collected by the engine | an observer's handler: kept until `disallow_future_use` |
| Two nodes read each other through a third | Sycamore panics; ownership unaffected | cycle | collected | `stabilize` raises |
| A value holds a handle to its own node | no reference cycle | leaks | collected | left to the OCaml collector |

Owner trees break every cycle by not counting: the owner frees, the edges hold nothing. The price is
the ghost. Counted systems need a weak edge by construction or a cycle collector.

## What breaks

| Mechanism | A handle outlives its owner | A node shared across owners | Moved to another thread or task | Reported as |
| --- | --- | --- | --- | --- |
| Leptos arena types | read panics; write does nothing | make it higher up, or use Arc types | `SyncStorage` anywhere; `LocalStorage` panics if dropped elsewhere | panic, `None` |
| Sycamore | read panics | one owner | not `Send` | panic |
| Dioxus | `Err(Dropped)`, `read` panics | `insert_reference`, `point_to` | storage `Sync`; owner on the DOM thread | warning, `Err`, panic |
| Solid 2.0 | read frozen at last value | detach with `runWithOwner(null, …)` | single-threaded | silent |
| Vue, Svelte, Angular | effect stopped; late registration runs at once (Vue) or throws (Angular) | detached scope, `$effect.root`, `manualCleanup` | single-threaded | warning, error |
| Salsa | cannot: `'db` lifetime | owned by the producing query | handles tied to one database | compile error; panic on a leaked id |
| `thread::scope`, arenas | cannot: lifetime | | `Bump` is `!Sync` | compile error |
| `JoinSet` | task aborted on drop | `TaskTracker` | | `JoinError` |
| slotmap, generational-box | stale key | | | `None`, `Err` |
| `Weak`, Swift `weak` | upgrade fails | | | `None`, `nil` |
| Swift `unowned` | access after free | | | runtime error |
| Cycle collection on counts (CPython, ORC, dumpster, cactusref) | nothing: a handle is an outside reference | free | YRC, dumpster `sync`: yes; ORC: isolated subgraphs only; cactusref, bacon_rajan_cc: one thread | nothing to report |

## What transfers to lithia

lithia's graph is not a tree and has cycles; nothing may assume or enforce a topological order, which is
for lita's `process!` to impose. Handles are `Send + Sync + 'static`, runs move between tokio workers and
async bodies span awaits. lita, "Domain-agnostic, hardware-accelerated signal processing through Slang
shader-fusion, facilitated by a descriptor-graph upon lithia's signal engine", aims to be effectively
real-time, so work per let-go should be bounded and predictable. And `node!` takes no constraints (the
maintainer, 2026-12-03); explicit owners were dropped before for needing declarations (`survey/lithia.md`),
so what needs a declaration fails the loop's test.

### Scopes for host-nodes

- **Creation scopes miss the loop.** Every owner, root, region and generation in this survey is "what was
  made while X was current". The loop is made by use, across files; a host-node scope over `local_user`
  would not hold `user_synchronizer`. A scope can make the common store cheaper, a host and the nodes it
  made, but it cannot replace whatever frees loops.
- **Holder, not owner.** Where a scope ends, owners ghost what escaped (Leptos, Sycamore and Dioxus panic,
  Solid freezes, Angular throws), which breaks lithia's rule that letting go never ghosts (§10.1); that is
  `dispose` applied to a group. Holding is what Dioxus's counted references, Leptos's Arc types and lithia's
  generations do: the scope drops one count per member, and a member shared with another scope or a handle
  lives on. As a holder, a host-node scope is one strong edge per member; with the back edge from members to
  the host weak, as in `Rc` trees, the host's chunk tears off with no scan when the host goes, unless a member
  holds the host strongly, which is the loop again.
- **No regions.** A counted region keeps all its memory while one outside pointer remains: memory waits on
  its neighbours. typed-arena and bumpalo free in bulk only with no survivors, and bumpalo skips `Drop`,
  which node values need. What arenas offer lithia is allocation: slab reuse with versioned slots, which
  Leptos, Sycamore and generational-box show, needs a lock or sharding on many cores.
- **No lifetimes.** Salsa's `'db`, arena lifetimes and `thread::scope` stop escapes at compile time, but need
  handles that are not `'static`; lithia's bodies and values are `'static` (§11.1), and an async scope that
  borrows is unsound by the trilemma.
- **Creation context transfers.** The thread-local current owner of Leptos, Sycamore, Solid and Vue is what
  lithia's run context already is; Solid 2.0's parked children are lithia's generation held until the
  creator's next run is decided.

### Clean-up without a collector

- **Count first.** Every runtime surveyed frees acyclic garbage at zero, inline. Only nodes left above zero
  that may be in a cycle become candidates, and kinds that cannot close one are never candidates (green
  classes, Nim's `acyclic`, CPython's untracked tuples). Which lithia nodes could be green depends on which
  edges a design counts. Under today's strong edges a reference cycle must run through a handle stored after
  creation, in a value, a captured `Arc` or shared state (`survey/lithia.md` §1.5), so most nodes would be
  green. A design that keeps effects alive by letting parents hold children makes every such pair a
  candidate, as in the section on weak back edges; the loop is one.
- **Then trial deletion, locally.** The loop is freed with no declaration and no order by trial deletion from
  `local_user` once it is a candidate: subtract the counts the pair gives each other, find nothing outside,
  free both. lithia's sweep already has this shape: anchors are the external references, internal handles
  and support's edges the internal ones, the backward search to an anchor a local Σ-test. The prior art
  differs in where the cost goes: a candidate only where a decrement leaves a node that may be in a cycle
  above zero, where lithia sweeps from most nodes whose last anchor goes (§10.1 skips nodes with no
  outgoing edges and nodes with an anchored parent); buffers per thread (ORC, YRC, dumpster); no global
  lock, but claimed partitions (YRC) or tags and conservative answers under contention (dumpster `sync`,
  Bacon and Rajan's Δ-test).
- **Deterministic or amortised.** cactusref frees at the drop that orphans the cycle: deterministic, as lithia
  is today, at the cost of a walk at each such drop. ORC, dumpster, CPython and Bacon and Rajan buffer and
  amortise: cheaper, and bounded per collection, but a loop waits for a threshold, and ORC's pruning and
  CPython's generations make old loops, like global nodes, wait longest. lithia's `live_nodes`, `settled` and
  first-run warning rely on freeing at the drop (`survey/lithia.md` §1.4), so a buffered scheme would need a
  flush that empties the buffer where those look.
- **Free the chunk member by member.** CPython clears each unreachable object's links so that its own count
  frees it; dumpster drops the set with nested drops suppressed; Bacon and Rajan's CollectWhite frees each
  white object. This is the maintainer's net: the chunk tears off together, and each node is freed alone.
- **Drops on threads that are already there.** Inline after locks are released (Leptos's `nodes_to_drop`,
  Salsa's deferred memos) keeps §10.3's rule that drops never run inside the protocol. Amortised onto
  threads that are working (crossbeam-epoch's 8 bags every 128 pins) bounds the cost per call. A step's end
  or `flush` is lithia's quiescent point, as `&mut` is Salsa's. Values that are slow to drop can say so in
  their type, as basedrop's `Shared` does, so lita's GPU frees go where lita chooses.
- **Real time.** Nim claims deterministic performance for hard real-time from counting and trial deletion
  without tracing; the published concurrent collectors report pauses of 6, 2.6 and about 1 ms. lita's live
  block is 5.3 ms (`survey/lithia.md` §2.6), so a collection must be bounded per call, as ORC's threshold
  and crossbeam's step count bound theirs.

### What does not transfer

- Incremental's counted necessity and Sycamore's sorted updates: both need the DAG they enforce.
- Disposal that ghosts at a scope's end, as the default.
- `Copy` handles over one shared arena lock (Leptos without sandboxing, generational-box's free list).
- A tracing collector over the whole heap (the JavaScript libraries, `gc`), and stop-the-world passes
  (CPython's free-threaded build).
- A collector or drop thread of its own (the Recycler, defer-drop, lithia's drop threads), which the second
  question asks to remove.
- Declarations: roots, scopes, injection contexts, weak captures chosen by hand, `acyclic` marks by the user.

## Sources

Each read on 2026-12-05. Crate sources were read from the published `.crate` files and npm packages from
the registry's tarballs; the links show the same files.

1. Leptos, `reactive_graph` 0.2.16: [owner.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/owner.rs),
   [owner/arena.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/owner/arena.rs),
   [owner/arena_item.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/owner/arena_item.rs),
   [owner/storage.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/owner/storage.rs),
   [traits.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/traits.rs),
   [effect/effect.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/effect/effect.rs),
   [effect/render_effect.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/effect/render_effect.rs),
   [channel.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/channel.rs),
   [graph/source.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/graph/source.rs),
   [graph/subscriber.rs](https://docs.rs/crate/reactive_graph/0.2.16/source/src/graph/subscriber.rs).
2. Leptos book, [The life cycle of a signal](https://book.leptos.dev/appendix_life_cycle.html)
   ([source](https://github.com/leptos-rs/book/blob/main/src/appendix_life_cycle.md)).
3. [send_wrapper 0.6.0, `SendWrapper`](https://docs.rs/send_wrapper/0.6.0/send_wrapper/struct.SendWrapper.html).
4. Sycamore, `sycamore-reactive` 0.9.4: [root.rs](https://docs.rs/crate/sycamore-reactive/0.9.4/source/src/root.rs),
   [node.rs](https://docs.rs/crate/sycamore-reactive/0.9.4/source/src/node.rs),
   [signals.rs](https://docs.rs/crate/sycamore-reactive/0.9.4/source/src/signals.rs); compared with
   [0.10.0-beta.1](https://docs.rs/crate/sycamore-reactive/0.10.0-beta.1/source/src/root.rs).
5. Dioxus 0.7.10: [generational-box lib.rs](https://docs.rs/crate/generational-box/0.7.10/source/src/lib.rs),
   [sync.rs](https://docs.rs/crate/generational-box/0.7.10/source/src/sync.rs),
   [error.rs](https://docs.rs/crate/generational-box/0.7.10/source/src/error.rs),
   [README](https://docs.rs/crate/generational-box/0.7.10/source/README.md);
   [dioxus-signals copy_value.rs](https://docs.rs/crate/dioxus-signals/0.7.10/source/src/copy_value.rs),
   [warnings.rs](https://docs.rs/crate/dioxus-signals/0.7.10/source/src/warnings.rs);
   [dioxus-core runtime.rs](https://docs.rs/crate/dioxus-core/0.7.10/source/src/runtime.rs),
   [scope_context.rs](https://docs.rs/crate/dioxus-core/0.7.10/source/src/scope_context.rs).
6. Solid, `@solidjs/signals` 2.0.4: [types/core/owner.d.ts](https://cdn.jsdelivr.net/npm/@solidjs/signals@2.0.4/dist/types/core/owner.d.ts),
   [types/signals.d.ts](https://cdn.jsdelivr.net/npm/@solidjs/signals@2.0.4/dist/types/signals.d.ts),
   [prod/core/owner.js](https://cdn.jsdelivr.net/npm/@solidjs/signals@2.0.4/dist/prod/core/owner.js),
   [prod/core/graph.js](https://cdn.jsdelivr.net/npm/@solidjs/signals@2.0.4/dist/prod/core/graph.js),
   [prod/core/core.js](https://cdn.jsdelivr.net/npm/@solidjs/signals@2.0.4/dist/prod/core/core.js),
   [README](https://cdn.jsdelivr.net/npm/@solidjs/signals@2.0.4/README.md);
   [createRoot documentation](https://docs.solidjs.com/v2/reference/advanced/owner-introspection/create-root).
7. Vue: [`@vue/reactivity` 3.5.47 build](https://cdn.jsdelivr.net/npm/@vue/reactivity@3.5.47/dist/reactivity.cjs.js);
   [Reactivity API: Advanced](https://vuejs.org/api/reactivity-advanced.html)
   ([source](https://github.com/vuejs/docs/blob/main/src/api/reactivity-advanced.md));
   [Announcing Vue 3.5](https://blog.vuejs.org/posts/vue-3-5).
8. Svelte: [`$effect`](https://svelte.dev/docs/svelte/$effect)
   ([source](https://github.com/sveltejs/svelte/blob/main/documentation/docs/02-runes/04-%24effect.md)),
   [runtime errors](https://svelte.dev/docs/svelte/runtime-errors)
   ([source](https://github.com/sveltejs/svelte/blob/main/documentation/docs/98-reference/.generated/client-errors.md)).
9. MobX: [Reactions](https://mobx.js.org/reactions.html) ([source](https://github.com/mobxjs/mobx/blob/main/docs/reactions.md)),
   [Computeds](https://mobx.js.org/computeds.html) ([source](https://github.com/mobxjs/mobx/blob/main/docs/computeds.md)).
10. Angular: [DestroyRef](https://angular.dev/api/core/DestroyRef)
    ([destroy_ref.ts](https://github.com/angular/angular/blob/main/packages/core/src/linker/destroy_ref.ts),
    [view_utils.ts](https://github.com/angular/angular/blob/main/packages/core/src/render3/util/view_utils.ts));
    [Effects](https://angular.dev/guide/signals/effect)
    ([source](https://github.com/angular/angular/blob/main/adev/src/content/guide/signals/effect.md));
    [NG0203](https://angular.dev/errors/NG0203);
    [signals primitives README](https://github.com/angular/angular/blob/main/packages/core/primitives/signals/README.md).
11. Jane Street, Incremental, [incremental_intf.ml](https://github.com/janestreet/incremental/blob/master/src/incremental_intf.ml).
12. Salsa 0.28.7: [lib.rs](https://docs.rs/crate/salsa/0.28.7/source/src/lib.rs),
    [function.rs](https://docs.rs/crate/salsa/0.28.7/source/src/function.rs),
    [function/delete.rs](https://docs.rs/crate/salsa/0.28.7/source/src/function/delete.rs),
    [tracked_struct.rs](https://docs.rs/crate/salsa/0.28.7/source/src/tracked_struct.rs).
13. Rust: [`std::rc`](https://doc.rust-lang.org/std/rc/index.html);
    [`std::thread::scope`](https://doc.rust-lang.org/std/thread/fn.scope.html)
    ([scoped.rs](https://github.com/rust-lang/rust/blob/master/library/std/src/thread/scoped.rs));
    [`mem::forget`](https://github.com/rust-lang/rust/blob/main/library/core/src/mem/mod.rs);
    The Rust Programming Language, [Reference Cycles Can Leak Memory](https://doc.rust-lang.org/book/ch15-06-reference-cycles.html)
    ([source](https://github.com/rust-lang/book/blob/main/src/ch15-06-reference-cycles.md)).
14. [typed-arena 2.0.2 README](https://docs.rs/crate/typed-arena/2.0.2/source/README.md);
    [bumpalo 3.20.4 README](https://docs.rs/crate/bumpalo/3.20.4/source/README.md);
    [slotmap 1.1.1 lib.rs](https://docs.rs/crate/slotmap/1.1.1/source/src/lib.rs).
15. D. Gay, A. Aiken, [Memory Management with Explicit Regions](https://www.cs.cornell.edu/courses/cs612/2000SP/papers/gay-regions.pdf),
    PLDI 1998 ([doi](https://doi.org/10.1145/277652.277748)).
16. tokio 1.54.1, [task/join_set.rs](https://docs.rs/crate/tokio/1.54.1/source/src/task/join_set.rs);
    tokio-util 0.7.20, [task/task_tracker.rs](https://docs.rs/crate/tokio-util/0.7.20/source/src/task/task_tracker.rs),
    [sync/cancellation_token.rs](https://docs.rs/crate/tokio-util/0.7.20/source/src/sync/cancellation_token.rs).
17. withoutboats, [The scoped task trilemma](https://without.boats/blog/the-scoped-task-trilemma/), 2023.
18. crossbeam-epoch 0.9.21: [lib.rs](https://docs.rs/crate/crossbeam-epoch/0.9.21/source/src/lib.rs),
    [internal.rs](https://docs.rs/crate/crossbeam-epoch/0.9.21/source/src/internal.rs),
    [guard.rs](https://docs.rs/crate/crossbeam-epoch/0.9.21/source/src/guard.rs).
19. basedrop 0.1.3: [lib.rs](https://docs.rs/crate/basedrop/0.1.3/source/src/lib.rs),
    [collector.rs](https://docs.rs/crate/basedrop/0.1.3/source/src/collector.rs).
20. rtrb 0.4.1, [lib.rs](https://docs.rs/crate/rtrb/0.4.1/source/src/lib.rs).
21. defer-drop 1.3.0, [README](https://docs.rs/crate/defer-drop/1.3.0/source/README.md),
    [lib.rs](https://docs.rs/crate/defer-drop/1.3.0/source/src/lib.rs).
22. CPython, [Garbage collector design](https://github.com/python/cpython/blob/main/InternalDocs/garbage_collector.md).
23. Swift, The Swift Programming Language, [Automatic Reference Counting](https://github.com/swiftlang/swift-book/blob/main/TSPL.docc/LanguageGuide/AutomaticReferenceCounting.md).
24. D. F. Bacon, V. T. Rajan, [Concurrent Cycle Collection in Reference Counted Systems](https://pages.cs.wisc.edu/%7Ecymen/misc/interests/Bacon01Concurrent.pdf),
    ECOOP 2001.
25. D. F. Bacon et al., [Java without the Coffee Breaks: A Nonintrusive Multiprocessor Garbage Collector](https://sites.cs.ucsb.edu/~ckrintz/racelab/gc/papers/bacon-concurrent.pdf),
    PLDI 2001.
26. H. Paz, D. F. Bacon, E. K. Kolodner, E. Petrank, V. T. Rajan, [An Efficient On-the-Fly Cycle Collection](https://research.ibm.com/publications/an-efficient-on-the-fly-cycle-collection),
    ACM TOPLAS 2007.
27. Nim: [Memory management](https://github.com/nim-lang/Nim/blob/v2.4.2/doc/mm.md) (2.4.2; `devel` the same);
    [manual, `acyclic` pragma](https://github.com/nim-lang/Nim/blob/devel/doc/manual.md);
    [orc.nim](https://github.com/nim-lang/Nim/blob/devel/lib/system/orc.nim);
    [yrc.nim](https://github.com/nim-lang/Nim/blob/v2.4.2/lib/system/yrc.nim).
28. [bacon_rajan_cc 0.4.0](https://docs.rs/crate/bacon_rajan_cc/0.4.0/source/README.md)
    ([collect.rs](https://docs.rs/crate/bacon_rajan_cc/0.4.0/source/src/collect.rs)).
29. [cactusref 0.5.0](https://docs.rs/crate/cactusref/0.5.0/source/README.md)
    ([drop.rs](https://docs.rs/crate/cactusref/0.5.0/source/src/drop.rs)).
30. dumpster 2.1.0, [README](https://docs.rs/crate/dumpster/2.1.0/source/README.md),
    [sync/mod.rs](https://docs.rs/crate/dumpster/2.1.0/source/src/sync/mod.rs);
    C. Ramsey, [I built a garbage collector for a language that doesn't need one](https://claytonwramsey.com/blog/dumpster), 2023.
31. [gcmodule 0.3.3 lib.rs](https://docs.rs/crate/gcmodule/0.3.3/source/src/lib.rs);
    [gc 0.5.1 lib.rs](https://docs.rs/crate/gc/0.5.1/source/src/lib.rs).
32. Versions and release dates: the crates.io API and the npm registry; Nim's tags on GitHub.
33. lithia: spec §10 and §11.1 (`docs/spec/LITHIA_design_spec_v1.0.0.md`); `survey/lithia.md` on
    `research/ownership/main` (commit `fa202a7`).
