<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `node!` with outputs: a formal definition

Built in 1.0.0-rc.3: spec §3.7 states what was decided, and where it differs from this draft, the spec
wins. This note stays as the record of how the design was reached.

A draft of `node!`'s entry point once a node can declare nodes inside it, for the design track's stores and
several outputs (D1–D4 in [HYPOTHESES.md](../HYPOTHESES.md)). The direction is the maintainer's
(2026-12-04): lithia stays general-purpose, and what were sub-nodes are nodes declared inside a node, so they
follow the rules every node follows. Decided points say so; the rest is proposed, and the open points are
listed at the end.

## Examples

```rust
// A derived node with two outputs and a value of its own.
let derived = node!(|input| (out_a, out_b) {
    emit { out_a: *input.get() + 5, out_b: *input.get() + 3 };
    "hi"
});
// derived: DerivedNode<&'static str>, with derived.out_a and derived.out_b: DerivedNode<i32>

// A source node whose body runs at creation and emits its outputs.
let source = node!((out_a { init: 0 }, out_b { init: 0 }) { emit { out_a: 3, out_b: 4 } });
// source: SourceNode<()>, with source.out_a and source.out_b: SourceNode<i32>, already 3 and 4

// Fields: each one a node, given by a value or by any node! form; no body of its own.
let a = node!(b: node!(5), c: 3);              // a.b and a.c: SourceNode<i32>
let a = node!(b: 5);                           // the same as node!(node!(b: 5))
let r = node!(w: 2, h: 3, area: node!(|w, h| *w.get() * *h.get()));   // a field reads earlier ones

// A single output, written without parentheses.
let b = node!(|a| out_a_of_b { emit { out_a_of_b: *a.get() + 1 } });
let p = node!(|a| (Point { x: *a.get(), y: 0 }));   // a struct literal returned: in parentheses

// An output as a dependency, and renamed for the body (roadmap, spec §16).
let x = node!(|a.c| *a.c.get() * 2);
let y = node!(|a.c as color| *color.get() * 2);   // only `color` in the body
let z = node!(|count| count.get() + 1);           // the macro reads it as *count.get() + 1
```

## Syntax

EBNF; quoted text is literal, `Name`, `Type`, `Expr` and `Block` are the host language's.

```ebnf
Node       = "node!" "(" Form { "," Option } [ "," ] ")" ;

Form       = Value                                  (* a source node of a value, a function, a future or a node *)
           | Fields                                 (* a source node whose fields are nodes *)
           | Outputs Body                           (* a source node with outputs; the body runs at creation *)
           | Params [ Outputs ] Body ;              (* a derived node *)

Fields     = Field { "," Field } ;
Field      = Name ":" Expr ;                        (* a value, as node!(Expr) takes it, or a node;
                                                       Expr may name earlier fields *)

Params     = [ "async" ] [ "move" ] "|" Param { "," Param } [ "," ] "|" ;   (* at least one *)
Param      = Path [ "as" Name ] [ ":" Type ] ;      (* `as` renames for the body only *)
Path       = Name { "." Name } ;                    (* a node, or an output of one *)

Outputs    = Name                                   (* one output, where a block follows *)
           | "(" Output { "," Output } [ "," ] ")" ;
Output     = Name [ "{" OutOption { "," OutOption } [ "," ] "}" ] ;
OutOption  = Name ":" Expr ;                        (* init, equals; as on a node *)

Body       = Expr                                   (* without Outputs *)
           | [ "async" [ "move" ] ] Block ;         (* with Outputs *)
Option     = Name [ "=" Expr ] ;                    (* init, equals, no_equals, key, batches, … *)

Emit       = "emit" "{" Name ":" Expr { "," Name ":" Expr } [ "," ] "}" ;   (* a statement in a Body *)
```

- An output list counts as one only where a block follows it. `node!((a, b))` and
  `node!((Point { x: 0 }, Size { w: 1 }))` stay source nodes of a tuple, as today; neither was valid input
  with a block after it, so no existing call changes meaning.
- After `Params`, a name or a parenthesised list followed by a block is an output list: `|x| out { … }`
  has the output `out`. A struct literal returned from a closure is written in parentheses,
  `|x| (Point { … })`. This inverts Rust's reading of `|x| out { … }` (decided); none of lithia's 1 417
  `node!` calls returns an unparenthesised struct literal. Where the braces hold what only a struct
  literal can (`name: value` pairs, `..base`), the macro says to add the parentheses; `|x| out {}` and
  `|x| out { y }` read both ways and are outputs.
