<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

Creates a node: a closure with parameters makes a derived node that reruns when a parameter changes,
anything else a source node that holds its value. Annotations are optional, so `let count = node!(0);`
infers `SourceHandle<i32>`. A derived node, and an async source node, needs a tokio runtime to be created
in, as `tokio::spawn` does; the examples below run under `#[lithia::main]`, which hides in them.

Four declarations are at the root of all others. A body writes nodes with `emit`, in which `node` is the node's own
value and any other name an output, a node that the body feeds:

```rust
# use lithia::node;
# #[lithia::main]
# async fn main() {
# async fn load(id: u32) -> String { format!("user {id}") }
# let (price, count, id) = (node!(3u32), node!(2u32), node!(7u32));
let user = node!({ emit { node: load(7) } }, { init: String::new() }); // a source node
let total = node!(|price, count| { emit { node: price.get() * count.get() } }); // a derived node
let feed = node!((last, seen) { emit { last: load(1), seen: 0 } }); // a source node with outputs
let page = node!(|id| (status) { emit { node: load(*id.get()), status: 200 } }); // a derived node with an output
# }
```

The rest is short for one of them: `node!(5)` for `node!({ emit { node: 5 } })`, a body that ends in a value for one
that ends in `emit { node: value }`, and fields, `node!(x: 2, y: 3)`, for a node each, `node!(2)` and `node!(3)`, held together.

# Source nodes

```rust
# use lithia::{SourceHandle, node};
# #[lithia::main]
# async fn main() {
fn compute() -> u32 { 7 }
async fn load(id: u32) -> String { format!("user {id}") }

let count: SourceHandle<u32> = node!(0);
let answer: SourceHandle<u32> = node!(compute); // calls `compute` once, holds the result
let handler: SourceHandle<fn() -> u32> = node!((compute)); // parentheses keep the function itself
let name: SourceHandle<String> = node!(load(7), { init: String::new() }); // awaits the future
let block: SourceHandle<u32> = node!(async { 5 }, { init: 0 }); // an async block is the same
let same: SourceHandle<u32> = node!(count.clone()); // a node given as the value is that node
let held: SourceHandle<SourceHandle<u32>> = node!((count.clone())); // parentheses make it a value
# }
```

- A value is an ordinary expression, evaluated where `node!` is written, so `node!(my_vec)` moves `my_vec`.
- A bare name that is callable without arguments is called, and a future, or whatever else `.await` takes, is awaited
  by the node: it stays `Pending` until the value arrives, and takes `init`. As the last item of a block such a name
  is a value like any other: write `compute()`.
- An async block may emit its node's value as it goes, so a loop over a stream feeds the node,
  `node!(async move { while let Some(x) = s.next().await { emit { node: x } } })`, until a write stops it.
- A block that emits is a body that runs as the node is made: `node!({ emit { node: 1 } })` holds what it emits, and
  `init`, or its type's default, where it emits nothing. Its `return` and `?` leave the block, and it may `.await`,
  as any body.
- A value in parentheses is kept as it is: a function, a closure, a future or a handle.
- `node!(1, 2)` reads `2` as an option and fails to compile; a tuple is written `node!((1, 2))`.
- The value's type must be known where `node!` is written: `node!(5u32)` or `node!(iter.collect::<Vec<u32>>())`,
  or a field's type, `v: Vec<u32> = iter.collect()`.

# Derived nodes

```rust
# use lithia::{DerivedHandle, SourceHandle, node};
# #[lithia::main]
# async fn main() {
# async fn load(id: u32) -> String { format!("user {id}") }
let count: SourceHandle<u32> = node!(0);
let id: SourceHandle<u32> = node!(7);
let doubled: DerivedHandle<u32> = node!(|count| count.get() * 2);
let log: DerivedHandle<()> = node!(|count| println!("count = {}", count.get())); // an effect
let user: DerivedHandle<String> = node!(|id| load(*id.get()), { init: String::new() }); // awaits the future
let again: DerivedHandle<String> = node!(|id| load(*id.get()).await); // a body that awaits is async too
let marked: DerivedHandle<String> = node!(async |id| load(*id.get()).await); // `async` says it outright
let large: DerivedHandle<u32> = node!(|count| if count.get() > 9 { emit { node: *count.get() } }); // a filter
# }
```

- Parameters name readable handles in scope: a node, an `Accessor`, or an output or field by its path, `b.c` or `a.b.c`.
  `as` renames one for the body, `b.c as color`, `count as n`. A node's state or error is one too, `|count.node.state() as state|`.
- A parameter may carry a type, `|count: SourceHandle<i32>|`, which the macro checks. It may not repeat, nor be a
  pattern, `ref`, `mut` or `_`.
- In the body, `count.get()` is a `Ref`. The macro adds the `*` where a `Ref` may not stand, as in `count.get() * 2`;
  elsewhere write it, `*id.get()`.
- `emit { node: value }` writes the node's own value, anywhere in a body and any number of times: a write, visible at
  once, so one before an `.await` lands while the run waits there. A returned value is short for that emit as the
  body's last act, and a body may do both; one that returns `()` and emits no `node` makes an effect.
- An emit writes the node of the body it is written in, from a closure or a macro there too. Carried out of that body's
  run, as by a closure another body calls or a task it spawned, it panics.
- A run that emits nothing leaves the value as it was, and nothing downstream runs. A derived node starts with `init`,
  or its type's default, until its body emits it a value.
- A body is async by what it does, with or without `async`: one that `.await`s (a `select!` or `join!` too) or is an
  async block, `|id| async move { … }`.
- A future given to a node, returned or emitted, `emit { node: load(1) }`, is awaited by that node while the body goes
  on. It owns what it uses; to borrow a capture, `.await` it in the body. The node's latest write stands, so another
  value or another future drops one still awaited.
- A body in parentheses keeps its value, a future too. A body whose type is written, `|id| -> T { … }`, gives a `T`: a
  future of a `T` that it returns is awaited. A plain body that also returns a value, or leaves by `?`, awaits that
  future itself, `fetch(id).await`, or is written `async |id|`. The value's type must be known where the body ends:
  `collect::<Vec<u32>>()`, not `collect()`.
- A bare `node!(|| x)`, `node!(async || x)` or `node!(move || x)` is a compile error.

# Outputs and fields

```rust
# use lithia::{DerivedHandle, SourceHandle, node};
# #[lithia::main]
# async fn main() {
let count: SourceHandle<u32> = node!(0);

// Outputs: a body feeds several nodes, which are fields of what `node!` returns.
let sums = node!(|count| (double, square) {
    emit { double: count.get() * 2, square: count.get() * count.get() };
});
let next = node!(|count| following { emit { following: count.get() + 1 } }); // one output
let source = node!((out_a: u64, out_b) { emit { out_a: 3, out_b: 4 } }); // a source node's outputs
let typed = node!(|count| -> u32 (even: bool, odd: bool) { // its own type, then each output's
    emit { even: count.get() % 2 == 0, odd: count.get() % 2 == 1 };
    *count.get()
});

// Fields: a node of fields, each field any form of `node!`, naming the fields before it.
let rect = node!(w: 2, h: 3, area: node!(|w, h| w.get() * h.get()));
let sized = node!(pub w: u32 = 2, pub label: String = "box".into());
let page = node!(offset: 0u32 { no_equals }, half: |offset| offset.get() / 2 { init: 1 }, { disposed: MASK });
rect.w.set(4);

// An output as a dependency.
let twice: DerivedHandle<u32> = node!(|rect.area as area| area.get() * 2);
# }
```

- An output is a node, and so is a field: each has its own value, state, error, options and lifetime, and is read, depended
  on, written and disposed of as any other.
- `|x| (a, b) { … }` makes a derived node with the outputs `a` and `b`, `(a, b) { … }` a source node whose
  body runs when it is created. A name or a parenthesised list followed by a block is an output list; a
  struct literal returned from a body is written in parentheses, `|x| (Point { x: 1, y: 2 })`.
- `emit { a: v, node: w, … }` writes the nodes it names, in order: outputs, and `node`, the host-node's own. Readers see
  what one `emit` writes together. An output not emitted keeps its value, and one never written yet is `Pending`.