- `|x| out` and `|x| (a, b)` without a block stay closures returning `out` and a tuple.
- Fields and options differ by `:` and `=`: `node!(b: 5, c: 3, key = id)`. An output's options are written
  `name: value`, a node's `name = value`.
- `emit` names only declared outputs, each at most once per `emit`.

## Types

Notation: `Source⟨τ⟩` and `Derived⟨τ⟩` are the two node kinds; `Readable⟨τ⟩` is what a dependency needs
(both kinds, and `Accessor⟨τ⟩`, the read-only view); `{ a: X, b: Y }` is a record; `X ∧ Y` is a value that
is both, with the record's fields and the node's operations.

| form | type of `node!(…)` |
|---|---|
| `v : τ` | `Source⟨τ⟩` |
| `f : () → τ` named bare | `Source⟨τ⟩`, `f` called at creation |
| `v : Future⟨τ⟩`, or `f : () → Future⟨τ⟩` named bare | `Source⟨τ⟩`, pending until the future completes |
| `n : Source⟨τ⟩` or `Derived⟨τ⟩` named bare | `n` itself |
| `(v)` | `Source⟨typeof v⟩`, kept as it is |
| `f₁: e₁, …, fₘ: eₘ` | `Source⟨()⟩ ∧ { fⱼ: node!(eⱼ) }` |
| `\|p₁ … pₙ\| b`, with `pᵢ : Readable⟨σᵢ⟩` and `b : τ` | `Derived⟨τ⟩` |
| `\|p₁ … pₙ\| (o₁ … oₘ) b`, with `b : τ` and each `emit` of `oⱼ` of type `τⱼ` | `Derived⟨τ⟩ ∧ { o₁: Derived⟨τ₁⟩, …, oₘ: Derived⟨τₘ⟩ }` |
| `(o₁ … oₘ) b`, with `b : τ` and each `emit` of `oⱼ` of type `τⱼ` | `Source⟨τ⟩ ∧ { o₁: Source⟨τ₁⟩, …, oₘ: Source⟨τₘ⟩ }` |

- `τⱼ` is the type every `emit` of `oⱼ` agrees on, or `init`'s type where nothing emits `oⱼ`.
- A body without a value has `τ = ()`. A node with fields or outputs and no value of its own is
  `Source⟨()⟩` or `Derived⟨()⟩`: there is no default output.

## Rules

The outputs are nodes, so the rules are the ones nodes follow, with these that say how one body feeds
several nodes.

1. **An output is a node** (decided): readable, a dependency, a stream of items (`changes()`), with a status,
   and a handle that keeps its node alive; a source output can be set and has `.accessor()` and `.setter()`
   views. Its handle is a `DerivedNode<τ>` or `SourceNode<τ>`, unless the field is a node already.
2. **`emit` is an item.** `emit { a: x }` publishes an item in which `a` is `x` and every other output and
   the node's own value keep theirs, when and how a `yield` would publish one (spec §3.6, §7.3). A
   synchronous run thus publishes all its emits and its value together, and no reader of several outputs,
   or of an output and the node, sees part of a run. An async body's emits publish as its yields would,
   and a superseded run's emits are discarded with its items.
3. **For a source output, `emit` and `set` are the same write** (decided): `source.out_a.set(4)` and
   `emit { out_a: 4 }` in its body leave the same value and run the same readers.
3a. **The body carries the node's behaviour** (decided): a write from outside to an output is allowed but
   never stops the body, and the body's emits take precedence over it: the body's next emit of the output
   replaces the outside value, and of a write and an emit in one batch, the emit is kept.
4. **An output not emitted keeps its value, and its readers do not run;** an emit equal to the output's
   value, by its `equals`, changes nothing. A derived output is thus a memo.
5. **The outputs share their node's status:** a pending, failed or disposed body makes every output
   pending, failed or disposed; a panic fails them all. **A node may have any number of outputs**
   (decided): the limit of 62 came from the diff's mask and the two status stamps, and outputs named by
   `emit` need neither, so a reader's set of outputs is one word up to 64 and spills to the heap above.
6. **An output is pending until it is first emitted, with `init`, or its type's default, as its value
   meanwhile** (the optimistic value of spec §8). Where the macro can see that a synchronous body emits an
   output on every path (below), the output is never pending and needs neither. An output that is not
   seen to be emitted, has no `init` and whose type has no default is a compile error that asks for
   `init`.