- A future for an output, `emit { a: load(1) }`, is awaited by that output alone, and goes on when the body ends or runs
  again, until the output is written again.
- What a body's run does is its own node's: where it waits or panics, its outputs and fields stay as they are. Only an output
  whose own `resilience` is `NONE` or `PARTIAL` fails with it, for as long as its host-node is failed.
- An output or a field takes a visibility before its name, which goes on its field of the sub-graph's
  struct, and a type, `name: T`. A field also takes `name: T = form`.
- Fields are evaluated and made in the order written, and a closure among them may name the fields before it.
- A field's own options follow its value with no comma, `offset: 0 { no_equals }`, or stand in a `node!` that is its
  value; they are those its value takes alone in `node!`. So a struct literal that is a field's value is written in
  parentheses, and takes options after them, `at: (Point { x: 1, y: 2 }) { no_equals }`.
- An output takes `init`, `equals`, `no_equals`, `resilience` and `disposed` in braces after its name and type. Without
  a type, it is inferred from its emits, `init` or `equals`, and refused where none says it. Every
  handle reserves `node` for the node itself, so a field or output cannot be named `node`: `rect.node` is the host-node.
- A node with outputs or fields is a `SubGraph`, which `lithia::types!` can give a name.

# Options

Options follow the closure or value after a comma, in one group in braces, which is last in the call; those of one
field follow its value, with no comma:

```rust
# use lithia::{DerivedHandle, SourceHandle, node};
# #[lithia::main]
# async fn main() {
let a: SourceHandle<i32> = node!(1);
let b: SourceHandle<i32> = node!(2);
let total: DerivedHandle<i32> = node!(|a, b| a.get() + b.get(),
    { init: 0, equals: lithia::eq, resilience: NONE, disposed: MASK });
let every: DerivedHandle<i32> = node!(|a| a.get() + 1, { no_equals, batches: WHOLE });

let ids: SourceHandle<Vec<u32>> = node!(vec![1, 2, 3]);
let kept: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|ids| {
    ids.get().iter().map(|id: &u32| node!(*id * 2, { key: *id })).collect::<Vec<SourceHandle<u32>>>()
});
# }
```

| Option | Value | Default | Applies to |
| --- | --- | --- | --- |
| `init` | an expression of the node's type | the type's default | nodes and outputs that may be without a value at first |
| `equals` | a comparator `(&K, &K) -> bool`, or `lithia::eq` | `PartialEq` where `K` has it, except for `()` | all nodes |
| `no_equals` | none, a flag: every write propagates | off | all nodes |
| `key` | an expression that is `Hash + Eq + Send + Sync + 'static`, or a closure `\|a, b\| expr` | none | all nodes and fields, in a body |
| `batches` | `WHOLE` or `PARTIAL` | `PARTIAL` | derived nodes |
| `resilience` | `COMPLETE`, `PARTIAL` or `NONE` | `COMPLETE` | derived nodes and outputs |
| `disposed` | `FAIL`, `MASK` or `PEND` | `FAIL` | all nodes |

- Each option may appear once, as `name: value`, and `no_equals` as its bare name. `equals` and `no_equals`
  together, an unknown name, `=` for `:`, and options outside braces or not last are compile errors.
- An option's constants resolve inside that option only: `{ resilience: WHOLE }` does not compile.
- `key` keeps a node made in a body across its maker's runs, which find the node with the same key again; what the
  next section says. Outside a body there is nothing to find.

# Keys

```rust
# use lithia::{DerivedHandle, SourceHandle, node};
# async fn fetch(id: u32) -> String { format!("user {id}") }
# #[lithia::main]
# async fn main() {
let user: SourceHandle<u32> = node!(1);
let name: SourceHandle<String> = node!("Ada".to_string());

let table = node!(|user, name| {
    let id: u32 = *user.get();
    // All of it is kept: `size` holds what was set, until the body gives another value.
    let kept = node!(title: (*name.get()).clone(), size: 20u32, { key: "table" });
    // One field is: the draft stays while `id` does, though `title` is made anew.
    let form = node!(title: (*name.get()).clone(), draft: String::new() { key: id });
    // `page` has a key of its own: it starts over with another user, the rows' size stays.
    let list = node!(rows: 20u32, page: 1u32 { key: id }, { key: "list" });
    // Loaded once for each user: the block follows `id`, which it is made from.
    let profile: SourceHandle<String> = node!(async { fetch(*id).await }, { key: id });
    let _ = (kept, form, list, profile);
});
# let _: &DerivedHandle<()> = &table;
# }
```

- A derived node or an async block found again runs again only if one of its captures changed; a node it captured is the
  same while it is that node, whatever it holds. So name what a block should follow: read it in the body that makes the
  block, `let id = *user.get();`, and let the block use `id`.
- Of a struct, `self` too, the named fields that are used count, each for itself: `load(self.user.id)` starts again as
  that `id` changes, whatever else `self` holds, while `pair.0` goes by `pair`. Passed on whole, `self.load()` or
  `load(&app)`, it counts whole, and as changed in every run of the maker if its type has no `PartialEq`: pass the
  fields instead. A field that can't be compared goes by what holds it, so `app.client.load(id)` starts again as `id`
  changes while `app` is the same `Arc`.
- A value, a field's too, and a block that emits are evaluated in each run of the maker, so what else such a block does is
  done again. Each value is compared with what the maker's run just before gave: the same is left out, so what a `set`
  from outside wrote stays, and another is written, as is one after a run that gave none.
- A load cannot be compared, so it goes by what its own expression names, the values of the nodes in it included:
  `node!(fetch(*user.get()), { key: 0 })` loads again once `user` holds another value, and as `page` changes a block's
  `emit { posts: fetch_posts(id, page) }` does, while the `emit { profile: fetch_profile(id) }` beside it leaves its node
  as it is, with what a `set` wrote there. A load that starts again replaces that, as does one from another place in the
  code, or after a run that gave the node none.
- A local that the block makes by a plain `let id = *user.get();` stands for what it is made from. Where a load names one
  bound in another way (`let mut`, a pattern), a name the block changes (`query.page(page);`), a macro of the block's
  own or one whose arguments are no expressions (`json!({ "id": id })`), it loads again if anything the block uses
  changed: name the value itself in the expression, or give that part a field of its own. Not every change is seen, as in
  `let first = queue.pop();`, so make a value that the block changes inside the block.
- A node only passed on, `poll(user)`, counts as read, as does `n.update(…)`, which hands the value on; one only written,
  `saved.set(true)`, does not. What a `macro_rules!` names isn't seen: a load through it starts again only as what is
  named beside it changes.
- A field without a key of its own follows the key in the last group. A key is evaluated once, and two nodes one run
  makes at the same place need keys that differ.
- What a load reads through something else isn't seen: a closure or `fn` pointer from outside the block called by its
  name, a node in an `Arc` that is used whole, `load(&app)` or `self.inner.load()`, which is compared by its pointer or
  its own `==`, a static, and the value of a node that only async code reads,
  `emit { a: async move { load(*n.get()).await } }`. Read it into a local before the `node!`,
  `let page = *app.page.get();`, and use that.

# Names and errors

Each call has a name and a node path read from where it stands in its file, which stay the same when
code moves: `let todos = node!(…)` in `fn make_store` is `MakeStoreTodos`, `make_store@todos`. A `let` annotated
with a type, `let pos: Pos = node!(…)`, names its sub-graph's type, which `lithia::types!` defines. A
body's captures are found by the macro (spec 4.2), and a call the macro cannot accept says why in a compile
error (spec 4.6).

The spec has the full rules: [`node!`](https://lilybw.com/lithia/spec/#31-node),
[options](https://lilybw.com/lithia/spec/#32-options),
[automatic capture](https://lilybw.com/lithia/spec/#42-automatic-capture),
[site](https://lilybw.com/lithia/spec/#43-site),
[outputs and fields](https://lilybw.com/lithia/spec/#37-outputs-and-fields) and
[compile errors](https://lilybw.com/lithia/spec/#46-compile-errors).