7. **The source form's body runs when the node is created**, as `node!(func)` does (decided): a
   synchronous body has run before `node!` returns, so `init` is never seen for an output it emits; an
   async body leaves the node pending.
8. **The derived form's body runs as any derived node's does:** first once its creation is delivered, then
   whenever a dependency changes.
9. **A node given bare is that node** (decided), as a function given bare is called and a future given
   bare is awaited: `node!(node!(b: 5))` is `node!(b: 5)`. A node that holds a handle is written
   `node!((handle))`, the rarer case, escaped as functions and futures are. Today `node!(handle)` makes a
   node holding the handle, so this changes stated behaviour.
10. **The fields form has no body of its own** (decided): `node!(b: …, c: …)` is its fields, each any
   `node!` form, and a value of `()`.
11. **A field may depend on fields before it, by name**, as a later `let` sees an earlier one (decided): in
   `node!(w: 2, h: 3, area: node!(|w, h| …))` the names `w` and `h` in `area` are the fields, shadowing any
   outer `w` and `h`. Only earlier fields can be named, so the fields cannot form a cycle, and a field's
   parents are created before it, as spec §5.1's order of ids requires. A field with a body is a node of
   its own; fields that are plain values can still share one node underneath (sub-nodes, O11). Nothing costs
   more when it runs: the macro binds the names.

**Seeing that a body emits an output.** Synchronous or async is known from the tokens (`async`, `.await`),
and for a function or future from its type, as `node!(func)` already tells them apart. An output is seen
to be emitted when an `emit` of it is a statement at the top level of a synchronous body, with no
`return`, `?`, `break` or `continue` before it; a panic before it fails the node (rule 5), so it is no
exit. This is conservative: an output emitted on every branch of an `if` is not seen and falls to rule
6's `init` or default. An exact check exists, Rust's own analysis of initialization run on a copy of the
body in which each `emit` assigns a local that is read at every exit, but it compiles the body twice and
must rewrite `?` and early returns; it is worth it only if the conservative rule proves too strict.

## How it maps to Rust

- `node!` with fields or outputs gives a value of a type the macro defines at the call site, unnameable
  like a closure's: one field per output, and `Deref` to the node, so `derived.get()` and `derived.out_a`
  both work. A function takes the outputs it needs; the bundle as a whole passes only as a generic or
  `impl` type, as a closure does.
- Underneath, one node with one value and a stamp per output (today's sub-nodes, spec §7.6) gives rules 2, 4
  and 5 without extra work, and a write reaches only the readers of outputs that changed (O11). A real node
  per output would cost a run per output per change: the profile's `store-projections` against `store`,
  3.3× the instructions.
- An output's handle is literally `DerivedNode<τ>` or `SourceNode<τ>` (rule 1). A handle is then a node
  and an output index: 16 bytes instead of 8, and a branch in each read. `get()` returns a `Ref<τ>`, an
  `Arc` underneath (`Ref::into_arc`), so each output's value lives in an `Arc` of its own: a cell per
  output inside the node's one value, replaced together by each item. That settles D2 for outputs.
- `|b.c|` depends on the output `c` alone (decided): the node reruns when `c` changes, not when `b`'s
  own value does; `b` is held alive and its status is `c`'s. The body reads it as `b.c`. `|b.c as color|`
  renames it for the body, as an import's `as` does in a JavaScript module (decided): the parameter brings
  only `color` into the body, and `color` is `b.c`.
- The macro dereferences a dependency's read (decided, roadmap): `count.get() + 1` reads as
  `*count.get() + 1`. A name in the input list stays a handle, so a body still passes it to a nested
  `node!`, calls `.accessor()` on it, or keeps it. The exact rule is to settle when it is built: a read
  already dereferenced is left alone; a read followed by a method or an index needs no `*` (`count.get()
  .len()` dereferences by itself) and is left alone too; a closure in the body that takes a parameter of
  the same name shadows it; and a body that wants the `Ref` itself needs a way to keep it.

## Open points

1. **Writes to derived outputs.** Spec §16 has writable derived nodes on its roadmap (Solid's writable
   memos, Angular's `linkedSignal`): a set overrides the output until its body next emits it. To look at
   later (2026-12-04).
2. **Nested outputs** (`(pos { … } (x, y))`).
